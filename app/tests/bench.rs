// SPDX-License-Identifier: AGPL-3.0-only

//! Timing the sweep kernel in a real browser.
//!
//! The counterpart is `bench/kernel.js`, a faithful JavaScript port of the
//! same equations, timed in the same Chrome build via Playwright. Running
//! both in the same browser is the only comparison worth making: native Rust
//! against Node would flatter wasm, and wasm against Node would compare two
//! different engines.
//!
//! This exists so the README can quote a measured number rather than assert
//! that "written in Rust" is a benefit the user experiences.
//!
//! Run with:
//!
//! ```text
//! cargo test -p groma-app --target wasm32-unknown-unknown --test bench -- --nocapture
//! ```

#![cfg(target_arch = "wasm32")]

use groma_core::analysis::{CptReading, SiteInputs};
use groma_core::sweep::{self, Axis, Parameter};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

/// Must match the workload in `bench/kernel.js`.
const READINGS: usize = 200;
const STEPS: usize = 40;
const REPEATS: usize = 3;

fn profile() -> Vec<CptReading> {
    (1..=READINGS)
        .map(|i| CptReading {
            depth_m: (i as f64) * 0.1,
            qc_mpa: 3.0 + ((i % 17) as f64) * 0.35,
            fs_kpa: 25.0 + ((i % 11) as f64) * 2.0,
            u2_kpa: Some((i as f64) * 0.4),
        })
        .collect()
}

#[wasm_bindgen_test]
fn time_the_sweep_in_the_browser() {
    let readings = profile();
    let base = SiteInputs::default();

    let run = || {
        sweep::sweep(
            &readings,
            base,
            Axis {
                parameter: Parameter::PeakAcceleration,
                min: 0.05,
                max: 0.6,
                steps: STEPS,
            },
            Axis {
                parameter: Parameter::WaterTable,
                min: 0.0,
                max: 8.0,
                steps: STEPS,
            },
        )
        .expect("sweep should succeed")
    };

    // One untimed pass so the comparison is steady-state, matching what the
    // JavaScript side does.
    let warm = run();
    assert_eq!(warm.cells.len(), STEPS * STEPS);

    let mut best = f64::INFINITY;
    for _ in 0..REPEATS {
        let start = js_sys::Date::now();
        let result = run();
        let elapsed = js_sys::Date::now() - start;
        assert_eq!(result.cells.len(), STEPS * STEPS);
        if elapsed < best {
            best = elapsed;
        }
    }

    // Print the middle cell so the JavaScript port can be checked against
    // this rather than assumed equivalent. Benchmarking two implementations
    // that compute different things measures nothing.
    let middle = warm
        .cells
        .get(warm.cells.len() / 2)
        .copied()
        .expect("a middle cell");

    web_sys::console::log_1(
        &format!(
            "GROMA_BENCH wasm sweep {STEPS}x{STEPS} over {READINGS} readings: {best:.1} ms \
             (best of {REPEATS})"
        )
        .into(),
    );
    web_sys::console::log_1(
        &format!(
            "GROMA_BENCH wasm middle cell: governingFs={:?} settlementMm={:.6}",
            middle.governing_fs, middle.settlement_mm
        )
        .into(),
    );

    // Not an assertion about speed, only that the workload actually ran.
    assert!(best.is_finite());
}

/// Isolate the transcendental functions.
///
/// The sweep kernel is dominated by `powf`, `exp`, `ln` and `sin`. V8 calls
/// the host's optimised math routines for these; wasm has no host math and
/// must carry its own compiled implementations. If wasm loses here, that
/// explains the whole-kernel result rather than leaving it a mystery.
#[wasm_bindgen_test]
fn time_the_transcendental_functions() {
    const ITERATIONS: usize = 2_000_000;

    let mut accumulator = 0.0_f64;
    let start = js_sys::Date::now();
    for i in 0..ITERATIONS {
        let x = 21.0 + ((i % 233) as f64);
        accumulator += x.powf(0.264);
    }
    let powf_ms = js_sys::Date::now() - start;

    let start = js_sys::Date::now();
    for i in 0..ITERATIONS {
        let x = -((i % 97) as f64) * 0.01;
        accumulator += x.exp();
    }
    let exp_ms = js_sys::Date::now() - start;

    web_sys::console::log_1(
        &format!(
            "GROMA_BENCH wasm powf x{ITERATIONS}: {powf_ms:.1} ms; \
             exp x{ITERATIONS}: {exp_ms:.1} ms (checksum {accumulator:.3})"
        )
        .into(),
    );
    assert!(accumulator.is_finite());
}
