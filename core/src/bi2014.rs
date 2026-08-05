// SPDX-License-Identifier: AGPL-3.0-only

//! The Boulanger & Idriss (2014) CPT relationships, as pure total functions.
//!
//! Every function here is a direct transcription of a numbered equation in
//! Report UCD/CGM-14/01 and is annotated with that number. Nothing in this
//! module iterates, allocates or fails: the coupled fixed-point solve that
//! ties `C_N`, `q_c1N` and `q_c1Ncs` together lives elsewhere, so that these
//! relationships can be tested one at a time against the report.
//!
//! Sign conventions and bracketing were taken from the report text. Where the
//! report states a numerical consequence of an equation (for example that
//! `MSF = 1` at `M = 7.5`, or that `MSF_max = 1.8` at `q_c1Ncs ~ 160`), that
//! statement is reproduced as a test rather than assumed.

use crate::stats::{norm_cdf, norm_ppf};

/// Fitting parameter `C_o` for the deterministic correlation (Eq. 2.24).
pub const C_O_DETERMINISTIC: f64 = 2.80;

/// Fitting parameter `C_o` for the median (`P_L = 50%`) correlation
/// (Eq. 5.24, recommended value).
pub const C_O_MEDIAN: f64 = 2.60;

/// Standard deviation of the model error term `ln(R)` (Eq. 5.24).
///
/// The report recommends `sigma_ln(R) = 0.20` for practice, and notes that
/// the deterministic curve is recovered at `ln(R) = -0.20`, i.e. one standard
/// deviation below the median, which corresponds to `P_L` of about 16%.
pub const SIGMA_LN_R: f64 = 0.20;

/// Lower bound on `q_c1Ncs` for the `C_N` and `K_sigma` expressions
/// (Section 2.3: "with q_c1Ncs limited to values between 21 and 254").
pub const QC1NCS_MIN: f64 = 21.0;
/// Upper bound on `q_c1Ncs` for the `C_N` and `K_sigma` expressions.
pub const QC1NCS_MAX: f64 = 254.0;

/// Cap on the overburden correction factor `C_N` (Eq. 2.15a).
pub const C_N_MAX: f64 = 1.7;
/// Cap on the overburden correction factor `K_sigma` (Eq. 2.16a).
pub const K_SIGMA_MAX: f64 = 1.1;
/// Cap on `C_sigma` (Eq. 2.16b).
pub const C_SIGMA_MAX: f64 = 0.3;
/// Cap on `MSF_max` (Eq. 2.20).
pub const MSF_MAX_CAP: f64 = 2.2;

/// Shear stress reduction coefficient `r_d` (Eq. 2.14a-c), after Idriss
/// (1999).
///
/// `depth_m` is depth below ground surface in metres; the arguments of the
/// sine terms are in radians.
#[must_use]
pub fn rd(depth_m: f64, magnitude: f64) -> f64 {
    let alpha = -1.012 - 1.126 * (depth_m / 11.73 + 5.133).sin();
    let beta = 0.106 + 0.118 * (depth_m / 11.28 + 5.142).sin();
    (alpha + beta * magnitude).exp()
}

/// Maximum magnitude scaling factor for CPT data (Eq. 2.20).
///
/// `MSF_max = 1.09 + (q_c1Ncs / 180)^3`, capped at 2.2.
#[must_use]
pub fn msf_max(qc1ncs: f64) -> f64 {
    let raw = 1.09 + (qc1ncs / 180.0).powi(3);
    raw.min(MSF_MAX_CAP)
}

