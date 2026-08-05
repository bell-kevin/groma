// SPDX-License-Identifier: AGPL-3.0-only

//! The application root.
//!
//! This crate owns the DOM and as little else as it can get away with. Every
//! number on screen was computed in `groma-core`, every warning string came
//! from there, and every exported file was serialised there: the UI renders
//! decisions, it does not make them.

use crate::views::{Field, ProfileChart, Summary, SweepChart, Warnings, WorkingTable};
use groma_core::analysis::{Analysis, CptReading, SiteInputs};
use groma_core::share::ShareState;
use groma_core::sweep::{self, Axis, Parameter};
use groma_core::{analyse, export, parse, share, CoreError};
use leptos::prelude::*;

/// A worked example that loads on first visit, so the tool does something
/// before you have found a file. A dense crust over loose saturated sand:
/// the shape that triggers.
const SAMPLE_SOUNDING: &str = "\
# Depth (m), qc (MPa), fs (kPa), u2 (kPa)
0.5,8.2,64.0,0.0
1.0,9.1,71.0,0.0
1.5,7.6,58.0,0.0
2.0,6.4,49.0,0.0
2.5,3.1,26.0,4.9
3.0,2.8,23.0,9.8
3.5,2.6,21.0,14.7
4.0,2.4,19.0,19.6
4.5,2.5,20.0,24.5
5.0,2.3,18.0,29.4
5.5,2.2,17.0,34.3
6.0,2.4,19.0,39.2
6.5,2.7,22.0,44.1
7.0,3.0,25.0,49.0
7.5,3.3,27.0,53.9
8.0,4.1,34.0,58.8
8.5,5.6,45.0,63.7
9.0,7.2,58.0,68.6
9.5,9.4,76.0,73.5
10.0,11.8,95.0,78.4
";

/// Grid resolution for the sweep. 40 by 40 is 1600 complete analyses, each
/// with two nested fixed-point solves at every depth, recomputed whenever an
/// input changes.
const SWEEP_STEPS: usize = 40;

/// Parse a number from an input event, keeping the previous value if the
/// field is mid-edit and unparseable.
fn number_or(previous: f64, raw: &str) -> f64 {
    raw.trim().parse::<f64>().unwrap_or(previous)
}

/// Render readings back to the text the textarea shows.
fn readings_to_text(readings: &[CptReading]) -> String {
    let mut out = String::from("# Depth (m), qc (MPa), fs (kPa), u2 (kPa)\n");
    for r in readings {
        match r.u2_kpa {
            Some(u2) => out.push_str(&format!(
                "{:.3},{:.4},{:.3},{:.3}\n",
                r.depth_m, r.qc_mpa, r.fs_kpa, u2
            )),
            None => out.push_str(&format!(
                "{:.3},{:.4},{:.3}\n",
                r.depth_m, r.qc_mpa, r.fs_kpa
            )),
        }
    }
    out
}

/// Where the initial state came from, so the UI can say so.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Sample,
    Restored,
    SharedLink,
}

/// Recover state from the URL fragment first, then local storage, then the
/// worked example.
fn initial_state() -> (String, SiteInputs, Origin) {
    if let Some(fragment) = crate::platform::read_fragment() {
        if let Ok(state) = share::decode(&fragment) {
            return (
                readings_to_text(&state.readings),
                state.inputs,
                Origin::SharedLink,
            );
        }
    }
    if let Some(stored) = crate::platform::load(crate::platform::STORAGE_KEY) {
        if let Ok(state) = share::decode(&stored) {
            return (
                readings_to_text(&state.readings),
                state.inputs,
                Origin::Restored,
            );
        }
    }
    (
        SAMPLE_SOUNDING.to_string(),
        SiteInputs::default(),
        Origin::Sample,
    )
}

