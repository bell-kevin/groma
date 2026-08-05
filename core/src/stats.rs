// SPDX-License-Identifier: AGPL-3.0-only

//! Standard normal distribution, hand-rolled.
//!
//! The dependency budget for this crate is zero, so `erf`, `erfc`, the normal
//! CDF and its inverse are implemented here rather than pulled from
//! `statrs` or `libm`.
//!
//! Both `erf` and `erfc` use convergent expansions rather than fixed-order
//! rational fits with magic coefficients: a series for small arguments and a
//! continued fraction for large ones. Each iterates to a relative tolerance,
//! so accuracy is a property of the loop rather than of a table of constants
//! that could be mistranscribed. `norm_ppf` does use a published rational
//! starting approximation, but it is refined by Halley iteration against
//! `norm_cdf`, so the final answer depends on the refinement rather than on
//! the starting coefficients.

/// 1/sqrt(2), from `core` rather than transcribed.
use core::f64::consts::FRAC_1_SQRT_2;
/// 2/sqrt(pi), from `core` rather than transcribed.
use core::f64::consts::FRAC_2_SQRT_PI;

/// 1/sqrt(2*pi). Not in `core`, so derived at compile time from `PI` rather
/// than written out as a literal.
const ONE_OVER_SQRT_2PI: f64 = 0.5 * FRAC_2_SQRT_PI * FRAC_1_SQRT_2;

/// Relative tolerance for the series and continued fraction.
const TOL: f64 = 1e-17;
/// Iteration ceiling. Both expansions converge far inside this for the
/// argument range we use; the cap exists so a pathological input cannot spin.
const MAX_ITER: usize = 300;

/// Argument above which `erf` switches from its series to `1 - erfc_cf`.
/// The series is accurate for `erf` itself throughout this range because
/// there is no cancellation in computing a value of order 1.
const ERF_SERIES_LIMIT: f64 = 4.0;

/// Argument above which `erfc` switches to the continued fraction.
///
/// Lower than [`ERF_SERIES_LIMIT`] on purpose. Computing `erfc` as
/// `1 - erf_series(x)` cancels catastrophically once `erf(x)` approaches 1:
/// at `x = 4`, `erfc` is about 1.5e-8, so the subtraction discards roughly
/// eight significant digits. The continued fraction has no such problem and
/// converges quickly from about `x = 2` upward, so `erfc` crosses over there
/// and keeps close to full precision across the whole range.
const ERFC_CF_LIMIT: f64 = 2.0;

/// Error function.
///
/// Uses the all-positive-terms Maclaurin form
/// `erf(x) = (2x/sqrt(pi)) * exp(-x^2) * sum_{n>=0} (2x^2)^n / (2n+1)!!`
/// for `|x| <= 4`, which avoids the cancellation the alternating series
/// suffers, and `1 - erfc(x)` above that.
pub fn erf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 {
        // Preserves the sign of negative zero.
        return x;
    }
    if !x.is_finite() {
        return if x > 0.0 { 1.0 } else { -1.0 };
    }
    if x.abs() > ERF_SERIES_LIMIT {
        let s = if x > 0.0 { 1.0 } else { -1.0 };
        return s * (1.0 - erfc_cf(x.abs()));
    }
    erf_series(x)
}

/// Complementary error function, `1 - erf(x)`, accurate in the far tail where
/// computing it by subtraction would lose all significance.
pub fn erfc(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if !x.is_finite() {
        return if x > 0.0 { 0.0 } else { 2.0 };
    }
    if x.abs() >= ERFC_CF_LIMIT {
        if x > 0.0 {
            erfc_cf(x)
        } else {
            2.0 - erfc_cf(-x)
        }
    } else {
        1.0 - erf_series(x)
    }
}

/// Maclaurin series with strictly positive terms.
fn erf_series(x: f64) -> f64 {
    let t = 2.0 * x * x;
    let mut term = 1.0_f64;
    let mut sum = 1.0_f64;
    let mut n = 0usize;
    while n < MAX_ITER {
        // (2n+3)!! / (2n+1)!! = 2n+3
        term *= t / ((2 * n + 3) as f64);
        sum += term;
        if term <= sum.abs() * TOL {
            break;
        }
        n += 1;
    }
    FRAC_2_SQRT_PI * x * (-x * x).exp() * sum
}