/// Magnitude scaling factor (Eq. 2.18), the exact form.
///
/// ```text
///                          exp(-M/4) - exp(-7.5/4)
/// MSF = 1 + (MSF_max - 1) * -----------------------
///                         exp(-5.25/4) - exp(-7.5/4)
/// ```
///
/// This form is normalised so that `MSF = 1` at `M = 7.5` and
/// `MSF = MSF_max` at `M = 5.25`, both exactly.
///
/// The report also gives Eq. 2.19, `1 + (MSF_max - 1)*(8.64*exp(-M/4) -
/// 1.325)`, described as the same equation "with the fixed terms expressed
/// numerically". Those constants are rounded: the exact values are 8.6362
/// and 1.32441. The rounding costs up to about 6e-4 in MSF, worst at low
/// magnitude with a high `MSF_max`, and means Eq. 2.19 does not return
/// exactly 1 at `M = 7.5`.
///
/// Six parts in ten thousand carries through to CSR and hence to the factor
/// of safety unchanged, which is far below the uncertainty in any input, so
/// this is a question of internal consistency rather than of accuracy. The
/// exact form is used here so the normalisation holds identically;
/// [`msf_eq_2_19`] is retained so the difference can be measured rather than
/// assumed.
#[must_use]
pub fn msf(magnitude: f64, msf_max: f64) -> f64 {
    let at_7_5 = (-7.5f64 / 4.0).exp();
    let at_5_25 = (-5.25f64 / 4.0).exp();
    1.0 + (msf_max - 1.0) * (((-magnitude / 4.0).exp() - at_7_5) / (at_5_25 - at_7_5))
}

/// Magnitude scaling factor as printed in Eq. 2.19, with the report's
/// rounded constants.
///
/// Provided so the rounding can be quantified rather than assumed. Use
/// [`msf`] for computation.
#[must_use]
pub fn msf_eq_2_19(magnitude: f64, msf_max: f64) -> f64 {
    1.0 + (msf_max - 1.0) * (8.64 * (-magnitude / 4.0).exp() - 1.325)
}

/// Exponent `m` in the `C_N` relationship (Eq. 2.15b).
///
/// `q_c1Ncs` is clamped to the report's stated validity range of 21 to 254
/// before use. Callers that need to know the clamp bound should test the
/// value themselves and raise the corresponding validity warning.
#[must_use]
pub fn c_n_exponent(qc1ncs: f64) -> f64 {
    let q = qc1ncs.clamp(QC1NCS_MIN, QC1NCS_MAX);
    1.338 - 0.249 * q.powf(0.264)
}

/// Overburden correction factor `C_N` (Eq. 2.15a), capped at 1.7.
///
/// The cap binds below roughly 35 kPa effective overburden, which the report
/// notes corresponds to a depth of about 2 to 4 m depending on water table.
#[must_use]
pub fn c_n(sigma_v_eff_kpa: f64, qc1ncs: f64, p_a_kpa: f64) -> f64 {
    if sigma_v_eff_kpa <= 0.0 {
        return C_N_MAX;
    }
    let m = c_n_exponent(qc1ncs);
    (p_a_kpa / sigma_v_eff_kpa).powf(m).min(C_N_MAX)
}

/// `C_sigma` in the `K_sigma` relationship (Eq. 2.16b), capped at 0.3.
#[must_use]
pub fn c_sigma(qc1ncs: f64) -> f64 {
    let q = qc1ncs.clamp(QC1NCS_MIN, QC1NCS_MAX);
    let denom = 37.3 - 8.27 * q.powf(0.264);
    if denom <= 0.0 {
        return C_SIGMA_MAX;
    }
    (1.0 / denom).min(C_SIGMA_MAX)
}

/// Overburden correction factor `K_sigma` (Eq. 2.16a), capped at 1.1.
#[must_use]
pub fn k_sigma(sigma_v_eff_kpa: f64, qc1ncs: f64, p_a_kpa: f64) -> f64 {
    if sigma_v_eff_kpa <= 0.0 || p_a_kpa <= 0.0 {
        return K_SIGMA_MAX;
    }
    let c_s = c_sigma(qc1ncs);
    (1.0 - c_s * (sigma_v_eff_kpa / p_a_kpa).ln()).min(K_SIGMA_MAX)
}

/// Equivalent clean sand adjustment for CPT penetration resistance
/// (Eq. 2.22).
///
/// `delta q_c1N = (11.9 + q_c1N/14.6) * exp(1.63 - 9.7/(FC+2) - (15.7/(FC+2))^2)`
///
/// `fines_content_pct` is the percent fines content. The report notes the
/// adjustment plateaus above about 35% fines because the soil matrix becomes
/// fines-dominated, and that it is derived for nonplastic to low-plasticity
/// silty fines.
#[must_use]
pub fn delta_qc1n(qc1n: f64, fines_content_pct: f64) -> f64 {
    let fc = fines_content_pct.clamp(0.0, 100.0);
    let d = fc + 2.0;
    (11.9 + qc1n / 14.6) * (1.63 - 9.7 / d - (15.7 / d).powi(2)).exp()
}

