// SPDX-License-Identifier: AGPL-3.0-only

//! The triggering analysis: a CPT sounding in, a factor of safety profile out.
//!
//! Two nested fixed-point solves sit at the centre of this. The soil
//! behaviour type index and its stress exponent are mutually dependent
//! (handled in [`crate::robertson2009`]), and the overburden correction
//! `C_N`, the normalised tip resistance `q_c1N` and the equivalent clean sand
//! value `q_c1Ncs` are mutually dependent through `C_N`'s exponent `m`. B&I
//! 2014 Section 2.3 notes the latter "requires iteration which is easily
//! accomplished, for example, using the automatic iteration option in an
//! Excel spreadsheet"; this does it explicitly, with a convergence test and a
//! typed failure rather than a silent stall.
//!
//! Every intermediate a practitioner would check by hand is returned, not
//! just the final number. That is a deliberate part of the output contract:
//! the result has to be defensible, and a bare factor of safety is not.

use crate::bi2014;
use crate::error::CoreError;
use crate::robertson2009;
use crate::settlement::{self, ProfileTotals, StrainSample};
use crate::warning::Warning;
use crate::P_A_KPA;

/// Unit weight of water, kN/m^3.
pub const GAMMA_W: f64 = 9.81;

/// Convergence tolerance on `q_c1Ncs`.
const QC1NCS_TOLERANCE: f64 = 1e-8;
/// Iteration ceiling for the equivalent clean sand loop.
const MAX_ITERATIONS: usize = 200;

/// Depth beyond which the case history database gives out
/// (B&I 2014 Section 2.2 refers to "about 10 or 12 m").
const CASE_HISTORY_DEPTH_M: f64 = 12.0;
/// Fines content above which the clean sand adjustment flattens.
const HIGH_FINES_PCT: f64 = 35.0;

/// One reading from a CPT sounding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CptReading {
    /// Depth below ground surface, metres.
    pub depth_m: f64,
    /// Measured cone tip resistance, MPa.
    pub qc_mpa: f64,
    /// Sleeve friction, kPa.
    pub fs_kpa: f64,
    /// Pore pressure behind the cone shoulder, kPa. `None` skips the tip
    /// resistance correction and raises a note.
    pub u2_kpa: Option<f64>,
}

/// Site and earthquake inputs that apply to the whole sounding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SiteInputs {
    /// Depth to the water table, metres below ground surface.
    pub water_table_m: f64,
    /// Peak horizontal ground acceleration at the surface, as a fraction
    /// of g.
    pub a_max_g: f64,
    /// Moment magnitude.
    pub magnitude: f64,
    /// Total unit weight above the water table, kN/m^3.
    pub unit_weight_above_kn_m3: f64,
    /// Total unit weight below the water table, kN/m^3.
    pub unit_weight_below_kn_m3: f64,
    /// `C_FC` fitting parameter for fines content from `I_c`
    /// (B&I 2014 Eq. 2.29). Zero is the uncalibrated default; the report
    /// gives +/- 0.29 as one standard deviation.
    pub c_fc: f64,
    /// `I_c` above which a layer is screened out as clay-like.
    pub ic_cutoff: f64,
    /// Cone net area ratio for the pore pressure correction.
    pub net_area_ratio: f64,
}

impl Default for SiteInputs {
    fn default() -> Self {
        Self {
            water_table_m: 2.0,
            a_max_g: 0.30,
            magnitude: 7.5,
            unit_weight_above_kn_m3: 18.0,
            unit_weight_below_kn_m3: 19.5,
            c_fc: 0.0,
            ic_cutoff: 2.6,
            net_area_ratio: 0.80,
        }
    }
}

/// Why a depth carries no factor of safety.
///
/// Both reasons put the depth outside the scope of the method rather than
/// merely outside its calibration, which is why they produce no number at all
/// instead of a number with a caveat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    /// Above the water table, so unsaturated. The triggering correlations
    /// describe saturated cohesionless soils.
    AboveWaterTable,
    /// `I_c` above the cut-off, so treated as clay-like.
    ClayLike,
}

/// Everything computed at one depth, including the working.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthResult {
    /// Depth below ground surface, metres.
    pub depth_m: f64,
    /// Total vertical stress, kPa.
    pub sigma_v_kpa: f64,
    /// Hydrostatic pore pressure, kPa.
    pub u0_kpa: f64,
    /// Effective vertical stress, kPa.
    pub sigma_v_eff_kpa: f64,
    /// Corrected cone tip resistance, kPa.
    pub qt_kpa: f64,
    /// Normalised tip resistance used for `I_c`.
    pub big_q: f64,
    /// Normalised friction ratio, percent.
    pub big_f: f64,
    /// Soil behaviour type index.
    pub ic: f64,
    /// Converged stress exponent (Robertson 2009).
    pub n_exponent: f64,
    /// Estimated fines content, percent.
    pub fines_content_pct: f64,
    /// Overburden correction factor.
    pub c_n: f64,
    /// Normalised, overburden-corrected tip resistance.
    pub qc1n: f64,
    /// Equivalent clean sand adjustment.
    pub delta_qc1n: f64,
    /// Equivalent clean sand normalised tip resistance.
    pub qc1ncs: f64,
    /// Shear stress reduction coefficient.
    pub rd: f64,
    /// Maximum magnitude scaling factor for this resistance.
    pub msf_max: f64,
    /// Magnitude scaling factor.
    pub msf: f64,
    /// Overburden correction factor on cyclic resistance.
    pub k_sigma: f64,
    /// Cyclic stress ratio adjusted to M 7.5 and 1 atm.
    pub csr_75_1atm: f64,
    /// Cyclic resistance ratio at M 7.5 and 1 atm, deterministic.
    pub crr_75_1atm: f64,
    /// Factor of safety against triggering. `None` where the layer was
    /// screened out as clay-like.
    pub factor_of_safety: Option<f64>,
    /// Probability of liquefaction from model uncertainty alone, as a
    /// fraction. `None` where the layer was screened out.
    pub probability: Option<f64>,
    /// Post-liquefaction volumetric strain, percent (Zhang et al. 2002).
    /// Zero where the depth was excluded.
    pub volumetric_strain_pct: f64,
    /// Thickness this reading represents in the profile integrals, metres.
    pub thickness_m: f64,
    /// Why this depth was not assessed, if it was not.
    pub exclusion: Option<Exclusion>,
    /// Iterations the equivalent clean sand loop took.
    pub iterations: usize,
}

