// SPDX-License-Identifier: AGPL-3.0-only

//! Components. Every number rendered here was computed in `groma-core`.

use groma_core::analysis::{Analysis, DepthResult, Exclusion};
use groma_core::chart::{nice_ticks, polyline_points, Scale};
use groma_core::settlement::LsnBand;
use groma_core::sweep::Sweep;
use groma_core::Severity;
use leptos::prelude::*;

#[component]
pub fn Field(
    label: &'static str,
    unit: &'static str,
    hint: &'static str,
    children: Children,
) -> impl IntoView {
    view! {
        <label class="field">
            <span class="field-label">
                {label}
                {(!unit.is_empty()).then(|| view! { <em class="unit">{unit}</em> })}
            </span>
            {children()}
            <span class="field-hint">{hint}</span>
        </label>
    }
}

#[component]
pub fn Summary(analysis: Analysis) -> impl IntoView {
    let shallowest = analysis.shallowest_triggering().copied();
    let critical = analysis.critical().copied();
    let assessed = analysis.assessed_count();
    let total = analysis.results.len();
    let unsaturated = analysis.excluded_count(Exclusion::AboveWaterTable);
    let clay_like = analysis.excluded_count(Exclusion::ClayLike);
    let totals = analysis.totals;
    let band = LsnBand::of(totals.lsn);

    view! {
        <div class="summary">
            {match (shallowest, critical) {
                (Some(first), Some(worst)) => view! {
                    <div class="verdict verdict-trigger">
                        <span class="verdict-label">"Triggering"</span>
                        <span class="verdict-value">
                            {format!(
                                "governing FS {:.2} at {:.2} m; shallowest at {:.2} m",
                                worst.factor_of_safety.unwrap_or(f64::NAN),
                                worst.depth_m,
                                first.depth_m,
                            )}
                        </span>
                        <span class="verdict-detail">
                            {format!(
                                "at {:.2} m — CSR {:.3} · CRR {:.3} · q_c1Ncs {:.0} · P_L {:.0}%",
                                worst.depth_m,
                                worst.csr_75_1atm,
                                worst.crr_75_1atm,
                                worst.qc1ncs,
                                worst.probability.unwrap_or(f64::NAN) * 100.0,
                            )}
                        </span>
                    </div>
                }.into_any(),
                (None, Some(worst)) => view! {
                    <div class="verdict verdict-clear">
                        <span class="verdict-label">"No triggering"</span>
                        <span class="verdict-value">
                            {format!(
                                "lowest FS {:.2} at {:.2} m",
                                worst.factor_of_safety.unwrap_or(f64::NAN),
                                worst.depth_m,
                            )}
                        </span>
                    </div>
                }.into_any(),
                _ => view! {
                    <div class="verdict">
                        <span class="verdict-label">"Nothing assessed"</span>
                        <span class="verdict-value">
                            "every depth is above the water table or clay-like"
                        </span>
                    </div>
                }.into_any(),
            }}

            <div class="metrics">
                <div class="metric">
                    <span class="metric-value">{format!("{:.0}", totals.settlement_mm)}</span>
                    <span class="metric-unit">"mm"</span>
                    <span class="metric-label">"Reconsolidation settlement"</span>
                </div>
                <div class="metric">
                    <span class="metric-value">{format!("{:.1}", totals.lpi)}</span>
                    <span class="metric-unit">""</span>
                    <span class="metric-label">"LPI"</span>
                </div>
                <div class=move || match band {
                    LsnBand::Major => "metric metric-severe",
                    LsnBand::ModerateToSevere => "metric metric-moderate",
                    LsnBand::LittleToNone => "metric",
                }>
                    <span class="metric-value">{format!("{:.1}", totals.lsn)}</span>
                    <span class="metric-unit">""</span>
                    <span class="metric-label">{format!("LSN — {}", band.description())}</span>
                </div>
            </div>

            <p class="counts">
                {format!(
                    "{assessed} of {total} depths assessed · \
                     {unsaturated} above the water table · {clay_like} clay-like"
                )}
            </p>
        </div>
    }
}

