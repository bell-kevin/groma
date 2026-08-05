// SPDX-License-Identifier: AGPL-3.0-only

//! Typed errors.
//!
//! Hand-rolled rather than derived with `thiserror`, because the dependency
//! budget for this crate is zero.
//!
//! Every variant carries enough context for the UI to render a sentence a
//! person can act on. A panic in wasm freezes the page with nothing the user
//! can do, so nothing in this crate panics on bad input: it returns one of
//! these instead.

use core::fmt;

/// Anything that can go wrong turning a CPT sounding into a result.
#[derive(Debug, Clone, PartialEq)]
pub enum CoreError {
    /// The sounding had no readings at all.
    EmptyProfile,

    /// Depths must increase down the sounding.
    DepthNotIncreasing {
        /// Index of the offending reading.
        index: usize,
        /// Depth of the previous reading, metres.
        previous_m: f64,
        /// Depth of this reading, metres.
        found_m: f64,
    },

    /// A field was NaN or infinite.
    NotFinite {
        /// Human-readable field name.
        field: &'static str,
        /// Index of the reading, if the field belongs to one.
        index: Option<usize>,
    },

    /// A field was outside the range the method can accept at all. This is
    /// distinct from a validity warning: these values cannot be computed
    /// with, rather than merely falling outside where the method was
    /// calibrated.
    OutOfRange {
        /// Human-readable field name.
        field: &'static str,
        /// The offending value.
        value: f64,
        /// Inclusive lower bound.
        min: f64,
        /// Inclusive upper bound.
        max: f64,
    },

    /// Effective vertical stress was zero or negative, which makes the
    /// overburden corrections undefined.
    NonPositiveEffectiveStress {
        /// Depth at which it occurred, metres.
        depth_m: f64,
        /// The computed value, kPa.
        value_kpa: f64,
    },

    /// A fixed-point iteration failed to settle.
    DidNotConverge {
        /// Which loop gave up.
        loop_name: &'static str,
        /// Depth at which it occurred, metres.
        depth_m: f64,
        /// Iterations attempted.
        iterations: usize,
        /// Size of the last step taken.
        last_change: f64,
    },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyProfile => write!(
                f,
                "The sounding contains no readings. Add at least one depth with a cone \
                 tip resistance and sleeve friction."
            ),
            Self::DepthNotIncreasing {
                index,
                previous_m,
                found_m,
            } => write!(
                f,
                "Depths must increase down the sounding. Reading {} is at {:.3} m, \
                 which is not deeper than the previous reading at {:.3} m.",
                index + 1,
                found_m,
                previous_m
            ),
            Self::NotFinite { field, index } => match index {
                Some(i) => write!(
                    f,
                    "{} is not a finite number in reading {}. Check that row for a \
                     blank, a text value, or a division by zero in the source file.",
                    field,
                    i + 1
                ),
                None => write!(f, "{field} is not a finite number. Enter a numeric value."),
            },
            Self::OutOfRange {
                field,
                value,
                min,
                max,
            } => write!(
                f,
                "{field} is {value:.4}, which is outside the accepted range \
                 {min:.4} to {max:.4}."
            ),
            Self::NonPositiveEffectiveStress { depth_m, value_kpa } => write!(
                f,
                "Effective vertical stress is {value_kpa:.2} kPa at {depth_m:.3} m, \
                 which cannot be zero or negative. Check the water table depth and \
                 the unit weights: a water table above the ground surface, or a unit \
                 weight below that of water, will produce this."
            ),
            Self::DidNotConverge {
                loop_name,
                depth_m,
                iterations,
                last_change,
            } => write!(
                f,
                "The {loop_name} iteration did not settle at {depth_m:.3} m after \
                 {iterations} passes; the last step was {last_change:.3e}. This \
                 usually means the tip resistance or sleeve friction at that depth is \
                 far outside the range the correlations were built for."
            ),
        }
    }
}

/// Not implementing `std::error::Error`: this crate is deliberately
/// `core`-only in spirit and the trait buys nothing here, since the UI
/// renders [`CoreError`] via [`fmt::Display`].
impl CoreError {
    /// A short machine-stable tag, for CSV/JSON export where the prose
    /// message would be unwieldy.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::EmptyProfile => "empty_profile",
            Self::DepthNotIncreasing { .. } => "depth_not_increasing",
            Self::NotFinite { .. } => "not_finite",
            Self::OutOfRange { .. } => "out_of_range",
            Self::NonPositiveEffectiveStress { .. } => "non_positive_effective_stress",
            Self::DidNotConverge { .. } => "did_not_converge",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_variant_renders_a_sentence() {
        let cases = [
            CoreError::EmptyProfile,
            CoreError::DepthNotIncreasing {
                index: 3,
                previous_m: 2.0,
                found_m: 1.5,
            },
            CoreError::NotFinite {
                field: "Cone tip resistance",
                index: Some(7),
            },
            CoreError::NotFinite {
                field: "Peak ground acceleration",
                index: None,
            },
            CoreError::OutOfRange {
                field: "Earthquake magnitude",
                value: 12.0,
                min: 4.0,
                max: 9.5,
            },
            CoreError::NonPositiveEffectiveStress {
                depth_m: 1.0,
                value_kpa: -3.0,
            },
            CoreError::DidNotConverge {
                loop_name: "equivalent clean sand",
                depth_m: 4.25,
                iterations: 100,
                last_change: 1e-3,
            },
        ];
        for case in cases {
            let rendered = case.to_string();
            assert!(rendered.len() > 30, "message too terse: {rendered}");
            assert!(
                rendered.ends_with('.'),
                "message is not a sentence: {rendered}"
            );
            assert!(!case.tag().is_empty());
        }
    }

    #[test]
    fn indices_are_reported_one_based_for_humans() {
        let e = CoreError::DepthNotIncreasing {
            index: 3,
            previous_m: 2.0,
            found_m: 1.5,
        };
        assert!(e.to_string().contains("Reading 4"));
    }
}