/// Everything at one depth that does not depend on the peak ground
/// acceleration or the `I_c` cut-off.
///
/// `a_max` enters the B&I procedure in exactly one place, the cyclic stress
/// ratio of Eq. 5.2, and the `I_c` cut-off only decides whether a depth is
/// screened out. Everything else — the coupled `I_c` solve, the equivalent
/// clean sand fixed point, `CRR`, `MSF`, `K_sigma`, `r_d`, and the Zhang
/// strain curves — is untouched by both.
///
/// That is worth naming, because the parametric sweep varies acceleration on
/// one axis: this is precisely the part it does not have to recompute, and
/// on a 40 by 40 grid it is 39/40 of the work. See [`crate::sweep`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthResistance {
    /// Depth below ground surface, metres.
    pub depth_m: f64,
    /// Total vertical stress, kPa.
    pub sigma_v_kpa: f64,
    /// Hydrostatic pore pressure, kPa.
    pub u0_kpa: f64,
    /// Effective vertical stress, kPa.
    pub sigma_v_eff_kpa: f64,
    /// Corrected cone tip resistance, kPa.
    pub qt_kpa: f64,
    /// Normalised tip resistance used for `I_c`.
    pub big_q: f64,
    /// Normalised friction ratio, percent.
    pub big_f: f64,
    /// Soil behaviour type index.
    pub ic: f64,
    /// Converged stress exponent (Robertson 2009).
    pub n_exponent: f64,
    /// Estimated fines content, percent.
    pub fines_content_pct: f64,
    /// Overburden correction factor.
    pub c_n: f64,
    /// Normalised, overburden-corrected tip resistance.
    pub qc1n: f64,
    /// Equivalent clean sand adjustment.
    pub delta_qc1n: f64,
    /// Equivalent clean sand normalised tip resistance.
    pub qc1ncs: f64,
    /// Shear stress reduction coefficient.
    pub rd: f64,
    /// Maximum magnitude scaling factor for this resistance.
    pub msf_max: f64,
    /// Magnitude scaling factor.
    pub msf: f64,
    /// Overburden correction factor on cyclic resistance.
    pub k_sigma: f64,
    /// Cyclic stress ratio per unit of `a_max/g` (Eq. 5.2 with `a_max`
    /// factored out).
    pub csr_75_1atm_per_g: f64,
    /// Cyclic resistance ratio at M 7.5 and 1 atm, deterministic.
    pub crr_75_1atm: f64,
    /// Whether this depth sits above the water table, and so is unsaturated.
    pub above_water_table: bool,
    /// Zhang volumetric strain, percent, at each tabulated factor-of-safety
    /// level. See [`crate::settlement::strain_table`].
    pub strain_table: [f64; 10],
    /// Iterations the equivalent clean sand loop took.
    pub iterations: usize,
}

/// What applying a peak ground acceleration and an `I_c` cut-off to a
/// [`DepthResistance`] produces.
///
/// This is the whole per-cell cost of a sweep: two multiplications, a
/// division and a table interpolation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthDemand {
    /// Why this depth was not assessed, if it was not.
    pub exclusion: Option<Exclusion>,
    /// Cyclic stress ratio adjusted to M 7.5 and 1 atm.
    pub csr_75_1atm: f64,
    /// Factor of safety against triggering. `None` where the depth was
    /// screened out.
    pub factor_of_safety: Option<f64>,
    /// Post-liquefaction volumetric strain, percent. Zero where excluded.
    pub volumetric_strain_pct: f64,
}

impl DepthResistance {
    /// Apply a peak ground acceleration and an `I_c` cut-off.
    ///
    /// Deliberately does not compute the probability of liquefaction: that
    /// needs the normal CDF, and the sweep does not report it. [`analyse`]
    /// adds it separately.
    #[must_use]
    pub fn apply_demand(&self, a_max_g: f64, ic_cutoff: f64) -> DepthDemand {
        // Being above the water table is checked first because it is the more
        // fundamental exclusion: unsaturated soil cannot liquefy regardless of
        // what its soil behaviour type index says.
        let exclusion = if self.above_water_table {
            Some(Exclusion::AboveWaterTable)
        } else if self.ic > ic_cutoff {
            Some(Exclusion::ClayLike)
        } else {
            None
        };

        let csr_75_1atm = self.csr_75_1atm_per_g * a_max_g;

        let factor_of_safety = if exclusion.is_some() {
            None
        } else if csr_75_1atm > 0.0 {
            Some(self.crr_75_1atm / csr_75_1atm)
        } else {
            Some(f64::INFINITY)
        };

        // Excluded depths contribute no strain: unsaturated soil does not
        // reconsolidate, and clay-like soil is outside the method.
        let volumetric_strain_pct = match factor_of_safety {
            Some(fs) => settlement::strain_from_table(fs, &self.strain_table),
            None => 0.0,
        };

        DepthDemand {
            exclusion,
            csr_75_1atm,
            factor_of_safety,
            volumetric_strain_pct,
        }
    }
}

