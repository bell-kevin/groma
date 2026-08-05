// SPDX-License-Identifier: AGPL-3.0-only

//! Property tests over generated inputs.
//!
//! These check invariants the method guarantees rather than specific values:
//! round-trip identity for the share encoding, monotonicity where the physics
//! requires it, and — most importantly — that no generated input, however
//! hostile, can make the engine panic. A panic in wasm freezes the page with
//! nothing the user can act on, so "never panics" is a correctness property
//! here, not a nicety.

use groma_core::analysis::{analyse, CptReading, SiteInputs};
use groma_core::share::{decode, encode, ShareState};
use groma_core::{bi2014, settlement, stats};
use proptest::prelude::*;

/// Values that routinely break numerical code, mixed into the generators.
fn nasty_float() -> impl Strategy<Value = f64> {
    prop_oneof![
        Just(0.0),
        Just(-0.0),
        Just(f64::MIN_POSITIVE),
        Just(-f64::MIN_POSITIVE),
        Just(f64::MAX),
        Just(f64::MIN),
        Just(f64::EPSILON),
        Just(f64::NAN),
        Just(f64::INFINITY),
        Just(f64::NEG_INFINITY),
        -1e6..1e6f64,
    ]
}

fn reasonable_reading() -> impl Strategy<Value = (f64, f64, f64, Option<f64>)> {
    (
        0.01..40.0f64,
        0.01..80.0f64,
        0.01..500.0f64,
        proptest::option::of(-100.0..2000.0f64),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The share encoding must be an identity to within its quantisation,
    /// for any state the app can produce.
    #[test]
    fn share_links_round_trip(
        water_table in 0.0..50.0f64,
        a_max in 0.0..3.0f64,
        magnitude in 4.0..9.5f64,
        gamma_above in 10.0..25.0f64,
        gamma_below in 10.0..25.0f64,
        c_fc in -1.0..1.0f64,
        ic_cutoff in 1.0..4.0f64,
        area_ratio in 0.5..1.0f64,
        raw in prop::collection::vec(reasonable_reading(), 1..200),
    ) {
        let readings: Vec<CptReading> = raw
            .into_iter()
            .map(|(depth_m, qc_mpa, fs_kpa, u2_kpa)| CptReading {
                depth_m,
                qc_mpa,
                fs_kpa,
                u2_kpa,
            })
            .collect();

        let original = ShareState {
            inputs: SiteInputs {
                water_table_m: water_table,
                a_max_g: a_max,
                magnitude,
                unit_weight_above_kn_m3: gamma_above,
                unit_weight_below_kn_m3: gamma_below,
                c_fc,
                ic_cutoff,
                net_area_ratio: area_ratio,
            },
            readings,
        };

        let decoded = decode(&encode(&original)).expect("a link we just made must decode");

        prop_assert_eq!(decoded.readings.len(), original.readings.len());
        prop_assert!((decoded.inputs.water_table_m - original.inputs.water_table_m).abs() < 1e-3);
        prop_assert!((decoded.inputs.a_max_g - original.inputs.a_max_g).abs() < 1e-4);
        prop_assert!((decoded.inputs.magnitude - original.inputs.magnitude).abs() < 1e-2);
        prop_assert!((decoded.inputs.c_fc - original.inputs.c_fc).abs() < 1e-3);

        for (a, b) in original.readings.iter().zip(decoded.readings.iter()) {
            prop_assert!((a.depth_m - b.depth_m).abs() < 1e-3);
            prop_assert!((a.qc_mpa - b.qc_mpa).abs() < 1e-3);
            prop_assert!((a.fs_kpa - b.fs_kpa).abs() < 1e-2);
            prop_assert_eq!(a.u2_kpa.is_some(), b.u2_kpa.is_some());
        }
    }

    /// No fragment, however malformed, may panic the decoder.
    #[test]
    fn decoding_arbitrary_text_never_panics(fragment in ".{0,400}") {
        let _ = decode(&fragment);
    }

    #[test]
    fn decoding_arbitrary_base64_never_panics(
        fragment in "[A-Za-z0-9_-]{0,400}"
    ) {
        let _ = decode(&fragment);
    }

    /// The analysis must return a typed error or a result for any input at
    /// all, including NaN, infinities and subnormals in every field.
    #[test]
    fn the_analysis_never_panics_on_any_input(
        water_table in nasty_float(),
        a_max in nasty_float(),
        magnitude in nasty_float(),
        gamma_above in nasty_float(),
        gamma_below in nasty_float(),
        c_fc in nasty_float(),
        ic_cutoff in nasty_float(),
        area_ratio in nasty_float(),
        raw in prop::collection::vec(
            (nasty_float(), nasty_float(), nasty_float()),
            0..40,
        ),
    ) {
        let readings: Vec<CptReading> = raw
            .into_iter()
            .map(|(depth_m, qc_mpa, fs_kpa)| CptReading {
                depth_m,
                qc_mpa,
                fs_kpa,
                u2_kpa: None,
            })
            .collect();

        let inputs = SiteInputs {
            water_table_m: water_table,
            a_max_g: a_max,
            magnitude,
            unit_weight_above_kn_m3: gamma_above,
            unit_weight_below_kn_m3: gamma_below,
            c_fc,
            ic_cutoff,
            net_area_ratio: area_ratio,
        };

        // Whatever comes back, it must be a value or a typed error.
        if let Ok(analysis) = analyse(&readings, inputs) {
            // A successful analysis must not contain NaN where a number was
            // promised.
            for r in &analysis.results {
                prop_assert!(r.depth_m.is_finite());
                prop_assert!(r.sigma_v_eff_kpa.is_finite());
                prop_assert!(r.volumetric_strain_pct.is_finite());
                if let Some(fs) = r.factor_of_safety {
                    prop_assert!(!fs.is_nan(), "factor of safety was NaN at {} m", r.depth_m);
                }
                if let Some(p) = r.probability {
                    prop_assert!((0.0..=1.0).contains(&p), "probability {p} out of range");
                }
            }
            prop_assert!(analysis.totals.settlement_mm.is_finite());
            prop_assert!(analysis.totals.lpi.is_finite());
            prop_assert!(analysis.totals.lsn.is_finite());
        }
    }

    /// A well-formed profile always yields finite, non-negative totals.
    #[test]
    fn well_formed_profiles_give_sane_totals(
        a_max in 0.01..1.5f64,
        magnitude in 5.0..8.5f64,
        water_table in 0.0..5.0f64,
        qc in 0.3..40.0f64,
        count in 2usize..80,
    ) {
        let readings: Vec<CptReading> = (1..=count)
            .map(|i| CptReading {
                depth_m: (i as f64) * 0.25,
                qc_mpa: qc,
                fs_kpa: qc * 8.0,
                u2_kpa: None,
            })
            .collect();

        let inputs = SiteInputs {
            a_max_g: a_max,
            magnitude,
            water_table_m: water_table,
            ..SiteInputs::default()
        };

        if let Ok(analysis) = analyse(&readings, inputs) {
            prop_assert!(analysis.totals.settlement_mm >= 0.0);
            prop_assert!(analysis.totals.lpi >= 0.0);
            prop_assert!(analysis.totals.lsn >= 0.0);
            prop_assert!(analysis.totals.settlement_mm.is_finite());

            for r in &analysis.results {
                // Stress decomposition must hold everywhere.
                prop_assert!(
                    (r.sigma_v_kpa - r.u0_kpa - r.sigma_v_eff_kpa).abs() < 1e-6,
                    "stresses do not decompose at {} m", r.depth_m
                );
                prop_assert!(r.volumetric_strain_pct >= 0.0);
                // The equivalent clean sand value is never below the raw one.
                prop_assert!(r.qc1ncs >= r.qc1n - 1e-9);
            }
        }
    }

    /// Stronger shaking can never raise the factor of safety.
    #[test]
    fn factor_of_safety_is_monotonic_in_shaking(
        base_a_max in 0.05..0.8f64,
        increment in 0.01..0.5f64,
        qc in 1.0..15.0f64,
    ) {
        let readings: Vec<CptReading> = (1..=24)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.5,
                qc_mpa: qc,
                fs_kpa: qc * 8.0,
                u2_kpa: None,
            })
            .collect();

        let weaker = analyse(&readings, SiteInputs {
            a_max_g: base_a_max, ..SiteInputs::default()
        });
        let stronger = analyse(&readings, SiteInputs {
            a_max_g: base_a_max + increment, ..SiteInputs::default()
        });

        if let (Ok(w), Ok(s)) = (weaker, stronger) {
            for (a, b) in w.results.iter().zip(s.results.iter()) {
                if let (Some(x), Some(y)) = (a.factor_of_safety, b.factor_of_safety) {
                    prop_assert!(
                        y <= x + 1e-9,
                        "FS rose from {x} to {y} when shaking increased at {} m", a.depth_m
                    );
                }
            }
            // Settlement can only increase.
            prop_assert!(s.totals.settlement_mm >= w.totals.settlement_mm - 1e-9);
        }
    }

    /// Cyclic resistance rises with penetration resistance, always.
    #[test]
    fn crr_is_monotonic_in_penetration_resistance(
        lower in 21.0..250.0f64,
        step in 0.1..30.0f64,
    ) {
        let upper = (lower + step).min(254.0);
        prop_assume!(upper > lower);
        prop_assert!(bi2014::crr_deterministic(upper) > bi2014::crr_deterministic(lower));
    }

    /// The probabilistic and deterministic forms must stay consistent for
    /// every resistance: evaluating at P_L = Phi(-1) reproduces the
    /// deterministic curve, which is what B&I 2014 Section 5.6 states.
    #[test]
    fn probabilistic_and_deterministic_curves_agree(q in 21.0..254.0f64) {
        let p_at_one_sigma = stats::norm_cdf(-1.0);
        let probabilistic = bi2014::crr_at_probability(q, p_at_one_sigma);
        let deterministic = bi2014::crr_deterministic(q);
        // Relative, not absolute: the CRR expression grows steeply and
        // reaches values in the hundreds at the top of the valid q range,
        // where an absolute tolerance of 1e-14 is below one unit in the last
        // place.
        let relative = (probabilistic - deterministic).abs() / deterministic.abs();
        prop_assert!(
            relative < 1e-12,
            "{probabilistic} against {deterministic} at q = {q}"
        );
    }

    /// The probability relationship must invert the CRR relationship.
    #[test]
    fn probability_inverts_resistance(
        q in 21.0..254.0f64,
        p in 0.001..0.999f64,
    ) {
        let crr = bi2014::crr_at_probability(q, p);
        let recovered = bi2014::probability_of_liquefaction(q, crr);
        prop_assert!(
            (recovered - p).abs() < 1e-9,
            "recovered {recovered} from {p} at q = {q}"
        );
    }

    /// The normal quantile and CDF must be mutual inverses.
    #[test]
    fn normal_distribution_round_trips(p in 1e-9..(1.0 - 1e-9)) {
        let z = stats::norm_ppf(p);
        prop_assert!(z.is_finite());
        let back = stats::norm_cdf(z);
        prop_assert!(
            (back - p).abs() <= p.min(1.0 - p) * 1e-8,
            "{p} became {back}"
        );
    }

    /// Volumetric strain falls as the factor of safety rises, for every
    /// resistance, with no reversals at the piecewise boundaries.
    #[test]
    fn volumetric_strain_is_monotonic_in_factor_of_safety(
        q in 33.0..200.0f64,
        fs_low in 0.3..1.9f64,
        gap in 0.01..0.5f64,
    ) {
        let fs_high = fs_low + gap;
        let low = settlement::volumetric_strain_pct(fs_low, q);
        let high = settlement::volumetric_strain_pct(fs_high, q);
        prop_assert!(
            high <= low + 1e-12,
            "strain rose from {low} to {high} between FS {fs_low} and {fs_high} at q = {q}"
        );
    }

    /// And falls as penetration resistance rises.
    #[test]
    fn volumetric_strain_is_monotonic_in_resistance(
        fs in 0.3..1.9f64,
        q_low in 33.0..199.0f64,
        gap in 0.5..50.0f64,
    ) {
        let q_high = (q_low + gap).min(200.0);
        prop_assume!(q_high > q_low);
        let low = settlement::volumetric_strain_pct(fs, q_low);
        let high = settlement::volumetric_strain_pct(fs, q_high);
        prop_assert!(high <= low + 1e-12);
    }

    /// Parsing arbitrary text never panics, and anything it accepts must
    /// then feed the analysis without panicking either.
    #[test]
    fn parsing_arbitrary_text_never_panics(text in ".{0,2000}") {
        if let Ok(parsed) = groma_core::parse::parse_delimited(&text) {
            let _ = analyse(&parsed.readings, SiteInputs::default());
        }
    }

    /// Chart geometry must never emit a non-finite coordinate, because a
    /// NaN in SVG path data silently blanks the whole element.
    #[test]
    fn chart_path_data_is_always_finite(
        pairs in prop::collection::vec((nasty_float(), nasty_float()), 0..50),
    ) {
        let x = groma_core::chart::Scale::new(0.0, 3.0, 40.0, 440.0);
        let y = groma_core::chart::Scale::new(0.0, 20.0, 20.0, 480.0);
        let points = groma_core::chart::polyline_points(&pairs, &x, &y);
        prop_assert!(!points.contains("NaN"));
        prop_assert!(!points.contains("inf"));
        for token in points.split([' ', ',']) {
            if token.is_empty() {
                continue;
            }
            let value: f64 = token.parse().expect("every emitted token must parse");
            prop_assert!(value.is_finite());
        }
    }
}
