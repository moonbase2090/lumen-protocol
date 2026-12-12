//! The capability query: every limit a producer may need, by a stable name, so
//! it can shape a list that will be admitted instead of finding out by refusal.
//!
//! There are two kinds of limit:
//!
//! - **Format limits**, fixed by the crate ([`FORMAT`]): the coordinate range,
//!   the largest block, the gradient stop count, the size of the fixed
//!   expansions, the flattening caps and tolerances. They are part of what the
//!   list means and do not change with settings.
//! - **Budget limits**, from admission (`Limits::advertised()`): counts, work
//!   and bytes. Those come from a default, may be raised by a local terminal
//!   setting and lowered by policy (policy wins); the values given here are the
//!   resolved ones in force.
//!
//! The terminal answers a capability query with [`capabilities`]: the format
//! limits, then the budget limits. A setting that raises or lowers a budget
//! limit uses the same name under `[vector.limits]`.

use crate::clip::MAX_PIECES;
use crate::fixed::{FRAC_BITS, Fx, LIMIT_PX};
use crate::flatten::{DEFAULT_TOLERANCE, MAX_CURVE_SEGMENTS, MIN_TOLERANCE};
use crate::geom::MAX_SIDE_PX;
use crate::list::{ARC_ELEMENTS, MAX_STOPS, RECT_ELEMENTS};
use crate::stroke::MAX_DISC_SIDES;

fn raw(v: Fx) -> u64 {
    u64::try_from(v.raw()).unwrap_or(0)
}

fn wide(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// The format limits, by stable name. Lengths and tolerances are in raw units
/// (1/256 px) where the name says `_raw`, otherwise in whole pixels or counts.
pub const FORMAT_NAMES: [&str; 11] = [
    "fraction_bits",
    "coordinate_range_px",
    "max_side_px",
    "max_gradient_stops",
    "rect_elements",
    "arc_elements",
    "max_curve_segments",
    "max_disc_sides",
    "max_clip_pieces",
    "min_tolerance_raw",
    "default_tolerance_raw",
];

/// The format limits with their values, in the order of [`FORMAT_NAMES`].
#[must_use]
pub fn format() -> [(&'static str, u64); 11] {
    let values = [
        u64::from(FRAC_BITS),
        u64::try_from(LIMIT_PX).unwrap_or(0),
        u64::from(MAX_SIDE_PX),
        wide(MAX_STOPS),
        u64::from(RECT_ELEMENTS),
        u64::from(ARC_ELEMENTS),
        u64::from(MAX_CURVE_SEGMENTS),
        u64::from(MAX_DISC_SIDES),
        MAX_PIECES,
        raw(MIN_TOLERANCE),
        raw(DEFAULT_TOLERANCE),
    ];
    let mut out = [("", 0); 11];
    for (slot, (name, value)) in out.iter_mut().zip(FORMAT_NAMES.iter().zip(values)) {
        *slot = (name, value);
    }
    out
}

/// A budget limit whose name is already taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateName(pub &'static str);

impl std::fmt::Display for DuplicateName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the limit {} is named twice", self.0)
    }
}

impl std::error::Error for DuplicateName {}

/// The answer to a capability query: the format limits, then `budget` (the
/// resolved admission limits, as `Limits::advertised()` gives them).
///
/// # Errors
///
/// [`DuplicateName`] if a name in `budget` is a format name or repeats, so two
/// values can never be advertised under one name.
pub fn capabilities(
    budget: &[(&'static str, u64)],
) -> Result<Vec<(&'static str, u64)>, DuplicateName> {
    let mut out: Vec<(&'static str, u64)> = format().to_vec();
    for &(name, value) in budget {
        if out.iter().any(|(n, _)| *n == name) {
            return Err(DuplicateName(name));
        }
        out.push((name, value));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_limits_have_their_stable_names_and_current_values() {
        let f = format();
        let get = |n: &str| f.iter().find(|(k, _)| *k == n).map(|(_, v)| *v);
        assert_eq!(get("fraction_bits"), Some(8));
        assert_eq!(get("coordinate_range_px"), Some(1 << 20));
        assert_eq!(get("max_side_px"), Some(16_384));
        assert_eq!(get("max_gradient_stops"), Some(4));
        assert_eq!(get("max_curve_segments"), Some(1024));
        assert_eq!(get("max_disc_sides"), Some(4096));
        assert_eq!(get("min_tolerance_raw"), Some(16));
        assert_eq!(get("default_tolerance_raw"), Some(64));
        let names: Vec<&str> = f.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, FORMAT_NAMES);
    }

    #[test]
    fn budget_limits_follow_the_format_limits() -> Result<(), DuplicateName> {
        let all = capabilities(&[("max_ops", 10), ("max_work", 20)])?;
        assert_eq!(all.len(), FORMAT_NAMES.len() + 2);
        assert_eq!(
            &all[FORMAT_NAMES.len()..],
            &[("max_ops", 10), ("max_work", 20)]
        );
        Ok(())
    }

    #[test]
    fn a_name_is_never_advertised_twice() {
        assert_eq!(
            capabilities(&[("max_side_px", 1)]),
            Err(DuplicateName("max_side_px"))
        );
        assert_eq!(
            capabilities(&[("max_ops", 1), ("max_ops", 2)]),
            Err(DuplicateName("max_ops"))
        );
    }
}