/// Continued fraction for `erfc(x)`, `x > 0`, evaluated by the modified
/// Lentz algorithm:
/// `erfc(x) = exp(-x^2)/(x*sqrt(pi)) * 1/(1+ (1/2)/x^2/(1+ (2/2)/x^2/(1+ ...)))`
fn erfc_cf(x: f64) -> f64 {
    let tiny = 1e-300_f64;
    let x2 = x * x;

    let mut f = tiny;
    let mut c = f;
    let mut d = 0.0_f64;

    let mut i = 0usize;
    while i < MAX_ITER {
        // b_i is 1 for every term; a_0 = 1, a_i = i/2 / x^2 thereafter.
        let a = if i == 0 { 1.0 } else { (i as f64) * 0.5 / x2 };
        d = 1.0 + a * d;
        if d.abs() < tiny {
            d = tiny;
        }
        c = 1.0 + a / c;
        if c.abs() < tiny {
            c = tiny;
        }
        d = 1.0 / d;
        let delta = c * d;
        f *= delta;
        if (delta - 1.0).abs() < TOL {
            break;
        }
        i += 1;
    }

    (-x2).exp() / (x * core::f64::consts::PI.sqrt()) * f
}

/// Standard normal cumulative distribution function, `Phi(z)`.
pub fn norm_cdf(z: f64) -> f64 {
    if z.is_nan() {
        return f64::NAN;
    }
    0.5 * erfc(-z * FRAC_1_SQRT_2)
}

/// Standard normal probability density function, `phi(z)`.
pub fn norm_pdf(z: f64) -> f64 {
    ONE_OVER_SQRT_2PI * (-0.5 * z * z).exp()
}

/// Inverse standard normal CDF, `Phi^-1(p)`, for `p` in `(0, 1)`.
///
/// Returns `-inf` at `p == 0` and `+inf` at `p == 1`, and `NaN` outside
/// `[0, 1]` or for `NaN` input. Callers that must not see a non-finite value
/// should clamp `p` before calling.
pub fn norm_ppf(p: f64) -> f64 {
    if p.is_nan() || !(0.0..=1.0).contains(&p) {
        return f64::NAN;
    }
    if p == 0.0 {
        return f64::NEG_INFINITY;
    }
    if p == 1.0 {
        return f64::INFINITY;
    }

    let mut z = ppf_start(p);

    // Halley refinement. Two passes take the rational start well below
    // 1e-15; the loop is capped rather than run to a tolerance so that the
    // cost is fixed and no input can make it spin.
    let mut i = 0usize;
    while i < 3 {
        let e = norm_cdf(z) - p;
        let u = e / norm_pdf(z);
        // Halley: z <- z - u / (1 + z*u/2)
        let denom = 1.0 + z * u * 0.5;
        if denom == 0.0 || !denom.is_finite() {
            break;
        }
        let step = u / denom;
        if !step.is_finite() {
            break;
        }
        z -= step;
        i += 1;
    }
    z
}

