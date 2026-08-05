// SPDX-License-Identifier: AGPL-3.0-only

//! Validity-range warnings, owned by the engine.
//!
//! A practitioner will push a method past where it holds; the tool should say
//! so. These are decided here, not in the UI, so the boundaries are testable
//! without a browser and so there is exactly one place they can be wrong.
//!
//! Each variant cites the source of its boundary. A warning is not an error:
//! the number is still produced, it just comes with a caveat that belongs in
//! the report alongside it.

use core::fmt;

/// How much notice a warning deserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Worth knowing, does not undermine the result.
    Note,
    /// The result is outside where the method was calibrated.
    Caution,
}

/// A condition that puts the result outside where the method was established.
#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    /// `q_c1Ncs` fell outside 21-254, where B&I 2014 Section 2.3 states the
    /// `C_N` and `K_sigma` expressions apply. Values are clamped to the bound.
    Qc1NcsOutsideCorrelationRange {
        /// Depth, metres.
        depth_m: f64,
        /// The unclamped value.
        value: f64,
    },

    /// Depth exceeds roughly 10-12 m, beyond which B&I 2014 Section 2.2
    /// states the case history database gives out and `r_d` uncertainty
    /// becomes large, and recommends site response analysis instead.
    BeyondCaseHistoryDepth {
        /// Depth, metres.
        depth_m: f64,
    },

    /// Fines content above about 35%, where B&I 2014 Section 2.6 notes the
    /// equivalent clean sand adjustment begins to plateau because the soil
    /// matrix has become fines-dominated.
    HighFinesContent {
        /// Depth, metres.
        depth_m: f64,
        /// Estimated fines content, percent.
        fines_content_pct: f64,
    },

    /// `C_N` hit its cap of 1.7. B&I 2014 Section 2.3 imposes this because
    /// the expressions were not derived or validated at very low effective
    /// stress.
    CnAtCap {
        /// Depth, metres.
        depth_m: f64,
        /// Effective vertical stress, kPa.
        sigma_v_eff_kpa: f64,
    },

    /// `K_sigma` hit its cap of 1.1 (B&I 2014 Eq. 2.16a).
    KSigmaAtCap {
        /// Depth, metres.
        depth_m: f64,
    },

    /// `I_c` exceeded the cut-off, so the layer was screened out as
    /// clay-like. B&I 2014 Section 3 is explicit that this cut-off rests on
    /// engineering judgement and site-specific data, not on the correlation.
    ScreenedOutAsClayLike {
        /// Depth, metres.
        depth_m: f64,
        /// The computed soil behaviour type index.
        ic: f64,
        /// The cut-off in force.
        cutoff: f64,
    },

    /// Fines content was estimated from `I_c` rather than measured. B&I 2014
    /// Section 2.6 strongly encourages site-specific calibration because the
    /// general `I_c`-to-`FC` relationship carries large scatter.
    FinesContentEstimatedFromIc {
        /// The `C_FC` fitting parameter in force.
        c_fc: f64,
    },

    /// The depth lies above the water table, so the soil is unsaturated and
    /// outside the scope of the method entirely: the triggering correlations
    /// describe saturated cohesionless soils. Excluded from assessment.
    AboveWaterTable {
        /// Depth, metres.
        depth_m: f64,
        /// Water table depth, metres.
        water_table_m: f64,
    },

    /// Tip resistance was not corrected for pore pressure acting on the cone
    /// shoulder, because `u2` was not supplied.
    NoPorePressureCorrection,

    /// Magnitude outside the range spanned by the case history database.
    MagnitudeOutsideDatabase {
        /// The magnitude supplied.
        magnitude: f64,
    },
}

impl Warning {
    /// How much notice this deserves.
    #[must_use]
    pub fn severity(&self) -> Severity {
        match self {
            Self::FinesContentEstimatedFromIc { .. } | Self::NoPorePressureCorrection => {
                Severity::Note
            }
            _ => Severity::Caution,
        }
    }

