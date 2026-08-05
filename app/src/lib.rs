// SPDX-License-Identifier: AGPL-3.0-only

//! Groma — CPT liquefaction triggering.
//!
//! This crate owns the DOM and as little else as it can get away with. Every
//! number on screen was computed in `groma-core`, every warning string came
//! from there, and every exported file was serialised there: the UI renders
//! decisions, it does not make them.
//!
//! It is built as a library with a thin binary on top, rather than a bare
//! binary, so that the browser-boundary tests in `tests/boundary.rs` can
//! reach [`platform`]. An integration test cannot import from a `main.rs`.

pub mod app;
pub mod platform;
pub mod views;