/// Factor of safety against depth. The FS = 1 line is the whole question, so
/// it is drawn as the reference the data is read against.
#[component]
pub fn ProfileChart(analysis: Analysis) -> impl IntoView {
    const WIDTH: f64 = 460.0;
    const HEIGHT: f64 = 520.0;
    const LEFT: f64 = 52.0;
    const RIGHT: f64 = 16.0;
    const TOP: f64 = 20.0;
    const BOTTOM: f64 = 40.0;
    const FS_MAX: f64 = 3.0;

    let max_depth = analysis
        .results
        .iter()
        .map(|r| r.depth_m)
        .fold(0.0_f64, f64::max);

    let x = Scale::new(0.0, FS_MAX, LEFT, WIDTH - RIGHT);
    let y = Scale::new(0.0, max_depth, TOP, HEIGHT - BOTTOM);

    let assessed: Vec<(f64, f64)> = analysis
        .results
        .iter()
        .filter_map(|r| r.factor_of_safety.map(|fs| (fs, r.depth_m)))
        .collect();

    let points = polyline_points(&assessed, &x, &y);
    let unity_x = x.map(1.0);
    let depth_ticks = nice_ticks(0.0, max_depth, 6);
    let fs_ticks = nice_ticks(0.0, FS_MAX, 6);

    let trigger_markers: Vec<DepthResult> = analysis
        .results
        .iter()
        .filter(|r| r.triggers())
        .copied()
        .collect();

    let excluded: Vec<DepthResult> = analysis
        .results
        .iter()
        .filter(|r| !r.is_assessed())
        .copied()
        .collect();

    let critical = analysis.critical().copied();

    view! {
        <figure class="chart">
            <figcaption>"Factor of safety against triggering, with depth"</figcaption>
            <svg
                viewBox=format!("0 0 {WIDTH} {HEIGHT}")
                role="img"
                aria-label="Factor of safety plotted against depth"
            >
                <rect class="zone-fail" x=LEFT y=TOP
                    width={unity_x - LEFT} height={HEIGHT - BOTTOM - TOP} />

                {fs_ticks.into_iter().map(|t| {
                    let px = x.map(t);
                    view! {
                        <g class="tick">
                            <line x1=px y1=TOP x2=px y2={HEIGHT - BOTTOM} />
                            <text x=px y={HEIGHT - BOTTOM + 16.0} text-anchor="middle">
                                {format!("{t:.1}")}
                            </text>
                        </g>
                    }
                }).collect::<Vec<_>>()}

                {depth_ticks.into_iter().map(|t| {
                    let py = y.map(t);
                    view! {
                        <g class="tick">
                            <line x1=LEFT y1=py x2={WIDTH - RIGHT} y2=py />
                            <text x={LEFT - 8.0} y={py + 4.0} text-anchor="end">
                                {format!("{t:.0}")}
                            </text>
                        </g>
                    }
                }).collect::<Vec<_>>()}

                {excluded.into_iter().map(|r| {
                    let py = y.map(r.depth_m);
                    let class = match r.exclusion {
                        Some(Exclusion::AboveWaterTable) => "excluded excluded-dry",
                        _ => "excluded excluded-clay",
                    };
                    let reason = match r.exclusion {
                        Some(Exclusion::AboveWaterTable) => "above the water table",
                        _ => "clay-like",
                    };
                    view! {
                        <line class=class x1=LEFT y1=py x2={WIDTH - RIGHT} y2=py>
                            <title>{format!("{:.2} m — {reason}", r.depth_m)}</title>
                        </line>
                    }
                }).collect::<Vec<_>>()}

                <line class="unity" x1=unity_x y1=TOP x2=unity_x y2={HEIGHT - BOTTOM} />
                <text class="unity-label" x={unity_x + 6.0} y={TOP + 12.0}>"FS = 1"</text>

                <polyline class="series" points=points />

                {trigger_markers.into_iter().map(|r| {
                    let fs = r.factor_of_safety.unwrap_or(0.0);
                    view! {
                        <circle class="marker-trigger"
                            cx=x.map_clamped(fs) cy=y.map(r.depth_m) r="3">
                            <title>{format!("{:.2} m — FS {:.2}", r.depth_m, fs)}</title>
                        </circle>
                    }
                }).collect::<Vec<_>>()}

                {critical.map(|r| {
                    let fs = r.factor_of_safety.unwrap_or(0.0);
                    let cx = x.map_clamped(fs);
                    let cy = y.map(r.depth_m);
                    view! {
                        <g class="marker-critical">
                            <circle cx=cx cy=cy r="6" />
                            <text x={cx + 10.0} y={cy + 4.0}>
                                {format!("governing FS {fs:.2}")}
                            </text>
                        </g>
                    }
                })}

                <text class="axis-title" x={(LEFT + WIDTH - RIGHT) / 2.0} y={HEIGHT - 6.0}
                    text-anchor="middle">"Factor of safety"</text>
                <text class="axis-title" x=14.0 y={HEIGHT / 2.0} text-anchor="middle"
                    transform=format!("rotate(-90 14 {})", HEIGHT / 2.0)>"Depth (m)"</text>
            </svg>
        </figure>
    }
}