    /// A short machine-stable tag for export.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Qc1NcsOutsideCorrelationRange { .. } => "qc1ncs_outside_range",
            Self::BeyondCaseHistoryDepth { .. } => "beyond_case_history_depth",
            Self::HighFinesContent { .. } => "high_fines_content",
            Self::CnAtCap { .. } => "cn_at_cap",
            Self::KSigmaAtCap { .. } => "ksigma_at_cap",
            Self::ScreenedOutAsClayLike { .. } => "screened_out_clay_like",
            Self::AboveWaterTable { .. } => "above_water_table",
            Self::FinesContentEstimatedFromIc { .. } => "fc_estimated_from_ic",
            Self::NoPorePressureCorrection => "no_pore_pressure_correction",
            Self::MagnitudeOutsideDatabase { .. } => "magnitude_outside_database",
        }
    }

    /// Where the boundary comes from, for the report footnote.
    #[must_use]
    pub fn citation(&self) -> &'static str {
        match self {
            Self::Qc1NcsOutsideCorrelationRange { .. } => "B&I 2014, Section 2.3",
            Self::BeyondCaseHistoryDepth { .. } => "B&I 2014, Section 2.2",
            Self::HighFinesContent { .. } => "B&I 2014, Section 2.6",
            Self::CnAtCap { .. } => "B&I 2014, Eq. 2.15a",
            Self::KSigmaAtCap { .. } => "B&I 2014, Eq. 2.16a",
            Self::ScreenedOutAsClayLike { .. } => "B&I 2014, Section 3.5",
            Self::AboveWaterTable { .. } => "B&I 2014, Section 1 (saturated soils)",
            Self::FinesContentEstimatedFromIc { .. } => "B&I 2014, Section 2.6 / Eq. 2.29",
            Self::NoPorePressureCorrection => "Robertson (2009)",
            Self::MagnitudeOutsideDatabase { .. } => "B&I 2014, Section 3",
        }
    }
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Qc1NcsOutsideCorrelationRange { depth_m, value } => write!(
                f,
                "At {depth_m:.2} m the equivalent clean sand tip resistance is \
                 {value:.1}, outside the range 21 to 254 over which the overburden \
                 corrections were established. The value has been clamped to the \
                 nearer bound."
            ),
            Self::BeyondCaseHistoryDepth { depth_m } => write!(
                f,
                "Results below about 12 m, here {depth_m:.2} m, extrapolate past the \
                 case history database. The report notes uncertainty in the stress \
                 reduction coefficient becomes large at these depths and recommends a \
                 site response analysis instead."
            ),
            Self::HighFinesContent {
                depth_m,
                fines_content_pct,
            } => write!(
                f,
                "Estimated fines content is {fines_content_pct:.0}% at {depth_m:.2} m. \
                 Above about 35% the soil matrix is fines-dominated and the equivalent \
                 clean sand adjustment flattens, so the result is less well constrained."
            ),
            Self::CnAtCap {
                depth_m,
                sigma_v_eff_kpa,
            } => write!(
                f,
                "The overburden correction is at its cap of 1.7 at {depth_m:.2} m, \
                 where effective stress is {sigma_v_eff_kpa:.1} kPa. The cap exists \
                 because the expression was not validated at very low effective stress."
            ),
            Self::KSigmaAtCap { depth_m } => write!(
                f,
                "The overburden correction factor K-sigma is at its cap of 1.1 at \
                 {depth_m:.2} m."
            ),
            Self::ScreenedOutAsClayLike {
                depth_m,
                ic,
                cutoff,
            } => write!(
                f,
                "At {depth_m:.2} m the soil behaviour type index is {ic:.2}, above the \
                 cut-off of {cutoff:.2}, so this layer is treated as clay-like and \
                 screened out of the triggering assessment. This cut-off is an \
                 engineering judgement, not a property of the correlation; confirm it \
                 against site-specific sampling."
            ),
            Self::FinesContentEstimatedFromIc { c_fc } => write!(
                f,
                "Fines content is estimated from the soil behaviour type index with \
                 C_FC = {c_fc:.2}, not measured. This relationship carries large \
                 scatter and site-specific calibration against laboratory gradings is \
                 strongly encouraged."
            ),
            Self::AboveWaterTable {
                depth_m,
                water_table_m,
            } => write!(
                f,
                "At {depth_m:.2} m the soil is above the water table at \
                 {water_table_m:.2} m and therefore unsaturated. The triggering \
                 correlations describe saturated cohesionless soils, so this depth is \
                 excluded from the assessment rather than assigned a factor of safety."
            ),
            Self::NoPorePressureCorrection => write!(
                f,
                "Tip resistance has not been corrected for pore pressure on the cone \
                 shoulder because u2 was not supplied. In soft fine-grained soils this \
                 correction is significant."
            ),
            Self::MagnitudeOutsideDatabase { magnitude } => write!(
                f,
                "Moment magnitude {magnitude:.2} sits outside the range well \
                 represented in the case history database, so the magnitude scaling \
                 factor is an extrapolation."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_variant() -> Vec<Warning> {
        vec![
            Warning::Qc1NcsOutsideCorrelationRange {
                depth_m: 3.0,
                value: 300.0,
            },
            Warning::BeyondCaseHistoryDepth { depth_m: 15.0 },
            Warning::HighFinesContent {
                depth_m: 4.0,
                fines_content_pct: 55.0,
            },
            Warning::CnAtCap {
                depth_m: 1.0,
                sigma_v_eff_kpa: 18.0,
            },
            Warning::KSigmaAtCap { depth_m: 1.0 },
            Warning::ScreenedOutAsClayLike {
                depth_m: 6.0,
                ic: 2.9,
                cutoff: 2.6,
            },
            Warning::FinesContentEstimatedFromIc { c_fc: 0.0 },
            Warning::NoPorePressureCorrection,
            Warning::MagnitudeOutsideDatabase { magnitude: 9.2 },
        ]
    }

    #[test]
    fn every_variant_renders_a_sentence_and_cites_a_source() {
        for w in every_variant() {
            let rendered = w.to_string();
            assert!(rendered.len() > 40, "message too terse: {rendered}");
            assert!(
                rendered.ends_with('.'),
                "message is not a sentence: {rendered}"
            );
            assert!(!w.tag().is_empty());
            assert!(
                w.citation().contains("2014") || w.citation().contains("2009"),
                "warning {} cites nothing checkable",
                w.tag()
            );
        }
    }

    #[test]
    fn tags_are_unique() {
        let all = every_variant();
        let mut tags: Vec<&str> = all.iter().map(Warning::tag).collect();
        tags.sort_unstable();
        let before = tags.len();
        tags.dedup();
        assert_eq!(before, tags.len(), "duplicate warning tags");
    }

    #[test]
    fn advisory_warnings_are_notes_and_range_breaches_are_cautions() {
        assert_eq!(Warning::NoPorePressureCorrection.severity(), Severity::Note);
        assert_eq!(
            Warning::FinesContentEstimatedFromIc { c_fc: 0.0 }.severity(),
            Severity::Note
        );
        assert_eq!(
            Warning::BeyondCaseHistoryDepth { depth_m: 20.0 }.severity(),
            Severity::Caution
        );
        assert!(Severity::Caution > Severity::Note);
    }
}
