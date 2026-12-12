//! The target surface and the shared painting of coverage onto it.
//!
//! [`Surface`] is premultiplied RGBA8, row-major, four bytes a pixel, with no
//! padding (`stride = width * 4`). [`PaintSink`] is the [`CoverageSink`] every
//! rasterizer paints through: it shades each covered pixel with the op's
//! [`Paint`], blends source-over, and records the rectangle it touched for
//! damage tracking. All of it is integer arithmetic.
//!
//! Colours in a [`Paint`] are straight alpha; they are premultiplied here.
//! Gradient colours are interpolated premultiplied (as CSS does), at pixel
//! centres, and a gradient whose two points coincide paints nothing (as Canvas
//! 2D does).

use crate::fixed::FRAC_BITS;
use crate::geom::{PixelRect, Size};
use crate::list::{Gradient, Paint, Rgba8};
use crate::raster::CoverageSink;

/// A premultiplied RGBA8 image the size of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surface {
    size: Size,
    data: Vec<u8>,
}

impl Surface {
    /// Bytes a surface of `size` holds (admission charges this).
    #[must_use]
    pub fn bytes(size: Size) -> u64 {
        size.pixels() * 4
    }

    /// A transparent surface of `size`.
    #[must_use]
    pub fn new(size: Size) -> Surface {
        let len = usize::try_from(Surface::bytes(size)).unwrap_or(0);
        Surface {
            size,
            data: vec![0; len],
        }
    }

    /// Its size.
    #[must_use]
    pub const fn size(&self) -> Size {
        self.size
    }

    /// Bytes per row.
    #[must_use]
    pub fn stride(&self) -> usize {
        usize::try_from(self.size.width()).unwrap_or(0) * 4
    }

    /// The pixels, premultiplied RGBA, row-major.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Set every pixel to transparent.
    pub fn clear(&mut self) {
        self.data.fill(0);
    }

    /// The pixel at `(x, y)` as premultiplied `[r, g, b, a]`, if inside.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let i = self.index(x, y)?;
        let p = self.data.get(i..i + 4)?;
        Some([p[0], p[1], p[2], p[3]])
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.size.width() || y >= self.size.height() {
            return None;
        }
        let i = (u64::from(y) * u64::from(self.size.width()) + u64::from(x)) * 4;
        usize::try_from(i).ok()
    }
}

/// `a * b / 255`, rounded, for bytes.
fn mul255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

fn premultiply(c: Rgba8) -> [u32; 4] {
    let a = u32::from(c.a);
    [
        mul255(u32::from(c.r), a),
        mul255(u32::from(c.g), a),
        mul255(u32::from(c.b), a),
        a,
    ]
}

enum Shader {
    Solid([u32; 4]),
    Linear {
        x0: i64,
        y0: i64,
        dx: i64,
        dy: i64,
        len2: i128,
        stops: Vec<(u32, [u32; 4])>,
    },
    Nothing,
}

impl Shader {
    fn new(paint: &Paint) -> Shader {
        match paint {
            Paint::Solid(c) => Shader::Solid(premultiply(*c)),
            Paint::Linear(g) => Shader::linear(g),
        }
    }

    fn linear(g: &Gradient) -> Shader {
        let (x0, y0) = (i64::from(g.p0().x.raw()), i64::from(g.p0().y.raw()));
        let dx = i64::from(g.p1().x.raw()) - x0;
        let dy = i64::from(g.p1().y.raw()) - y0;
        let len2 = i128::from(dx) * i128::from(dx) + i128::from(dy) * i128::from(dy);
        if len2 == 0 {
            return Shader::Nothing;
        }
        let stops = g
            .stops()
            .iter()
            .map(|s| (u32::from(s.offset), premultiply(s.color)))
            .collect();
        Shader::Linear {
            x0,
            y0,
            dx,
            dy,
            len2,
            stops,
        }
    }

    /// The premultiplied colour at pixel `(x, y)`, or `None` for nothing: the
    /// per-pixel definition the span paths are tested against.
    #[cfg(test)]
    fn at(&self, x: u32, y: u32) -> Option<[u32; 4]> {
        match self {
            Shader::Solid(c) => Some(*c),
            Shader::Nothing => None,
            Shader::Linear {
                x0,
                y0,
                dx,
                dy,
                len2,
                stops,
            } => {
                let half = 1_i64 << (FRAC_BITS - 1);
                let px = (i64::from(x) << FRAC_BITS) + half - x0;
                let py = (i64::from(y) << FRAC_BITS) + half - y0;
                let dot = i128::from(px) * i128::from(*dx) + i128::from(py) * i128::from(*dy);
                let t = (dot * 65535 / len2).clamp(0, 65535);
                let t = u32::try_from(t).unwrap_or(0);
                Some(stop_colour(stops, t))
            }
        }
    }
}