/// The shared polynomial in the CRR correlation (Eqs. 2.24, 5.24, 5.25).
///
/// `q/113 + (q/1000)^2 - (q/140)^3 + (q/137)^4`
#[must_use]
pub fn crr_polynomial(qc1ncs: f64) -> f64 {
    qc1ncs / 113.0 + (qc1ncs / 1000.0).powi(2) - (qc1ncs / 140.0).powi(3) + (qc1ncs / 137.0).powi(4)
}

/// Cyclic resistance ratio at `M = 7.5` and `sigma'_v = 1 atm` for an
/// arbitrary fitting parameter `C_o` (Eq. 5.1).
///
/// This is the single kernel behind both the deterministic and the
/// probabilistic correlations; they differ only in `C_o`.
#[must_use]
pub fn crr_75_1atm_with_co(qc1ncs: f64, c_o: f64) -> f64 {
    (crr_polynomial(qc1ncs) - c_o).exp()
}

/// Deterministic cyclic resistance ratio at `M = 7.5`, `sigma'_v = 1 atm`
/// (Eq. 2.24).
#[must_use]
pub fn crr_deterministic(qc1ncs: f64) -> f64 {
    crr_75_1atm_with_co(qc1ncs, C_O_DETERMINISTIC)
}

/// Cyclic resistance ratio at a chosen probability of liquefaction
/// (Eq. 5.25).
///
/// `CRR = exp(poly - 2.60 + sigma_ln(R) * Phi^-1(P_L))`
///
/// At `P_L = Phi(-1) ~ 0.1587` this reproduces [`crr_deterministic`] exactly,
/// which the report states and which this crate tests.
#[must_use]
pub fn crr_at_probability(qc1ncs: f64, probability: f64) -> f64 {
    (crr_polynomial(qc1ncs) - C_O_MEDIAN + SIGMA_LN_R * norm_ppf(probability)).exp()
}

/// Conditional probability of liquefaction given `q_c1Ncs` and the
/// magnitude- and overburden-corrected cyclic stress ratio (Eq. 5.26).
///
/// This is model uncertainty only. It does not include parameter uncertainty
/// in the inputs, which the report is explicit must be combined separately.
#[must_use]
pub fn probability_of_liquefaction(qc1ncs: f64, csr_75_1atm: f64) -> f64 {
    if csr_75_1atm.is_nan() {
        return f64::NAN;
    }
    if csr_75_1atm <= 0.0 {
        // No cyclic demand means no triggering.
        return 0.0;
    }
    let numerator = crr_polynomial(qc1ncs) - C_O_MEDIAN - csr_75_1atm.ln();
    norm_cdf(-numerator / SIGMA_LN_R)
}

/// Cyclic stress ratio adjusted to `M = 7.5` and `sigma'_v = 1 atm`, per unit
/// of peak ground acceleration: Eq. 5.2 with `a_max/g` factored out.
///
/// `CSR / (a_max/g) = 0.65 * (sigma_v / sigma'_v) * r_d / (MSF * K_sigma)`
///
/// `a_max` appears exactly once in Eq. 5.2, and only there, so everything
/// else in the triggering calculation is independent of it. Exposing the
/// coefficient lets [`crate::sweep`] hold an acceleration axis constant for
/// free rather than re-deriving the entire resistance side per grid cell.
///
/// [`csr_75_1atm`] is this multiplied by `a_max/g`, and is the only way the
/// crate forms a CSR, so the sweep and a standalone analysis evaluate the
/// identical expression and agree bit for bit.
#[must_use]
pub fn csr_75_1atm_per_g(
    sigma_v_kpa: f64,
    sigma_v_eff_kpa: f64,
    rd: f64,
    msf: f64,
    k_sigma: f64,
) -> f64 {
    if sigma_v_eff_kpa <= 0.0 || msf <= 0.0 || k_sigma <= 0.0 {
        return f64::NAN;
    }
    0.65 * (sigma_v_kpa / sigma_v_eff_kpa) * rd / (msf * k_sigma)
}

