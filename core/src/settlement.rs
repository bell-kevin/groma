// SPDX-License-Identifier: AGPL-3.0-only

//! Post-liquefaction reconsolidation settlement and the damage indices.
//!
//! Volumetric strain is from Zhang, G., Robertson, P.K. & Brachman, R.W.I.
//! (2002), "Estimating liquefaction-induced ground settlements from CPT for
//! level ground", *Canadian Geotechnical Journal* 39(5), 1168-1180. The
//! fourteen piecewise relations are Appendix A of that paper, transcribed
//! here with their equation numbers.
//!
//! This is a separate citation from Boulanger & Idriss (2014) and lives in
//! its own module for the same reason [`crate::robertson2009`] does: a reader
//! checking this crate against the B&I report would not find settlement
//! there.
//!
//! `LPI` is Iwasaki et al. (1978). `LSN` is van Ballegooy et al. (2014).

/// Lower bound on `q_c1Ncs` for the Zhang relations (Appendix A).
pub const Q_MIN: f64 = 33.0;
/// Upper bound on `q_c1Ncs` for the Zhang relations (Appendix A).
pub const Q_MAX: f64 = 200.0;

/// Factor of safety at or below which the strain saturates (Eq. A1).
pub const FS_SATURATED: f64 = 0.5;
/// Factor of safety at or above which no strain occurs (Eq. A14).
pub const FS_NO_STRAIN: f64 = 2.0;

/// Depth to which LPI is integrated, metres (Iwasaki et al. 1978).
pub const LPI_DEPTH_M: f64 = 20.0;

/// The tabulated factor-of-safety levels in Zhang et al. Appendix A.
const LEVELS: [f64; 10] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 2.0];

/// Volumetric strain in percent at one of the tabulated factor-of-safety
/// levels, for `q` already clamped to `[Q_MIN, Q_MAX]`.
///
/// Equation numbers refer to Zhang et al. (2002) Appendix A.
fn strain_at_level(level: f64, q: f64) -> f64 {
    // The three-significant-figure comparisons here are against the literal
    // members of LEVELS, so exact equality is correct.
    if level <= 0.5 {
        // [A1]
        102.0 * q.powf(-0.82)
    } else if level == 0.6 {
        if q <= 147.0 {
            102.0 * q.powf(-0.82) // [A2]
        } else {
            2411.0 * q.powf(-1.45) // [A3]
        }
    } else if level == 0.7 {
        if q <= 110.0 {
            102.0 * q.powf(-0.82) // [A4]
        } else {
            1701.0 * q.powf(-1.42) // [A5]
        }
    } else if level == 0.8 {
        if q <= 80.0 {
            102.0 * q.powf(-0.82) // [A6]
        } else {
            1690.0 * q.powf(-1.46) // [A7]
        }
    } else if level == 0.9 {
        if q <= 60.0 {
            102.0 * q.powf(-0.82) // [A8]
        } else {
            1430.0 * q.powf(-1.48) // [A9]
        }
    } else if level == 1.0 {
        64.0 * q.powf(-0.93) // [A10]
    } else if level == 1.1 {
        11.0 * q.powf(-0.65) // [A11]
    } else if level == 1.2 {
        9.7 * q.powf(-0.69) // [A12]
    } else if level == 1.3 {
        7.6 * q.powf(-0.71) // [A13]
    } else {
        0.0 // [A14]
    }
}

