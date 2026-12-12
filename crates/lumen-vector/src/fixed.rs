//! The fixed-point number every coordinate is held in.
//!
//! [`Fx`] is a signed 32-bit integer with [`FRAC_BITS`] fraction bits (24.8): one
//! unit is 1/256 of a pixel. Every value is kept inside `[-LIMIT, LIMIT]` (a
//! million pixels each way), so the difference of two coordinates fits in an
//! `i32` and the product of two differences fits in an `i64` with room to spare.
//! Constructors saturate into that range; arithmetic that could leave it is
//! saturating or done in a wider type by the caller.
//!
//! The only way in from a float is [`Fx::from_f64`], which refuses a value that
//! is not finite and clamps before it converts, so no float-to-integer
//! conversion in the crate is unchecked.

/// Fraction bits of [`Fx`].
pub const FRAC_BITS: u32 = 8;

/// The raw value of one pixel.
pub const ONE_RAW: i32 = 1 << FRAC_BITS;

/// The largest coordinate magnitude, in whole pixels, that [`Fx`] holds.
/// Larger inputs saturate to it.
///
/// Reason: it is the overflow bound the geometry rests on. A raw coordinate is
/// below 2^28, so the difference of two fits an `i32` with room to spare, and
/// the product of two differences fits an `i64` (the flattener and the clip
/// work in `i64` and `i128` from there). It is 64 widths of the largest block,
/// so geometry can reach 64 blocks past an edge before a point is moved.
pub const LIMIT_PX: i32 = 1 << 20;

const LIMIT_RAW: i32 = LIMIT_PX << FRAC_BITS;

/// A coordinate or length in 24.8 fixed point, always within
/// `[-LIMIT_PX, LIMIT_PX]` pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fx(i32);

/// A float that was NaN or infinite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotFinite;

impl std::fmt::Display for NotFinite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a coordinate was not a finite number")
    }
}

impl std::error::Error for NotFinite {}

impl Fx {
    /// Zero.
    pub const ZERO: Fx = Fx(0);
    /// One pixel.
    pub const ONE: Fx = Fx(ONE_RAW);
    /// The largest value, `LIMIT_PX` pixels.
    pub const MAX: Fx = Fx(LIMIT_RAW);
    /// The smallest value, `-LIMIT_PX` pixels.
    pub const MIN: Fx = Fx(-LIMIT_RAW);

    /// The value with this raw 24.8 representation, saturated into range.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Fx {
        if raw > LIMIT_RAW {
            Fx(LIMIT_RAW)
        } else if raw < -LIMIT_RAW {
            Fx(-LIMIT_RAW)
        } else {
            Fx(raw)
        }
    }

    /// A raw value from a wider integer, saturated into range.
    #[must_use]
    pub fn from_raw_i64(raw: i64) -> Fx {
        let clamped = raw.clamp(i64::from(-LIMIT_RAW), i64::from(LIMIT_RAW));
        // In range by the clamp above.
        Fx(i32::try_from(clamped).unwrap_or(0))
    }

    /// Whole pixels, saturated into range.
    #[must_use]
    pub const fn from_px(px: i32) -> Fx {
        if px > LIMIT_PX {
            Fx::MAX
        } else if px < -LIMIT_PX {
            Fx::MIN
        } else {
            Fx(px << FRAC_BITS)
        }
    }

    /// The nearest value to `v` pixels, saturated into range.
    ///
    /// # Errors
    ///
    /// [`NotFinite`] when `v` is NaN or infinite.
    pub fn from_f64(v: f64) -> Result<Fx, NotFinite> {
        if !v.is_finite() {
            return Err(NotFinite);
        }
        let scaled = (v * f64::from(ONE_RAW))
            .round()
            .clamp(f64::from(-LIMIT_RAW), f64::from(LIMIT_RAW));
        // `scaled` is finite, integral and within the i32 range here, so the
        // conversion is exact; it is the only float-to-integer conversion.
        #[allow(clippy::cast_possible_truncation)]
        let raw = scaled as i32;
        Ok(Fx(raw))
    }

    /// The raw 24.8 representation.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// The value in pixels as a float (for tests and diagnostics only).
    #[must_use]
    pub fn to_f64(self) -> f64 {
        f64::from(self.0) / f64::from(ONE_RAW)
    }

    /// The largest whole pixel not above the value.
    #[must_use]
    pub const fn floor_px(self) -> i32 {
        self.0 >> FRAC_BITS
    }

    /// The smallest whole pixel not below the value.
    #[must_use]
    pub const fn ceil_px(self) -> i32 {
        (self.0 + ONE_RAW - 1) >> FRAC_BITS
    }

    /// Sum, saturated into range.
    #[must_use]
    pub fn saturating_add(self, other: Fx) -> Fx {
        Fx::from_raw_i64(i64::from(self.0) + i64::from(other.0))
    }

    /// Difference, saturated into range.
    #[must_use]
    pub fn saturating_sub(self, other: Fx) -> Fx {
        Fx::from_raw_i64(i64::from(self.0) - i64::from(other.0))
    }

    /// Negation (the range is symmetric, so this is exact).
    #[must_use]
    pub const fn neg(self) -> Fx {
        Fx(-self.0)
    }

    /// Absolute value.
    #[must_use]
    pub const fn abs(self) -> Fx {
        Fx(self.0.abs())
    }
}

/// The integer square root, rounded down.
pub(crate) fn isqrt(v: u128) -> u128 {
    if v < 2 {
        return v;
    }
    let mut x = v;
    let mut y = x.div_ceil(2);
    while y < x {
        x = y;
        y = x.midpoint(v / x);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_round_to_the_nearest_256th_and_saturate() {
        assert_eq!(Fx::from_f64(1.5), Ok(Fx::from_raw(384)));
        assert_eq!(Fx::from_f64(-0.001), Ok(Fx::ZERO));
        assert_eq!(Fx::from_f64(0.003), Ok(Fx::from_raw(1)));
        assert_eq!(Fx::from_f64(1e300), Ok(Fx::MAX));
        assert_eq!(Fx::from_f64(-1e300), Ok(Fx::MIN));
        assert_eq!(Fx::from_f64(f64::NAN), Err(NotFinite));
        assert_eq!(Fx::from_f64(f64::INFINITY), Err(NotFinite));
        assert_eq!(Fx::from_f64(f64::NEG_INFINITY), Err(NotFinite));
    }

    #[test]
    fn constructors_and_sums_stay_in_range() {
        assert_eq!(Fx::from_raw(i32::MAX), Fx::MAX);
        assert_eq!(Fx::from_raw(i32::MIN), Fx::MIN);
        assert_eq!(Fx::from_px(i32::MAX), Fx::MAX);
        assert_eq!(Fx::MAX.saturating_add(Fx::MAX), Fx::MAX);
        assert_eq!(Fx::MIN.saturating_sub(Fx::MAX), Fx::MIN);
        assert_eq!(Fx::MIN.neg(), Fx::MAX);
    }

    #[test]
    fn floor_and_ceil_are_in_whole_pixels() {
        assert_eq!(Fx::from_raw(257).floor_px(), 1);
        assert_eq!(Fx::from_raw(257).ceil_px(), 2);
        assert_eq!(Fx::from_raw(256).ceil_px(), 1);
        assert_eq!(Fx::from_raw(-1).floor_px(), -1);
        assert_eq!(Fx::from_raw(-1).ceil_px(), 0);
    }
}