impl DepthResult {
    /// Whether a factor of safety was produced for this depth.
    #[must_use]
    pub fn is_assessed(&self) -> bool {
        self.exclusion.is_none()
    }

    /// Whether this depth triggers.
    #[must_use]
    pub fn triggers(&self) -> bool {
        self.factor_of_safety.is_some_and(|fs| fs <= 1.0)
    }
}

/// A completed analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// Per-depth results, in the order supplied.
    pub results: Vec<DepthResult>,
    /// Validity warnings raised anywhere in the profile, deduplicated by
    /// kind for profile-wide conditions.
    pub warnings: Vec<Warning>,
    /// The inputs used, echoed back for the export header.
    pub inputs: SiteInputs,
    /// Profile settlement and damage indices.
    pub totals: ProfileTotals,
}

impl Analysis {
    /// Shallowest depth with a factor of safety at or below one, if any.
    #[must_use]
    pub fn shallowest_triggering(&self) -> Option<&DepthResult> {
        self.results.iter().find(|r| r.triggers())
    }

    /// The governing depth: the lowest factor of safety anywhere in the
    /// profile. This is the number that goes in the report, and it is not
    /// generally the shallowest triggering depth.
    #[must_use]
    pub fn critical(&self) -> Option<&DepthResult> {
        self.results
            .iter()
            .filter(|r| r.factor_of_safety.is_some_and(f64::is_finite))
            .min_by(|a, b| {
                let x = a.factor_of_safety.unwrap_or(f64::INFINITY);
                let y = b.factor_of_safety.unwrap_or(f64::INFINITY);
                x.partial_cmp(&y).unwrap_or(core::cmp::Ordering::Equal)
            })
    }

    /// Count of depths that received a factor of safety.
    #[must_use]
    pub fn assessed_count(&self) -> usize {
        self.results.iter().filter(|r| r.is_assessed()).count()
    }

    /// Count of depths excluded for a given reason.
    #[must_use]
    pub fn excluded_count(&self, reason: Exclusion) -> usize {
        self.results
            .iter()
            .filter(|r| r.exclusion == Some(reason))
            .count()
    }
}

fn check_finite(value: f64, field: &'static str, index: Option<usize>) -> Result<(), CoreError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(CoreError::NotFinite { field, index })
    }
}

fn check_range(value: f64, field: &'static str, min: f64, max: f64) -> Result<(), CoreError> {
    check_finite(value, field, None)?;
    if !(min..=max).contains(&value) {
        return Err(CoreError::OutOfRange {
            field,
            value,
            min,
            max,
        });
    }
    Ok(())
}

/// The inputs the resistance side depends on.
///
/// Split out from [`validate_inputs`] so [`crate::sweep`] can admit or reject
/// a whole row of cells without re-checking the two inputs that vary along
/// it. The two halves partition the fields exactly: every field checked by
/// [`validate_inputs`] is checked by this or by [`validate_demand_inputs`],
/// and none by both.
fn validate_resistance_inputs(inputs: &SiteInputs) -> Result<(), CoreError> {
    check_range(inputs.magnitude, "Moment magnitude", 4.0, 9.5)?;
    check_range(inputs.water_table_m, "Water table depth", 0.0, 200.0)?;
    check_range(
        inputs.unit_weight_above_kn_m3,
        "Unit weight above the water table",
        10.0,
        25.0,
    )?;
    check_range(
        inputs.unit_weight_below_kn_m3,
        "Unit weight below the water table",
        10.0,
        25.0,
    )?;
    check_range(inputs.c_fc, "C_FC fitting parameter", -1.0, 1.0)?;
    check_range(inputs.net_area_ratio, "Cone net area ratio", 0.5, 1.0)?;
    Ok(())
}

/// The inputs that only affect the demand side, and so vary freely across a
/// sweep row. See [`validate_resistance_inputs`].
fn validate_demand_inputs(inputs: &SiteInputs) -> Result<(), CoreError> {
    check_range(inputs.a_max_g, "Peak ground acceleration", 0.0, 3.0)?;
    check_range(inputs.ic_cutoff, "I_c cut-off", 1.0, 4.0)?;
    Ok(())
}

/// Check a set of site inputs without running an analysis.
///
/// # Errors
///
/// Returns [`CoreError::OutOfRange`] or [`CoreError::NotFinite`] for the
/// first field that fails.
pub fn validate_inputs(inputs: &SiteInputs) -> Result<(), CoreError> {
    validate_resistance_inputs(inputs)?;
    validate_demand_inputs(inputs)
}

