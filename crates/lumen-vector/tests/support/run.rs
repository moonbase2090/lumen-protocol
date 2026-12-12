//! Running a rasterizer on a case and checking what it sends.

use lumen_vector::{CoverageSink, FillRule, RasterError, Rasterizer, Segment, Size};

/// What a fill produced, with the sink contract checked as it arrived.
#[derive(Debug, Default)]
pub struct Image {
    /// Block width in pixels.
    pub width: u32,
    /// Block height in pixels.
    pub height: u32,
    /// Coverage, row-major, one byte per pixel.
    pub coverage: Vec<u8>,
    /// Spans that fell outside the block.
    pub out_of_bounds: u64,
    /// Pixels sent more than once in the one fill.
    pub repeated: u64,
    written: Vec<bool>,
}

impl Image {
    /// An empty image for a block of `size`.
    #[must_use]
    pub fn new(size: Size) -> Image {
        let n = usize::try_from(size.pixels()).unwrap_or(0);
        Image {
            width: size.width(),
            height: size.height(),
            coverage: vec![0; n],
            written: vec![false; n],
            ..Image::default()
        }
    }

    /// Both contract counters are zero.
    #[must_use]
    pub const fn contract_held(&self) -> bool {
        self.out_of_bounds == 0 && self.repeated == 0
    }
}

impl CoverageSink for Image {
    fn span(&mut self, y: u32, x: u32, coverage: &[u8]) {
        let len = u32::try_from(coverage.len()).unwrap_or(u32::MAX);
        if y >= self.height || x.checked_add(len).is_none_or(|end| end > self.width) {
            self.out_of_bounds += 1;
            return;
        }
        let base = usize::try_from(y).unwrap_or(0) * usize::try_from(self.width).unwrap_or(0)
            + usize::try_from(x).unwrap_or(0);
        for (k, &c) in coverage.iter().enumerate() {
            let i = base + k;
            if let (Some(seen), Some(slot)) = (self.written.get_mut(i), self.coverage.get_mut(i)) {
                if *seen {
                    self.repeated += 1;
                }
                *seen = true;
                *slot = c;
            }
        }
    }
}

/// Fill `segments` with `rasterizer` into a fresh [`Image`].
///
/// # Errors
///
/// What the rasterizer returned.
pub fn render(
    rasterizer: &mut dyn Rasterizer,
    size: Size,
    segments: &[Segment],
    rule: FillRule,
) -> Result<Image, RasterError> {
    let mut image = Image::new(size);
    rasterizer.fill(size, segments, rule, &mut image)?;
    Ok(image)
}

/// The largest per-pixel difference between two coverage images of one size,
/// or `None` if their sizes differ.
#[must_use]
pub fn max_difference(a: &Image, b: &Image) -> Option<u8> {
    if a.width != b.width || a.height != b.height {
        return None;
    }
    Some(
        a.coverage
            .iter()
            .zip(&b.coverage)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0),
    )
}
