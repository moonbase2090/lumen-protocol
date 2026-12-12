//! Golden coverage images: binary PGM (`P5`) files, one per case and
//! rasterizer-independent. A rasterizer matches when no pixel is more than
//! [`TOLERANCE`] away.

use std::fs;
use std::path::{Path, PathBuf};

use super::run::Image;

/// The per-pixel difference allowed against a golden: one 8-bit step, as the
/// rasterizer contract allows in every pixel.
pub const TOLERANCE: u8 = 1;

/// Where the goldens live.
#[must_use]
pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The PGM bytes of `image`.
#[must_use]
pub fn encode(image: &Image) -> Vec<u8> {
    let mut out = format!("P5\n{} {}\n255\n", image.width, image.height).into_bytes();
    out.extend_from_slice(&image.coverage);
    out
}

/// Read a PGM written by [`encode`] as `(width, height, pixels)`.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut parts = bytes.splitn(4, |b| *b == b'\n');
    if parts.next()? != b"P5" {
        return None;
    }
    let dims = std::str::from_utf8(parts.next()?).ok()?;
    let (w, h) = dims.split_once(' ')?;
    let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
    if parts.next()? != b"255" {
        return None;
    }
    let pixels = parts.next()?.to_vec();
    (pixels.len() == usize::try_from(u64::from(w) * u64::from(h)).ok()?).then_some((w, h, pixels))
}

/// How an image compares with its golden.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Within [`TOLERANCE`] everywhere.
    Match,
    /// No golden file exists for this case.
    Missing,
    /// The golden is not a valid image or has another size.
    Mismatched,
    /// The largest difference was above the tolerance, first at `(x, y)`.
    Differs {
        /// Largest difference.
        max: u8,
        /// First pixel above the tolerance.
        first: (u32, u32),
    },
}

/// Compare `image` with the golden file called `name`.
#[must_use]
pub fn compare(name: &str, image: &Image) -> Verdict {
    let Ok(bytes) = fs::read(dir().join(format!("{name}.pgm"))) else {
        return Verdict::Missing;
    };
    let Some((w, h, pixels)) = decode(&bytes) else {
        return Verdict::Mismatched;
    };
    if (w, h) != (image.width, image.height) {
        return Verdict::Mismatched;
    }
    let mut max = 0;
    let mut first = None;
    for (i, (a, b)) in pixels.iter().zip(&image.coverage).enumerate() {
        let d = a.abs_diff(*b);
        max = max.max(d);
        if d > TOLERANCE && first.is_none() {
            let i = u32::try_from(i).unwrap_or(0);
            first = Some((i % w, i / w));
        }
    }
    first.map_or(Verdict::Match, |first| Verdict::Differs { max, first })
}

/// Write `image` as the golden called `name` (used to bless a new golden from
/// the reference rasterizer, never from the one under test).
///
/// # Errors
///
/// The I/O error from writing the file.
pub fn write(name: &str, image: &Image) -> std::io::Result<()> {
    fs::create_dir_all(dir())?;
    fs::write(dir().join(format!("{name}.pgm")), encode(image))
}