/// The ten tabulated strains for one `q_c1Ncs`, with monotonicity in the
/// factor of safety enforced across levels. Entry `i` corresponds to
/// `LEVELS[i]`.
///
/// # Why the levels are capped
///
/// A lower factor of safety must never produce less strain. Taken literally,
/// Appendix A violates that: the FS = 0.6 curve uses branch [A3] above
/// `q = 147`, and just past that breakpoint [A3] rises above [A1], so the
/// FS = 0.6 curve crosses over the FS = 0.5 curve. Around `q = 151` the
/// literal relations give 1.6678% at FS 0.5 and 1.6713% at FS 0.6 — more
/// strain at the *higher* factor of safety.
///
/// The curves in the paper's Figure 3 do not cross; the crossing is an
/// artefact of fitting each segment as an independent power law. Rather than
/// propagate a physically backwards result, each level is capped at the value
/// of the next lower level, which reproduces Appendix A exactly everywhere
/// the fits are consistent and clips only inside the narrow band where they
/// contradict themselves.
///
/// This is a deliberate deviation from a literal transcription and is
/// recorded in the README.
///
/// # Why the whole table at once
///
/// The cap is a running minimum down the levels, so every level is available
/// from a single descent. Deriving one level in isolation means re-deriving
/// every level below it, which costs up to twenty-one `powf` calls for one
/// strain value; the descent costs at most nine, because the five branches
/// that share [A1]'s exponent share one call.
///
/// The table depends on `q_c1Ncs` alone, not on the factor of safety, so it
/// is a constant along any sweep axis that leaves the resistance side alone.
/// [`crate::sweep`] relies on that.
#[must_use]
pub fn strain_table(qc1ncs: f64) -> [f64; 10] {
    let q = qc1ncs.clamp(Q_MIN, Q_MAX);

    // [A2], [A4], [A6] and [A8] are [A1] evaluated at the same exponent, so
    // below their breakpoints they are not merely equal to [A1] in value —
    // they are the same expression, and one call answers all five.
    let a1 = 102.0 * q.powf(-0.82);
    let raw = [
        a1,
        if q <= 147.0 {
            a1
        } else {
            strain_at_level(0.6, q)
        },
        if q <= 110.0 {
            a1
        } else {
            strain_at_level(0.7, q)
        },
        if q <= 80.0 {
            a1
        } else {
            strain_at_level(0.8, q)
        },
        if q <= 60.0 {
            a1
        } else {
            strain_at_level(0.9, q)
        },
        strain_at_level(1.0, q),
        strain_at_level(1.1, q),
        strain_at_level(1.2, q),
        strain_at_level(1.3, q),
        0.0, // [A14]
    ];

    let mut out = [0.0_f64; 10];
    let mut cap = f64::INFINITY;
    for (slot, value) in out.iter_mut().zip(raw) {
        cap = cap.min(value);
        *slot = cap;
    }
    out
}

/// Volumetric strain from a table [`strain_table`] already built, by
/// bracketing and linear interpolation.
///
/// This is the whole per-cell cost of settlement once the table is in hand:
/// no transcendental functions at all.
#[must_use]
pub fn strain_from_table(factor_of_safety: f64, table: &[f64; 10]) -> f64 {
    if factor_of_safety.is_nan() {
        return f64::NAN;
    }
    if factor_of_safety <= FS_SATURATED {
        return table.first().copied().unwrap_or(f64::NAN);
    }
    if factor_of_safety >= FS_NO_STRAIN {
        return 0.0;
    }

    // Find the bracketing tabulated levels and interpolate. The initial
    // bounds are the first and last entries of LEVELS.
    let mut lower = FS_SATURATED;
    let mut upper = FS_NO_STRAIN;
    let mut lower_index = 0_usize;
    let mut upper_index = LEVELS.len().saturating_sub(1);
    for (index, level) in LEVELS.into_iter().enumerate() {
        if level <= factor_of_safety && level > lower {
            lower = level;
            lower_index = index;
        }
        if level >= factor_of_safety && level < upper {
            upper = level;
            upper_index = index;
        }
    }

    let at_lower = table.get(lower_index).copied().unwrap_or(f64::NAN);
    if (upper - lower).abs() < f64::EPSILON {
        return at_lower;
    }
    let at_upper = table.get(upper_index).copied().unwrap_or(f64::NAN);
    let t = (factor_of_safety - lower) / (upper - lower);
    at_lower + t * (at_upper - at_lower)
}

/// Post-liquefaction volumetric strain, percent (Zhang et al. 2002, Fig. 3
/// and Appendix A).
///
/// Between the tabulated factor-of-safety curves the value is interpolated
/// linearly, which is how the figure is intended to be read. `q_c1Ncs` is
/// clamped to 33-200 as the paper's bounds require; outside that range the
/// relations were not fitted.
///
/// See [`strain_table`] for the one place this departs from a literal reading
/// of Appendix A, and why.
///
/// Evaluating a whole profile, or a sweep, should build the table once per
/// `q_c1Ncs` with [`strain_table`] and then call [`strain_from_table`] for
/// each factor of safety. This function is the convenience form for a single
/// isolated value and does both.
#[must_use]
pub fn volumetric_strain_pct(factor_of_safety: f64, qc1ncs: f64) -> f64 {
    if factor_of_safety.is_nan() || qc1ncs.is_nan() {
        return f64::NAN;
    }
    strain_from_table(factor_of_safety, &strain_table(qc1ncs))
}

