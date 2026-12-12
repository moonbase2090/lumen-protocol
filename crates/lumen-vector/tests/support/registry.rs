//! The rasterizers under test.
//!
//! Each entry is added here when its branch lands. The harness tests and the
//! bench run every entry on every case.

use lumen_vector::dense::Dense;
use lumen_vector::sparse::Sparse;
use lumen_vector::{CoverageSink, FillRule, RasterError, Rasterizer, Segment, Size};

/// A named rasterizer.
pub struct Entry {
    /// Its name in reports.
    pub name: &'static str,
    /// The rasterizer.
    pub rasterizer: Box<dyn Rasterizer>,
}

/// A rasterizer that covers the whole block fully and ignores the segments.
/// It exists only so the harness can be tested before the real ones land:
/// it checks the plumbing, not any geometry.
pub struct Whole;

impl Rasterizer for Whole {
    fn scratch_bytes(&self, _size: Size, _segments: u64) -> u64 {
        0
    }

    fn fill(
        &mut self,
        size: Size,
        _segments: &[Segment],
        _rule: FillRule,
        sink: &mut dyn CoverageSink,
    ) -> Result<(), RasterError> {
        let row = vec![255u8; usize::try_from(size.width()).unwrap_or(0)];
        for y in 0..size.height() {
            sink.span(y, 0, &row);
        }
        Ok(())
    }
}

/// Every rasterizer under test.
#[must_use]
pub fn all() -> Vec<Entry> {
    vec![
        Entry {
            name: "whole",
            rasterizer: Box::new(Whole),
        },
        Entry {
            name: "sparse",
            rasterizer: Box::new(Sparse::new()),
        },
        Entry {
            name: "dense",
            rasterizer: Box::new(Dense::new()),
        },
    ]
}