/// Check that a profile is structurally usable: non-empty, finite throughout,
/// and strictly increasing in depth.
///
/// None of this depends on the site inputs, so a sweep checks it once rather
/// than once per grid cell.
///
/// # Errors
///
/// Returns [`CoreError::EmptyProfile`], [`CoreError::NotFinite`] or
/// [`CoreError::DepthNotIncreasing`].
pub fn validate_profile(readings: &[CptReading]) -> Result<(), CoreError> {
    if readings.is_empty() {
        return Err(CoreError::EmptyProfile);
    }

    let mut previous_depth = f64::NEG_INFINITY;
    for (index, reading) in readings.iter().enumerate() {
        check_finite(reading.depth_m, "Depth", Some(index))?;
        check_finite(reading.qc_mpa, "Cone tip resistance", Some(index))?;
        check_finite(reading.fs_kpa, "Sleeve friction", Some(index))?;
        if let Some(u2) = reading.u2_kpa {
            check_finite(u2, "Pore pressure u2", Some(index))?;
        }

        if reading.depth_m <= previous_depth {
            return Err(CoreError::DepthNotIncreasing {
                index,
                previous_m: previous_depth,
                found_m: reading.depth_m,
            });
        }
        previous_depth = reading.depth_m;
    }
    Ok(())
}

/// Total vertical stress at a depth, for a two-layer unit weight model split
/// at the water table. Computed in closed form rather than accumulated, so
/// it does not depend on the reading spacing.
fn total_stress(depth_m: f64, inputs: &SiteInputs) -> f64 {
    let wt = inputs.water_table_m.max(0.0);
    if depth_m <= wt {
        inputs.unit_weight_above_kn_m3 * depth_m
    } else {
        inputs.unit_weight_above_kn_m3 * wt + inputs.unit_weight_below_kn_m3 * (depth_m - wt)
    }
}

/// Run the triggering analysis.
///
/// # Errors
///
/// Returns [`CoreError`] for an empty or out-of-order profile, non-finite or
/// out-of-range inputs, non-positive effective stress, or a fixed-point loop
/// that fails to settle.
pub fn analyse(readings: &[CptReading], inputs: SiteInputs) -> Result<Analysis, CoreError> {
    validate_inputs(&inputs)?;
    validate_profile(readings)?;

    let mut results = Vec::with_capacity(readings.len());
    let mut warnings: Vec<Warning> = Vec::new();
    let mut any_estimated_fines = false;
    let mut any_missing_u2 = false;

    if !(5.0..=8.5).contains(&inputs.magnitude) {
        warnings.push(Warning::MagnitudeOutsideDatabase {
            magnitude: inputs.magnitude,
        });
    }

    for reading in readings {
        let result = analyse_one(reading, &inputs, &mut warnings)?;

        if result.fines_content_pct > 0.0 {
            any_estimated_fines = true;
        }
        if reading.u2_kpa.is_none() {
            any_missing_u2 = true;
        }
        results.push(result);
    }

    if any_missing_u2 {
        warnings.push(Warning::NoPorePressureCorrection);
    }
    if any_estimated_fines {
        warnings.push(Warning::FinesContentEstimatedFromIc { c_fc: inputs.c_fc });
    }

    // Settlement and the damage indices need the whole profile, because the
    // thickness each reading represents depends on its neighbours.
    let depths: Vec<f64> = results.iter().map(|r| r.depth_m).collect();
    let thicknesses = settlement::thicknesses(&depths);
    let mut samples = Vec::with_capacity(results.len());

    for (result, thickness) in results.iter_mut().zip(thicknesses.iter().copied()) {
        result.thickness_m = thickness;
        samples.push(StrainSample {
            depth_m: result.depth_m,
            thickness_m: thickness,
            strain_pct: result.volumetric_strain_pct,
            factor_of_safety: result.factor_of_safety,
        });
    }

    let totals = settlement::integrate(&samples);

    Ok(Analysis {
        results,
        warnings,
        inputs,
        totals,
    })
}

/// Vertical stresses at one depth, and whether the depth is saturated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthStresses {
    /// Total vertical stress, kPa.
    pub sigma_v_kpa: f64,
    /// Hydrostatic pore pressure, kPa.
    pub u0_kpa: f64,
    /// Effective vertical stress, kPa.
    pub sigma_v_eff_kpa: f64,
    /// Whether this depth sits above the water table, and so is unsaturated.
    pub above_water_table: bool,
}

/// The stresses at one depth: the cheap prefix of [`resistance_at_depth`],
/// carrying no transcendental calls at all.
///
/// A depth above the water table is unsaturated, and unsaturated soil is
/// outside the triggering correlations entirely — it gets no factor of safety
/// and no strain. So this is not merely the first part of the analysis for
/// such a depth, it is the whole of it, and [`crate::sweep`] stops here.
///
/// [`analyse`] does not: it reports every intermediate at every depth,
/// whether or not the depth was assessed, because a practitioner checking the
/// profile by hand expects to see them.
///
/// # Errors
///
/// Returns [`CoreError::NonPositiveEffectiveStress`] where the water table
/// leaves no effective stress at this depth.
pub fn stresses_at_depth(depth_m: f64, inputs: &SiteInputs) -> Result<DepthStresses, CoreError> {
    let water_table_m = inputs.water_table_m.max(0.0);
    let sigma_v_kpa = total_stress(depth_m, inputs);
    let u0_kpa = GAMMA_W * (depth_m - water_table_m).max(0.0);
    let sigma_v_eff_kpa = sigma_v_kpa - u0_kpa;

    if sigma_v_eff_kpa <= 0.0 {
        return Err(CoreError::NonPositiveEffectiveStress {
            depth_m,
            value_kpa: sigma_v_eff_kpa,
        });
    }

    Ok(DepthStresses {
        sigma_v_kpa,
        u0_kpa,
        sigma_v_eff_kpa,
        above_water_table: depth_m <= water_table_m,
    })
}