/// Iwasaki depth weighting for LPI: `w(z) = 10 - 0.5z`, zero below 20 m.
#[must_use]
pub fn lpi_weight(depth_m: f64) -> f64 {
    if !(0.0..=LPI_DEPTH_M).contains(&depth_m) {
        0.0
    } else {
        10.0 - 0.5 * depth_m
    }
}

/// Severity of an LSN value, after Tonkin & Taylor (2013) as reported by
/// Maurer et al. (2015).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LsnBand {
    /// LSN below 20: little to no manifestation expected.
    LittleToNone,
    /// LSN 20 to 40: moderate to severe manifestation expected.
    ModerateToSevere,
    /// LSN above 40: major manifestation expected.
    Major,
}

impl LsnBand {
    /// Classify an LSN value.
    #[must_use]
    pub fn of(lsn: f64) -> Self {
        if lsn < 20.0 {
            Self::LittleToNone
        } else if lsn <= 40.0 {
            Self::ModerateToSevere
        } else {
            Self::Major
        }
    }

    /// A short description for the report.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            Self::LittleToNone => "little to no surface manifestation expected",
            Self::ModerateToSevere => "moderate to severe surface manifestation expected",
            Self::Major => "major surface manifestation expected",
        }
    }
}

/// One depth's contribution, as the profile integrator needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrainSample {
    /// Depth, metres.
    pub depth_m: f64,
    /// Thickness this sample represents, metres.
    pub thickness_m: f64,
    /// Volumetric strain, percent. Zero where the depth was excluded.
    pub strain_pct: f64,
    /// Factor of safety, or `None` where the depth was excluded.
    pub factor_of_safety: Option<f64>,
}

/// Profile-level settlement and damage indices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileTotals {
    /// One-dimensional reconsolidation settlement, millimetres.
    pub settlement_mm: f64,
    /// Liquefaction potential index (Iwasaki et al. 1978).
    pub lpi: f64,
    /// Liquefaction severity number (van Ballegooy et al. 2014).
    pub lsn: f64,
}

/// Thickness each reading represents, by half-intervals to its neighbours.
///
/// The first reading extends up to the ground surface and the last extends
/// half an interval below itself, so the integral covers the whole sounding
/// rather than stopping at the sample points.
#[must_use]
pub fn thicknesses(depths: &[f64]) -> Vec<f64> {
    let count = depths.len();
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![depths.first().copied().unwrap_or(0.0).max(0.0)];
    }

    let mut out = Vec::with_capacity(count);
    for (index, depth) in depths.iter().copied().enumerate() {
        let previous = if index == 0 {
            None
        } else {
            depths.get(index - 1).copied()
        };
        let next = depths.get(index + 1).copied();

        let top = match previous {
            Some(p) => (depth + p) / 2.0,
            None => 0.0,
        };
        let bottom = match next {
            Some(n) => (depth + n) / 2.0,
            None => {
                // Mirror the interval above.
                match previous {
                    Some(p) => depth + (depth - p) / 2.0,
                    None => depth,
                }
            }
        };
        out.push((bottom - top).max(0.0));
    }
    out
}

