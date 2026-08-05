// SPDX-License-Identifier: AGPL-3.0-only
//
// Times the JavaScript port of the sweep kernel in the same Chrome build the
// wasm benchmark uses, on the same workload.
//
// Usage:  node bench/run.mjs [path-to-chrome]
//
// The wasm counterpart is `app/tests/bench.rs`, run with
//   cargo test -p groma-app --target wasm32-unknown-unknown --test bench --release -- --nocapture

import { chromium } from 'playwright';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));
const kernelSource = readFileSync(join(here, 'kernel.js'), 'utf8');

// Must match app/tests/bench.rs exactly.
const READINGS = 200;
const STEPS = 40;
const REPEATS = 3;

const executablePath = process.argv[2] || undefined;
const browser = await chromium.launch({ executablePath });
const page = await browser.newPage();

const result = await page.evaluate(
  async ({ source, READINGS, STEPS, REPEATS }) => {
    // Load the kernel as a module in the page.
    const blob = new Blob([source], { type: 'text/javascript' });
    const url = URL.createObjectURL(blob);
    const mod = await import(url);

    const depths = new Float64Array(READINGS);
    const qcs = new Float64Array(READINGS);
    const fss = new Float64Array(READINGS);
    const u2s = new Float64Array(READINGS);
    for (let i = 1; i <= READINGS; i += 1) {
      depths[i - 1] = i * 0.1;
      qcs[i - 1] = 3.0 + (i % 17) * 0.35;
      fss[i - 1] = 25.0 + (i % 11) * 2.0;
      u2s[i - 1] = i * 0.4;
    }

    const base = {
      magnitude: 7.5,
      gammaAbove: 18.0,
      gammaBelow: 19.5,
      cFc: 0.0,
      icCutoff: 2.6,
      areaRatio: 0.8,
    };

    // One untimed pass, matching the Rust side.
    const warm = mod.sweep(depths, qcs, fss, u2s, base, STEPS);
    if (warm.length !== STEPS * STEPS) throw new Error('wrong cell count');

    let best = Infinity;
    for (let r = 0; r < REPEATS; r += 1) {
      const start = performance.now();
      const cells = mod.sweep(depths, qcs, fss, u2s, base, STEPS);
      const elapsed = performance.now() - start;
      if (cells.length !== STEPS * STEPS) throw new Error('wrong cell count');
      if (elapsed < best) best = elapsed;
    }

    // Return one cell so the results can be cross-checked against Rust.
    const sample = warm[Math.floor(warm.length / 2)];
    URL.revokeObjectURL(url);
    return { best, sample };
  },
  { source: kernelSource, READINGS, STEPS, REPEATS },
);

console.log(
  `GROMA_BENCH js   sweep ${STEPS}x${STEPS} over ${READINGS} readings: ` +
    `${result.best.toFixed(1)} ms (best of ${REPEATS})`,
);
console.log('  middle cell:', JSON.stringify(result.sample));

await browser.close();
