// SPDX-License-Identifier: AGPL-3.0-only
//
// A JavaScript port of the Groma sweep kernel, for benchmarking only.
//
// This exists so the README can state a measured number instead of asserting
// that "written in Rust" is a user-facing benefit. It is a faithful port of
// the same equations in `core/src/bi2014.rs`, `robertson2009.rs`,
// `settlement.rs` and `analysis.rs`: same fixed-point loops, same tolerances,
// same iteration caps, same order of operations. It is idiomatic JavaScript
// written to be fast, not deliberately hobbled — flat arrays, no allocation
// in the inner loop, monomorphic call sites.
//
// It is NOT part of the application and is never shipped.

const P_A = 101.3;
const GAMMA_W = 9.81;
const QC1NCS_MIN = 21.0;
const QC1NCS_MAX = 254.0;
const C_N_MAX = 1.7;
const K_SIGMA_MAX = 1.1;
const C_SIGMA_MAX = 0.3;
const MSF_MAX_CAP = 2.2;
const C_O_DETERMINISTIC = 2.8;

const AT_7_5 = Math.exp(-7.5 / 4);
const AT_5_25 = Math.exp(-5.25 / 4);

function clamp(v, lo, hi) {
  return v < lo ? lo : v > hi ? hi : v;
}

function rd(z, m) {
  const alpha = -1.012 - 1.126 * Math.sin(z / 11.73 + 5.133);
  const beta = 0.106 + 0.118 * Math.sin(z / 11.28 + 5.142);
  return Math.exp(alpha + beta * m);
}

function msfMax(q) {
  const raw = 1.09 + Math.pow(q / 180, 3);
  return raw < MSF_MAX_CAP ? raw : MSF_MAX_CAP;
}

function msf(m, mMax) {
  return 1 + (mMax - 1) * ((Math.exp(-m / 4) - AT_7_5) / (AT_5_25 - AT_7_5));
}

function cN(sigmaEff, q) {
  if (sigmaEff <= 0) return C_N_MAX;
  const qc = clamp(q, QC1NCS_MIN, QC1NCS_MAX);
  const m = 1.338 - 0.249 * Math.pow(qc, 0.264);
  const v = Math.pow(P_A / sigmaEff, m);
  return v < C_N_MAX ? v : C_N_MAX;
}

function cSigma(q) {
  const qc = clamp(q, QC1NCS_MIN, QC1NCS_MAX);
  const denom = 37.3 - 8.27 * Math.pow(qc, 0.264);
  if (denom <= 0) return C_SIGMA_MAX;
  const v = 1 / denom;
  return v < C_SIGMA_MAX ? v : C_SIGMA_MAX;
}

function kSigma(sigmaEff, q) {
  if (sigmaEff <= 0) return K_SIGMA_MAX;
  const v = 1 - cSigma(q) * Math.log(sigmaEff / P_A);
  return v < K_SIGMA_MAX ? v : K_SIGMA_MAX;
}

function deltaQc1n(qc1n, fc) {
  const f = clamp(fc, 0, 100);
  const d = f + 2;
  return (11.9 + qc1n / 14.6) * Math.exp(1.63 - 9.7 / d - Math.pow(15.7 / d, 2));
}

function crrDeterministic(q) {
  const poly =
    q / 113 + Math.pow(q / 1000, 2) - Math.pow(q / 140, 3) + Math.pow(q / 137, 4);
  return Math.exp(poly - C_O_DETERMINISTIC);
}

function icFromQF(Q, F) {
  if (!(Q > 0) || !(F > 0)) return NaN;
  const a = 3.47 - Math.log10(Q);
  const b = 1.22 + Math.log10(F);
  return Math.sqrt(a * a + b * b);
}

function stressExponent(ic, sigmaEff) {
  return clamp(0.381 * ic + 0.05 * (sigmaEff / P_A) - 0.15, 0.5, 1.0);
}

// Coupled Ic / n fixed point, same tolerance and cap as the Rust version.
function solveIc(qt, fs, sigmaV, sigmaEff) {
  let n = 0.5;
  for (let i = 0; i < 100; i += 1) {
    const Q = ((qt - sigmaV) / P_A) * Math.pow(P_A / sigmaEff, n);
    const F = (100 * fs) / (qt - sigmaV);
    const ic = icFromQF(Q, F);
    if (!Number.isFinite(ic)) return null;
    const next = stressExponent(ic, sigmaEff);
    const change = Math.abs(next - n);
    n = next;
    if (change < 1e-8) return ic;
  }
  return null;
}

function fcFromIc(ic, cFc) {
  return clamp(80 * (ic + cFc) - 137, 0, 100);
}

const LEVELS = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 2.0];

