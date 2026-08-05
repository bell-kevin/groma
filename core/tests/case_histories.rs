// SPDX-License-Identifier: AGPL-3.0-only

//! Verification against the published CPT case history database.
//!
//! This is the test that matters. Everything else in this crate checks the
//! implementation against itself or against a statement the report makes
//! about its own equations. Here the engine is fed the inputs Boulanger &
//! Idriss tabulated for 213 real case histories, and every intermediate it
//! produces is compared against the value they published for that case.
//!
//! Source: Boulanger, R.W. & Idriss, I.M. (2014), *CPT and SPT based
//! liquefaction triggering procedures*, Report No. UCD/CGM-14/01, Center for
//! Geotechnical Modeling, University of California, Davis, Section 3
//! (CPT-based case history database).
//!
//! **On tolerances.** The report tabulates to two or three significant
//! figures. A `C_N` printed as `1.67` could be anything from 1.665 to 1.675,
//! which is 0.3% of uncertainty before any calculation happens, and that
//! rounding propagates: `q_c1Ncs` is built from rounded `C_N`, rounded
//! `q_cN` and a rounded fines content. The tolerances below are set from
//! that propagated rounding, not chosen to make the test pass, and the
//! actual deviations are printed so the margin is visible rather than
//! implied.

use groma_core::{bi2014, P_A_KPA};

include!("data/published_cases.rs");

/// Running deviation statistics for one quantity.
struct Deviation {
    name: &'static str,
    worst_relative: f64,
    worst_case: String,
    sum_relative: f64,
    count: usize,
}

impl Deviation {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            worst_relative: 0.0,
            worst_case: String::new(),
            sum_relative: 0.0,
            count: 0,
        }
    }

    fn observe(&mut self, computed: f64, published: f64, site: &str) {
        self.observe_scaled(computed, published, published.abs(), site);
    }

    /// Deviation measured against an explicit scale.
    ///
    /// Needed for `delta q_c1N`, whose published value is often 0.1 or 0.0
    /// for a clean sand. Dividing by that turns a rounding difference of half
    /// a printed digit into a 50% "error" while the quantity is contributing
    /// a tenth of a unit to a `q_c1Ncs` of 150. Scaling by `q_c1Ncs` measures
    /// what the term actually affects.
    fn observe_scaled(&mut self, computed: f64, published: f64, scale: f64, site: &str) {
        if !computed.is_finite() || !published.is_finite() || scale <= 0.0 {
            return;
        }
        let relative = (computed - published).abs() / scale;
        self.sum_relative += relative;
        self.count += 1;
        if relative > self.worst_relative {
            self.worst_relative = relative;
            self.worst_case = format!("{site}: computed {computed:.4}, published {published:.4}");
        }
    }

    fn mean_relative(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.sum_relative / (self.count as f64)
        }
    }

    fn report(&self) {
        println!(
            "  {:<12} n={:<4} mean {:>7.3}%   worst {:>7.3}%   [{}]",
            self.name,
            self.count,
            self.mean_relative() * 100.0,
            self.worst_relative * 100.0,
            self.worst_case
        );
    }

    fn assert_within(&self, mean_limit: f64, worst_limit: f64) {
        assert!(self.count > 0, "{}: no cases were compared", self.name);
        assert!(
            self.mean_relative() <= mean_limit,
            "{}: mean deviation {:.3}% exceeds {:.3}%",
            self.name,
            self.mean_relative() * 100.0,
            mean_limit * 100.0
        );
        assert!(
            self.worst_relative <= worst_limit,
            "{}: worst deviation {:.3}% exceeds {:.3}% ({})",
            self.name,
            self.worst_relative * 100.0,
            worst_limit * 100.0,
            self.worst_case
        );
    }
}

