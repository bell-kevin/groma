// SPDX-License-Identifier: AGPL-3.0-only

//! Export: CSV, JSON and a printable summary.
//!
//! All string generation lives here so it can be unit-tested without a
//! browser; the app only triggers the download. JSON is hand-rolled because
//! the dependency budget for this crate is zero, which means escaping is
//! this module's responsibility and is tested accordingly.
//!
//! Every export carries its own provenance: method, edition, app version,
//! every input, and the validity warnings. A number that arrives in a report
//! without those cannot be defended six months later.

use crate::analysis::{Analysis, Exclusion};
use crate::settlement::LsnBand;
use crate::{APP_VERSION, METHOD_EDITION, METHOD_NAME};

/// Context the engine cannot know: the clock and where the data came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportMeta<'a> {
    /// ISO-8601 timestamp, supplied by the caller because this crate has no
    /// access to a clock. Empty omits the line entirely.
    pub timestamp: &'a str,
    /// A label for the sounding, if the user gave one.
    pub sounding_label: &'a str,
}

/// Escape a string for embedding in a CSV field.
fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('"');
        for ch in value.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        value.to_string()
    }
}

/// Escape a string for embedding in a JSON string literal.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Render a float as JSON, mapping non-finite values to `null` because JSON
/// has no representation for them and `NaN` is not valid JSON.
fn json_number(value: f64) -> String {
    if value.is_finite() {
        format!("{value}")
    } else {
        "null".to_string()
    }
}

fn json_number_opt(value: Option<f64>) -> String {
    match value {
        Some(v) => json_number(v),
        None => "null".to_string(),
    }
}

fn exclusion_tag(exclusion: Option<Exclusion>) -> &'static str {
    match exclusion {
        None => "",
        Some(Exclusion::AboveWaterTable) => "above_water_table",
        Some(Exclusion::ClayLike) => "clay_like",
    }
}

/// Column headers for the CSV body, in order.
pub const CSV_COLUMNS: [&str; 20] = [
    "depth_m",
    "sigma_v_kPa",
    "u0_kPa",
    "sigma_v_eff_kPa",
    "qt_kPa",
    "Ic",
    "n",
    "FC_pct",
    "CN",
    "qc1N",
    "delta_qc1N",
    "qc1Ncs",
    "rd",
    "MSF",
    "Ksigma",
    "CSR_M7.5_1atm",
    "CRR_M7.5_1atm",
    "FS",
    "P_L",
    "eps_v_pct",
];

/// Full CSV export: a provenance header in `#` comments, then the working.
#[must_use]
pub fn to_csv(analysis: &Analysis, meta: &ExportMeta) -> String {
    let mut out = String::with_capacity(4096);
    let inputs = &analysis.inputs;

    out.push_str("# ");
    out.push_str(METHOD_NAME);
    out.push('\n');
    out.push_str("# ");
    out.push_str(METHOD_EDITION);
    out.push('\n');
    out.push_str("# Stress exponent after Robertson (2009)\n");
    out.push_str("# Settlement after Zhang, Robertson & Brachman (2002)\n");
    out.push_str("# LPI after Iwasaki et al. (1978); LSN after van Ballegooy et al. (2014)\n");
    out.push_str(&format!("# Groma version,{APP_VERSION}\n"));
    if !meta.timestamp.is_empty() {
        out.push_str(&format!("# Generated,{}\n", csv_field(meta.timestamp)));
    }
    if !meta.sounding_label.is_empty() {
        out.push_str(&format!("# Sounding,{}\n", csv_field(meta.sounding_label)));
    }

    out.push_str("#\n# Inputs\n");
    out.push_str(&format!("# a_max_g,{}\n", inputs.a_max_g));
    out.push_str(&format!("# magnitude,{}\n", inputs.magnitude));
    out.push_str(&format!("# water_table_m,{}\n", inputs.water_table_m));
    out.push_str(&format!(
        "# unit_weight_above_kN_m3,{}\n",
        inputs.unit_weight_above_kn_m3
    ));
    out.push_str(&format!(
        "# unit_weight_below_kN_m3,{}\n",
        inputs.unit_weight_below_kn_m3
    ));
    out.push_str(&format!("# Ic_cutoff,{}\n", inputs.ic_cutoff));
    out.push_str(&format!("# C_FC,{}\n", inputs.c_fc));
    out.push_str(&format!("# net_area_ratio,{}\n", inputs.net_area_ratio));

    out.push_str("#\n# Results\n");
    out.push_str(&format!(
        "# settlement_mm,{}\n",
        analysis.totals.settlement_mm
    ));
    out.push_str(&format!("# LPI,{}\n", analysis.totals.lpi));
    out.push_str(&format!(
        "# LSN,{},{}\n",
        analysis.totals.lsn,
        csv_field(LsnBand::of(analysis.totals.lsn).description())
    ));
    if let Some(critical) = analysis.critical() {
        out.push_str(&format!(
            "# governing_FS,{},at_depth_m,{}\n",
            critical.factor_of_safety.unwrap_or(f64::NAN),
            critical.depth_m
        ));
    }

    if !analysis.warnings.is_empty() {
        out.push_str("#\n# Validity warnings\n");
        for warning in &analysis.warnings {
            out.push_str(&format!(
                "# {},{},{}\n",
                warning.tag(),
                csv_field(warning.citation()),
                csv_field(&warning.to_string())
            ));
        }
    }

    out.push_str("#\n");
    out.push_str(&CSV_COLUMNS.join(","));
    out.push_str(",excluded\n");

    for r in &analysis.results {
        let fields = [
            r.depth_m.to_string(),
            r.sigma_v_kpa.to_string(),
            r.u0_kpa.to_string(),
            r.sigma_v_eff_kpa.to_string(),
            r.qt_kpa.to_string(),
            r.ic.to_string(),
            r.n_exponent.to_string(),
            r.fines_content_pct.to_string(),
            r.c_n.to_string(),
            r.qc1n.to_string(),
            r.delta_qc1n.to_string(),
            r.qc1ncs.to_string(),
            r.rd.to_string(),
            r.msf.to_string(),
            r.k_sigma.to_string(),
            r.csr_75_1atm.to_string(),
            r.crr_75_1atm.to_string(),
            r.factor_of_safety
                .map(|v| v.to_string())
                .unwrap_or_default(),
            r.probability.map(|v| v.to_string()).unwrap_or_default(),
            r.volumetric_strain_pct.to_string(),
        ];
        out.push_str(&fields.join(","));
        out.push(',');
        out.push_str(exclusion_tag(r.exclusion));
        out.push('\n');
    }

    out
}

