//! Exact numbers.
//!
//! Cells and thresholds are read with `cmdrvl_core::exact_decimal`, the
//! family's exact decimal, and masses are summed with it. Ratios of those
//! values are compared here as exact integer fractions. Nothing goes through
//! floating point until a finished ratio is rounded for the report, so no
//! result depends on row order or on how a sum was grouped.

use std::cmp::Ordering;

use cmdrvl_core::exact_decimal::{DecimalError, ExactDecimal};
use num_bigint::{BigInt, Sign};

/// Places kept when a ratio is rounded for the report.
pub const REPORT_PLACES: u32 = 6;

/// Why a piece of text is not a usable number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberError {
    /// `NaN`, `inf`, `Infinity` and their signed forms, in any letter case.
    NonFinite,
    /// Anything else `ExactDecimal` does not read: thousands separators,
    /// currency or percent signs, a leading `+` or zero, surrounding spaces,
    /// or a value outside its bounds.
    NotANumber,
}

/// Read one number exactly. The grammar is the JSON number token:
/// `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
pub fn parse_number(text: &[u8]) -> Result<ExactDecimal, NumberError> {
    let unsigned = text
        .strip_prefix(b"-")
        .or_else(|| text.strip_prefix(b"+"))
        .unwrap_or(text);
    if [&b"nan"[..], b"inf", b"infinity"]
        .iter()
        .any(|word| unsigned.eq_ignore_ascii_case(word))
    {
        return Err(NumberError::NonFinite);
    }
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| ExactDecimal::parse(text).ok())
        .ok_or(NumberError::NotANumber)
}

fn pow10(exponent: u32) -> BigInt {
    BigInt::from(10u8).pow(exponent)
}

/// `(mantissa, scale)` with `value == mantissa / 10^scale`, read from the
/// plain decimal text `ExactDecimal` prints.
fn mantissa_and_scale(value: &ExactDecimal) -> (BigInt, u32) {
    let text = value.to_key_string();
    let scale = text.find('.').map_or(0, |dot| text.len() - dot - 1);
    let digits: Vec<u8> = text.bytes().filter(|&byte| byte != b'.').collect();
    // `to_key_string` prints an optional `-`, digits and at most one point.
    let mantissa = BigInt::parse_bytes(&digits, 10).unwrap_or_default();
    (mantissa, scale as u32)
}

/// The values as integers over one shared power of ten.
fn common_mantissas(values: &[&ExactDecimal]) -> Vec<BigInt> {
    let parts: Vec<(BigInt, u32)> = values
        .iter()
        .map(|value| mantissa_and_scale(value))
        .collect();
    let scale = parts.iter().map(|(_, scale)| *scale).max().unwrap_or(0);
    parts
        .into_iter()
        .map(|(mantissa, own)| mantissa * pow10(scale - own))
        .collect()
}

/// Accumulate exactly before applying the bounds on the final decimal.
pub(crate) fn algebraic_sum<'a>(
    values: impl Iterator<Item = &'a ExactDecimal>,
) -> Result<ExactDecimal, DecimalError> {
    let mut total = BigInt::default();
    let mut scale = 0;
    for (mantissa, own_scale) in values.map(mantissa_and_scale) {
        if own_scale > scale {
            total *= pow10(own_scale - scale);
            scale = own_scale;
        }
        total += mantissa * pow10(scale - own_scale);
    }
    ExactDecimal::parse(&format!("{total}e-{scale}"))
}

/// An exact fraction with a positive denominator. Not reduced: only
/// comparison and rounding are needed.
#[derive(Debug, Clone)]
pub struct Ratio {
    numerator: BigInt,
    denominator: BigInt,
}

impl Ratio {
    /// `denominator` must be positive.
    fn new(numerator: BigInt, denominator: BigInt) -> Self {
        debug_assert!(denominator.sign() == Sign::Plus);
        Ratio {
            numerator,
            denominator,
        }
    }

    pub fn from_counts(numerator: u64, denominator: u64) -> Self {
        Ratio::new(BigInt::from(numerator), BigInt::from(denominator))
    }

    /// `numerator / denominator`. `denominator` must be nonzero.
    pub fn of(numerator: &ExactDecimal, denominator: &ExactDecimal) -> Self {
        let mut parts = common_mantissas(&[numerator, denominator]);
        let denominator = parts.pop().unwrap_or_default();
        let numerator = parts.pop().unwrap_or_default();
        if denominator.sign() == Sign::Minus {
            Ratio::new(-numerator, -denominator)
        } else {
            Ratio::new(numerator, denominator)
        }
    }

    pub fn from_decimal(value: &ExactDecimal) -> Self {
        let (mantissa, scale) = mantissa_and_scale(value);
        Ratio::new(mantissa, pow10(scale))
    }

    pub fn one() -> Self {
        Ratio::from_counts(1, 1)
    }

    pub fn min(self, other: Ratio) -> Ratio {
        if other < self { other } else { self }
    }