function strainAtLevel(level, q) {
  if (level <= 0.5) return 102 * Math.pow(q, -0.82);
  if (level === 0.6)
    return q <= 147 ? 102 * Math.pow(q, -0.82) : 2411 * Math.pow(q, -1.45);
  if (level === 0.7)
    return q <= 110 ? 102 * Math.pow(q, -0.82) : 1701 * Math.pow(q, -1.42);
  if (level === 0.8)
    return q <= 80 ? 102 * Math.pow(q, -0.82) : 1690 * Math.pow(q, -1.46);
  if (level === 0.9)
    return q <= 60 ? 102 * Math.pow(q, -0.82) : 1430 * Math.pow(q, -1.48);
  if (level === 1.0) return 64 * Math.pow(q, -0.93);
  if (level === 1.1) return 11 * Math.pow(q, -0.65);
  if (level === 1.2) return 9.7 * Math.pow(q, -0.69);
  if (level === 1.3) return 7.6 * Math.pow(q, -0.71);
  return 0;
}

function monotoneStrainAtLevel(level, q) {
  let cap = Infinity;
  for (const candidate of LEVELS) {
    if (candidate > level) break;
    const v = strainAtLevel(candidate, q);
    if (v < cap) cap = v;
  }
  const own = strainAtLevel(level, q);
  return own < cap ? own : cap;
}

function volumetricStrainPct(fs, q0) {
  const q = clamp(q0, 33, 200);
  if (fs <= 0.5) return monotoneStrainAtLevel(0.5, q);
  if (fs >= 2.0) return 0;
  let lower = 0.5;
  let upper = 2.0;
  for (const level of LEVELS) {
    if (level <= fs && level > lower) lower = level;
    if (level >= fs && level < upper) upper = level;
  }
  const atLower = monotoneStrainAtLevel(lower, q);
  if (Math.abs(upper - lower) < Number.EPSILON) return atLower;
  const atUpper = monotoneStrainAtLevel(upper, q);
  return atLower + ((fs - lower) / (upper - lower)) * (atUpper - atLower);
}

/**
 * One complete analysis of a sounding. Returns the governing factor of
 * safety and the reconsolidation settlement, matching what the sweep keeps.
 */
function analyse(depths, qcs, fss, u2s, inputs) {
  const n = depths.length;
  const wt = Math.max(inputs.waterTable, 0);
  let governing = Infinity;
  let settlementM = 0;

  for (let i = 0; i < n; i += 1) {
    const z = depths[i];
    const sigmaV =
      z <= wt
        ? inputs.gammaAbove * z
        : inputs.gammaAbove * wt + inputs.gammaBelow * (z - wt);
    const u0 = GAMMA_W * Math.max(z - wt, 0);
    const sigmaEff = sigmaV - u0;
    if (sigmaEff <= 0) return null;

    const qcKpa = qcs[i] * 1000;
    const qt = u2s ? qcKpa + u2s[i] * (1 - inputs.areaRatio) : qcKpa;

    const ic = solveIc(qt, fss[i], sigmaV, sigmaEff);
    if (ic === null) continue;

    const excluded = z <= wt || ic > inputs.icCutoff;
    const fc = fcFromIc(ic, inputs.cFc);

    // Equivalent clean sand fixed point.
    const qcNorm = qt / P_A;
    let q = qcNorm;
    for (let pass = 0; pass < 200; pass += 1) {
      const c = cN(sigmaEff, q);
      const qc1n = c * qcNorm;
      const next = qc1n + deltaQc1n(qc1n, fc);
      const change = Math.abs(next - q);
      q = next;
      if (change < 1e-8) break;
    }

    if (excluded) continue;

    const r = rd(z, inputs.magnitude);
    const ms = msf(inputs.magnitude, msfMax(q));
    const ks = kSigma(sigmaEff, q);
    const csr = 0.65 * (sigmaV / sigmaEff) * inputs.aMax * r * (1 / (ms * ks));
    const crr = crrDeterministic(q);
    const fs = csr > 0 ? crr / csr : Infinity;
    if (Number.isFinite(fs) && fs < governing) governing = fs;

    // Half-interval thickness, same as the Rust integrator.
    const top = i === 0 ? 0 : (z + depths[i - 1]) / 2;
    const bottom =
      i === n - 1
        ? i === 0
          ? z
          : z + (z - depths[i - 1]) / 2
        : (z + depths[i + 1]) / 2;
    const thickness = Math.max(bottom - top, 0);
    settlementM += (volumetricStrainPct(fs, q) / 100) * thickness;
  }

  return {
    governingFs: Number.isFinite(governing) ? governing : null,
    settlementMm: settlementM * 1000,
  };
}

/** Run the full parametric sweep. */
export function sweep(depths, qcs, fss, u2s, base, steps) {
  const cells = new Array(steps * steps);
  for (let yi = 0; yi < steps; yi += 1) {
    const waterTable = 0 + (8 - 0) * (yi / (steps - 1));
    for (let xi = 0; xi < steps; xi += 1) {
      const aMax = 0.05 + (0.6 - 0.05) * (xi / (steps - 1));
      cells[yi * steps + xi] = analyse(depths, qcs, fss, u2s, {
        ...base,
        aMax,
        waterTable,
      });
    }
  }
  return cells;
}

export { analyse, volumetricStrainPct, crrDeterministic, rd, msf, msfMax, cN, kSigma };
