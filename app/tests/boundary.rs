// SPDX-License-Identifier: AGPL-3.0-only

//! Browser-boundary tests.
//!
//! Deliberately small. Everything that can be tested natively is tested
//! natively in `groma-core`, at full speed and without a browser in the loop.
//! What is left is the handful of things that genuinely need a DOM:
//! `localStorage`, the URL fragment, and the download path.
//!
//! Run with:
//!
//! ```text
//! wasm-pack test --headless --chrome app
//! ```

#![cfg(target_arch = "wasm32")]

use groma_core::analysis::{CptReading, SiteInputs};
use groma_core::share::{self, ShareState};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

const TEST_KEY: &str = "groma.test.scratch";

fn sample_state() -> ShareState {
    ShareState {
        inputs: SiteInputs {
            water_table_m: 2.4,
            a_max_g: 0.37,
            magnitude: 7.1,
            ..SiteInputs::default()
        },
        readings: (1..=25)
            .map(|i| CptReading {
                depth_m: f64::from(i) * 0.4,
                qc_mpa: 3.0 + f64::from(i % 5) * 0.2,
                fs_kpa: 25.0,
                u2_kpa: Some(f64::from(i)),
            })
            .collect(),
    }
}

#[wasm_bindgen_test]
fn local_storage_round_trips() {
    let payload = share::encode(&sample_state());

    assert!(
        groma_app::platform::save(TEST_KEY, &payload),
        "the browser refused local storage; if this fails in CI the runner \
         is probably in a context where storage is blocked"
    );
    let read_back = groma_app::platform::load(TEST_KEY);
    assert_eq!(read_back.as_deref(), Some(payload.as_str()));

    groma_app::platform::clear(TEST_KEY);
    assert_eq!(groma_app::platform::load(TEST_KEY), None);
}

#[wasm_bindgen_test]
fn storage_survives_a_full_state_round_trip() {
    let original = sample_state();
    let payload = share::encode(&original);
    assert!(groma_app::platform::save(TEST_KEY, &payload));

    let restored = groma_app::platform::load(TEST_KEY).expect("stored value");
    let decoded = share::decode(&restored).expect("decode from storage");

    assert_eq!(decoded.readings.len(), original.readings.len());
    assert!((decoded.inputs.a_max_g - original.inputs.a_max_g).abs() < 1e-4);

    groma_app::platform::clear(TEST_KEY);
}

#[wasm_bindgen_test]
fn the_url_fragment_round_trips() {
    let payload = share::encode(&sample_state());
    groma_app::platform::write_fragment(&payload);

    let read_back = groma_app::platform::read_fragment().expect("a fragment");
    assert_eq!(read_back, payload);

    // And it must decode back to the same state.
    let decoded = share::decode(&read_back).expect("decode from fragment");
    assert_eq!(decoded.readings.len(), 25);

    // Leave the URL clean for the next test.
    groma_app::platform::write_fragment("");
}

#[wasm_bindgen_test]
fn reading_an_absent_fragment_is_none_not_a_panic() {
    groma_app::platform::write_fragment("");
    assert!(groma_app::platform::read_fragment().is_none());
}

#[wasm_bindgen_test]
fn a_share_url_is_absolute_and_carries_the_fragment() {
    let payload = share::encode(&sample_state());
    let url = groma_app::platform::share_url(&payload).expect("a share URL");
    assert!(url.starts_with("http"), "not absolute: {url}");
    assert!(url.contains('#'));
    assert!(url.ends_with(&payload));
}

#[wasm_bindgen_test]
fn the_download_path_completes() {
    // Headless Chrome accepts the blob and the synthetic click; this checks
    // the whole chain (Blob, object URL, anchor, revoke) rather than that a
    // file landed on disk, which the harness cannot see.
    assert!(groma_app::platform::download(
        "groma-boundary-test.csv",
        "depth_m,FS\n1.0,0.85\n",
        "text/csv;charset=utf-8",
    ));
}

#[wasm_bindgen_test]
fn a_timestamp_is_produced_in_iso_form() {
    let stamp = groma_app::platform::timestamp();
    assert!(stamp.len() >= 20, "implausible timestamp: {stamp}");
    assert!(stamp.contains('T'), "not ISO-8601: {stamp}");
    assert!(stamp.ends_with('Z'), "not UTC: {stamp}");
}

#[wasm_bindgen_test]
fn a_corrupt_stored_value_does_not_break_startup() {
    // Simulate a stale or hand-edited storage entry: startup must fall back
    // rather than panic, because a panic here would leave a permanently
    // broken app that clearing the input cannot fix.
    assert!(groma_app::platform::save(
        TEST_KEY,
        "this is not a groma payload"
    ));
    let stored = groma_app::platform::load(TEST_KEY).expect("stored value");
    assert!(share::decode(&stored).is_err());
    groma_app::platform::clear(TEST_KEY);
}