/// Cyclic stress ratio adjusted to `M = 7.5` and `sigma'_v = 1 atm`
/// (Eq. 5.2).
///
/// `CSR = 0.65 * (sigma_v / sigma'_v) * (a_max/g) * r_d / (MSF * K_sigma)`
#[must_use]
pub fn csr_75_1atm(
    sigma_v_kpa: f64,
    sigma_v_eff_kpa: f64,
    a_max_g: f64,
    rd: f64,
    msf: f64,
    k_sigma: f64,
) -> f64 {
    csr_75_1atm_per_g(sigma_v_kpa, sigma_v_eff_kpa, rd, msf, k_sigma) * a_max_g
}

/// Normalised tip resistance `Q` (Eq. 2.27).
#[must_use]
pub fn normalised_q(
    qt_kpa: f64,
    sigma_v_kpa: f64,
    sigma_v_eff_kpa: f64,
    p_a_kpa: f64,
    n: f64,
) -> f64 {
    if sigma_v_eff_kpa <= 0.0 || p_a_kpa <= 0.0 {
        return f64::NAN;
    }
    ((qt_kpa - sigma_v_kpa) / p_a_kpa) * (p_a_kpa / sigma_v_eff_kpa).powf(n)
}

/// Normalised friction ratio `F`, in percent (Eq. 2.28).
#[must_use]
pub fn friction_ratio_f(fs_kpa: f64, qt_kpa: f64, sigma_v_kpa: f64) -> f64 {
    let net = qt_kpa - sigma_v_kpa;
    if net <= 0.0 {
        return f64::NAN;
    }
    100.0 * fs_kpa / net
}

/// Soil behaviour type index `I_c` (Eq. 2.26), after Robertson & Wride
/// (1997).
///
/// `I_c = sqrt((3.47 - log10 Q)^2 + (1.22 + log10 F)^2)`
///
/// The report notes `I_c = 2.05` approximates the boundary between soil
/// behaviour types 5 and 6, and `I_c = 2.60` the boundary between types 4
/// and 5.
#[must_use]
pub fn ic_from_q_f(q: f64, f: f64) -> f64 {
    if q.is_nan() || f.is_nan() || q <= 0.0 || f <= 0.0 {
        // Both logarithms are undefined outside the positive quadrant.
        return f64::NAN;
    }
    let a = 3.47 - q.log10();
    let b = 1.22 + f.log10();
    (a * a + b * b).sqrt()
}

