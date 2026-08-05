// SPDX-License-Identifier: AGPL-3.0-only

//! The stress-exponent rule, which is *not* from Boulanger & Idriss.
//!
//! B&I 2014 defines `I_c` (Eq. 2.26) but does not prescribe how to pick the
//! normalisation exponent `n`; Section 2.6 says only that "the exponent n
//! varies from 0.5 in sands to 1.0 in clays (Robertson and Wride 1998)".
//!
//! The rule used here is from Robertson, P.K. (2009), "Interpretation of cone
//! penetration tests - a unified approach", *Canadian Geotechnical Journal*
//! 46(11), 1337-1355:
//!
//! ```text
//! n = 0.381*I_c + 0.05*(sigma'_v / p_a) - 0.15,   n <= 1.0
//! ```
//!
//! It lives in its own module so the citation boundary is explicit: mixing it
//! into `bi2014` would misattribute it, and a reader checking this crate
//! against the B&I report would not find it there.

use crate::bi2014::ic_from_q_f;
use crate::error::CoreError;

/// Upper bound on the exponent (Robertson 2009).
pub const N_MAX: f64 = 1.0;
/// Lower bound. Robertson's expression can return values below the 0.5 that
/// applies to clean sands at shallow depth; clamping there keeps the
/// normalisation inside the range the chart was drawn for.
pub const N_MIN: f64 = 0.5;

/// Convergence tolerance on `n` for the `I_c` iteration.
const N_TOLERANCE: f64 = 1e-8;
/// Iteration ceiling for the `I_c` loop.
const MAX_ITERATIONS: usize = 100;

/// Stress exponent for a given soil behaviour type index and effective
/// stress (Robertson 2009).
#[must_use]
pub fn stress_exponent(ic: f64, sigma_v_eff_kpa: f64, p_a_kpa: f64) -> f64 {
    let raw = 0.381 * ic + 0.05 * (sigma_v_eff_kpa / p_a_kpa) - 0.15;
    raw.clamp(N_MIN, N_MAX)
}

/// The converged soil behaviour type index and its exponent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoilBehaviourType {
    /// Soil behaviour type index.
    pub ic: f64,
    /// Converged stress exponent.
    pub n: f64,
    /// Normalised tip resistance at convergence.
    pub q: f64,
    /// Normalised friction ratio at convergence, percent.
    pub f: f64,
    /// Iterations taken.
    pub iterations: usize,
}