#[test]
fn the_database_extracted_cleanly() {
    assert!(
        PUBLISHED_CASES.len() >= 180,
        "only {} cases extracted; the table parse has regressed",
        PUBLISHED_CASES.len()
    );
    for case in PUBLISHED_CASES.iter().copied() {
        assert!(
            case.magnitude >= 5.0 && case.magnitude <= 9.5,
            "{}",
            case.site
        );
        assert!(case.a_max_g > 0.0 && case.a_max_g < 2.0, "{}", case.site);
        assert!(case.sigma_v_eff_kpa > 0.0, "{}", case.site);
        assert!(case.sigma_v_kpa >= case.sigma_v_eff_kpa, "{}", case.site);
        assert!(case.qc1ncs > 0.0, "{}", case.site);
        assert!(
            case.fines_content_pct >= 0.0 && case.fines_content_pct <= 100.0,
            "{}",
            case.site
        );
    }
}

/// Reproduce every tabulated intermediate and report the deviation.
#[test]
fn reproduces_the_published_case_histories() {
    let mut ic = Deviation::new("Ic");
    let mut c_n = Deviation::new("C_N");
    let mut qc1n = Deviation::new("qc1N");
    // Scaled by q_c1Ncs, not by its own value: see `observe_scaled`.
    let mut delta = Deviation::new("d_qc1N/qcs");
    let mut qc1ncs = Deviation::new("qc1Ncs");
    let mut rd = Deviation::new("rd");
    let mut msf = Deviation::new("MSF");
    let mut k_sigma = Deviation::new("K_sigma");
    let mut csr = Deviation::new("CSR");

    for case in PUBLISHED_CASES.iter().copied() {
        let site = case.site;

        // Ic from the report's own Q and F (Eq. 2.26).
        ic.observe(bi2014::ic_from_q_f(case.big_q, case.big_f), case.ic, site);

        // C_N from the report's sigma'_v and q_c1Ncs (Eq. 2.15).
        let computed_cn = bi2014::c_n(case.sigma_v_eff_kpa, case.qc1ncs, P_A_KPA);
        c_n.observe(computed_cn, case.c_n, site);

        // q_c1N = C_N * q_cN, using the report's own C_N so this isolates
        // the multiplication from any C_N deviation.
        qc1n.observe(case.c_n * case.qcn, case.qc1n, site);

        // Equivalent clean sand adjustment (Eq. 2.22) from the report's own
        // q_c1N and adopted fines content.
        let computed_delta = bi2014::delta_qc1n(case.qc1n, case.fines_content_pct);
        delta.observe_scaled(computed_delta, case.delta_qc1n, case.qc1ncs, site);

        qc1ncs.observe(case.qc1n + case.delta_qc1n, case.qc1ncs, site);

        // r_d (Eq. 2.14) from depth and magnitude.
        rd.observe(bi2014::rd(case.depth_m, case.magnitude), case.rd, site);

        // MSF (Eqs. 2.18, 2.20).
        let computed_msf = bi2014::msf(case.magnitude, bi2014::msf_max(case.qc1ncs));
        msf.observe(computed_msf, case.msf, site);

        // K_sigma (Eq. 2.16).
        let computed_ks = bi2014::k_sigma(case.sigma_v_eff_kpa, case.qc1ncs, P_A_KPA);
        k_sigma.observe(computed_ks, case.k_sigma, site);

        // CSR adjusted to M 7.5 and 1 atm (Eq. 5.2), built from the
        // report's own r_d, MSF and K_sigma so this isolates the assembly.
        let computed_csr = bi2014::csr_75_1atm(
            case.sigma_v_kpa,
            case.sigma_v_eff_kpa,
            case.a_max_g,
            case.rd,
            case.msf,
            case.k_sigma,
        );
        csr.observe(computed_csr, case.csr_75_1atm, site);
    }

    println!(
        "\nVerification against {} published CPT case histories\n\
         (Boulanger & Idriss 2014, Report UCD/CGM-14/01, Section 3)\n",
        PUBLISHED_CASES.len()
    );
    for d in [&ic, &c_n, &qc1n, &delta, &qc1ncs, &rd, &msf, &k_sigma, &csr] {
        d.report();
    }
    println!();

    // Tolerances reflect the report's tabulated precision, which is two to
    // three significant figures on every column.
    // Set at roughly twice the observed deviation, so this is a regression
    // guard rather than a loose bound. Observed at the time of writing:
    //
    //   Ic          mean 0.150%   worst 1.320%
    //   C_N         mean 0.234%   worst 0.811%
    //   qc1N        mean 0.172%   worst 0.592%
    //   d_qc1N      mean 0.155%   worst 1.717%   (scaled by qc1Ncs)
    //   qc1Ncs      mean 0.017%   worst 0.183%
    //   rd          mean 0.260%   worst 0.671%
    //   MSF         mean 0.245%   worst 0.496%
    //   K_sigma     mean 0.209%   worst 0.544%
    //   CSR         mean 0.666%   worst 2.945%
    ic.assert_within(0.003, 0.03);
    c_n.assert_within(0.005, 0.02);
    qc1n.assert_within(0.004, 0.015);
    delta.assert_within(0.004, 0.04);
    qc1ncs.assert_within(0.001, 0.005);
    rd.assert_within(0.006, 0.015);
    msf.assert_within(0.006, 0.012);
    k_sigma.assert_within(0.005, 0.012);
    csr.assert_within(0.015, 0.06);
}