/// Fines content estimated from `I_c` (Eq. 2.29).
///
/// `FC = 80 * (I_c + C_FC) - 137`, clamped to 0-100%.
///
/// `c_fc` is a site-specific fitting parameter, zero by default. The report
/// gives `C_FC = +/- 0.29` as one standard deviation of the fit, and states
/// that site-specific calibration is strongly encouraged because the general
/// `I_c`-versus-`FC` relationship carries large scatter.
#[must_use]
pub fn fc_from_ic(ic: f64, c_fc: f64) -> f64 {
    if ic.is_nan() {
        return f64::NAN;
    }
    (80.0 * (ic + c_fc) - 137.0).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::norm_cdf;

    fn close(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol,
            "expected {b}, got {a}, difference {:.3e} exceeds {tol:.3e}",
            (a - b).abs()
        );
    }

    // --- statements the report makes about its own equations ---

    /// Eq. 2.18 is normalised so that MSF = 1 at M = 7.5 and MSF = MSF_max
    /// at M = 5.25, for any MSF_max. Both hold identically in the exact form.
    #[test]
    fn msf_is_unity_at_magnitude_7_5() {
        for msf_max_value in [1.09, 1.5, 1.8, 2.2] {
            close(msf(7.5, msf_max_value), 1.0, 1e-15);
            close(msf(5.25, msf_max_value), msf_max_value, 1e-15);
        }
    }

    /// Eq. 2.19 is Eq. 2.18 with its two leading constants rounded. Recover
    /// the exact constants from the exact form, confirm the report's printed
    /// values are those rounded, and measure what the rounding costs.
    #[test]
    fn eq_2_19_is_the_rounded_presentation_of_eq_2_18() {
        let at_7_5 = (-7.5f64 / 4.0).exp();
        let at_5_25 = (-5.25f64 / 4.0).exp();
        let exact_a = 1.0 / (at_5_25 - at_7_5);
        let exact_b = at_7_5 / (at_5_25 - at_7_5);

        // The report prints 8.64 and 1.325. Those must be these, rounded.
        close(exact_a, 8.6362, 1e-3);
        close(exact_b, 1.32441, 1e-4);
        assert_eq!(format!("{exact_a:.2}"), "8.64");
        assert_eq!(format!("{exact_b:.3}"), "1.324");

        // Worst-case cost of the rounding across the usable range.
        let mut worst: f64 = 0.0;
        for i in 0..=40 {
            let m = 5.0 + (i as f64) * 0.1;
            for msf_max_value in [1.09, 1.5, 1.8, 2.2] {
                let diff = (msf(m, msf_max_value) - msf_eq_2_19(m, msf_max_value)).abs();
                worst = worst.max(diff);
            }
        }
        assert!(
            worst < 1e-3,
            "Eq. 2.19 deviates from Eq. 2.18 by {worst:.3e}, more than rounding explains"
        );
        assert!(
            worst > 1e-4,
            "expected a measurable rounding difference, saw {worst:.3e}"
        );
        // The rounded form does not quite reach unity at M = 7.5.
        assert!((msf_eq_2_19(7.5, 1.8) - 1.0).abs() > 1e-9);
    }

    /// Section 2.5: "This relationship produces MSF_max = 1.8 at
    /// q_c1Ncs ~ 160 ... and MSF_max ~ 1.10 for q_c1Ncs < 60".
    #[test]
    fn msf_max_matches_the_values_quoted_in_the_report() {
        close(msf_max(160.0), 1.8, 0.01);
        close(msf_max(60.0), 1.10, 0.04);
        // Capped at 2.2.
        assert_eq!(msf_max(1000.0), MSF_MAX_CAP);
    }

    #[test]
    fn msf_decreases_with_magnitude() {
        let mut previous = f64::INFINITY;
        for i in 0..=40 {
            let m = 5.0 + (i as f64) * 0.1;
            let value = msf(m, msf_max(140.0));
            assert!(value < previous, "MSF not monotonic at M = {m}");
            previous = value;
        }
    }

    /// r_d is a reduction factor and must be ~1 at the ground surface.
    #[test]
    fn rd_is_approximately_unity_at_the_surface() {
        for m in [5.5, 6.5, 7.5, 8.5] {
            close(rd(0.0, m), 1.0, 0.01);
        }
    }

    #[test]
    fn rd_decreases_with_depth() {
        let mut previous = f64::INFINITY;
        for i in 0..=30 {
            let z = i as f64;
            let value = rd(z, 7.5);
            assert!(value < previous, "r_d not monotonic at z = {z} m");
            previous = value;
        }
    }

    /// Section 2.3: C_N is capped at 1.7, and the report states the cap is
    /// reached below about 0.35 atm (~35 kPa).
    #[test]
    fn c_n_cap_binds_below_about_35_kpa() {
        let q = 100.0;
        assert_eq!(c_n(1.0, q, crate::P_A_KPA), C_N_MAX);
        assert_eq!(c_n(30.0, q, crate::P_A_KPA), C_N_MAX);
        assert!(c_n(50.0, q, crate::P_A_KPA) < C_N_MAX);
        // C_N is unity at one atmosphere by construction.
        close(c_n(crate::P_A_KPA, q, crate::P_A_KPA), 1.0, 1e-12);
    }

    /// Section 2.4: K_sigma is unity at one atmosphere and capped at 1.1.
    #[test]
    fn k_sigma_is_unity_at_one_atmosphere_and_capped() {
        close(k_sigma(crate::P_A_KPA, 100.0, crate::P_A_KPA), 1.0, 1e-12);
        // Shallow, i.e. sigma'_v well below 1 atm, drives K_sigma up to cap.
        assert_eq!(k_sigma(1.0, 100.0, crate::P_A_KPA), K_SIGMA_MAX);
        // Deep reduces it below unity.
        assert!(k_sigma(400.0, 100.0, crate::P_A_KPA) < 1.0);
    }

    /// C_sigma rises with penetration resistance, because the denominator
    /// `37.3 - 8.27*q^0.264` shrinks. The 0.3 cap therefore binds at the
    /// dense end, not the loose end.
    #[test]
    fn c_sigma_respects_its_cap_at_the_dense_end() {
        assert!(c_sigma(21.0) <= C_SIGMA_MAX);
        assert!(c_sigma(254.0) <= C_SIGMA_MAX);
        assert!(c_sigma(21.0) < c_sigma(150.0));
        // At the top of the valid range the cap is active.
        assert_eq!(c_sigma(254.0), C_SIGMA_MAX);
        // Below the valid range the input is clamped to 21, not to the cap.
        assert_eq!(c_sigma(1.0), c_sigma(QC1NCS_MIN));
        assert!(c_sigma(1.0) < C_SIGMA_MAX);
    }

    /// Section 2.6: the adjustments "begin to plateau for FC values
    /// exceeding about 35%".
    ///
    /// Note that is a statement about the *rate*, not a hard ceiling: the
    /// expression keeps climbing towards its asymptote of
    /// `(11.9 + q/14.6) * exp(1.63)` well past 35% fines. The testable claim
    /// is that the increment per 10% of fines is falling, and that the curve
    /// is decelerating once past 35%.
    #[test]
    fn fines_adjustment_decelerates_above_35_percent() {
        let q = 80.0;
        let step = |from: f64, to: f64| delta_qc1n(q, to) - delta_qc1n(q, from);

        let below = step(15.0, 25.0);
        let around = step(35.0, 45.0);
        let above = step(65.0, 75.0);

        assert!(around < below, "not decelerating by 35-45%");
        assert!(above < around, "not decelerating by 65-75%");

        // Asymptote check: exp(1.63) times the leading bracket.
        let asymptote = (11.9 + q / 14.6) * 1.63f64.exp();
        assert!(delta_qc1n(q, 100.0) < asymptote);
        assert!(delta_qc1n(q, 100.0) > 0.85 * asymptote);
    }

    #[test]
    fn fines_adjustment_is_monotonic_and_vanishes_for_clean_sand() {
        assert!(delta_qc1n(80.0, 0.0) < delta_qc1n(80.0, 5.0));
        assert!(delta_qc1n(80.0, 5.0) < delta_qc1n(80.0, 15.0));
        // A clean sand gets a small but non-negative adjustment.
        assert!(delta_qc1n(80.0, 0.0) >= 0.0);
    }

    // --- the identity that ties the deterministic and probabilistic forms ---

    /// Section 5.6: "The above probabilistic triggering relationship
    /// (equation 5.24) is equal to the deterministic triggering correlation
    /// in Section 4 when ln(R) = -0.20. The deterministic relationship is
    /// therefore 1 standard deviation below the expected triggering curve and
    /// accordingly corresponds to a probability of liquefaction of about 16%."
    ///
    /// This is the single most load-bearing consistency check in the crate:
    /// it confirms that C_O_DETERMINISTIC, C_O_MEDIAN, SIGMA_LN_R and the
    /// normal quantile function are all mutually consistent.
    #[test]
    fn deterministic_curve_is_one_sigma_below_the_median_curve() {
        let p_at_one_sigma_below = norm_cdf(-1.0);
        for q in [21.0, 50.0, 100.0, 160.0, 200.0, 254.0] {
            close(
                crr_at_probability(q, p_at_one_sigma_below),
                crr_deterministic(q),
                1e-15,
            );
        }
        // And the constants themselves must satisfy 2.80 = 2.60 + 1 sigma.
        close(C_O_DETERMINISTIC, C_O_MEDIAN + SIGMA_LN_R, 1e-15);
        // The report's "about 16%".
        close(p_at_one_sigma_below, 0.1587, 1e-4);
    }

    /// Eq. 5.26 must invert Eq. 5.25 exactly.
    #[test]
    fn probability_inverts_the_crr_relationship() {
        for q in [25.0, 75.0, 130.0, 180.0, 240.0] {
            for p in [0.05, 0.15, 0.5, 0.85, 0.95] {
                let crr = crr_at_probability(q, p);
                close(probability_of_liquefaction(q, crr), p, 1e-12);
            }
        }
    }

    /// Feeding the deterministic CRR back in must return P_L ~ 16%.
    #[test]
    fn deterministic_crr_maps_back_to_16_percent() {
        for q in [30.0, 90.0, 150.0, 220.0] {
            let p = probability_of_liquefaction(q, crr_deterministic(q));
            close(p, norm_cdf(-1.0), 1e-12);
        }
    }

    #[test]
    fn crr_increases_with_penetration_resistance() {
        let mut previous = 0.0;
        for i in 21..=254 {
            let value = crr_deterministic(i as f64);
            assert!(value > previous, "CRR not monotonic at q_c1Ncs = {i}");
            previous = value;
        }
    }

    #[test]
    fn probability_increases_with_demand() {
        let q = 100.0;
        let mut previous = 0.0;
        for i in 1..100 {
            let csr = (i as f64) * 0.01;
            let p = probability_of_liquefaction(q, csr);
            assert!(p >= previous, "P_L not monotonic in CSR at {csr}");
            previous = p;
        }
    }

    // --- soil behaviour type ---

    /// Section 2.6: "The term I_c represents the radial distance between any
    /// point on this chart and the point defined by Q = 2951 and
    /// F = 0.06026%." I_c must therefore be zero at that centre.
    #[test]
    fn ic_is_zero_at_the_chart_centre() {
        close(ic_from_q_f(2951.0, 0.06026), 0.0, 1e-3);
    }

    #[test]
    fn fc_from_ic_is_clamped_and_matches_the_stated_form() {
        // FC = 80 * (Ic + C_FC) - 137
        close(fc_from_ic(2.60, 0.0), 80.0 * 2.60 - 137.0, 1e-12);
        // Clean sand end: clamped at zero, not negative.
        assert_eq!(fc_from_ic(1.0, 0.0), 0.0);
        // Clay end: clamped at 100, not above.
        assert_eq!(fc_from_ic(4.0, 0.0), 100.0);
        // The +/- 0.29 one-standard-deviation band shifts FC by 80 * 0.29.
        close(
            fc_from_ic(2.60, 0.29) - fc_from_ic(2.60, 0.0),
            80.0 * 0.29,
            1e-12,
        );
    }

    // --- degenerate inputs must not panic ---

    #[test]
    fn degenerate_inputs_do_not_panic() {
        // Zero and negative effective stress.
        assert_eq!(c_n(0.0, 100.0, crate::P_A_KPA), C_N_MAX);
        assert_eq!(c_n(-5.0, 100.0, crate::P_A_KPA), C_N_MAX);
        assert_eq!(k_sigma(0.0, 100.0, crate::P_A_KPA), K_SIGMA_MAX);
        assert!(csr_75_1atm(100.0, 0.0, 0.3, 1.0, 1.0, 1.0).is_nan());
        assert!(csr_75_1atm(100.0, 50.0, 0.3, 1.0, 0.0, 1.0).is_nan());

        // Non-finite inputs.
        assert!(ic_from_q_f(0.0, 1.0).is_nan());
        assert!(ic_from_q_f(1.0, 0.0).is_nan());
        assert!(ic_from_q_f(-1.0, 1.0).is_nan());
        assert!(friction_ratio_f(10.0, 50.0, 50.0).is_nan());
        assert!(friction_ratio_f(10.0, 40.0, 50.0).is_nan());
        assert!(normalised_q(1000.0, 50.0, 0.0, crate::P_A_KPA, 0.5).is_nan());
        assert!(fc_from_ic(f64::NAN, 0.0).is_nan());

        // Zero and negative demand.
        assert_eq!(probability_of_liquefaction(100.0, 0.0), 0.0);
        assert_eq!(probability_of_liquefaction(100.0, -1.0), 0.0);
        assert!(probability_of_liquefaction(100.0, f64::NAN).is_nan());

        // Subnormals must not trip anything.
        let sub = f64::MIN_POSITIVE / 2.0;
        assert!(c_n(sub, 100.0, crate::P_A_KPA).is_finite());
        assert!(delta_qc1n(sub, sub).is_finite());
        assert!(rd(sub, 7.5).is_finite());
    }
}