/// Acklam's rational starting approximation for the normal quantile.
///
/// Accurate to roughly 1.15e-9 on its own; here it only has to land close
/// enough for the Halley refinement in [`norm_ppf`] to converge.
fn ppf_start(p: f64) -> f64 {
    const P_LOW: f64 = 0.02425;

    const A1: f64 = -3.969_683_028_665_376e1;
    const A2: f64 = 2.209_460_984_245_205e2;
    const A3: f64 = -2.759_285_104_469_687e2;
    const A4: f64 = 1.383_577_518_672_69e2;
    const A5: f64 = -3.066_479_806_614_716e1;
    const A6: f64 = 2.506_628_277_459_239;

    const B1: f64 = -5.447_609_879_822_406e1;
    const B2: f64 = 1.615_858_368_580_409e2;
    const B3: f64 = -1.556_989_798_598_866e2;
    const B4: f64 = 6.680_131_188_771_972e1;
    const B5: f64 = -1.328_068_155_288_572e1;

    const C1: f64 = -7.784_894_002_430_293e-3;
    const C2: f64 = -3.223_964_580_411_365e-1;
    const C3: f64 = -2.400_758_277_161_838;
    const C4: f64 = -2.549_732_539_343_734;
    const C5: f64 = 4.374_664_141_464_968;
    const C6: f64 = 2.938_163_982_698_783;

    const D1: f64 = 7.784_695_709_041_462e-3;
    const D2: f64 = 3.224_671_290_700_398e-1;
    const D3: f64 = 2.445_134_137_142_996;
    const D4: f64 = 3.754_408_661_907_416;

    if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C1 * q + C2) * q + C3) * q + C4) * q + C5) * q + C6)
            / ((((D1 * q + D2) * q + D3) * q + D4) * q + 1.0)
    } else if p <= 1.0 - P_LOW {
        let q = p - 0.5;
        let r = q * q;
        (((((A1 * r + A2) * r + A3) * r + A4) * r + A5) * r + A6) * q
            / (((((B1 * r + B2) * r + B3) * r + B4) * r + B5) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C1 * q + C2) * q + C3) * q + C4) * q + C5) * q + C6)
            / ((((D1 * q + D2) * q + D3) * q + D4) * q + 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol,
            "expected {b}, got {a}, difference {:.3e} exceeds {tol:.3e}",
            (a - b).abs()
        );
    }

    // Reference values: Abramowitz & Stegun, Handbook of Mathematical
    // Functions (1964), Table 7.1, and NIST DLMF 7.
    #[test]
    fn erf_matches_published_values() {
        close(erf(0.0), 0.0, 0.0);
        close(erf(0.5), 0.520_499_877_813_046_5, 1e-15);
        close(erf(1.0), 0.842_700_792_949_714_9, 1e-15);
        close(erf(2.0), 0.995_322_265_018_952_7, 1e-15);
        close(erf(3.0), 0.999_977_909_503_001_4, 1e-15);
    }

    #[test]
    fn erf_is_odd() {
        for i in 0..80 {
            let x = -4.0 + (i as f64) * 0.1;
            close(erf(-x), -erf(x), 1e-15);
        }
    }

    #[test]
    fn erfc_agrees_with_erf_in_the_overlap() {
        for i in 0..=60 {
            let x = -3.0 + (i as f64) * 0.1;
            close(erfc(x), 1.0 - erf(x), 1e-14);
        }
    }

    #[test]
    fn erfc_is_accurate_in_the_far_tail() {
        // erfc(5) = 1.5374597944280351e-12 (DLMF 7). A subtraction-based
        // implementation returns 0 here; this one must not.
        close(erfc(5.0), 1.537_459_794_428_035_1e-12, 1e-24);
        assert!(erfc(10.0) > 0.0, "erfc(10) underflowed to zero");
    }

    fn close_relative(a: f64, b: f64, tol: f64) {
        let rel = (a - b).abs() / b.abs();
        assert!(
            rel <= tol,
            "expected {b:.17e}, got {a:.17e}, relative error {rel:.3e} exceeds {tol:.3e}"
        );
    }

    /// Both branches are valid at the crossover, but not equally good: the
    /// subtraction route has already shed about two digits by `x = 2`. They
    /// must still agree to within that loss, which pins the continued
    /// fraction against an independent calculation.
    #[test]
    fn erfc_branches_agree_at_the_switchover_within_the_cancellation_loss() {
        let series = 1.0 - erf_series(ERFC_CF_LIMIT);
        let cf = erfc_cf(ERFC_CF_LIMIT);
        close_relative(series, cf, 1e-13);
    }

    /// Why the crossover sits at 2 and not 4, recorded as a measurement
    /// rather than a preference: the subtraction route degrades roughly one
    /// digit per unit of `x` through this range.
    #[test]
    fn subtraction_route_degrades_as_the_crossover_predicts() {
        let relative_error_at = |x: f64| {
            let subtraction = 1.0 - erf_series(x);
            let accurate = erfc_cf(x);
            (subtraction - accurate).abs() / accurate
        };
        // About two digits gone at the crossover: tolerable, hence the choice.
        assert!(relative_error_at(2.0) < 1e-12);
        // About eight digits gone by x = 4: not tolerable, hence not 4.
        assert!(
            relative_error_at(4.0) > 1e-10,
            "expected visible cancellation at x = 4"
        );
        assert!(relative_error_at(4.0) > relative_error_at(2.0));
    }

    /// Values across the range the continued fraction now covers, checked
    /// against published references (NIST DLMF Table 7.1 / A&S Table 7.1).
    ///
    /// Tolerance is 5e-15 relative, about 22 units in the last place. The
    /// continued fraction reaches roughly 5 ULP at the crossover, where it
    /// converges most slowly, and better than 2 ULP further out. That is far
    /// tighter than anything this crate needs: these values feed a
    /// probability of liquefaction reported to a tenth of a percent.
    #[test]
    fn erfc_is_accurate_between_two_and_four() {
        close_relative(erfc(2.0), 4.677_734_981_047_266e-3, 5e-15);
        close_relative(erfc(3.0), 2.209_049_699_858_544e-5, 5e-15);
        close_relative(erfc(4.0), 1.541_725_790_028_002e-8, 5e-15);
    }

    // Reference values: standard normal table, e.g. A&S Table 26.1.
    #[test]
    fn norm_cdf_matches_published_values() {
        close(norm_cdf(0.0), 0.5, 1e-15);
        close(norm_cdf(1.0), 0.841_344_746_068_542_9, 1e-15);
        close(norm_cdf(-1.0), 0.158_655_253_931_457_1, 1e-15);
        close(norm_cdf(1.959_963_984_540_054), 0.975, 1e-15);
        close(norm_cdf(2.575_829_303_548_901), 0.995, 1e-15);
    }

    #[test]
    fn norm_ppf_matches_published_quantiles() {
        close(norm_ppf(0.5), 0.0, 1e-15);
        close(norm_ppf(0.975), 1.959_963_984_540_054, 1e-12);
        close(norm_ppf(0.995), 2.575_829_303_548_901, 1e-12);
        close(norm_ppf(0.025), -1.959_963_984_540_054, 1e-12);
        // The quantile B&I 2014 lands on: the deterministic curve sits at
        // P_L ~ 16%, i.e. one standard deviation below the median.
        close(norm_ppf(0.158_655_253_931_457_1), -1.0, 1e-12);
    }

    #[test]
    fn ppf_and_cdf_round_trip() {
        for i in 1..1000 {
            let p = (i as f64) / 1000.0;
            let z = norm_ppf(p);
            close(norm_cdf(z), p, 1e-13);
        }
    }

    #[test]
    fn ppf_round_trips_in_the_tails() {
        for p in [1e-10, 1e-6, 1e-3, 0.999, 1.0 - 1e-6] {
            let z = norm_ppf(p);
            close(norm_cdf(z), p, p.min(1.0 - p) * 1e-9);
        }
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        assert!(erf(f64::NAN).is_nan());
        assert!(erfc(f64::NAN).is_nan());
        assert!(norm_cdf(f64::NAN).is_nan());
        assert!(norm_ppf(f64::NAN).is_nan());
        assert!(norm_ppf(-0.1).is_nan());
        assert!(norm_ppf(1.1).is_nan());
        assert_eq!(norm_ppf(0.0), f64::NEG_INFINITY);
        assert_eq!(norm_ppf(1.0), f64::INFINITY);
        assert_eq!(erf(f64::INFINITY), 1.0);
        assert_eq!(erf(f64::NEG_INFINITY), -1.0);
        assert_eq!(norm_cdf(f64::INFINITY), 1.0);
        assert_eq!(norm_cdf(f64::NEG_INFINITY), 0.0);
    }
}