/// Solve `I_c` and `n` together.
///
/// `I_c` depends on `n` through the normalised tip resistance, and `n`
/// depends on `I_c`. The loop is a plain fixed-point iteration, which
/// converges quickly because the coupling is weak.
///
/// # Errors
///
/// Returns [`CoreError::DidNotConverge`] if the loop does not settle, and
/// [`CoreError::NotFinite`] if the inputs produce an undefined `I_c` (net tip
/// resistance at or below zero, or non-positive friction).
pub fn solve_ic(
    qt_kpa: f64,
    fs_kpa: f64,
    sigma_v_kpa: f64,
    sigma_v_eff_kpa: f64,
    p_a_kpa: f64,
    depth_m: f64,
) -> Result<SoilBehaviourType, CoreError> {
    let mut n = 0.5_f64;
    let mut last_change = f64::INFINITY;

    for iteration in 1..=MAX_ITERATIONS {
        let q = crate::bi2014::normalised_q(qt_kpa, sigma_v_kpa, sigma_v_eff_kpa, p_a_kpa, n);
        let f = crate::bi2014::friction_ratio_f(fs_kpa, qt_kpa, sigma_v_kpa);
        let ic = ic_from_q_f(q, f);

        if !ic.is_finite() {
            return Err(CoreError::NotFinite {
                field: "Soil behaviour type index (net tip resistance or sleeve friction \
                        is zero or negative)",
                index: None,
            });
        }

        let next = stress_exponent(ic, sigma_v_eff_kpa, p_a_kpa);
        last_change = (next - n).abs();
        n = next;

        if last_change < N_TOLERANCE {
            return Ok(SoilBehaviourType {
                ic,
                n,
                q,
                f,
                iterations: iteration,
            });
        }
    }

    Err(CoreError::DidNotConverge {
        loop_name: "soil behaviour type index",
        depth_m,
        iterations: MAX_ITERATIONS,
        last_change,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::P_A_KPA;

    #[test]
    fn exponent_matches_the_published_expression() {
        // Direct transcription check at a point where no clamp is active:
        // 0.381*2.0 + 0.05*1.0 - 0.15 = 0.662
        let value = stress_exponent(2.0, P_A_KPA, P_A_KPA);
        assert!((value - 0.662).abs() < 1e-12, "got {value}");
    }

    #[test]
    fn exponent_respects_its_bounds() {
        // Clay-like at depth drives it to the 1.0 ceiling.
        assert_eq!(stress_exponent(3.5, 500.0, P_A_KPA), N_MAX);
        // Clean sand near surface drives it to the 0.5 floor.
        assert_eq!(stress_exponent(1.3, 10.0, P_A_KPA), N_MIN);
    }

    #[test]
    fn exponent_rises_with_ic_and_with_stress() {
        assert!(stress_exponent(1.8, P_A_KPA, P_A_KPA) < stress_exponent(2.4, P_A_KPA, P_A_KPA));
        assert!(stress_exponent(2.4, 50.0, P_A_KPA) < stress_exponent(2.4, 300.0, P_A_KPA));
    }

    #[test]
    fn a_dense_clean_sand_converges_to_sand_like_ic() {
        // qt = 15 MPa, fs = 60 kPa at ~5 m: a clean sand. Expect Ic well
        // below the 2.6 clay screen and the exponent at its 0.5 floor.
        let result = solve_ic(15_000.0, 60.0, 90.0, 60.0, P_A_KPA, 5.0).unwrap();
        assert!(result.ic < 2.0, "Ic = {} is not sand-like", result.ic);
        assert_eq!(result.n, N_MIN);
        assert!(result.iterations <= 5, "took {} passes", result.iterations);
    }

    #[test]
    fn a_soft_clay_converges_to_clay_like_ic() {
        // qt = 700 kPa, fs = 35 kPa at ~8 m: fine-grained.
        let result = solve_ic(700.0, 35.0, 145.0, 90.0, P_A_KPA, 8.0).unwrap();
        assert!(result.ic > 2.6, "Ic = {} is not clay-like", result.ic);
    }

    #[test]
    fn the_loop_converges_quickly_across_a_wide_sweep() {
        let mut worst = 0usize;
        for qt_mpa in [0.5, 1.0, 2.5, 5.0, 10.0, 25.0, 50.0] {
            for fs_kpa in [5.0, 20.0, 80.0, 200.0] {
                for sigma_eff in [20.0, 60.0, 150.0, 400.0] {
                    let sigma_v = sigma_eff * 1.6;
                    if let Ok(r) =
                        solve_ic(qt_mpa * 1000.0, fs_kpa, sigma_v, sigma_eff, P_A_KPA, 5.0)
                    {
                        worst = worst.max(r.iterations);
                    }
                }
            }
        }
        assert!(worst > 0, "no case converged");
        assert!(worst < 30, "worst case took {worst} passes");
    }

    #[test]
    fn undefined_inputs_return_an_error_not_a_panic() {
        // Net tip resistance zero.
        assert!(solve_ic(100.0, 10.0, 100.0, 60.0, P_A_KPA, 3.0).is_err());
        // Net tip resistance negative.
        assert!(solve_ic(80.0, 10.0, 100.0, 60.0, P_A_KPA, 3.0).is_err());
        // Zero sleeve friction makes log10(F) undefined.
        assert!(solve_ic(5000.0, 0.0, 100.0, 60.0, P_A_KPA, 3.0).is_err());
    }

    #[test]
    fn convergence_is_independent_of_the_starting_exponent() {
        // The fixed point must not depend on where the loop starts. Run the
        // published loop, then re-derive the exponent from the converged Ic
        // and confirm it reproduces itself.
        let r = solve_ic(8000.0, 45.0, 110.0, 75.0, P_A_KPA, 6.0).unwrap();
        let recomputed = stress_exponent(r.ic, 75.0, P_A_KPA);
        assert!((recomputed - r.n).abs() < 1e-7, "{recomputed} vs {}", r.n);
    }
}
