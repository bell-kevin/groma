// SPDX-License-Identifier: AGPL-3.0-only

//! SVG geometry, computed here rather than in the view.
//!
//! The charts are hand-rolled SVG emitted by the Leptos `view!` macro, with
//! no charting crate and no canvas. The path data and tick positions are
//! computed in this module so the geometry is unit-testable without a DOM:
//! a chart that plots the wrong number is a correctness bug, not a styling
//! one, and it should be caught by `cargo test`.

/// A linear mapping from data space to pixel space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Lower end of the data range.
    pub domain_min: f64,
    /// Upper end of the data range.
    pub domain_max: f64,
    /// Pixel coordinate corresponding to `domain_min`.
    pub range_min: f64,
    /// Pixel coordinate corresponding to `domain_max`.
    pub range_max: f64,
}

impl Scale {
    /// Build a scale, guarding against a zero-width domain.
    #[must_use]
    pub fn new(domain_min: f64, domain_max: f64, range_min: f64, range_max: f64) -> Self {
        let (lo, hi) = if (domain_max - domain_min).abs() < f64::EPSILON {
            // A flat series would divide by zero; give it a unit window.
            (domain_min - 0.5, domain_min + 0.5)
        } else if domain_min <= domain_max {
            (domain_min, domain_max)
        } else {
            (domain_max, domain_min)
        };
        Self {
            domain_min: lo,
            domain_max: hi,
            range_min,
            range_max,
        }
    }

    /// Map a data value to a pixel coordinate. Values outside the domain map
    /// outside the range; clamping is the caller's decision.
    #[must_use]
    pub fn map(&self, value: f64) -> f64 {
        let span = self.domain_max - self.domain_min;
        if span == 0.0 || !value.is_finite() {
            return self.range_min;
        }
        let t = (value - self.domain_min) / span;
        self.range_min + t * (self.range_max - self.range_min)
    }

    /// Map and clamp to the pixel range.
    #[must_use]
    pub fn map_clamped(&self, value: f64) -> f64 {
        let lo = self.range_min.min(self.range_max);
        let hi = self.range_min.max(self.range_max);
        self.map(value).clamp(lo, hi)
    }
}

/// Build the `points` attribute for an SVG `<polyline>`.
///
/// Non-finite values are dropped rather than emitted, because a `NaN` in path
/// data silently blanks the whole element in every browser.
#[must_use]
pub fn polyline_points(pairs: &[(f64, f64)], x: &Scale, y: &Scale) -> String {
    let mut out = String::with_capacity(pairs.len() * 16);
    for (vx, vy) in pairs.iter().copied() {
        if !vx.is_finite() || !vy.is_finite() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let px = x.map_clamped(vx);
        let py = y.map_clamped(vy);
        out.push_str(&format_coordinate(px));
        out.push(',');
        out.push_str(&format_coordinate(py));
    }
    out
}

/// Emitted precision for SVG coordinates, in one place so tests can pin it.
///
/// Two decimals is well below a device pixel at any sane viewport and keeps
/// the path data compact, which matters because these strings are rebuilt on
/// every signal update.
pub const COORDINATE_DECIMALS: usize = 2;

fn format_coordinate(value: f64) -> String {
    // Normalise anything that rounds to zero, including -0.0 and small
    // negatives. The sign is invisible in SVG but shows up in string
    // comparisons, which would make path data churn for no visible reason.
    let factor = 10_f64.powi(COORDINATE_DECIMALS as i32);
    let normalised = if (value * factor).round() == 0.0 {
        0.0
    } else {
        value
    };
    format!("{normalised:.*}", COORDINATE_DECIMALS)
}

