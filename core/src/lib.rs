// SPDX-License-Identifier: AGPL-3.0-only

//! Groma core engine.
//!
//! CPT-based liquefaction triggering after Boulanger & Idriss (2014),
//! *CPT and SPT based liquefaction triggering procedures*, Report No.
//! UCD/CGM-14/01, Center for Geotechnical Modeling, University of
//! California, Davis. Equation numbers in this crate refer to that report.
//!
//! This crate is pure Rust with no dependencies and no knowledge of the DOM.
//! Every calculation lives here so that it can be tested natively at speed.
//!
//! A panic in wasm aborts the module and freezes the page with no error the
//! user can act on: there is no unwinding and no recovery. Every fallible
//! path therefore returns [`Result`] with a typed error, and user input never
//! reaches an unwrap.

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
// Tests assert, index fixtures and unwrap known-good values deliberately.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod analysis;
pub mod bi2014;
pub mod chart;
pub mod error;
pub mod export;
pub mod parse;
pub mod robertson2009;
pub mod settlement;
pub mod share;
pub mod stats;
pub mod sweep;
pub mod warning;

pub use analysis::{analyse, Analysis, CptReading, DepthResult, Exclusion, SiteInputs};
pub use error::CoreError;
pub use warning::{Severity, Warning};

/// Method provenance, emitted into every export so a result can be defended.
pub const METHOD_NAME: &str = "Boulanger & Idriss (2014) CPT-based liquefaction triggering";
/// The specific edition implemented.
pub const METHOD_EDITION: &str = "Report UCD/CGM-14/01, April 2014";
/// Application version, from the crate manifest.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Atmospheric pressure reference, kPa. B&I 2014 uses Pa = 101.3 kPa.
pub const P_A_KPA: f64 = 101.3;
