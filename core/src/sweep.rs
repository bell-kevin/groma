// SPDX-License-Identifier: AGPL-3.0-only

//! Deterministic parametric sweep.
//!
//! Every cell is a complete, traceable, reproducible run of the same
//! deterministic procedure. Nothing is sampled and no distribution is
//! invented: the practitioner can point at any cell and say "that is the
//! answer if the water table is at 2.4 m and the peak ground acceleration is
//! 0.35 g", and defend it, which is not true of a Monte Carlo percentile
//! built on input distributions nobody published.
//!
//! This is also where the compute actually is. A 40 by 40 grid over a
//! twenty-metre sounding at 0.5 m spacing is 1600 full analyses, each with
//! two nested fixed-point solves per depth.

use crate::analysis::{analyse, CptReading, SiteInputs};
use crate::error::CoreError;

/// Which input a sweep axis varies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parameter {
    /// Depth to the water table, metres.
    WaterTable,
    /// Peak ground acceleration, fraction of g.
    PeakAcceleration,
    /// Moment magnitude.
    Magnitude,
    /// `I_c` cut-off for the clay-like screen.
    IcCutoff,
    /// `C_FC` fines calibration parameter.
    CFc,
}

impl Parameter {
    /// Label for an axis title.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::WaterTable => "Water table depth",
            Self::PeakAcceleration => "Peak ground acceleration",
            Self::Magnitude => "Moment magnitude",
            Self::IcCutoff => "I_c cut-off",
            Self::CFc => "C_FC",
        }
    }

    /// Unit for an axis title, empty where dimensionless.
    #[must_use]
    pub fn unit(self) -> &'static str {
        match self {
            Self::WaterTable => "m",
            Self::PeakAcceleration => "g",
            Self::Magnitude | Self::IcCutoff | Self::CFc => "",
        }
    }

    /// Apply a value of this parameter to a set of inputs.
    #[must_use]
    pub fn apply(self, inputs: SiteInputs, value: f64) -> SiteInputs {
        let mut out = inputs;
        match self {
            Self::WaterTable => out.water_table_m = value,
            Self::PeakAcceleration => out.a_max_g = value,
            Self::Magnitude => out.magnitude = value,
            Self::IcCutoff => out.ic_cutoff = value,
            Self::CFc => out.c_fc = value,
        }
        out
    }

    /// Read the current value of this parameter.
    #[must_use]
    pub fn read(self, inputs: &SiteInputs) -> f64 {
        match self {
            Self::WaterTable => inputs.water_table_m,
            Self::PeakAcceleration => inputs.a_max_g,
            Self::Magnitude => inputs.magnitude,
            Self::IcCutoff => inputs.ic_cutoff,
            Self::CFc => inputs.c_fc,
        }
    }
}

/// A swept range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    /// Which input this axis varies.
    pub parameter: Parameter,
    /// Lower end of the range.
    pub min: f64,
    /// Upper end of the range.
    pub max: f64,
    /// Number of samples, inclusive of both ends. Must be at least 2.
    pub steps: usize,
}

impl Axis {
    /// The value at a given step.
    #[must_use]
    pub fn value_at(&self, index: usize) -> f64 {
        if self.steps <= 1 {
            return self.min;
        }
        let t = (index as f64) / ((self.steps - 1) as f64);
        self.min + t * (self.max - self.min)
    }
}

/// The outcome at one grid cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Lowest factor of safety anywhere in the profile, if any depth was
    /// assessed at all.
    pub governing_fs: Option<f64>,
    /// Depth at which the governing factor of safety occurs, metres.
    pub governing_depth_m: Option<f64>,
    /// Reconsolidation settlement, millimetres.
    pub settlement_mm: f64,
    /// Liquefaction severity number.
    pub lsn: f64,
    /// Liquefaction potential index.
    pub lpi: f64,
}

/// A completed sweep, row-major with the `y` axis outermost.
#[derive(Debug, Clone, PartialEq)]
pub struct Sweep {
    /// Horizontal axis.
    pub x: Axis,
    /// Vertical axis.
    pub y: Axis,
    /// `y.steps * x.steps` cells, `y` outermost.
    pub cells: Vec<Cell>,
}

impl Sweep {
    /// Fetch a cell, or `None` if the indices are out of range.
    #[must_use]
    pub fn cell(&self, x_index: usize, y_index: usize) -> Option<&Cell> {
        if x_index >= self.x.steps || y_index >= self.y.steps {
            return None;
        }
        self.cells.get(y_index * self.x.steps + x_index)
    }

    /// Number of cells whose governing factor of safety is at or below one.
    #[must_use]
    pub fn triggering_count(&self) -> usize {
        self.cells
            .iter()
            .filter(|c| c.governing_fs.is_some_and(|fs| fs <= 1.0))
            .count()
    }

    /// Range of settlement across the sweep, for scaling a colour ramp.
    #[must_use]
    pub fn settlement_range(&self) -> (f64, f64) {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for cell in &self.cells {
            if cell.settlement_mm.is_finite() {
                lo = lo.min(cell.settlement_mm);
                hi = hi.max(cell.settlement_mm);
            }
        }
        if lo.is_finite() && hi.is_finite() {
            (lo, hi)
        } else {
            (0.0, 0.0)
        }
    }
}

