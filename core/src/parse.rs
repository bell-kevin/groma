// SPDX-License-Identifier: AGPL-3.0-only

//! Delimited-text parsing for CPT soundings.
//!
//! Parsing lives here rather than in the UI so it can be tested without a
//! browser, and so that a malformed file produces a typed error naming the
//! row rather than a frozen page.
//!
//! The format is deliberately forgiving, because a practitioner is going to
//! paste whatever their rig software exported: comma, tab, semicolon or
//! whitespace delimited; an optional header row; blank lines and `#`
//! comments skipped; and a decimal comma tolerated when the delimiter is
//! unambiguous.

use crate::analysis::CptReading;
use crate::error::CoreError;

/// Which columns were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// Whether a header row was detected and skipped.
    pub had_header: bool,
    /// Whether a fourth column was present and read as `u2`.
    pub had_u2: bool,
}

/// Result of parsing.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    /// The readings, in file order.
    pub readings: Vec<CptReading>,
    /// What the parser found.
    pub layout: Layout,
    /// Line numbers skipped as blank or comments, for the UI to report.
    pub skipped_lines: Vec<usize>,
}

fn split_fields(line: &str) -> Vec<&str> {
    let delimiter = if line.contains('\t') {
        '\t'
    } else if line.contains(';') {
        ';'
    } else if line.contains(',') {
        ','
    } else {
        ' '
    };
    line.split(delimiter)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_number(raw: &str) -> Option<f64> {
    let cleaned = raw.trim().replace(',', ".");
    cleaned.parse::<f64>().ok()
}

fn looks_like_header(fields: &[&str]) -> bool {
    // A header is a row where the first field is not a number.
    fields.first().is_some_and(|f| parse_number(f).is_none())
}

/// Parse delimited text into CPT readings.
///
/// Expected columns, in order: depth (m), cone tip resistance (MPa), sleeve
/// friction (kPa), and optionally pore pressure `u2` (kPa).
///
/// # Errors
///
/// Returns [`CoreError::EmptyProfile`] if no data rows were found, and
/// [`CoreError::NotFinite`] naming the row if a field cannot be read as a
/// finite number.
pub fn parse_delimited(text: &str) -> Result<Parsed, CoreError> {
    let mut readings = Vec::new();
    let mut skipped_lines = Vec::new();
    let mut had_header = false;
    let mut had_u2 = false;

    for (line_number, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            skipped_lines.push(line_number + 1);
            continue;
        }

        let fields = split_fields(line);
        if fields.len() < 3 {
            skipped_lines.push(line_number + 1);
            continue;
        }

        if readings.is_empty() && !had_header && looks_like_header(&fields) {
            had_header = true;
            skipped_lines.push(line_number + 1);
            continue;
        }

        let index = readings.len();
        let value_at = |position: usize, field: &'static str| -> Result<f64, CoreError> {
            let raw = fields.get(position).copied().unwrap_or("");
            match parse_number(raw) {
                Some(v) if v.is_finite() => Ok(v),
                _ => Err(CoreError::NotFinite {
                    field,
                    index: Some(index),
                }),
            }
        };

        let depth_m = value_at(0, "Depth")?;
        let qc_mpa = value_at(1, "Cone tip resistance")?;
        let fs_kpa = value_at(2, "Sleeve friction")?;

        let u2_kpa = match fields.get(3) {
            Some(raw) => match parse_number(raw) {
                Some(v) if v.is_finite() => {
                    had_u2 = true;
                    Some(v)
                }
                _ => {
                    return Err(CoreError::NotFinite {
                        field: "Pore pressure u2",
                        index: Some(index),
                    })
                }
            },
            None => None,
        };

        readings.push(CptReading {
            depth_m,
            qc_mpa,
            fs_kpa,
            u2_kpa,
        });
    }

    if readings.is_empty() {
        return Err(CoreError::EmptyProfile);
    }

    Ok(Parsed {
        readings,
        layout: Layout { had_header, had_u2 },
        skipped_lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_plain_comma_file() {
        let parsed = parse_delimited("0.5,4.2,31.0\n1.0,4.4,33.5\n").unwrap();
        assert_eq!(parsed.readings.len(), 2);
        let first = parsed.readings.first().unwrap();
        assert_eq!(first.depth_m, 0.5);
        assert_eq!(first.qc_mpa, 4.2);
        assert_eq!(first.fs_kpa, 31.0);
        assert_eq!(first.u2_kpa, None);
        assert!(!parsed.layout.had_header);
        assert!(!parsed.layout.had_u2);
    }

    #[test]
    fn skips_a_header_row() {
        let parsed = parse_delimited("Depth,qc,fs\n0.5,4.2,31.0\n1.0,4.4,33.5\n").unwrap();
        assert_eq!(parsed.readings.len(), 2);
        assert!(parsed.layout.had_header);
        assert!(parsed.skipped_lines.contains(&1));
    }

    #[test]
    fn reads_the_optional_pore_pressure_column() {
        let parsed = parse_delimited("0.5,4.2,31.0,12.5\n").unwrap();
        assert_eq!(parsed.readings.first().unwrap().u2_kpa, Some(12.5));
        assert!(parsed.layout.had_u2);
    }

    #[test]
    fn accepts_tabs_semicolons_and_spaces() {
        for text in [
            "0.5\t4.2\t31.0",
            "0.5;4.2;31.0",
            "0.5 4.2 31.0",
            "0.5   4.2   31.0",
        ] {
            let parsed = parse_delimited(text).unwrap();
            assert_eq!(parsed.readings.len(), 1, "failed on {text:?}");
            assert_eq!(parsed.readings.first().unwrap().qc_mpa, 4.2);
        }
    }

    #[test]
    fn tolerates_a_decimal_comma_when_the_delimiter_is_unambiguous() {
        let parsed = parse_delimited("0,5;4,2;31,0").unwrap();
        let r = parsed.readings.first().unwrap();
        assert_eq!(r.depth_m, 0.5);
        assert_eq!(r.qc_mpa, 4.2);
    }

    #[test]
    fn skips_blank_lines_and_comments() {
        let text = "# exported from the rig\n\n0.5,4.2,31.0\n\n// note\n1.0,4.4,33.5\n";
        let parsed = parse_delimited(text).unwrap();
        assert_eq!(parsed.readings.len(), 2);
        assert!(parsed.skipped_lines.len() >= 4);
    }

    #[test]
    fn windows_line_endings_are_handled() {
        let parsed = parse_delimited("0.5,4.2,31.0\r\n1.0,4.4,33.5\r\n").unwrap();
        assert_eq!(parsed.readings.len(), 2);
        assert_eq!(parsed.readings.last().unwrap().fs_kpa, 33.5);
    }

    // --- degenerate inputs ---

    #[test]
    fn empty_input_is_an_error() {
        assert_eq!(parse_delimited(""), Err(CoreError::EmptyProfile));
        assert_eq!(parse_delimited("   \n\n  "), Err(CoreError::EmptyProfile));
        assert_eq!(
            parse_delimited("# only comments\n"),
            Err(CoreError::EmptyProfile)
        );
    }

    #[test]
    fn a_header_alone_is_an_error_not_a_silent_empty_result() {
        assert_eq!(
            parse_delimited("Depth,qc,fs\n"),
            Err(CoreError::EmptyProfile)
        );
    }

    #[test]
    fn unparseable_numbers_name_the_field_and_row() {
        match parse_delimited("0.5,4.2,31.0\n1.0,banana,33.5\n") {
            Err(CoreError::NotFinite { field, index }) => {
                assert_eq!(field, "Cone tip resistance");
                assert_eq!(index, Some(1));
            }
            other => panic!("expected NotFinite, got {other:?}"),
        }
    }

    #[test]
    fn infinities_and_nan_text_are_rejected() {
        for bad in ["inf", "-inf", "NaN", "infinity"] {
            let text = format!("0.5,{bad},31.0");
            assert!(
                parse_delimited(&text).is_err(),
                "accepted {bad:?} as a tip resistance"
            );
        }
    }

    #[test]
    fn short_rows_are_skipped_rather_than_crashing() {
        let parsed = parse_delimited("0.5,4.2,31.0\n1.0,4.4\n1.5,4.6,35.0\n").unwrap();
        assert_eq!(parsed.readings.len(), 2);
        assert!(parsed.skipped_lines.contains(&2));
    }

    #[test]
    fn a_very_long_profile_parses() {
        let mut text = String::new();
        for i in 1..=5000 {
            text.push_str(&format!("{:.2},4.2,31.0\n", f64::from(i) * 0.02));
        }
        let parsed = parse_delimited(&text).unwrap();
        assert_eq!(parsed.readings.len(), 5000);
    }

    #[test]
    fn parsed_output_feeds_the_analysis() {
        let text = "Depth,qc,fs,u2\n1.0,3.0,25.0,0.0\n2.0,3.1,26.0,0.0\n3.0,2.9,24.0,9.8\n";
        let parsed = parse_delimited(text).unwrap();
        let analysis =
            crate::analysis::analyse(&parsed.readings, crate::analysis::SiteInputs::default())
                .unwrap();
        assert_eq!(analysis.results.len(), 3);
    }
}