fn stop_colour(stops: &[(u32, [u32; 4])], t: u32) -> [u32; 4] {
    let Some(&(first_at, first)) = stops.first() else {
        return [0; 4];
    };
    if t <= first_at {
        return first;
    }
    for pair in stops.windows(2) {
        let ((a_at, a), (b_at, b)) = (pair[0], pair[1]);
        if t <= b_at {
            let span = b_at - a_at;
            if span == 0 {
                return b;
            }
            let f = t - a_at;
            let mut out = [0; 4];
            for i in 0..4 {
                out[i] = (a[i] * (span - f) + b[i] * f + span / 2) / span;
            }
            return out;
        }
    }
    stops.last().map_or([0; 4], |s| s.1)
}

/// Paints one fill's coverage onto a [`Surface`] and records the damage.
pub struct PaintSink<'a> {
    surface: &'a mut Surface,
    shader: Shader,
    damage: PixelRect,
}

impl<'a> PaintSink<'a> {
    /// A sink painting `paint` onto `surface`.
    #[must_use]
    pub fn new(surface: &'a mut Surface, paint: &Paint) -> PaintSink<'a> {
        PaintSink {
            surface,
            shader: Shader::new(paint),
            damage: PixelRect::default(),
        }
    }

    /// The pixels touched so far.
    #[must_use]
    pub const fn damage(&self) -> PixelRect {
        self.damage
    }
}

/// Blend premultiplied `src` at coverage `cov` over the pixel `dst`.
fn blend(dst: &mut [u8], src: [u32; 4], cov: u32) {
    let s = [
        mul255(src[0], cov),
        mul255(src[1], cov),
        mul255(src[2], cov),
        mul255(src[3], cov),
    ];
    let keep = 255 - s[3];
    for (d, s) in dst.iter_mut().zip(s) {
        let v = s + mul255(u32::from(*d), keep);
        *d = u8::try_from(v.min(255)).unwrap_or(255);
    }
}

impl CoverageSink for PaintSink<'_> {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        let width = self.surface.size.width();
        if y >= self.surface.size.height() || x >= width {
            return;
        }
        let room = usize::try_from(width - x).unwrap_or(0);
        let coverage = &coverage[..coverage.len().min(room)];
        let Some(start) = self.surface.index(x, y) else {
            return;
        };
        let Some(row) = self.surface.data.get_mut(start..start + coverage.len() * 4) else {
            return;
        };
        let (mut lo, mut hi) = (usize::MAX, 0);
        match &self.shader {
            Shader::Nothing => return,
            Shader::Solid(src) => {
                let opaque = src[3] == 255;
                let bytes = src.map(|c| u8::try_from(c).unwrap_or(255));
                for (k, (dst, &cov)) in row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(coverage)
                    .enumerate()
                {
                    if cov == 0 {
                        continue;
                    }
                    if cov == 255 && opaque {
                        *dst = bytes;
                    } else {
                        blend(&mut dst[..], *src, u32::from(cov));
                    }
                    lo = lo.min(k);
                    hi = k + 1;
                }
            }
            Shader::Linear {
                x0,
                y0,
                dx,
                dy,
                len2,
                stops,
            } => {
                let half = 1_i64 << (FRAC_BITS - 1);
                let px = (i64::from(x) << FRAC_BITS) + half - x0;
                let py = (i64::from(y) << FRAC_BITS) + half - y0;
                // The dot product at the first pixel, then one step a pixel.
                let mut dot = i128::from(px) * i128::from(*dx) + i128::from(py) * i128::from(*dy);
                let step = i128::from(*dx) << FRAC_BITS;
                for (k, (dst, &cov)) in row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(coverage)
                    .enumerate()
                {
                    if cov != 0 {
                        let t = u32::try_from((dot * 65535 / len2).clamp(0, 65535)).unwrap_or(0);
                        blend(&mut dst[..], stop_colour(stops, t), u32::from(cov));
                        lo = lo.min(k);
                        hi = k + 1;
                    }
                    dot += step;
                }
            }
        }
        if lo < hi {
            let to_x = |k: usize| x + u32::try_from(k).unwrap_or(0);
            self.damage = self.damage.union(PixelRect {
                x0: to_x(lo),
                y0: y,
                x1: to_x(hi),
                y1: y + 1,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{BadSize, Point};
    use crate::list::Stop;

    #[test]
    fn half_coverage_of_opaque_red_on_transparent_is_half_red() -> Result<(), BadSize> {
        let mut s = Surface::new(Size::new(4, 2)?);
        let mut sink = PaintSink::new(&mut s, &Paint::Solid(Rgba8::new(255, 0, 0, 255)));
        sink.span(1, 1, &[128, 255, 0]);
        assert_eq!(
            sink.damage(),
            PixelRect {
                x0: 1,
                y0: 1,
                x1: 3,
                y1: 2
            }
        );
        assert_eq!(s.pixel(1, 1), Some([128, 0, 0, 128]));
        assert_eq!(s.pixel(2, 1), Some([255, 0, 0, 255]));
        assert_eq!(s.pixel(3, 1), Some([0, 0, 0, 0]));
        Ok(())
    }

    #[test]
    fn spans_past_the_edge_are_cut_not_written() -> Result<(), BadSize> {
        let mut s = Surface::new(Size::new(2, 1)?);
        let mut sink = PaintSink::new(&mut s, &Paint::Solid(Rgba8::new(0, 0, 255, 255)));
        sink.span(0, 1, &[255, 255, 255]);
        sink.span(5, 0, &[255]);
        sink.span(0, 9, &[255]);
        assert_eq!(
            sink.damage(),
            PixelRect {
                x0: 1,
                y0: 0,
                x1: 2,
                y1: 1
            }
        );
        Ok(())
    }

    #[test]
    fn a_gradient_runs_between_its_stops_and_a_point_gradient_paints_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let stops = [
            Stop {
                offset: 0,
                color: Rgba8::new(0, 0, 0, 255),
            },
            Stop {
                offset: 65535,
                color: Rgba8::new(255, 255, 255, 255),
            },
        ];
        let g = Gradient::new(Point::px(0, 0), Point::px(4, 0), &stops)?;
        let mut s = Surface::new(Size::new(4, 1)?);
        PaintSink::new(&mut s, &Paint::Linear(g)).span(0, 0, &[255; 4]);
        let reds: Vec<u8> = (0..4).filter_map(|x| s.pixel(x, 0)).map(|p| p[0]).collect();
        // Pixel centres at 0.5, 1.5, 2.5, 3.5 of 4.
        assert_eq!(reds, vec![32, 96, 159, 223]);
        let point = Gradient::new(Point::px(1, 1), Point::px(1, 1), &stops)?;
        let mut t = Surface::new(Size::new(2, 2)?);
        let mut sink = PaintSink::new(&mut t, &Paint::Linear(point));
        sink.span(0, 0, &[255, 255]);
        assert!(sink.damage().is_empty());
        Ok(())
    }

    #[test]
    fn the_fast_span_paths_match_the_per_pixel_definition() -> Result<(), Box<dyn std::error::Error>>
    {
        let stops = [
            Stop {
                offset: 0,
                color: Rgba8::new(10, 200, 30, 255),
            },
            Stop {
                offset: 30000,
                color: Rgba8::new(250, 20, 90, 128),
            },
            Stop {
                offset: 65535,
                color: Rgba8::new(0, 0, 255, 40),
            },
        ];
        let paints = [
            Paint::Solid(Rgba8::new(255, 0, 0, 255)),
            Paint::Solid(Rgba8::new(30, 60, 90, 100)),
            Paint::Linear(Gradient::new(Point::px(-3, 2), Point::px(40, 9), &stops)?),
        ];
        let size = Size::new(37, 3)?;
        let coverage: Vec<u8> = (0..37_u32)
            .map(|i| u8::try_from((i * 71) % 256).unwrap_or(0))
            .collect();
        for paint in &paints {
            // A non-blank background so the blend is exercised.
            let mut fast = Surface::new(size);
            fast.data
                .iter_mut()
                .enumerate()
                .for_each(|(i, b)| *b = u8::try_from(i % 97).unwrap_or(0));
            let mut slow = fast.clone();
            PaintSink::new(&mut fast, paint).span(1, 0, &coverage);
            let shader = Shader::new(paint);
            for (k, &cov) in coverage.iter().enumerate() {
                let x = u32::try_from(k)?;
                if cov == 0 {
                    continue;
                }
                if let (Some(src), Some(i)) = (shader.at(x, 1), slow.index(x, 1)) {
                    blend(&mut slow.data[i..i + 4], src, u32::from(cov));
                }
            }
            assert_eq!(fast, slow, "{paint:?}");
        }
        Ok(())
    }
}
