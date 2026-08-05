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

use crate::analysis::{
    analyse, resistance_at_depth, stresses_at_depth, validate_inputs, validate_profile, CptReading,
    DepthResistance, SiteInputs,
};
use crate::error::CoreError;
use crate::settlement;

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

/// A cell whose parameter combination admits no assessable depth.
const UNASSESSABLE: Cell = Cell {
    governing_fs: None,
    governing_depth_m: None,
    settlement_mm: f64::NAN,
    lsn: f64::NAN,
    lpi: f64::NAN,
};

/// Whether varying this parameter leaves the resistance side of the analysis
/// untouched.
///
/// `a_max` appears only in the cyclic stress ratio, and the `I_c` cut-off
/// only decides whether a depth is screened out. Neither touches the coupled
/// `I_c` solve, the equivalent clean sand fixed point, `CRR`, `MSF`,
/// `K_sigma` or the Zhang strain curves — which is all of the cost.
///
/// Matched exhaustively rather than by pattern, so that adding a parameter is
/// a decision rather than an omission.
fn is_demand_only(parameter: Parameter) -> bool {
    match parameter {
        Parameter::PeakAcceleration | Parameter::IcCutoff => true,
        Parameter::WaterTable | Parameter::Magnitude | Parameter::CFc => false,
    }
}

/// The resistance side at every depth, for one set of inputs.
///
/// Reuses the caller's buffer: a sweep runs this once per row and would
/// otherwise allocate a profile's worth of results per row.
///
/// `None` marks a depth above the water table. Such a depth is unsaturated,
/// which puts it outside the triggering correlations no matter what else is
/// true of it: it can never carry a factor of safety and never contributes
/// strain, so the resistance side is not computed for it at all. The
/// effective stress is still checked, because a water table that leaves none
/// is a property of the row rather than of the depth's admissibility.
fn precompute_row(
    readings: &[CptReading],
    inputs: &SiteInputs,
    row: &mut Vec<Option<DepthResistance>>,
) -> Result<(), CoreError> {
    row.clear();
    for reading in readings {
        let stresses = stresses_at_depth(reading.depth_m, inputs)?;
        if stresses.above_water_table {
            row.push(None);
        } else {
            row.push(Some(resistance_at_depth(reading, inputs)?));
        }
    }
    Ok(())
}

/// One grid cell from a precomputed row.
///
/// This must agree bit for bit with [`crate::analysis::Analysis::critical`]
/// and [`crate::settlement::integrate`] run over the same inputs, which is
/// what `a_cell_reproduces_the_standalone_analysis_at_the_same_inputs`
/// checks. The accumulators are therefore stepped in the same order over the
/// same depths, and the governing depth is taken on a strict improvement so
/// that ties resolve to the shallowest, as `min_by` does.
fn cell_from_row(
    row: &[Option<DepthResistance>],
    thicknesses: &[f64],
    a_max_g: f64,
    ic_cutoff: f64,
) -> Cell {
    let mut governing_fs = f64::INFINITY;
    let mut governing_depth_m = 0.0_f64;
    let mut found = false;
    let mut settlement_m = 0.0_f64;
    let mut lpi = 0.0_f64;
    let mut lsn = 0.0_f64;

    for (entry, thickness) in row.iter().zip(thicknesses.iter().copied()) {
        // A depth above the water table contributes nothing to any of the
        // three accumulators — not a small amount, exactly zero — so it is
        // skipped rather than added.
        let Some(resistance) = entry else {
            continue;
        };
        let demand = resistance.apply_demand(a_max_g, ic_cutoff);
        let depth_m = resistance.depth_m;

        if let Some(fs) = demand.factor_of_safety {
            if fs.is_finite() && fs < governing_fs {
                governing_fs = fs;
                governing_depth_m = depth_m;
                found = true;
            }
            if fs < 1.0 && depth_m <= settlement::LPI_DEPTH_M {
                lpi += (1.0 - fs) * settlement::lpi_weight(depth_m) * thickness;
            }
        }

        let strain_fraction = demand.volumetric_strain_pct / 100.0;
        settlement_m += strain_fraction * thickness;
        // The LSN integrand is singular at the surface; guarded as in
        // `settlement::integrate`.
        if depth_m > 0.0 {
            lsn += 1000.0 * strain_fraction / depth_m * thickness;
        }
    }

    Cell {
        governing_fs: found.then_some(governing_fs),
        governing_depth_m: found.then_some(governing_depth_m),
        settlement_mm: settlement_m * 1000.0,
        lsn,
        lpi,
    }
}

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

    if is_demand_only(x.parameter) {
        sweep_by_row(readings, base, x, y, &mut cells)?;
    } else {
        sweep_cell_by_cell(readings, base, x, y, &mut cells)?;
    }

    Ok(Sweep { x, y, cells })
}