/// Choose round tick values covering a range.
///
/// Returns ticks at a 1, 2 or 5 times a power of ten spacing, which is what
/// makes an axis readable at a glance.
#[must_use]
pub fn nice_ticks(min: f64, max: f64, target_count: usize) -> Vec<f64> {
    if !min.is_finite() || !max.is_finite() || target_count == 0 {
        return Vec::new();
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    let span = hi - lo;
    if span <= 0.0 {
        return vec![lo];
    }

    let rough = span / (target_count as f64);
    let magnitude = 10_f64.powf(rough.log10().floor());
    let normalised = rough / magnitude;
    let step = if normalised <= 1.0 {
        magnitude
    } else if normalised <= 2.0 {
        2.0 * magnitude
    } else if normalised <= 5.0 {
        5.0 * magnitude
    } else {
        10.0 * magnitude
    };

    let first = (lo / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut value = first;
    // Bound the loop so a pathological range cannot spin.
    while value <= hi + step * 1e-9 && ticks.len() < 1000 {
        // Snap values that are within rounding noise of zero.
        ticks.push(if value.abs() < step * 1e-9 {
            0.0
        } else {
            value
        });
        value += step;
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_maps_the_endpoints_exactly() {
        let s = Scale::new(0.0, 10.0, 40.0, 440.0);
        assert_eq!(s.map(0.0), 40.0);
        assert_eq!(s.map(10.0), 440.0);
        assert_eq!(s.map(5.0), 240.0);
    }

    #[test]
    fn scale_supports_an_inverted_range_for_depth_downwards() {
        // Depth increases downwards, so the pixel range runs top to bottom.
        let s = Scale::new(0.0, 20.0, 20.0, 480.0);
        assert!(s.map(0.0) < s.map(20.0));
    }

    #[test]
    fn a_flat_domain_does_not_divide_by_zero() {
        let s = Scale::new(3.0, 3.0, 0.0, 100.0);
        let mapped = s.map(3.0);
        assert!(mapped.is_finite());
        assert_eq!(mapped, 50.0);
    }

    #[test]
    fn a_reversed_domain_is_normalised() {
        let s = Scale::new(10.0, 0.0, 0.0, 100.0);
        assert_eq!(s.domain_min, 0.0);
        assert_eq!(s.domain_max, 10.0);
    }

    #[test]
    fn map_clamped_stays_inside_the_pixel_range() {
        let s = Scale::new(0.0, 10.0, 40.0, 440.0);
        assert_eq!(s.map_clamped(-100.0), 40.0);
        assert_eq!(s.map_clamped(1000.0), 440.0);
    }

    #[test]
    fn non_finite_values_map_to_the_range_start_rather_than_nan() {
        let s = Scale::new(0.0, 10.0, 40.0, 440.0);
        assert_eq!(s.map(f64::NAN), 40.0);
        assert_eq!(s.map(f64::INFINITY), 40.0);
    }

    #[test]
    fn polyline_emits_expected_coordinates() {
        let x = Scale::new(0.0, 10.0, 0.0, 100.0);
        let y = Scale::new(0.0, 10.0, 0.0, 100.0);
        let points = polyline_points(&[(0.0, 0.0), (5.0, 5.0), (10.0, 10.0)], &x, &y);
        assert_eq!(points, "0.00,0.00 50.00,50.00 100.00,100.00");
    }

    /// A NaN in path data blanks the entire element in every browser, so it
    /// must never be emitted. This is the whole reason the geometry is
    /// computed in a testable place.
    #[test]
    fn non_finite_points_are_dropped_not_emitted() {
        let x = Scale::new(0.0, 10.0, 0.0, 100.0);
        let y = Scale::new(0.0, 10.0, 0.0, 100.0);
        let points = polyline_points(
            &[
                (0.0, 0.0),
                (f64::NAN, 5.0),
                (5.0, f64::INFINITY),
                (10.0, 10.0),
            ],
            &x,
            &y,
        );
        assert_eq!(points, "0.00,0.00 100.00,100.00");
        assert!(!points.contains("NaN"));
        assert!(!points.contains("inf"));
    }

    #[test]
    fn an_empty_series_yields_an_empty_string() {
        let x = Scale::new(0.0, 1.0, 0.0, 1.0);
        let y = Scale::new(0.0, 1.0, 0.0, 1.0);
        assert_eq!(polyline_points(&[], &x, &y), "");
    }

    #[test]
    fn coordinates_are_emitted_at_a_pinned_precision() {
        assert_eq!(COORDINATE_DECIMALS, 2);
        assert_eq!(format_coordinate(3.19159), "3.19");
        assert_eq!(format_coordinate(-2.61828), "-2.62");
        assert_eq!(format_coordinate(123.456), "123.46");
    }

    /// A negative zero renders identically in SVG but differs as a string,
    /// which would make path data unstable between runs for no visible
    /// reason. Normalise it.
    #[test]
    fn negative_zero_is_normalised() {
        assert_eq!(format_coordinate(-0.0), "0.00");
        assert_eq!(format_coordinate(0.0), "0.00");
        assert_eq!(format_coordinate(-0.001), "0.00");
    }

    #[test]
    fn ticks_are_round_numbers_covering_the_range() {
        let ticks = nice_ticks(0.0, 10.0, 5);
        assert_eq!(ticks, vec![0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);

        let ticks = nice_ticks(0.0, 3.0, 3);
        assert!(ticks.contains(&1.0));
        assert!(ticks.iter().all(|t| *t >= 0.0 && *t <= 3.0));
    }

    #[test]
    fn ticks_handle_degenerate_ranges_without_spinning() {
        assert_eq!(nice_ticks(5.0, 5.0, 5), vec![5.0]);
        assert!(nice_ticks(f64::NAN, 10.0, 5).is_empty());
        assert!(nice_ticks(0.0, f64::INFINITY, 5).is_empty());
        assert!(nice_ticks(0.0, 10.0, 0).is_empty());
        // A huge range must terminate and stay bounded.
        let many = nice_ticks(0.0, 1e12, 4);
        assert!(!many.is_empty() && many.len() < 1000);
    }

    #[test]
    fn ticks_are_monotonic_and_evenly_spaced() {
        let ticks = nice_ticks(-3.0, 17.0, 6);
        assert!(ticks.len() >= 2);
        let mut windows = ticks.windows(2);
        let first_gap = windows
            .next()
            .map(|w| w.get(1).copied().unwrap_or_default() - w.first().copied().unwrap_or_default())
            .unwrap_or_default();
        for w in ticks.windows(2) {
            let a = w.first().copied().unwrap_or_default();
            let b = w.get(1).copied().unwrap_or_default();
            assert!(b > a, "ticks not increasing");
            assert!((b - a - first_gap).abs() < 1e-9, "uneven spacing");
        }
    }
}