/// The parametric sweep. Every cell is a full deterministic run, so any point
/// on this surface can be defended individually — which is the reason it is
/// a grid and not a Monte Carlo cloud.
#[component]
pub fn SweepChart(sweep: Sweep) -> impl IntoView {
    const WIDTH: f64 = 560.0;
    const HEIGHT: f64 = 420.0;
    const LEFT: f64 = 64.0;
    const RIGHT: f64 = 20.0;
    const TOP: f64 = 20.0;
    const BOTTOM: f64 = 48.0;

    let plot_width = WIDTH - LEFT - RIGHT;
    let plot_height = HEIGHT - TOP - BOTTOM;
    let cell_w = plot_width / (sweep.x.steps as f64);
    let cell_h = plot_height / (sweep.y.steps as f64);

    let x_scale = Scale::new(sweep.x.min, sweep.x.max, LEFT, WIDTH - RIGHT);
    let y_scale = Scale::new(sweep.y.min, sweep.y.max, HEIGHT - BOTTOM, TOP);

    let x_ticks = nice_ticks(sweep.x.min, sweep.x.max, 6);
    let y_ticks = nice_ticks(sweep.y.min, sweep.y.max, 5);

    let x_label = format!(
        "{}{}",
        sweep.x.parameter.label(),
        if sweep.x.parameter.unit().is_empty() {
            String::new()
        } else {
            format!(" ({})", sweep.x.parameter.unit())
        }
    );
    let y_label = format!(
        "{}{}",
        sweep.y.parameter.label(),
        if sweep.y.parameter.unit().is_empty() {
            String::new()
        } else {
            format!(" ({})", sweep.y.parameter.unit())
        }
    );

    let triggering = sweep.triggering_count();
    let total = sweep.cells.len();

    // Build the cells. Colour carries one meaning only: whether the cell
    // triggers. Opacity carries how far it is from the FS = 1 boundary, so
    // the boundary reads as a ridge rather than a hard edge.
    let mut rects = Vec::with_capacity(total);
    for y_index in 0..sweep.y.steps {
        for x_index in 0..sweep.x.steps {
            let Some(cell) = sweep.cell(x_index, y_index) else {
                continue;
            };
            let px = LEFT + (x_index as f64) * cell_w;
            let py = HEIGHT - BOTTOM - ((y_index + 1) as f64) * cell_h;

            let (class, opacity, label) = match cell.governing_fs {
                Some(fs) if fs.is_finite() => {
                    if fs <= 1.0 {
                        // Deeper red the further below 1.
                        let strength = ((1.0 - fs) / 0.6).clamp(0.12, 1.0);
                        ("sweep-trigger", strength, format!("FS {fs:.2}"))
                    } else {
                        let strength = ((fs - 1.0) / 1.5).clamp(0.10, 0.9);
                        ("sweep-clear", strength, format!("FS {fs:.2}"))
                    }
                }
                _ => ("sweep-void", 0.5, "not assessable".to_string()),
            };

            let x_value = sweep.x.value_at(x_index);
            let y_value = sweep.y.value_at(y_index);
            rects.push(view! {
                <rect class=class x=px y=py
                    width={cell_w + 0.5} height={cell_h + 0.5}
                    opacity=opacity>
                    <title>
                        {format!(
                            "{} {:.3}, {} {:.3} — {} · settlement {:.0} mm · LSN {:.1}",
                            sweep.x.parameter.label(), x_value,
                            sweep.y.parameter.label(), y_value,
                            label, cell.settlement_mm, cell.lsn,
                        )}
                    </title>
                </rect>
            });
        }
    }

    view! {
        <figure class="chart chart-sweep">
            <figcaption>
                "Parametric sweep — governing factor of safety"
                <span class="caption-note">
                    {format!("{triggering} of {total} combinations trigger")}
                </span>
            </figcaption>
            <svg
                viewBox=format!("0 0 {WIDTH} {HEIGHT}")
                role="img"
                aria-label="Governing factor of safety across a grid of two inputs"
            >
                {rects}

                {x_ticks.into_iter().map(|t| {
                    let px = x_scale.map(t);
                    view! {
                        <g class="tick">
                            <line x1=px y1={HEIGHT - BOTTOM} x2=px y2={HEIGHT - BOTTOM + 4.0} />
                            <text x=px y={HEIGHT - BOTTOM + 16.0} text-anchor="middle">
                                {format!("{t:.2}")}
                            </text>
                        </g>
                    }
                }).collect::<Vec<_>>()}

                {y_ticks.into_iter().map(|t| {
                    let py = y_scale.map(t);
                    view! {
                        <g class="tick">
                            <line x1={LEFT - 4.0} y1=py x2=LEFT y2=py />
                            <text x={LEFT - 8.0} y={py + 4.0} text-anchor="end">
                                {format!("{t:.2}")}
                            </text>
                        </g>
                    }
                }).collect::<Vec<_>>()}

                <rect class="sweep-frame" x=LEFT y=TOP
                    width=plot_width height=plot_height />

                <text class="axis-title" x={LEFT + plot_width / 2.0} y={HEIGHT - 8.0}
                    text-anchor="middle">{x_label}</text>
                <text class="axis-title" x=14.0 y={TOP + plot_height / 2.0}
                    text-anchor="middle"
                    transform=format!("rotate(-90 14 {})", TOP + plot_height / 2.0)>
                    {y_label}
                </text>
            </svg>
        </figure>
    }
}