/// The fast path: the horizontal axis leaves the resistance side alone, so
/// each row is solved once and every cell in it is a table lookup.
///
/// This is the case the application actually runs — acceleration against
/// water table — and on its 40 by 40 grid it does 1/40th of the work the
/// general path would.
fn sweep_by_row(
    readings: &[CptReading],
    base: SiteInputs,
    x: Axis,
    y: Axis,
    cells: &mut Vec<Cell>,
) -> Result<(), CoreError> {
    // Neither of these depends on a cell's parameters, so they are done once.
    // The general path pays for both per cell.
    validate_profile(readings)?;
    let depths: Vec<f64> = readings.iter().map(|r| r.depth_m).collect();
    let thicknesses = settlement::thicknesses(&depths);

    let mut row: Vec<Option<DepthResistance>> = Vec::with_capacity(readings.len());

    for y_index in 0..y.steps {
        let row_inputs = y.parameter.apply(base, y.value_at(y_index));

        // Solving the row is only worth doing, and only *permitted*, if some
        // cell in it has admissible inputs. A row where every cell is out of
        // range must not reach the analysis at all, because the general path
        // would have rejected those cells before ever touching the profile.
        let any_admissible = (0..x.steps).any(|x_index| {
            validate_inputs(&x.parameter.apply(row_inputs, x.value_at(x_index))).is_ok()
        });

        let solved = if any_admissible {
            match precompute_row(readings, &row_inputs, &mut row) {
                Ok(()) => true,
                // Input-range failures are the sweep's own fault for asking;
                // a structural failure of the profile is not.
                Err(
                    CoreError::OutOfRange { .. } | CoreError::NonPositiveEffectiveStress { .. },
                ) => false,
                Err(other) => return Err(other),
            }
        } else {
            false
        };

        for x_index in 0..x.steps {
            let inputs = x.parameter.apply(row_inputs, x.value_at(x_index));
            if !solved || validate_inputs(&inputs).is_err() {
                cells.push(UNASSESSABLE);
                continue;
            }
            cells.push(cell_from_row(
                &row,
                &thicknesses,
                inputs.a_max_g,
                inputs.ic_cutoff,
            ));
        }
    }
    Ok(())
}