    /// Rounded half-up to [`REPORT_PLACES`] places, for display only.
    pub fn rounded(&self) -> f64 {
        let scaled = BigInt::from(self.numerator.magnitude().clone()) * pow10(REPORT_PLACES) * 2
            + &self.denominator;
        let quotient: BigInt = scaled / (&self.denominator * 2);
        let quotient = quotient.to_string();
        let places = REPORT_PLACES as usize;
        let padded = format!("{quotient:0>width$}", width = places + 1);
        let (int_part, frac_part) = padded.split_at(padded.len() - places);
        let magnitude = format!("{int_part}.{frac_part}")
            .parse::<f64>()
            .unwrap_or(f64::NAN);
        if self.numerator.sign() == Sign::Minus && magnitude != 0.0 {
            -magnitude
        } else {
            magnitude
        }
    }
}

impl PartialEq for Ratio {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Ratio {}

impl Ord for Ratio {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.numerator * &other.denominator).cmp(&(&other.numerator * &self.denominator))
    }
}

impl PartialOrd for Ratio {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// What a set of non-negative weights says about concentration.
pub struct WeightShape {
    /// Kish effective sample size, `(Σw)² / Σw²`.
    pub n_eff: Ratio,
    pub top_1_share: Ratio,
    pub top_3_share: Ratio,
}

/// `None` when the weights sum to zero (or there are none).
pub fn weight_shape(weights: &[&ExactDecimal]) -> Option<WeightShape> {
    let mut mantissas = common_mantissas(weights);
    let total: BigInt = mantissas.iter().sum();
    if total.sign() != Sign::Plus {
        return None;
    }
    let squares: BigInt = mantissas.iter().map(|mantissa| mantissa * mantissa).sum();
    mantissas.sort_by(|a, b| b.cmp(a));
    let top = |count: usize| -> BigInt { mantissas.iter().take(count).sum() };
    Some(WeightShape {
        n_eff: Ratio::new(&total * &total, squares),
        top_1_share: Ratio::new(top(1), total.clone()),
        top_3_share: Ratio::new(top(3), total),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(text: &str) -> ExactDecimal {
        parse_number(text.as_bytes()).unwrap()
    }

    #[test]
    fn reads_plain_and_exponent_forms() {
        assert_eq!(dec("48200000.00").to_key_string(), "48200000");
        assert_eq!(dec("-0.05").to_key_string(), "-0.05");
        assert_eq!(dec("1.5e3").to_key_string(), "1500");
        assert_eq!(dec("1.5E-3").to_key_string(), "0.0015");
    }

    #[test]
    fn rejects_what_is_not_a_plain_number() {
        for text in [
            "", "-", "1,000", "$5", "12.", ".5", "1e", "5%", "0x10", "1 2", " 12", "+7", "007",
        ] {
            assert_eq!(
                parse_number(text.as_bytes()).err(),
                Some(NumberError::NotANumber),
                "{text:?}"
            );
        }
        for text in ["NaN", "nan", "inf", "-Inf", "+Infinity", "INFINITY"] {
            assert_eq!(
                parse_number(text.as_bytes()).err(),
                Some(NumberError::NonFinite),
                "{text:?}"
            );
        }
        assert_eq!(
            parse_number(&[0xff, 0xfe]).err(),
            Some(NumberError::NotANumber)
        );
    }

    #[test]
    fn ratios_compare_exactly_and_round_half_up() {
        let ratio = Ratio::of(&dec("310000000"), &dec("450000000.00"));
        assert_eq!(ratio.rounded(), 0.688889);
        assert!(ratio < Ratio::from_decimal(&dec("0.995")));
        assert!(ratio >= Ratio::from_decimal(&dec("0.01")));
        assert_eq!(Ratio::from_counts(1, 3).rounded(), 0.333333);
        assert_eq!(Ratio::from_counts(2, 3).rounded(), 0.666667);
        assert_eq!(Ratio::from_counts(1, 2_000_000).rounded(), 0.000001);
        assert_eq!(Ratio::from_counts(3, 300).rounded(), 0.01);
        assert_eq!(Ratio::from_counts(0, 7).rounded(), 0.0);
        assert_eq!(Ratio::from_counts(7, 2).rounded(), 3.5);
        // 0.98 exactly meets a 0.98 floor; no float fuzz either way.
        assert!(Ratio::from_counts(49, 50) >= Ratio::from_decimal(&dec("0.98")));
        assert!(Ratio::from_counts(4899, 5000) < Ratio::from_decimal(&dec("0.98")));
        // Mixed scales line up.
        assert_eq!(Ratio::of(&dec("0.5"), &dec("2")).rounded(), 0.25);
    }

    #[test]
    fn weight_shape_matches_the_kish_formula() {
        let equal = [dec("4"), dec("4.0"), dec("4.00")];
        let shape = weight_shape(&equal.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!(shape.n_eff.rounded(), 3.0);
        assert_eq!(shape.top_1_share.rounded(), 0.333333);
        assert_eq!(shape.top_3_share.rounded(), 1.0);

        // One $850M loan beside thirty-nine $4M loans (spec example 3).
        let mut trophy = vec![dec("850000000")];
        trophy.extend((0..39).map(|_| dec("4000000")));
        let shape = weight_shape(&trophy.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!(shape.n_eff.rounded(), 1.399533);
        assert_eq!(shape.top_1_share.rounded(), 0.844930);

        assert!(weight_shape(&[&dec("0"), &dec("0.0")]).is_none());
        assert!(weight_shape(&[]).is_none());
    }
}