#[component]
pub fn App() -> impl IntoView {
    let (initial_text, initial_inputs, origin) = initial_state();

    let sounding = RwSignal::new(initial_text);
    let a_max = RwSignal::new(initial_inputs.a_max_g);
    let magnitude = RwSignal::new(initial_inputs.magnitude);
    let water_table = RwSignal::new(initial_inputs.water_table_m);
    let ic_cutoff = RwSignal::new(initial_inputs.ic_cutoff);
    let c_fc = RwSignal::new(initial_inputs.c_fc);
    let gamma_above = RwSignal::new(initial_inputs.unit_weight_above_kn_m3);
    let gamma_below = RwSignal::new(initial_inputs.unit_weight_below_kn_m3);

    let show_sweep = RwSignal::new(true);
    let notice = RwSignal::new(String::new());

    let inputs = Memo::new(move |_| SiteInputs {
        water_table_m: water_table.get(),
        a_max_g: a_max.get(),
        magnitude: magnitude.get(),
        unit_weight_above_kn_m3: gamma_above.get(),
        unit_weight_below_kn_m3: gamma_below.get(),
        ic_cutoff: ic_cutoff.get(),
        c_fc: c_fc.get(),
        net_area_ratio: SiteInputs::default().net_area_ratio,
    });

    let readings = Memo::new(move |_| parse::parse_delimited(&sounding.get()).map(|p| p.readings));

    let outcome = Memo::new(move |_| -> Result<Analysis, CoreError> {
        let readings = readings.get()?;
        analyse(&readings, inputs.get())
    });

    // The share fragment doubles as the persistence format, so there is one
    // encoder to get right rather than two.
    let fragment = Memo::new(move |_| {
        readings.get().ok().map(|readings| {
            share::encode(&ShareState {
                inputs: inputs.get(),
                readings,
            })
        })
    });

    // Keep the URL and local storage in step with the state. `replaceState`
    // rather than a hash assignment, so dragging an input does not fill the
    // back button.
    Effect::new(move |_| {
        if let Some(encoded) = fragment.get() {
            crate::platform::write_fragment(&encoded);
            crate::platform::save(crate::platform::STORAGE_KEY, &encoded);
        }
    });

    let sweep_result = Memo::new(move |_| {
        if !show_sweep.get() {
            return None;
        }
        let readings = readings.get().ok()?;
        let base = inputs.get();
        sweep::sweep(
            &readings,
            base,
            Axis {
                parameter: Parameter::PeakAcceleration,
                min: 0.05,
                max: (base.a_max_g * 2.0).max(0.6),
                steps: SWEEP_STEPS,
            },
            Axis {
                parameter: Parameter::WaterTable,
                min: 0.0,
                max: 8.0,
                steps: SWEEP_STEPS,
            },
        )
        .ok()
    });

    let download_as = move |kind: &'static str| {
        let Ok(analysis) = outcome.get_untracked() else {
            notice.set("Nothing to export while the sounding cannot be read.".into());
            return;
        };
        let stamp = crate::platform::timestamp();
        let meta = export::ExportMeta {
            timestamp: &stamp,
            sounding_label: "",
        };
        let (name, body, mime) = match kind {
            "csv" => (
                "groma-assessment.csv",
                export::to_csv(&analysis, &meta),
                "text/csv;charset=utf-8",
            ),
            "json" => (
                "groma-assessment.json",
                export::to_json(&analysis, &meta),
                "application/json;charset=utf-8",
            ),
            _ => (
                "groma-summary.txt",
                export::to_summary(&analysis, &meta),
                "text/plain;charset=utf-8",
            ),
        };
        if crate::platform::download(name, &body, mime) {
            notice.set(format!("Downloaded {name}."));
        } else {
            notice.set("The browser refused the download.".into());
        }
    };

    view! {
        <header class="masthead">
            <h1>"Groma"</h1>
            <p class="subtitle">
                "CPT liquefaction triggering — Boulanger & Idriss (2014), "
                "Report UCD/CGM-14/01"
            </p>
            <p class="privacy">
                "Runs entirely in this browser. Your sounding is never uploaded."
                {match origin {
                    Origin::SharedLink => " Loaded from a shared link.",
                    Origin::Restored => " Restored from this browser's storage.",
                    Origin::Sample => " Showing a worked example.",
                }}
            </p>
        </header>

        <main class="layout">
            <section class="panel controls">
                <h2>"Seismic demand"</h2>

                <Field label="Peak ground acceleration" unit="g" hint="a_max at the surface">
                    <input type="number" step="0.01" min="0" max="3"
                        prop:value=move || a_max.get()
                        on:input=move |ev| a_max.set(number_or(a_max.get(), &event_target_value(&ev))) />
                </Field>

                <Field label="Moment magnitude" unit="M" hint="drives the magnitude scaling factor">
                    <input type="number" step="0.1" min="4" max="9.5"
                        prop:value=move || magnitude.get()
                        on:input=move |ev| magnitude.set(number_or(magnitude.get(), &event_target_value(&ev))) />
                </Field>

                <h2>"Site"</h2>

                <Field label="Water table depth" unit="m" hint="below ground surface">
                    <input type="number" step="0.1" min="0"
                        prop:value=move || water_table.get()
                        on:input=move |ev| water_table.set(number_or(water_table.get(), &event_target_value(&ev))) />
                </Field>

                <Field label="Unit weight above" unit="kN/m³" hint="total, above the water table">
                    <input type="number" step="0.5" min="10" max="25"
                        prop:value=move || gamma_above.get()
                        on:input=move |ev| gamma_above.set(number_or(gamma_above.get(), &event_target_value(&ev))) />
                </Field>

                <Field label="Unit weight below" unit="kN/m³" hint="total, below the water table">
                    <input type="number" step="0.5" min="10" max="25"
                        prop:value=move || gamma_below.get()
                        on:input=move |ev| gamma_below.set(number_or(gamma_below.get(), &event_target_value(&ev))) />
                </Field>

                <h2>"Judgement"</h2>

                <Field label="I_c cut-off" unit="" hint="above this a layer is screened out as clay-like">
                    <input type="number" step="0.05" min="1" max="4"
                        prop:value=move || ic_cutoff.get()
                        on:input=move |ev| ic_cutoff.set(number_or(ic_cutoff.get(), &event_target_value(&ev))) />
                </Field>

                <Field label="C_FC" unit="" hint="fines calibration; ±0.29 is one standard deviation">
                    <input type="number" step="0.01" min="-1" max="1"
                        prop:value=move || c_fc.get()
                        on:input=move |ev| c_fc.set(number_or(c_fc.get(), &event_target_value(&ev))) />
                </Field>

                <h2>"Sounding"</h2>
                <p class="hint">"depth (m), qc (MPa), fs (kPa), u2 (kPa, optional)"</p>
                <textarea rows="12" spellcheck="false"
                    prop:value=move || sounding.get()
                    on:input=move |ev| sounding.set(event_target_value(&ev))></textarea>

                <h2>"Export"</h2>
                <div class="button-row">
                    <button on:click=move |_| download_as("csv")>"CSV"</button>
                    <button on:click=move |_| download_as("json")>"JSON"</button>
                    <button on:click=move |_| download_as("summary")>"Summary"</button>
                </div>
                <div class="button-row">
                    <button on:click=move |_| {
                        match fragment.get_untracked().and_then(|f| crate::platform::share_url(&f)) {
                            Some(url) => notice.set(url),
                            None => notice.set("No shareable state yet.".into()),
                        }
                    }>"Show share link"</button>
                    <button class="button-quiet" on:click=move |_| {
                        crate::platform::clear(crate::platform::STORAGE_KEY);
                        notice.set("Cleared this browser's stored copy.".into());
                    }>"Clear stored copy"</button>
                </div>
                <label class="toggle">
                    <input type="checkbox"
                        prop:checked=move || show_sweep.get()
                        on:change=move |_| show_sweep.set(!show_sweep.get_untracked()) />
                    " Compute the parametric sweep"
                </label>
                {move || (!notice.get().is_empty()).then(|| view! {
                    <p class="notice">{notice.get()}</p>
                })}
            </section>

            <section class="panel results">
                {move || match outcome.get() {
                    Err(error) => view! {
                        <div class="error">
                            <h2>"Cannot compute"</h2>
                            <p>{error.to_string()}</p>
                        </div>
                    }.into_any(),
                    Ok(analysis) => view! {
                        <Summary analysis=analysis.clone() />
                        <div class="chart-row">
                            <ProfileChart analysis=analysis.clone() />
                            {move || sweep_result.get().map(|s| view! { <SweepChart sweep=s /> })}
                        </div>
                        <Warnings analysis=analysis.clone() />
                        <WorkingTable analysis=analysis />
                    }.into_any(),
                }}
            </section>
        </main>

        <footer class="colophon">
            <p>
                {format!(
                    "{} — {} — Groma v{}",
                    groma_core::METHOD_NAME,
                    groma_core::METHOD_EDITION,
                    groma_core::APP_VERSION,
                )}
            </p>
            <p>
                "Stress exponent after Robertson (2009). "
                "Settlement after Zhang, Robertson & Brachman (2002). "
                "LPI after Iwasaki et al. (1978); LSN after van Ballegooy et al. (2014)."
            </p>
            // The AGPL requires that anyone interacting with this over a
            // network be offered the source. A licence name alone does not
            // do that, so the link is part of the licence notice, not a
            // courtesy.
            <p>
                "Free software under the AGPL-3.0-only licence — "
                <a
                    href="https://github.com/bell-kevin/groma"
                    target="_blank"
                    rel="noopener"
                >
                    "source code"
                </a>
                ". Not certified or approved by any regulator or trade body."
            </p>
        </footer>
    }
}