/// Largest grid this will compute, as a guard against an accidental
/// hundred-million-cell request from a URL parameter.
pub const MAX_CELLS: usize = 10_000;

/// Run the sweep.
///
/// # Errors
///
/// Returns [`CoreError::OutOfRange`] if either axis has fewer than two steps
/// or the grid exceeds [`MAX_CELLS`], and propagates any [`CoreError`] from
/// the underlying analysis. Cells whose parameter combination is invalid
/// (for example a water table below the whole sounding) are recorded as
/// having no governing factor of safety rather than failing the sweep.
pub fn sweep(
    readings: &[CptReading],
    base: SiteInputs,
    x: Axis,
    y: Axis,
) -> Result<Sweep, CoreError> {
    if x.steps < 2 {
        return Err(CoreError::OutOfRange {
            field: "Sweep steps on the horizontal axis",
            value: x.steps as f64,
            min: 2.0,
            max: MAX_CELLS as f64,
        });
    }
    if y.steps < 2 {
        return Err(CoreError::OutOfRange {
            field: "Sweep steps on the vertical axis",
            value: y.steps as f64,
            min: 2.0,
            max: MAX_CELLS as f64,
        });
    }
    let total = x.steps.saturating_mul(y.steps);
    if total > MAX_CELLS {
        return Err(CoreError::OutOfRange {
            field: "Total sweep cells",
            value: total as f64,
            min: 4.0,
            max: MAX_CELLS as f64,
        });
    }

    let mut cells = Vec::with_capacity(total);

    for y_index in 0..y.steps {
        let with_y = y.parameter.apply(base, y.value_at(y_index));
        for x_index in 0..x.steps {
            let inputs = x.parameter.apply(with_y, x.value_at(x_index));

            // A cell whose parameters are individually valid but jointly
            // produce no assessable depth is a legitimate result, not an
            // error. Only a genuinely malformed profile stops the sweep, and
            // that would have failed at the first cell.
            match analyse(readings, inputs) {
                Ok(analysis) => {
                    let critical = analysis.critical();
                    cells.push(Cell {
                        governing_fs: critical.and_then(|r| r.factor_of_safety),
                        governing_depth_m: critical.map(|r| r.depth_m),
                        settlement_mm: analysis.totals.settlement_mm,
                        lsn: analysis.totals.lsn,
                        lpi: analysis.totals.lpi,
                    });
                }
                Err(error) => {
                    // Input-range failures are the sweep's own fault for
                    // asking; a structural failure of the profile is not.
                    match error {
                        CoreError::OutOfRange { .. }
                        | CoreError::NonPositiveEffectiveStress { .. } => cells.push(Cell {
                            governing_fs: None,
                            governing_depth_m: None,
                            settlement_mm: f64::NAN,
                            lsn: f64::NAN,
                            lpi: f64::NAN,
                        }),
                        other => return Err(other),
                    }
                }
            }
        }
    }

    Ok(Sweep { x, y, cells })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Vec<CptReading> {
        (1..=24)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.5,
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: None,
            })
            .collect()
    }

    fn axis(parameter: Parameter, min: f64, max: f64, steps: usize) -> Axis {
        Axis {
            parameter,
            min,
            max,
            steps,
        }
    }

    #[test]
    fn axis_endpoints_are_exact() {
        let a = axis(Parameter::PeakAcceleration, 0.1, 0.5, 5);
        assert_eq!(a.value_at(0), 0.1);
        assert_eq!(a.value_at(4), 0.5);
        assert!((a.value_at(2) - 0.3).abs() < 1e-12);
    }

    #[test]
    fn a_sweep_has_the_shape_it_was_asked_for() {
        let result = sweep(
            &profile(),
            SiteInputs::default(),
            axis(Parameter::PeakAcceleration, 0.05, 0.5, 8),
            axis(Parameter::WaterTable, 0.5, 5.0, 6),
        )
        .unwrap();
        assert_eq!(result.cells.len(), 48);
        assert!(result.cell(7, 5).is_some());
        assert!(result.cell(8, 5).is_none());
        assert!(result.cell(7, 6).is_none());
    }

    /// The whole point of the sweep is that it reproduces the base case
    /// exactly at the corresponding grid point, so a reviewer can tie the
    /// contour back to the single deterministic run.
    #[test]
    fn a_cell_reproduces_the_standalone_analysis_at_the_same_inputs() {
        let base = SiteInputs::default();
        let x = axis(Parameter::PeakAcceleration, 0.1, 0.5, 5);
        let y = axis(Parameter::WaterTable, 1.0, 3.0, 3);
        let result = sweep(&profile(), base, x, y).unwrap();

        // Cell (2, 1) is a_max = 0.3, water table = 2.0. Take the values
        // from the axes rather than retyping them: `0.1 + 0.5 * 0.4` is not
        // bit-identical to the literal `0.3`, and the invariant under test is
        // that the sweep runs the same code on the same inputs, not that
        // floating-point arithmetic is associative.
        let cell = result.cell(2, 1).unwrap();
        let standalone = analyse(
            &profile(),
            SiteInputs {
                a_max_g: x.value_at(2),
                water_table_m: y.value_at(1),
                ..base
            },
        )
        .unwrap();
        assert!((x.value_at(2) - 0.3).abs() < 1e-12);
        assert!((y.value_at(1) - 2.0).abs() < 1e-12);

        assert_eq!(
            cell.governing_fs,
            standalone.critical().and_then(|r| r.factor_of_safety)
        );
        assert!((cell.settlement_mm - standalone.totals.settlement_mm).abs() < 1e-12);
        assert!((cell.lsn - standalone.totals.lsn).abs() < 1e-12);
    }

    #[test]
    fn the_factor_of_safety_falls_monotonically_across_the_acceleration_axis() {
        let result = sweep(
            &profile(),
            SiteInputs::default(),
            axis(Parameter::PeakAcceleration, 0.05, 0.6, 12),
            axis(Parameter::WaterTable, 2.0, 2.0, 2),
        )
        .unwrap();

        for y_index in 0..result.y.steps {
            let mut previous = f64::INFINITY;
            for x_index in 0..result.x.steps {
                let cell = result.cell(x_index, y_index).unwrap();
                if let Some(fs) = cell.governing_fs {
                    assert!(
                        fs <= previous + 1e-9,
                        "FS rose with acceleration at column {x_index}"
                    );
                    previous = fs;
                }
            }
        }
    }

    #[test]
    fn a_deeper_water_table_reduces_settlement() {
        let result = sweep(
            &profile(),
            SiteInputs::default(),
            axis(Parameter::WaterTable, 0.5, 8.0, 10),
            axis(Parameter::PeakAcceleration, 0.3, 0.3, 2),
        )
        .unwrap();

        let shallow = result.cell(0, 0).unwrap().settlement_mm;
        let deep = result.cell(9, 0).unwrap().settlement_mm;
        assert!(
            deep < shallow,
            "settlement did not fall with a deeper water table: {shallow} then {deep}"
        );
    }

    #[test]
    fn a_degenerate_axis_is_rejected_with_a_typed_error() {
        for (x_steps, y_steps) in [(1, 5), (5, 1), (0, 5)] {
            assert!(matches!(
                sweep(
                    &profile(),
                    SiteInputs::default(),
                    axis(Parameter::PeakAcceleration, 0.1, 0.5, x_steps),
                    axis(Parameter::WaterTable, 1.0, 3.0, y_steps),
                ),
                Err(CoreError::OutOfRange { .. })
            ));
        }
    }

    #[test]
    fn an_oversized_grid_is_refused_rather_than_attempted() {
        assert!(matches!(
            sweep(
                &profile(),
                SiteInputs::default(),
                axis(Parameter::PeakAcceleration, 0.1, 0.5, 500),
                axis(Parameter::WaterTable, 1.0, 3.0, 500),
            ),
            Err(CoreError::OutOfRange { .. })
        ));
    }

    /// A cell that asks for an impossible combination records "no result"
    /// rather than aborting the whole sweep.
    #[test]
    fn invalid_cells_are_recorded_not_fatal() {
        let result = sweep(
            &profile(),
            SiteInputs::default(),
            // Magnitude range that runs outside the accepted 4.0 to 9.5.
            axis(Parameter::Magnitude, 3.0, 9.0, 7),
            axis(Parameter::PeakAcceleration, 0.2, 0.4, 3),
        )
        .unwrap();
        assert_eq!(result.cells.len(), 21);
        assert!(
            result.cells.iter().any(|c| c.governing_fs.is_none()),
            "expected some cells to be unassessable"
        );
        assert!(
            result.cells.iter().any(|c| c.governing_fs.is_some()),
            "expected some cells to succeed"
        );
    }

    #[test]
    fn parameters_round_trip_through_apply_and_read() {
        let base = SiteInputs::default();
        for parameter in [
            Parameter::WaterTable,
            Parameter::PeakAcceleration,
            Parameter::Magnitude,
            Parameter::IcCutoff,
            Parameter::CFc,
        ] {
            let updated = parameter.apply(base, 0.42);
            assert!((parameter.read(&updated) - 0.42).abs() < 1e-15);
            assert!(!parameter.label().is_empty());
        }
    }

    #[test]
    fn settlement_range_handles_an_all_invalid_sweep() {
        let empty = Sweep {
            x: axis(Parameter::WaterTable, 0.0, 1.0, 2),
            y: axis(Parameter::PeakAcceleration, 0.0, 1.0, 2),
            cells: vec![
                Cell {
                    governing_fs: None,
                    governing_depth_m: None,
                    settlement_mm: f64::NAN,
                    lsn: f64::NAN,
                    lpi: f64::NAN,
                };
                4
            ],
        };
        assert_eq!(empty.settlement_range(), (0.0, 0.0));
        assert_eq!(empty.triggering_count(), 0);
    }
}