/// Full JSON export.
#[must_use]
pub fn to_json(analysis: &Analysis, meta: &ExportMeta) -> String {
    let inputs = &analysis.inputs;
    let mut out = String::with_capacity(8192);

    out.push_str("{\n");
    out.push_str(&format!("  \"method\": {},\n", json_string(METHOD_NAME)));
    out.push_str(&format!(
        "  \"edition\": {},\n",
        json_string(METHOD_EDITION)
    ));
    out.push_str(&format!(
        "  \"appVersion\": {},\n",
        json_string(APP_VERSION)
    ));
    out.push_str(&format!(
        "  \"generated\": {},\n",
        json_string(meta.timestamp)
    ));
    out.push_str(&format!(
        "  \"soundingLabel\": {},\n",
        json_string(meta.sounding_label)
    ));
    out.push_str("  \"references\": [\n");
    out.push_str("    \"Boulanger & Idriss (2014), Report UCD/CGM-14/01\",\n");
    out.push_str("    \"Robertson (2009), Can. Geotech. J. 46(11)\",\n");
    out.push_str("    \"Zhang, Robertson & Brachman (2002), Can. Geotech. J. 39(5)\",\n");
    out.push_str("    \"Iwasaki et al. (1978)\",\n");
    out.push_str("    \"van Ballegooy et al. (2014)\"\n");
    out.push_str("  ],\n");

    out.push_str("  \"inputs\": {\n");
    out.push_str(&format!(
        "    \"aMaxG\": {},\n",
        json_number(inputs.a_max_g)
    ));
    out.push_str(&format!(
        "    \"magnitude\": {},\n",
        json_number(inputs.magnitude)
    ));
    out.push_str(&format!(
        "    \"waterTableM\": {},\n",
        json_number(inputs.water_table_m)
    ));
    out.push_str(&format!(
        "    \"unitWeightAboveKnM3\": {},\n",
        json_number(inputs.unit_weight_above_kn_m3)
    ));
    out.push_str(&format!(
        "    \"unitWeightBelowKnM3\": {},\n",
        json_number(inputs.unit_weight_below_kn_m3)
    ));
    out.push_str(&format!(
        "    \"icCutoff\": {},\n",
        json_number(inputs.ic_cutoff)
    ));
    out.push_str(&format!("    \"cFc\": {},\n", json_number(inputs.c_fc)));
    out.push_str(&format!(
        "    \"netAreaRatio\": {}\n",
        json_number(inputs.net_area_ratio)
    ));
    out.push_str("  },\n");

    out.push_str("  \"totals\": {\n");
    out.push_str(&format!(
        "    \"settlementMm\": {},\n",
        json_number(analysis.totals.settlement_mm)
    ));
    out.push_str(&format!(
        "    \"lpi\": {},\n",
        json_number(analysis.totals.lpi)
    ));
    out.push_str(&format!(
        "    \"lsn\": {},\n",
        json_number(analysis.totals.lsn)
    ));
    out.push_str(&format!(
        "    \"lsnBand\": {},\n",
        json_string(LsnBand::of(analysis.totals.lsn).description())
    ));
    out.push_str(&format!(
        "    \"governingFs\": {},\n",
        json_number_opt(analysis.critical().and_then(|r| r.factor_of_safety))
    ));
    out.push_str(&format!(
        "    \"governingDepthM\": {},\n",
        json_number_opt(analysis.critical().map(|r| r.depth_m))
    ));
    out.push_str(&format!(
        "    \"assessedDepths\": {},\n",
        analysis.assessed_count()
    ));
    out.push_str(&format!(
        "    \"totalDepths\": {}\n",
        analysis.results.len()
    ));
    out.push_str("  },\n");

    out.push_str("  \"warnings\": [\n");
    for (index, warning) in analysis.warnings.iter().enumerate() {
        out.push_str("    {");
        out.push_str(&format!("\"tag\": {}, ", json_string(warning.tag())));
        out.push_str(&format!(
            "\"citation\": {}, ",
            json_string(warning.citation())
        ));
        out.push_str(&format!(
            "\"message\": {}",
            json_string(&warning.to_string())
        ));
        out.push('}');
        if index + 1 < analysis.warnings.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");

    out.push_str("  \"depths\": [\n");
    for (index, r) in analysis.results.iter().enumerate() {
        out.push_str("    {");
        out.push_str(&format!("\"depthM\": {}, ", json_number(r.depth_m)));
        out.push_str(&format!("\"sigmaVKpa\": {}, ", json_number(r.sigma_v_kpa)));
        out.push_str(&format!(
            "\"sigmaVEffKpa\": {}, ",
            json_number(r.sigma_v_eff_kpa)
        ));
        out.push_str(&format!("\"qtKpa\": {}, ", json_number(r.qt_kpa)));
        out.push_str(&format!("\"ic\": {}, ", json_number(r.ic)));
        out.push_str(&format!("\"n\": {}, ", json_number(r.n_exponent)));
        out.push_str(&format!(
            "\"finesContentPct\": {}, ",
            json_number(r.fines_content_pct)
        ));
        out.push_str(&format!("\"cN\": {}, ", json_number(r.c_n)));
        out.push_str(&format!("\"qc1n\": {}, ", json_number(r.qc1n)));
        out.push_str(&format!("\"deltaQc1n\": {}, ", json_number(r.delta_qc1n)));
        out.push_str(&format!("\"qc1ncs\": {}, ", json_number(r.qc1ncs)));
        out.push_str(&format!("\"rd\": {}, ", json_number(r.rd)));
        out.push_str(&format!("\"msf\": {}, ", json_number(r.msf)));
        out.push_str(&format!("\"kSigma\": {}, ", json_number(r.k_sigma)));
        out.push_str(&format!("\"csr\": {}, ", json_number(r.csr_75_1atm)));
        out.push_str(&format!("\"crr\": {}, ", json_number(r.crr_75_1atm)));
        out.push_str(&format!(
            "\"factorOfSafety\": {}, ",
            json_number_opt(r.factor_of_safety)
        ));
        out.push_str(&format!(
            "\"probability\": {}, ",
            json_number_opt(r.probability)
        ));
        out.push_str(&format!(
            "\"volumetricStrainPct\": {}, ",
            json_number(r.volumetric_strain_pct)
        ));
        let tag = exclusion_tag(r.exclusion);
        out.push_str(&format!(
            "\"excluded\": {}",
            if tag.is_empty() {
                "null".to_string()
            } else {
                json_string(tag)
            }
        ));
        out.push('}');
        if index + 1 < analysis.results.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ]\n}\n");

    out
}