/// The general path: a full analysis per cell, for axes that move the
/// resistance side.
fn sweep_cell_by_cell(
    readings: &[CptReading],
    base: SiteInputs,
    x: Axis,
    y: Axis,
    cells: &mut Vec<Cell>,
) -> Result<(), CoreError> {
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
                        | CoreError::NonPositiveEffectiveStress { .. } => {
                            cells.push(UNASSESSABLE);
                        }
                        other => return Err(other),
                    }
                }
            }
        }
    }
    Ok(())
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

    /// What one cell must be, derived the long way round.
    fn reference_cell(readings: &[CptReading], inputs: SiteInputs) -> Cell {
        match analyse(readings, inputs) {
            Ok(analysis) => {
                let critical = analysis.critical();
                Cell {
                    governing_fs: critical.and_then(|r| r.factor_of_safety),
                    governing_depth_m: critical.map(|r| r.depth_m),
                    settlement_mm: analysis.totals.settlement_mm,
                    lsn: analysis.totals.lsn,
                    lpi: analysis.totals.lpi,
                }
            }
            Err(CoreError::OutOfRange { .. } | CoreError::NonPositiveEffectiveStress { .. }) => {
                UNASSESSABLE
            }
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }

    /// Bitwise, so that NaN compares equal to NaN and a one-ulp drift fails.
    fn same_bits(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits()
    }

    fn assert_same_cell(fast: &Cell, reference: &Cell, context: &str) {
        assert_eq!(
            fast.governing_fs.is_some(),
            reference.governing_fs.is_some(),
            "{context}: disagreed on whether any depth is assessable"
        );
        if let (Some(a), Some(b)) = (fast.governing_fs, reference.governing_fs) {
            assert!(same_bits(a, b), "{context}: governing FS {a} vs {b}");
        }
        assert_eq!(
            fast.governing_depth_m, reference.governing_depth_m,
            "{context}: governing depth"
        );
        assert!(
            same_bits(fast.settlement_mm, reference.settlement_mm),
            "{context}: settlement {} vs {}",
            fast.settlement_mm,
            reference.settlement_mm
        );
        assert!(
            same_bits(fast.lsn, reference.lsn),
            "{context}: LSN {} vs {}",
            fast.lsn,
            reference.lsn
        );
        assert!(
            same_bits(fast.lpi, reference.lpi),
            "{context}: LPI {} vs {}",
            fast.lpi,
            reference.lpi
        );
    }

    /// The row-precompute path must reproduce a per-cell `analyse` exactly,
    /// on every cell, to the last bit.
    ///
    /// This is the entire safety net for the optimisation. The row path
    /// hoists the resistance side out of the acceleration loop on the
    /// argument that nothing in it depends on `a_max`; if that argument is
    /// ever wrong — or a future edit makes it wrong — the sweep would quietly
    /// report numbers the standalone analysis does not, which is exactly the
    /// failure this tool cannot afford. A tolerance would hide it, so there
    /// is none.
    ///
    /// The ranges deliberately run off the ends of what the method accepts,
    /// so that out-of-range cells, all-above-water-table profiles and
    /// zero-acceleration cells are all compared too.
    #[test]
    fn the_row_path_reproduces_a_per_cell_analysis_bit_for_bit() {
        let readings = profile();
        let base = SiteInputs::default();

        let cases = [
            // The grid the application actually runs.
            (
                axis(Parameter::PeakAcceleration, 0.05, 0.6, 12),
                axis(Parameter::WaterTable, 0.0, 8.0, 12),
            ),
            // Acceleration running past the 3.0 g ceiling, and down to zero.
            (
                axis(Parameter::PeakAcceleration, 0.0, 3.5, 9),
                axis(Parameter::WaterTable, 0.5, 4.0, 5),
            ),
            // A water table below the whole sounding: nothing is saturated.
            (
                axis(Parameter::PeakAcceleration, 0.1, 0.5, 6),
                axis(Parameter::WaterTable, 10.0, 30.0, 5),
            ),
            // The other demand-only axis, against a resistance-side axis.
            (
                axis(Parameter::IcCutoff, 0.8, 4.2, 9),
                axis(Parameter::Magnitude, 5.0, 8.0, 5),
            ),
            (
                axis(Parameter::IcCutoff, 1.8, 3.0, 6),
                axis(Parameter::CFc, -0.29, 0.29, 5),
            ),
        ];

        for (x, y) in cases {
            assert!(
                is_demand_only(x.parameter),
                "this case does not exercise the row path"
            );
            let fast = sweep(&readings, base, x, y).unwrap();

            for y_index in 0..y.steps {
                for x_index in 0..x.steps {
                    let inputs = x.parameter.apply(
                        y.parameter.apply(base, y.value_at(y_index)),
                        x.value_at(x_index),
                    );
                    let context = format!(
                        "{:?}={} {:?}={}",
                        x.parameter,
                        x.value_at(x_index),
                        y.parameter,
                        y.value_at(y_index)
                    );
                    assert_same_cell(
                        fast.cell(x_index, y_index).unwrap(),
                        &reference_cell(&readings, inputs),
                        &context,
                    );
                }
            }
        }
    }

    /// The two paths must also agree on when to give up, not only on values.
    #[test]
    fn both_paths_fail_alike_on_a_malformed_profile() {
        let broken = vec![
            CptReading {
                depth_m: 1.0,
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: None,
            },
            CptReading {
                depth_m: 0.5, // out of order
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: None,
            },
        ];
        let base = SiteInputs::default();

        // Row path (acceleration on x) and cell path (water table on x).
        let row = sweep(
            &broken,
            base,
            axis(Parameter::PeakAcceleration, 0.1, 0.5, 4),
            axis(Parameter::WaterTable, 0.5, 3.0, 4),
        );
        let cell = sweep(
            &broken,
            base,
            axis(Parameter::WaterTable, 0.5, 3.0, 4),
            axis(Parameter::PeakAcceleration, 0.1, 0.5, 4),
        );
        assert!(matches!(row, Err(CoreError::DepthNotIncreasing { .. })));
        assert!(matches!(cell, Err(CoreError::DepthNotIncreasing { .. })));

        assert!(matches!(
            sweep(
                &[],
                base,
                axis(Parameter::PeakAcceleration, 0.1, 0.5, 4),
                axis(Parameter::WaterTable, 0.5, 3.0, 4),
            ),
            Err(CoreError::EmptyProfile)
        ));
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