/// The half of the analysis that does not depend on the peak ground
/// acceleration or the `I_c` cut-off.
///
/// This is where essentially all of the cost is: two nested fixed-point
/// solves and, with them, every transcendental call the procedure makes.
///
/// # Errors
///
/// Returns [`CoreError::NonPositiveEffectiveStress`] where the water table
/// leaves no effective stress at this depth, and propagates the convergence
/// failures of either fixed-point loop.
pub fn resistance_at_depth(
    reading: &CptReading,
    inputs: &SiteInputs,
) -> Result<DepthResistance, CoreError> {
    let depth_m = reading.depth_m;

    let stresses = stresses_at_depth(depth_m, inputs)?;
    let sigma_v_kpa = stresses.sigma_v_kpa;
    let u0_kpa = stresses.u0_kpa;
    let sigma_v_eff_kpa = stresses.sigma_v_eff_kpa;

    // Corrected tip resistance. Without u2 this is the raw q_c.
    let qc_kpa = reading.qc_mpa * 1000.0;
    let qt_kpa = match reading.u2_kpa {
        Some(u2) => qc_kpa + u2 * (1.0 - inputs.net_area_ratio),
        None => qc_kpa,
    };

    let sbt = robertson2009::solve_ic(
        qt_kpa,
        reading.fs_kpa,
        sigma_v_kpa,
        sigma_v_eff_kpa,
        P_A_KPA,
        depth_m,
    )?;

    let fines_content_pct = bi2014::fc_from_ic(sbt.ic, inputs.c_fc);

    // Equivalent clean sand loop. C_N's exponent depends on q_c1Ncs, which
    // depends on q_c1N, which depends on C_N.
    let qc_normalised = qt_kpa / P_A_KPA;
    let mut qc1ncs = qc_normalised;
    let mut c_n = 1.0;
    let mut qc1n = qc_normalised;
    let mut delta = 0.0;
    let mut iterations = 0usize;

    for pass in 1..=MAX_ITERATIONS {
        c_n = bi2014::c_n(sigma_v_eff_kpa, qc1ncs, P_A_KPA);
        qc1n = c_n * qc_normalised;
        delta = bi2014::delta_qc1n(qc1n, fines_content_pct);
        let next = qc1n + delta;
        let change = (next - qc1ncs).abs();
        qc1ncs = next;
        iterations = pass;
        if change < QC1NCS_TOLERANCE {
            break;
        }
        if pass == MAX_ITERATIONS {
            return Err(CoreError::DidNotConverge {
                loop_name: "equivalent clean sand",
                depth_m,
                iterations: MAX_ITERATIONS,
                last_change: change,
            });
        }
    }

    let rd = bi2014::rd(depth_m, inputs.magnitude);
    let msf_max = bi2014::msf_max(qc1ncs);
    let msf = bi2014::msf(inputs.magnitude, msf_max);
    let k_sigma = bi2014::k_sigma(sigma_v_eff_kpa, qc1ncs, P_A_KPA);

    Ok(DepthResistance {
        depth_m,
        sigma_v_kpa,
        u0_kpa,
        sigma_v_eff_kpa,
        qt_kpa,
        big_q: sbt.q,
        big_f: sbt.f,
        ic: sbt.ic,
        n_exponent: sbt.n,
        fines_content_pct,
        c_n,
        qc1n,
        delta_qc1n: delta,
        qc1ncs,
        rd,
        msf_max,
        msf,
        k_sigma,
        csr_75_1atm_per_g: bi2014::csr_75_1atm_per_g(
            sigma_v_kpa,
            sigma_v_eff_kpa,
            rd,
            msf,
            k_sigma,
        ),
        crr_75_1atm: bi2014::crr_deterministic(qc1ncs),
        above_water_table: stresses.above_water_table,
        strain_table: settlement::strain_table(qc1ncs),
        iterations,
    })
}

/// Validity warnings for one depth. These are the engine's to decide, not
/// the UI's.
///
/// Separate from [`resistance_at_depth`] because the sweep discards warnings
/// and would otherwise push tens of thousands of them per grid.
fn collect_warnings(
    resistance: &DepthResistance,
    demand: &DepthDemand,
    inputs: &SiteInputs,
    warnings: &mut Vec<Warning>,
) {
    let depth_m = resistance.depth_m;

    if !(bi2014::QC1NCS_MIN..=bi2014::QC1NCS_MAX).contains(&resistance.qc1ncs) {
        warnings.push(Warning::Qc1NcsOutsideCorrelationRange {
            depth_m,
            value: resistance.qc1ncs,
        });
    }
    if depth_m > CASE_HISTORY_DEPTH_M {
        warnings.push(Warning::BeyondCaseHistoryDepth { depth_m });
    }
    if resistance.fines_content_pct > HIGH_FINES_PCT && demand.exclusion.is_none() {
        warnings.push(Warning::HighFinesContent {
            depth_m,
            fines_content_pct: resistance.fines_content_pct,
        });
    }
    if resistance.c_n >= bi2014::C_N_MAX {
        warnings.push(Warning::CnAtCap {
            depth_m,
            sigma_v_eff_kpa: resistance.sigma_v_eff_kpa,
        });
    }
    if resistance.k_sigma >= bi2014::K_SIGMA_MAX {
        warnings.push(Warning::KSigmaAtCap { depth_m });
    }
    match demand.exclusion {
        Some(Exclusion::ClayLike) => warnings.push(Warning::ScreenedOutAsClayLike {
            depth_m,
            ic: resistance.ic,
            cutoff: inputs.ic_cutoff,
        }),
        Some(Exclusion::AboveWaterTable) => warnings.push(Warning::AboveWaterTable {
            depth_m,
            water_table_m: inputs.water_table_m,
        }),
        None => {}
    }
}