#[component]
pub fn Warnings(analysis: Analysis) -> impl IntoView {
    if analysis.warnings.is_empty() {
        return ().into_any();
    }

    let mut seen: Vec<(&'static str, String, Severity, &'static str, usize)> = Vec::new();
    for warning in &analysis.warnings {
        let tag = warning.tag();
        if let Some(existing) = seen.iter_mut().find(|(t, _, _, _, _)| *t == tag) {
            existing.4 += 1;
        } else {
            seen.push((
                tag,
                warning.to_string(),
                warning.severity(),
                warning.citation(),
                1,
            ));
        }
    }
    seen.sort_by_key(|entry| core::cmp::Reverse(entry.2));

    view! {
        <div class="warnings">
            <h2>"Validity"</h2>
            <ul>
                {seen.into_iter().map(|(_, message, severity, citation, count)| {
                    let class = match severity {
                        Severity::Caution => "warning warning-caution",
                        Severity::Note => "warning warning-note",
                    };
                    view! {
                        <li class=class>
                            <p>{message}</p>
                            <p class="provenance">
                                {citation}
                                {(count > 1).then(|| format!(" · {count} depths"))}
                            </p>
                        </li>
                    }
                }).collect::<Vec<_>>()}
            </ul>
        </div>
    }
    .into_any()
}

/// The intermediates a practitioner would check by hand. Part of the output
/// contract, not a debug view.
#[component]
pub fn WorkingTable(analysis: Analysis) -> impl IntoView {
    view! {
        <details class="working">
            <summary>{format!("Working — {} depths", analysis.results.len())}</summary>
            <div class="table-scroll">
                <table>
                    <thead>
                        <tr>
                            <th>"z (m)"</th><th>"σv"</th><th>"σ'v"</th><th>"Ic"</th>
                            <th>"n"</th><th>"FC %"</th><th>"CN"</th><th>"qc1N"</th>
                            <th>"Δqc1N"</th><th>"qc1Ncs"</th><th>"rd"</th><th>"MSF"</th>
                            <th>"Kσ"</th><th>"CSR"</th><th>"CRR"</th><th>"FS"</th>
                            <th>"P_L"</th><th>"εv %"</th>
                        </tr>
                    </thead>
                    <tbody>
                        {analysis.results.iter().map(|r| {
                            let row_class = if !r.is_assessed() {
                                "row-excluded"
                            } else if r.triggers() {
                                "row-trigger"
                            } else {
                                ""
                            };
                            view! {
                                <tr class=row_class>
                                    <td>{format!("{:.2}", r.depth_m)}</td>
                                    <td>{format!("{:.1}", r.sigma_v_kpa)}</td>
                                    <td>{format!("{:.1}", r.sigma_v_eff_kpa)}</td>
                                    <td>{format!("{:.2}", r.ic)}</td>
                                    <td>{format!("{:.2}", r.n_exponent)}</td>
                                    <td>{format!("{:.0}", r.fines_content_pct)}</td>
                                    <td>{format!("{:.3}", r.c_n)}</td>
                                    <td>{format!("{:.1}", r.qc1n)}</td>
                                    <td>{format!("{:.1}", r.delta_qc1n)}</td>
                                    <td>{format!("{:.1}", r.qc1ncs)}</td>
                                    <td>{format!("{:.3}", r.rd)}</td>
                                    <td>{format!("{:.3}", r.msf)}</td>
                                    <td>{format!("{:.3}", r.k_sigma)}</td>
                                    <td>{format!("{:.3}", r.csr_75_1atm)}</td>
                                    <td>{format!("{:.3}", r.crr_75_1atm)}</td>
                                    <td>{match r.factor_of_safety {
                                        Some(fs) if fs.is_finite() => format!("{fs:.2}"),
                                        Some(_) => "∞".to_string(),
                                        None => "—".to_string(),
                                    }}</td>
                                    <td>{match r.probability {
                                        Some(p) => format!("{:.0}%", p * 100.0),
                                        None => "—".to_string(),
                                    }}</td>
                                    <td>{format!("{:.2}", r.volumetric_strain_pct)}</td>
                                </tr>
                            }
                        }).collect::<Vec<_>>()}
                    </tbody>
                </table>
            </div>
        </details>
    }
}
