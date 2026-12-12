//! Timing: median, p95 and worst per frame.

use std::time::{Duration, Instant};

use lumen_vector::{CoverageSink, FillRule, RasterError, Rasterizer, Segment, Size};

/// The most a worst admitted frame may take at the benchmark block size.
pub const FRAME_BUDGET: Duration = Duration::from_millis(16);

/// Per-frame timings of one case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Frames timed.
    pub frames: usize,
    /// The middle frame.
    pub median: Duration,
    /// The 95th percentile (nearest rank).
    pub p95: Duration,
    /// The slowest frame.
    pub worst: Duration,
}

/// Median, p95 and worst of `samples`; `None` if there are none.
#[must_use]
pub fn summarize(samples: &[Duration]) -> Option<Timing> {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let rank = |per_cent: usize| -> Duration {
        // Nearest rank: ceil(p/100 * n), 1-based.
        let k = (per_cent * n).div_ceil(100).clamp(1, n);
        sorted[k - 1]
    };
    if n == 0 {
        return None;
    }
    Some(Timing {
        frames: n,
        median: rank(50),
        p95: rank(95),
        worst: sorted[n - 1],
    })
}

/// A sink that only adds up what it is sent, so a timed fill pays for the
/// rasterizer and not for allocating or checking an image (painting is shared
/// code and is timed apart).
#[derive(Default)]
struct Tally(u64);

impl CoverageSink for Tally {
    fn span(&mut self, _y: u32, _x: u32, coverage: &[u8]) {
        self.0 = self
            .0
            .wrapping_add(coverage.iter().map(|c| u64::from(*c)).sum::<u64>());
    }
}

/// Time `frames` fills (after `warmup` unrecorded ones).
///
/// # Errors
///
/// The first error the rasterizer returned.
pub fn time_fill(
    rasterizer: &mut dyn Rasterizer,
    size: Size,
    segments: &[Segment],
    rule: FillRule,
    warmup: usize,
    frames: usize,
) -> Result<Option<Timing>, RasterError> {
    let mut samples = Vec::with_capacity(frames);
    for i in 0..warmup + frames {
        let mut tally = Tally::default();
        let start = Instant::now();
        rasterizer.fill(size, segments, rule, &mut tally)?;
        let took = start.elapsed();
        std::hint::black_box(tally.0);
        if i >= warmup {
            samples.push(took);
        }
    }
    Ok(summarize(&samples))
}