/// Integrate settlement, LPI and LSN over a profile.
///
/// `LSN = 1000 * integral(strain / z) dz` with strain as a fraction
/// (van Ballegooy et al. 2014). `LPI = integral(F(z) * w(z)) dz` with
/// `F = max(0, 1 - FS)` and `w = 10 - 0.5z` to 20 m (Iwasaki et al. 1978).
#[must_use]
pub fn integrate(samples: &[StrainSample]) -> ProfileTotals {
    let mut settlement_m = 0.0;
    let mut lpi = 0.0;
    let mut lsn = 0.0;

    for sample in samples {
        let strain_fraction = sample.strain_pct / 100.0;
        settlement_m += strain_fraction * sample.thickness_m;

        if let Some(fs) = sample.factor_of_safety {
            if fs < 1.0 && sample.depth_m <= LPI_DEPTH_M {
                lpi += (1.0 - fs) * lpi_weight(sample.depth_m) * sample.thickness_m;
            }
        }

        // The LSN integrand is singular at the surface. Depths above the
        // water table contribute no strain, so in practice the singularity
        // is never reached, but guard it anyway.
        if sample.depth_m > 0.0 {
            lsn += 1000.0 * strain_fraction / sample.depth_m * sample.thickness_m;
        }
    }

    ProfileTotals {
        settlement_mm: settlement_m * 1000.0,
        lpi,
        lsn,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "expected {b}, got {a}");
    }

    /// Direct transcription check against Zhang et al. Appendix A.
    #[test]
    fn tabulated_relations_match_the_published_equations() {
        // [A1] FS <= 0.5: 102 * q^-0.82
        close(
            volumetric_strain_pct(0.5, 100.0),
            102.0 * 100f64.powf(-0.82),
            1e-12,
        );
        close(
            volumetric_strain_pct(0.3, 100.0),
            102.0 * 100f64.powf(-0.82),
            1e-12,
        );
        // [A10] FS = 1.0: 64 * q^-0.93
        close(
            volumetric_strain_pct(1.0, 100.0),
            64.0 * 100f64.powf(-0.93),
            1e-12,
        );
        // [A11] FS = 1.1: 11 * q^-0.65
        close(
            volumetric_strain_pct(1.1, 100.0),
            11.0 * 100f64.powf(-0.65),
            1e-12,
        );
        // [A13] FS = 1.3: 7.6 * q^-0.71
        close(
            volumetric_strain_pct(1.3, 100.0),
            7.6 * 100f64.powf(-0.71),
            1e-12,
        );
        // [A14] FS >= 2.0: zero
        assert_eq!(volumetric_strain_pct(2.0, 100.0), 0.0);
        assert_eq!(volumetric_strain_pct(5.0, 100.0), 0.0);
    }

    /// The paired branches within one FS level (Eqs. A2/A3, A4/A5, A6/A7,
    /// A8/A9) are separate power-law fits to one drawn curve, so they do not
    /// meet exactly at their breakpoints. Measure the step rather than
    /// assume it away: this is a property of the published relations, and it
    /// belongs in the README rather than being silently smoothed over.
    ///
    /// Measured steps, as transcribed: about 1.9% at the FS 0.6 breakpoint
    /// and about 6.0% at the FS 0.9 breakpoint, the largest. Six percent of
    /// a strain of roughly 3.5% is 0.2 percentage points, which over a
    /// one-metre layer is about two millimetres of settlement. That is far
    /// inside the scatter of the underlying laboratory data and of no
    /// engineering consequence, but it is a real discontinuity in the
    /// published relations and is recorded here rather than smoothed away.
    #[test]
    fn the_within_level_branch_steps_are_small_and_bounded() {
        let cases: [(f64, f64, f64, f64, f64, f64); 4] = [
            // (FS level, breakpoint q, lower coefficient and exponent,
            //  upper coefficient and exponent)
            (0.6, 147.0, 102.0, -0.82, 2411.0, -1.45),
            (0.7, 110.0, 102.0, -0.82, 1701.0, -1.42),
            (0.8, 80.0, 102.0, -0.82, 1690.0, -1.46),
            (0.9, 60.0, 102.0, -0.82, 1430.0, -1.48),
        ];
        let mut worst_relative: f64 = 0.0;
        for (fs, q, a_lo, b_lo, a_hi, b_hi) in cases {
            let below = a_lo * q.powf(b_lo);
            let above = a_hi * q.powf(b_hi);
            let relative = (below - above).abs() / below;
            assert!(
                relative < 0.08,
                "FS {fs} branches step by {:.1}% at q = {q}, more than a curve fit explains",
                relative * 100.0
            );
            worst_relative = worst_relative.max(relative);
        }
        // There genuinely is a step; if this ever becomes zero, the
        // transcription has been "tidied" and no longer matches the paper.
        assert!(
            worst_relative > 1e-4,
            "expected a measurable step between the published branches"
        );
    }

    /// The implementation must not introduce a step larger than the one the
    /// paper already has, and the settlement consequence of the largest step
    /// must be negligible in the units the practitioner reads.
    #[test]
    fn the_strain_curve_step_is_negligible_in_millimetres() {
        let mut worst_mm: f64 = 0.0;
        for (fs, breakpoint) in [(0.6_f64, 147.0_f64), (0.7, 110.0), (0.8, 80.0), (0.9, 60.0)] {
            let before = volumetric_strain_pct(fs, breakpoint - 0.001);
            let after = volumetric_strain_pct(fs, breakpoint + 0.001);
            let relative = (before - after).abs() / before;
            assert!(
                relative < 0.08,
                "FS {fs} steps by {:.1}% across q = {breakpoint}",
                relative * 100.0
            );
            // Settlement effect of the step over a one-metre layer.
            worst_mm = worst_mm.max((before - after).abs() / 100.0 * 1000.0);
        }
        assert!(
            worst_mm < 3.0,
            "worst breakpoint step is {worst_mm:.1} mm per metre of layer"
        );
    }

    /// The specific counterexample that forced the monotone cap, found by a
    /// property test on the whole analysis rather than by inspection.
    ///
    /// Taken literally, Appendix A gives 1.6678% at FS 0.5 and 1.6713% at
    /// FS 0.6 for q = 150.93: more strain at the higher factor of safety.
    #[test]
    fn the_published_curves_cross_just_past_the_fs_0_6_breakpoint() {
        let q = 150.93_f64;
        let literal_at_0_5 = strain_at_level(0.5, q);
        let literal_at_0_6 = strain_at_level(0.6, q);
        assert!(
            literal_at_0_6 > literal_at_0_5,
            "the crossing this cap exists to handle is no longer present; \
             if Appendix A was re-transcribed, revisit strain_table"
        );

        let table = strain_table(q);
        // After the cap, order is restored.
        assert!(table[1] <= table[0]);
        // And the cap is tight: it clips to the lower-FS value, not below it.
        assert!((table[1] - literal_at_0_5).abs() < 1e-12);
    }

    /// The cap must not disturb Appendix A anywhere the fits agree with
    /// themselves, which is almost everywhere.
    #[test]
    fn the_monotone_cap_is_inactive_across_most_of_the_domain() {
        let mut clipped = 0usize;
        let mut total = 0usize;
        for (index, level) in LEVELS.into_iter().enumerate() {
            for step in 0..=167 {
                let q = Q_MIN + f64::from(step);
                total += 1;
                if (strain_table(q)[index] - strain_at_level(level, q)).abs() > 1e-12 {
                    clipped += 1;
                }
            }
        }
        let fraction = (clipped as f64) / (total as f64);
        assert!(
            fraction < 0.10,
            "the cap is active over {:.0}% of the domain, which is too much to \
             be a fitting artefact",
            fraction * 100.0
        );
        assert!(clipped > 0, "the cap never engages; the crossing has gone");
    }

    /// [`strain_table`] shares one `powf` across the five branches that use
    /// [A1]'s exponent, and restates their breakpoints in order to do it.
    /// Those breakpoints now live in two places, so this is the guard: the
    /// table must equal a literal running minimum over [`strain_at_level`],
    /// bit for bit, across the whole domain. Not to a tolerance — the
    /// shortcut is an algebraic identity, so any difference at all means the
    /// two copies have drifted apart.
    #[test]
    fn the_table_is_bit_identical_to_a_literal_running_minimum() {
        let mut checked = 0usize;
        for step in 0..=(167 * 8) {
            let q = Q_MIN + f64::from(step) / 8.0;
            let table = strain_table(q);

            let mut cap = f64::INFINITY;
            for (index, level) in LEVELS.into_iter().enumerate() {
                cap = cap.min(strain_at_level(level, q));
                assert_eq!(
                    table[index], cap,
                    "table diverged from the literal relations at q = {q}, level {level}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, (167 * 8 + 1) * LEVELS.len());
    }

    /// Monotonicity in the factor of safety, swept finely enough to cross
    /// the band where the published curves contradict each other.
    #[test]
    fn strain_is_monotonic_in_fs_across_the_crossing_band() {
        for q_step in 0..=60 {
            let q = 140.0 + f64::from(q_step);
            let mut previous = f64::INFINITY;
            for fs_step in 0..=200 {
                let fs = 0.3 + f64::from(fs_step) * 0.01;
                let value = volumetric_strain_pct(fs, q);
                assert!(
                    value <= previous + 1e-12,
                    "strain rose from {previous} to {value} at FS {fs}, q {q}"
                );
                previous = value;
            }
        }
    }

    #[test]
    fn strain_falls_as_the_factor_of_safety_rises() {
        let q = 90.0;
        let mut previous = f64::INFINITY;
        for i in 0..=30 {
            let fs = 0.4 + f64::from(i) * 0.06;
            let value = volumetric_strain_pct(fs, q);
            assert!(value <= previous + 1e-12, "strain rose at FS {fs}");
            previous = value;
        }
    }

    #[test]
    fn strain_falls_as_penetration_resistance_rises() {
        let fs = 0.8;
        let mut previous = f64::INFINITY;
        for q in [33.0, 50.0, 80.0, 120.0, 160.0, 200.0] {
            let value = volumetric_strain_pct(fs, q);
            assert!(value < previous, "strain rose at q = {q}");
            previous = value;
        }
    }

    #[test]
    fn resistance_is_clamped_to_the_papers_bounds() {
        assert_eq!(
            volumetric_strain_pct(0.5, 10.0),
            volumetric_strain_pct(0.5, Q_MIN)
        );
        assert_eq!(
            volumetric_strain_pct(0.5, 1000.0),
            volumetric_strain_pct(0.5, Q_MAX)
        );
    }

    #[test]
    fn interpolation_between_levels_is_bounded_by_them() {
        let q = 75.0;
        for (lower, upper) in [(0.9_f64, 1.0_f64), (1.0, 1.1), (1.3, 2.0)] {
            let a = volumetric_strain_pct(lower, q);
            let b = volumetric_strain_pct(upper, q);
            let mid = volumetric_strain_pct((lower + upper) / 2.0, q);
            assert!(
                mid <= a.max(b) + 1e-12 && mid >= a.min(b) - 1e-12,
                "interpolated {mid} outside [{b}, {a}] between FS {lower} and {upper}"
            );
        }
    }

    #[test]
    fn strain_is_never_negative_or_absurd() {
        for i in 0..=40 {
            let fs = f64::from(i) * 0.06;
            for q in [33.0, 60.0, 100.0, 150.0, 200.0] {
                let value = volumetric_strain_pct(fs, q);
                assert!(value >= 0.0, "negative strain at FS {fs}, q {q}");
                assert!(
                    value < 15.0,
                    "implausible strain {value}% at FS {fs}, q {q}"
                );
            }
        }
    }

    // --- weighting and indices ---

    #[test]
    fn lpi_weight_matches_iwasaki() {
        close(lpi_weight(0.0), 10.0, 1e-12);
        close(lpi_weight(10.0), 5.0, 1e-12);
        close(lpi_weight(20.0), 0.0, 1e-12);
        assert_eq!(lpi_weight(20.1), 0.0);
        assert_eq!(lpi_weight(-1.0), 0.0);
    }

    #[test]
    fn thicknesses_partition_the_profile_without_gaps_or_overlap() {
        let depths = vec![0.5, 1.0, 1.5, 2.0];
        let t = thicknesses(&depths);
        assert_eq!(t.len(), 4);
        // First reaches the surface, last mirrors the interval above.
        close(t.iter().sum::<f64>(), 2.25, 1e-12);
        for value in &t {
            assert!(*value > 0.0);
        }
    }

    #[test]
    fn thicknesses_handle_degenerate_profiles() {
        assert!(thicknesses(&[]).is_empty());
        assert_eq!(thicknesses(&[2.0]), vec![2.0]);
        // Uneven spacing.
        let t = thicknesses(&[1.0, 2.0, 5.0]);
        assert_eq!(t.len(), 3);
        assert!(t.iter().all(|v| *v > 0.0));
    }

    #[test]
    fn a_uniform_liquefied_layer_gives_the_settlement_you_would_hand_calculate() {
        // 5 m of soil at a uniform 2% volumetric strain settles 100 mm.
        let samples: Vec<StrainSample> = (0..10)
            .map(|i| StrainSample {
                depth_m: 1.0 + f64::from(i) * 0.5,
                thickness_m: 0.5,
                strain_pct: 2.0,
                factor_of_safety: Some(0.5),
            })
            .collect();
        let totals = integrate(&samples);
        close(totals.settlement_mm, 100.0, 1e-9);
        assert!(totals.lpi > 0.0);
        assert!(totals.lsn > 0.0);
    }

    #[test]
    fn no_strain_means_no_settlement_and_no_indices() {
        let samples: Vec<StrainSample> = (0..10)
            .map(|i| StrainSample {
                depth_m: 1.0 + f64::from(i) * 0.5,
                thickness_m: 0.5,
                strain_pct: 0.0,
                factor_of_safety: Some(2.5),
            })
            .collect();
        let totals = integrate(&samples);
        assert_eq!(totals.settlement_mm, 0.0);
        assert_eq!(totals.lpi, 0.0);
        assert_eq!(totals.lsn, 0.0);
    }

    /// LSN weights shallow strain far more heavily than deep strain, which
    /// is the entire point of the index: the depth to the liquefying layer
    /// governs whether damage reaches the surface.
    #[test]
    fn lsn_weights_shallow_layers_more_heavily() {
        let shallow = integrate(&[StrainSample {
            depth_m: 2.0,
            thickness_m: 1.0,
            strain_pct: 3.0,
            factor_of_safety: Some(0.6),
        }]);
        let deep = integrate(&[StrainSample {
            depth_m: 10.0,
            thickness_m: 1.0,
            strain_pct: 3.0,
            factor_of_safety: Some(0.6),
        }]);
        assert!(shallow.lsn > deep.lsn * 4.0);
        // Settlement is depth-independent, unlike LSN.
        close(shallow.settlement_mm, deep.settlement_mm, 1e-12);
    }

    #[test]
    fn lpi_stops_at_twenty_metres() {
        let within = integrate(&[StrainSample {
            depth_m: 19.0,
            thickness_m: 1.0,
            strain_pct: 2.0,
            factor_of_safety: Some(0.5),
        }]);
        let beyond = integrate(&[StrainSample {
            depth_m: 21.0,
            thickness_m: 1.0,
            strain_pct: 2.0,
            factor_of_safety: Some(0.5),
        }]);
        assert!(within.lpi > 0.0);
        assert_eq!(beyond.lpi, 0.0);
    }

    #[test]
    fn lsn_bands_match_the_published_thresholds() {
        assert_eq!(LsnBand::of(0.0), LsnBand::LittleToNone);
        assert_eq!(LsnBand::of(19.9), LsnBand::LittleToNone);
        assert_eq!(LsnBand::of(20.0), LsnBand::ModerateToSevere);
        assert_eq!(LsnBand::of(40.0), LsnBand::ModerateToSevere);
        assert_eq!(LsnBand::of(40.1), LsnBand::Major);
        for band in [
            LsnBand::LittleToNone,
            LsnBand::ModerateToSevere,
            LsnBand::Major,
        ] {
            assert!(!band.description().is_empty());
        }
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        assert!(volumetric_strain_pct(f64::NAN, 100.0).is_nan());
        assert!(volumetric_strain_pct(1.0, f64::NAN).is_nan());
        assert_eq!(volumetric_strain_pct(f64::INFINITY, 100.0), 0.0);
        assert!(volumetric_strain_pct(f64::NEG_INFINITY, 100.0).is_finite());
        assert_eq!(integrate(&[]).settlement_mm, 0.0);
        // A sample at exactly zero depth must not divide by zero in LSN.
        let at_surface = integrate(&[StrainSample {
            depth_m: 0.0,
            thickness_m: 0.5,
            strain_pct: 3.0,
            factor_of_safety: Some(0.5),
        }]);
        assert!(at_surface.lsn.is_finite());
    }
}