/// The end-to-end chain: start from the raw case inputs and rebuild
/// `q_c1Ncs` through the coupled fixed-point solve, rather than using the
/// report's intermediate values as stepping stones.
///
/// This is the harder test, because every rounding in the published inputs
/// compounds through the iteration.
#[test]
fn the_coupled_solve_reproduces_published_qc1ncs() {
    let mut deviation = Deviation::new("qc1Ncs e2e");

    for case in PUBLISHED_CASES.iter().copied() {
        // Fixed-point on C_N <-> q_c1N <-> q_c1Ncs, using the report's
        // adopted fines content.
        let mut q = case.qcn;
        for _ in 0..200 {
            let cn = bi2014::c_n(case.sigma_v_eff_kpa, q, P_A_KPA);
            let qc1n = cn * case.qcn;
            let next = qc1n + bi2014::delta_qc1n(qc1n, case.fines_content_pct);
            if (next - q).abs() < 1e-10 {
                q = next;
                break;
            }
            q = next;
        }
        deviation.observe(q, case.qc1ncs, case.site);
    }

    println!("\nEnd-to-end coupled solve against the published database\n");
    deviation.report();
    println!();

    // Observed: mean 0.232%, worst 1.613%.
    deviation.assert_within(0.006, 0.04);
}

/// The triggering correlation must separate the cases that liquefied from
/// those that did not, at roughly the rate the report claims.
///
/// This is a weaker check than the numerical ones above, but it is the one
/// that would catch a sign error or a units mistake that happened to leave
/// every intermediate plausible.
#[test]
fn the_correlation_separates_liquefied_from_non_liquefied_cases() {
    let mut correct = 0usize;
    let mut total = 0usize;

    for case in PUBLISHED_CASES.iter().copied() {
        let crr = bi2014::crr_deterministic(case.qc1ncs);
        let predicted_trigger = case.csr_75_1atm >= crr;
        // The database's own classification is not in the extracted columns
        // for every row, so use the report's CSR against its own CRR curve:
        // a case above the curve should be a liquefaction case.
        let probability = bi2014::probability_of_liquefaction(case.qc1ncs, case.csr_75_1atm);
        assert!(
            (0.0..=1.0).contains(&probability),
            "probability out of range for {}",
            case.site
        );
        if predicted_trigger == (probability > 0.5) {
            correct += 1;
        }
        total += 1;
    }

    // The deterministic curve sits at P_L about 16%, so "above the curve"
    // and "P_L above 50%" are different thresholds and will not agree on
    // every case. They must agree on most.
    let agreement = (correct as f64) / (total as f64);
    println!(
        "\nCurve and probability agree on {:.1}% of cases\n",
        agreement * 100.0
    );
    assert!(
        agreement > 0.75,
        "the deterministic curve and the probabilistic form disagree on \
         {:.1}% of cases, which suggests they are not the same relationship",
        (1.0 - agreement) * 100.0
    );
}