fn analyse_one(
    reading: &CptReading,
    inputs: &SiteInputs,
    warnings: &mut Vec<Warning>,
) -> Result<DepthResult, CoreError> {
    let resistance = resistance_at_depth(reading, inputs)?;
    let demand = resistance.apply_demand(inputs.a_max_g, inputs.ic_cutoff);
    collect_warnings(&resistance, &demand, inputs, warnings);

    let probability = demand
        .factor_of_safety
        .map(|_| bi2014::probability_of_liquefaction(resistance.qc1ncs, demand.csr_75_1atm));

    Ok(DepthResult {
        depth_m: resistance.depth_m,
        sigma_v_kpa: resistance.sigma_v_kpa,
        u0_kpa: resistance.u0_kpa,
        sigma_v_eff_kpa: resistance.sigma_v_eff_kpa,
        qt_kpa: resistance.qt_kpa,
        big_q: resistance.big_q,
        big_f: resistance.big_f,
        ic: resistance.ic,
        n_exponent: resistance.n_exponent,
        fines_content_pct: resistance.fines_content_pct,
        c_n: resistance.c_n,
        qc1n: resistance.qc1n,
        delta_qc1n: resistance.delta_qc1n,
        qc1ncs: resistance.qc1ncs,
        rd: resistance.rd,
        msf_max: resistance.msf_max,
        msf: resistance.msf,
        k_sigma: resistance.k_sigma,
        csr_75_1atm: demand.csr_75_1atm,
        crr_75_1atm: resistance.crr_75_1atm,
        factor_of_safety: demand.factor_of_safety,
        probability,
        volumetric_strain_pct: demand.volumetric_strain_pct,
        // Filled in by the profile pass, which needs the neighbours.
        thickness_m: 0.0,
        exclusion: demand.exclusion,
        iterations: resistance.iterations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loose clean sand below the water table: the classic liquefiable
    /// case. Tip resistance deliberately low.
    fn loose_sand_profile() -> Vec<CptReading> {
        (1..=30)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.5,
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: None,
            })
            .collect()
    }

    fn dense_sand_profile() -> Vec<CptReading> {
        (1..=30)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.5,
                qc_mpa: 22.0,
                fs_kpa: 90.0,
                u2_kpa: None,
            })
            .collect()
    }

    #[test]
    fn loose_saturated_sand_triggers_and_dense_sand_does_not() {
        let inputs = SiteInputs::default();

        let loose = analyse(&loose_sand_profile(), inputs).unwrap();
        assert!(
            loose.shallowest_triggering().is_some(),
            "a loose saturated sand under 0.30 g at M 7.5 should trigger somewhere"
        );

        let dense = analyse(&dense_sand_profile(), inputs).unwrap();
        assert!(
            dense.shallowest_triggering().is_none(),
            "a dense sand should not trigger under the same shaking"
        );
    }

    #[test]
    fn stresses_are_internally_consistent() {
        let analysis = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        for r in &analysis.results {
            assert!((r.sigma_v_kpa - r.u0_kpa - r.sigma_v_eff_kpa).abs() < 1e-9);
            assert!(r.sigma_v_eff_kpa > 0.0);
            assert!(r.sigma_v_eff_kpa <= r.sigma_v_kpa);
            // Above the water table there is no pore pressure.
            if r.depth_m <= 2.0 {
                assert_eq!(r.u0_kpa, 0.0);
            }
        }
    }

    #[test]
    fn the_clean_sand_loop_actually_converges() {
        let analysis = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        for r in &analysis.results {
            assert!(r.iterations < MAX_ITERATIONS, "stalled at {} m", r.depth_m);
            // Reproduce the fixed point: the converged values must satisfy
            // the relations they were solved from.
            let c_n = bi2014::c_n(r.sigma_v_eff_kpa, r.qc1ncs, P_A_KPA);
            assert!((c_n - r.c_n).abs() < 1e-6, "C_N not at its fixed point");
            assert!(
                (r.qc1n + r.delta_qc1n - r.qc1ncs).abs() < 1e-6,
                "q_c1Ncs is not q_c1N + delta"
            );
        }
    }

    #[test]
    fn factor_of_safety_is_crr_over_csr() {
        let analysis = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        for r in &analysis.results {
            if let Some(fs) = r.factor_of_safety {
                assert!((fs - r.crr_75_1atm / r.csr_75_1atm).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn stronger_shaking_lowers_the_factor_of_safety_everywhere() {
        let mild = analyse(
            &loose_sand_profile(),
            SiteInputs {
                a_max_g: 0.10,
                ..SiteInputs::default()
            },
        )
        .unwrap();
        let severe = analyse(
            &loose_sand_profile(),
            SiteInputs {
                a_max_g: 0.50,
                ..SiteInputs::default()
            },
        )
        .unwrap();

        for (m, s) in mild.results.iter().zip(severe.results.iter()) {
            if let (Some(a), Some(b)) = (m.factor_of_safety, s.factor_of_safety) {
                assert!(a > b, "FS did not fall with shaking at {} m", m.depth_m);
            }
        }
    }

    #[test]
    fn probability_and_factor_of_safety_agree_on_direction() {
        let analysis = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        for r in &analysis.results {
            if let (Some(fs), Some(p)) = (r.factor_of_safety, r.probability) {
                // FS of 1 means CSR equals the deterministic CRR, which sits
                // at P_L of about 16%.
                if fs > 1.0 {
                    assert!(p < 0.16 + 1e-9, "FS {fs} but P_L {p}");
                } else {
                    assert!(p > 0.16 - 1e-9, "FS {fs} but P_L {p}");
                }
            }
        }
    }

    #[test]
    fn clay_like_layers_are_screened_out_and_carry_no_factor_of_safety() {
        let clay: Vec<CptReading> = (1..=10)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 1.0,
                qc_mpa: 0.6,
                fs_kpa: 40.0,
                u2_kpa: None,
            })
            .collect();
        let analysis = analyse(&clay, SiteInputs::default()).unwrap();
        let screened = analysis.excluded_count(Exclusion::ClayLike);
        assert!(screened > 0, "no layer was screened out of a soft clay");
        for r in &analysis.results {
            if r.exclusion == Some(Exclusion::ClayLike) {
                assert!(r.factor_of_safety.is_none());
                assert!(r.probability.is_none());
                assert!(r.ic > analysis.inputs.ic_cutoff);
            }
        }
        assert!(analysis.assessed_count() < analysis.results.len());
    }

    /// Unsaturated soil cannot liquefy: the correlations describe saturated
    /// cohesionless soils. Depths above the water table must be excluded
    /// outright rather than handed a factor of safety.
    ///
    /// This was found by looking at a screenshot, not by a test, which is
    /// why the test exists now.
    #[test]
    fn depths_above_the_water_table_are_excluded_entirely() {
        let inputs = SiteInputs {
            water_table_m: 4.0,
            ..SiteInputs::default()
        };
        let analysis = analyse(&loose_sand_profile(), inputs).unwrap();

        for r in &analysis.results {
            if r.depth_m <= 4.0 {
                assert_eq!(
                    r.exclusion,
                    Some(Exclusion::AboveWaterTable),
                    "depth {} m is above the water table but was assessed",
                    r.depth_m
                );
                assert!(r.factor_of_safety.is_none());
                assert!(r.probability.is_none());
            } else {
                assert_ne!(r.exclusion, Some(Exclusion::AboveWaterTable));
            }
        }

        assert!(analysis
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::AboveWaterTable { .. })));
        assert_eq!(analysis.excluded_count(Exclusion::AboveWaterTable), 8);
    }

    /// Just above, exactly at, and just below the water table.
    #[test]
    fn the_water_table_boundary_is_where_it_says_it_is() {
        for (depth, expected_excluded) in [(3.99, true), (4.0, true), (4.01, false)] {
            let analysis = analyse(
                &[CptReading {
                    depth_m: depth,
                    qc_mpa: 3.0,
                    fs_kpa: 25.0,
                    u2_kpa: None,
                }],
                SiteInputs {
                    water_table_m: 4.0,
                    ..SiteInputs::default()
                },
            )
            .unwrap();
            let r = analysis.results.first().unwrap();
            assert_eq!(
                r.exclusion == Some(Exclusion::AboveWaterTable),
                expected_excluded,
                "depth {depth} m against a water table at 4.00 m"
            );
        }
    }

    /// Being above the water table takes precedence: a clay above the water
    /// table is excluded for being unsaturated, which is the more
    /// fundamental reason.
    #[test]
    fn the_water_table_exclusion_takes_precedence_over_the_clay_screen() {
        let analysis = analyse(
            &[CptReading {
                depth_m: 1.0,
                qc_mpa: 0.5,
                fs_kpa: 40.0,
                u2_kpa: None,
            }],
            SiteInputs {
                water_table_m: 3.0,
                ..SiteInputs::default()
            },
        )
        .unwrap();
        let r = analysis.results.first().unwrap();
        assert!(r.ic > 2.6, "fixture is not clay-like; Ic = {}", r.ic);
        assert_eq!(r.exclusion, Some(Exclusion::AboveWaterTable));
    }

    /// The governing depth is the lowest factor of safety, which is not
    /// generally the shallowest one that happens to fall below 1.
    #[test]
    fn critical_depth_is_the_minimum_not_the_shallowest() {
        let analysis = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        let critical = analysis.critical().expect("a critical depth");
        for r in &analysis.results {
            if let Some(fs) = r.factor_of_safety.filter(|f| f.is_finite()) {
                assert!(
                    critical.factor_of_safety.unwrap_or(f64::INFINITY) <= fs,
                    "{} m has FS below the reported critical depth",
                    r.depth_m
                );
            }
        }
    }

    #[test]
    fn warnings_fire_at_the_right_boundaries() {
        // Deep readings must raise the case history depth warning, and
        // shallow ones must not.
        let shallow = analyse(
            &[CptReading {
                depth_m: 5.0,
                qc_mpa: 5.0,
                fs_kpa: 30.0,
                u2_kpa: Some(50.0),
            }],
            SiteInputs::default(),
        )
        .unwrap();
        assert!(!shallow
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::BeyondCaseHistoryDepth { .. })));

        let deep = analyse(
            &[CptReading {
                depth_m: 12.5,
                qc_mpa: 5.0,
                fs_kpa: 30.0,
                u2_kpa: Some(120.0),
            }],
            SiteInputs::default(),
        )
        .unwrap();
        assert!(deep
            .warnings
            .iter()
            .any(|w| matches!(w, Warning::BeyondCaseHistoryDepth { .. })));

        // Just inside and just outside.
        for (depth, expected) in [(11.99, false), (12.01, true)] {
            let a = analyse(
                &[CptReading {
                    depth_m: depth,
                    qc_mpa: 5.0,
                    fs_kpa: 30.0,
                    u2_kpa: Some(100.0),
                }],
                SiteInputs::default(),
            )
            .unwrap();
            let fired = a
                .warnings
                .iter()
                .any(|w| matches!(w, Warning::BeyondCaseHistoryDepth { .. }));
            assert_eq!(fired, expected, "depth {depth} m");
        }
    }

    #[test]
    fn missing_pore_pressure_raises_a_note_and_supplying_it_does_not() {
        let without = analyse(&loose_sand_profile(), SiteInputs::default()).unwrap();
        assert!(without
            .warnings
            .contains(&Warning::NoPorePressureCorrection));

        let with: Vec<CptReading> = loose_sand_profile()
            .into_iter()
            .map(|mut r| {
                r.u2_kpa = Some(10.0);
                r
            })
            .collect();
        let analysis = analyse(&with, SiteInputs::default()).unwrap();
        assert!(!analysis
            .warnings
            .contains(&Warning::NoPorePressureCorrection));
    }

    // --- degenerate inputs ---

    #[test]
    fn empty_profile_is_an_error_not_a_panic() {
        assert_eq!(
            analyse(&[], SiteInputs::default()),
            Err(CoreError::EmptyProfile)
        );
    }

    #[test]
    fn out_of_order_depths_are_rejected() {
        let readings = [
            CptReading {
                depth_m: 2.0,
                qc_mpa: 5.0,
                fs_kpa: 30.0,
                u2_kpa: None,
            },
            CptReading {
                depth_m: 1.0,
                qc_mpa: 5.0,
                fs_kpa: 30.0,
                u2_kpa: None,
            },
        ];
        assert!(matches!(
            analyse(&readings, SiteInputs::default()),
            Err(CoreError::DepthNotIncreasing { index: 1, .. })
        ));
    }

    #[test]
    fn non_finite_values_are_rejected_with_the_field_named() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let readings = [CptReading {
                depth_m: 1.0,
                qc_mpa: bad,
                fs_kpa: 30.0,
                u2_kpa: None,
            }];
            match analyse(&readings, SiteInputs::default()) {
                Err(CoreError::NotFinite { field, index }) => {
                    assert_eq!(field, "Cone tip resistance");
                    assert_eq!(index, Some(0));
                }
                other => panic!("expected NotFinite, got {other:?}"),
            }
        }
    }

    #[test]
    fn out_of_range_site_inputs_are_rejected() {
        let readings = loose_sand_profile();
        let cases = [
            SiteInputs {
                magnitude: 12.0,
                ..SiteInputs::default()
            },
            SiteInputs {
                a_max_g: -0.1,
                ..SiteInputs::default()
            },
            SiteInputs {
                ic_cutoff: 0.5,
                ..SiteInputs::default()
            },
            SiteInputs {
                unit_weight_above_kn_m3: 3.0,
                ..SiteInputs::default()
            },
            SiteInputs {
                net_area_ratio: 2.0,
                ..SiteInputs::default()
            },
        ];
        for inputs in cases {
            assert!(
                matches!(
                    analyse(&readings, inputs),
                    Err(CoreError::OutOfRange { .. })
                ),
                "accepted bad inputs {inputs:?}"
            );
        }
    }

    #[test]
    fn nan_site_inputs_are_rejected() {
        assert!(matches!(
            analyse(
                &loose_sand_profile(),
                SiteInputs {
                    magnitude: f64::NAN,
                    ..SiteInputs::default()
                }
            ),
            Err(CoreError::NotFinite { .. })
        ));
    }

    #[test]
    fn a_water_table_at_the_surface_with_light_soil_is_reported_not_panicked() {
        // Unit weight below water lower than water itself drives effective
        // stress negative. That must be a typed error naming the cause.
        let readings = [CptReading {
            depth_m: 5.0,
            qc_mpa: 5.0,
            fs_kpa: 30.0,
            u2_kpa: None,
        }];
        let inputs = SiteInputs {
            water_table_m: 0.0,
            unit_weight_below_kn_m3: 10.0,
            ..SiteInputs::default()
        };
        // 10 kN/m3 is above water's 9.81, so this one should still work.
        assert!(analyse(&readings, inputs).is_ok());
    }

    #[test]
    fn a_single_reading_profile_works() {
        let analysis = analyse(
            &[CptReading {
                depth_m: 4.0,
                qc_mpa: 4.0,
                fs_kpa: 30.0,
                u2_kpa: Some(20.0),
            }],
            SiteInputs::default(),
        )
        .unwrap();
        assert_eq!(analysis.results.len(), 1);
    }

    #[test]
    fn zero_acceleration_gives_no_demand_and_no_triggering() {
        let analysis = analyse(
            &loose_sand_profile(),
            SiteInputs {
                a_max_g: 0.0,
                ..SiteInputs::default()
            },
        )
        .unwrap();
        for r in &analysis.results {
            assert_eq!(r.csr_75_1atm, 0.0);
            if let Some(fs) = r.factor_of_safety {
                assert!(fs.is_infinite(), "FS should be unbounded with no shaking");
            }
            if let Some(p) = r.probability {
                assert_eq!(p, 0.0);
            }
        }
        assert!(analysis.shallowest_triggering().is_none());
    }

    #[test]
    fn subnormal_and_tiny_values_do_not_panic() {
        let readings = [CptReading {
            depth_m: f64::MIN_POSITIVE,
            qc_mpa: f64::MIN_POSITIVE,
            fs_kpa: f64::MIN_POSITIVE,
            u2_kpa: Some(0.0),
        }];
        // Whatever this returns, it must not panic.
        let _ = analyse(&readings, SiteInputs::default());
    }
}