/// A printable summary, for pasting into a report.
#[must_use]
pub fn to_summary(analysis: &Analysis, meta: &ExportMeta) -> String {
    let inputs = &analysis.inputs;
    let mut out = String::with_capacity(2048);

    out.push_str("CPT LIQUEFACTION TRIGGERING ASSESSMENT\n");
    out.push_str("======================================\n\n");
    out.push_str(&format!("Method     {METHOD_NAME}\n"));
    out.push_str(&format!("Edition    {METHOD_EDITION}\n"));
    out.push_str(&format!("Tool       Groma v{APP_VERSION}\n"));
    if !meta.timestamp.is_empty() {
        out.push_str(&format!("Generated  {}\n", meta.timestamp));
    }
    if !meta.sounding_label.is_empty() {
        out.push_str(&format!("Sounding   {}\n", meta.sounding_label));
    }

    out.push_str("\nINPUTS\n------\n");
    out.push_str(&format!(
        "Peak ground acceleration   {:.3} g\n",
        inputs.a_max_g
    ));
    out.push_str(&format!(
        "Moment magnitude           {:.2}\n",
        inputs.magnitude
    ));
    out.push_str(&format!(
        "Water table depth          {:.2} m\n",
        inputs.water_table_m
    ));
    out.push_str(&format!(
        "Unit weight above / below  {:.1} / {:.1} kN/m3\n",
        inputs.unit_weight_above_kn_m3, inputs.unit_weight_below_kn_m3
    ));
    out.push_str(&format!(
        "Ic cut-off                 {:.2}\n",
        inputs.ic_cutoff
    ));
    out.push_str(&format!("C_FC                       {:.2}\n", inputs.c_fc));

    out.push_str("\nRESULT\n------\n");
    match analysis.critical() {
        Some(r) => {
            let fs = r.factor_of_safety.unwrap_or(f64::NAN);
            out.push_str(&format!(
                "Governing factor of safety {fs:.2} at {:.2} m\n",
                r.depth_m
            ));
            out.push_str(&format!(
                "  CSR {:.3}   CRR {:.3}   qc1Ncs {:.0}   P_L {:.0}%\n",
                r.csr_75_1atm,
                r.crr_75_1atm,
                r.qc1ncs,
                r.probability.unwrap_or(f64::NAN) * 100.0
            ));
            out.push_str(&format!(
                "Triggering ({})\n",
                if fs <= 1.0 { "yes" } else { "no" }
            ));
        }
        None => out.push_str("No depth was assessable.\n"),
    }
    out.push_str(&format!(
        "Reconsolidation settlement {:.0} mm\n",
        analysis.totals.settlement_mm
    ));
    out.push_str(&format!(
        "LPI                        {:.1}\n",
        analysis.totals.lpi
    ));
    out.push_str(&format!(
        "LSN                        {:.1}  ({})\n",
        analysis.totals.lsn,
        LsnBand::of(analysis.totals.lsn).description()
    ));
    out.push_str(&format!(
        "Depths assessed            {} of {}\n",
        analysis.assessed_count(),
        analysis.results.len()
    ));

    if !analysis.warnings.is_empty() {
        out.push_str("\nVALIDITY\n--------\n");
        // Collapse repeats; the same boundary crossed at forty depths is one
        // finding.
        let mut seen: Vec<&str> = Vec::new();
        for warning in &analysis.warnings {
            if seen.contains(&warning.tag()) {
                continue;
            }
            seen.push(warning.tag());
            out.push_str(&format!("- {} [{}]\n", warning, warning.citation()));
        }
    }

    out.push_str(
        "\nThis assessment is not certified or approved by any regulator or\n\
         trade body. Confirm the fines content correlation against site-specific\n\
         sampling before relying on it.\n",
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{analyse, CptReading, SiteInputs};

    fn sample() -> Analysis {
        let readings: Vec<CptReading> = (1..=12)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.5,
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: Some(f64::from(i)),
            })
            .collect();
        analyse(&readings, SiteInputs::default()).unwrap()
    }

    fn meta() -> ExportMeta<'static> {
        ExportMeta {
            timestamp: "2026-08-05T12:00:00Z",
            sounding_label: "CPT-01",
        }
    }

    #[test]
    fn csv_carries_its_own_provenance() {
        let csv = to_csv(&sample(), &meta());
        assert!(csv.contains(METHOD_NAME));
        assert!(csv.contains(METHOD_EDITION));
        assert!(csv.contains(APP_VERSION));
        assert!(csv.contains("2026-08-05T12:00:00Z"));
        assert!(csv.contains("CPT-01"));
        assert!(csv.contains("Robertson (2009)"));
        assert!(csv.contains("Zhang, Robertson & Brachman (2002)"));
        assert!(csv.contains("# a_max_g,0.3"));
    }

    #[test]
    fn csv_has_one_data_row_per_reading_with_the_right_column_count() {
        let analysis = sample();
        let csv = to_csv(&analysis, &meta());
        let data_rows: Vec<&str> = csv
            .lines()
            .filter(|l| !l.starts_with('#') && !l.starts_with("depth_m") && !l.is_empty())
            .collect();
        assert_eq!(data_rows.len(), analysis.results.len());
        let expected_columns = CSV_COLUMNS.len() + 1;
        for row in data_rows {
            assert_eq!(
                row.split(',').count(),
                expected_columns,
                "wrong column count in {row}"
            );
        }
    }

    #[test]
    fn csv_fields_are_escaped() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("has,comma"), "\"has,comma\"");
        assert_eq!(csv_field("has\"quote"), "\"has\"\"quote\"");
        assert_eq!(csv_field("has\nnewline"), "\"has\nnewline\"");
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(json_string("plain"), "\"plain\"");
        assert_eq!(json_string("a\"b"), "\"a\\\"b\"");
        assert_eq!(json_string("a\\b"), "\"a\\\\b\"");
        assert_eq!(json_string("a\nb"), "\"a\\nb\"");
        assert_eq!(json_string("a\tb"), "\"a\\tb\"");
        assert_eq!(json_string("\u{1}"), "\"\\u0001\"");
    }

    /// JSON has no NaN or Infinity. Emitting them would produce a file that
    /// every parser rejects, so they must become null.
    #[test]
    fn json_maps_non_finite_numbers_to_null() {
        assert_eq!(json_number(f64::NAN), "null");
        assert_eq!(json_number(f64::INFINITY), "null");
        assert_eq!(json_number(f64::NEG_INFINITY), "null");
        assert_eq!(json_number(1.5), "1.5");
        assert_eq!(json_number_opt(None), "null");
    }

    #[test]
    fn json_output_is_well_formed_and_balanced() {
        let json = to_json(&sample(), &meta());
        // Brace and bracket balance.
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        for ch in json.chars() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            match ch {
                '"' => in_string = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0, "unbalanced closing bracket");
        }
        assert_eq!(depth, 0, "unbalanced JSON");
        assert!(!in_string, "unterminated string");
        // No trailing commas before a closing bracket.
        assert!(!json.contains(",\n  ]"));
        assert!(!json.contains(",\n}"));
        assert!(!json.contains("NaN"));
        assert!(!json.contains("inf"));
    }

    #[test]
    fn json_contains_the_figures_a_report_needs() {
        let json = to_json(&sample(), &meta());
        for key in [
            "\"method\"",
            "\"edition\"",
            "\"appVersion\"",
            "\"generated\"",
            "\"settlementMm\"",
            "\"lpi\"",
            "\"lsn\"",
            "\"governingFs\"",
            "\"warnings\"",
            "\"depths\"",
        ] {
            assert!(json.contains(key), "missing {key}");
        }
    }

    #[test]
    fn summary_reads_as_a_report_extract() {
        let summary = to_summary(&sample(), &meta());
        assert!(summary.contains("CPT LIQUEFACTION TRIGGERING ASSESSMENT"));
        assert!(summary.contains("Governing factor of safety"));
        assert!(summary.contains("Reconsolidation settlement"));
        assert!(summary.contains("LSN"));
        assert!(summary.contains("not certified or approved"));
        assert!(summary.contains(APP_VERSION));
    }

    #[test]
    fn summary_deduplicates_repeated_warnings() {
        let analysis = sample();
        let summary = to_summary(&analysis, &meta());
        // The above-water-table warning fires at several depths but should
        // appear once.
        let occurrences = summary.matches("above the water table at").count();
        assert!(occurrences <= 1, "warning repeated {occurrences} times");
    }

    #[test]
    fn exports_survive_an_analysis_with_nothing_assessable() {
        // Water table below the whole sounding: nothing is saturated.
        let readings: Vec<CptReading> = (1..=4)
            .map(|i| CptReading {
                depth_m: f64::from(i),
                qc_mpa: 3.0,
                fs_kpa: 25.0,
                u2_kpa: None,
            })
            .collect();
        let analysis = analyse(
            &readings,
            SiteInputs {
                water_table_m: 50.0,
                ..SiteInputs::default()
            },
        )
        .unwrap();
        assert_eq!(analysis.assessed_count(), 0);

        let csv = to_csv(&analysis, &meta());
        let json = to_json(&analysis, &meta());
        let summary = to_summary(&analysis, &meta());
        assert!(!csv.is_empty());
        assert!(json.contains("\"governingFs\": null"));
        assert!(summary.contains("No depth was assessable."));
    }

    #[test]
    fn empty_metadata_does_not_produce_dangling_labels() {
        let analysis = sample();
        let csv = to_csv(&analysis, &ExportMeta::default());
        let summary = to_summary(&analysis, &ExportMeta::default());
        assert!(!csv.contains("# Generated,\n"));
        assert!(!summary.contains("Generated  \n"));
        assert!(!summary.contains("Sounding   \n"));
    }
}
