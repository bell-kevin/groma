// SPDX-License-Identifier: AGPL-3.0-only
//
// Copies the prebuilt bundle from dist/ into the bolt.new shell.
//
// Trunk content-hashes the filenames, so old assets are removed rather than
// left to accumulate. Run from the repository root after `trunk build
// --release` in app/.

import {
  readdirSync,
  rmSync,
  mkdirSync,
  copyFileSync,
  existsSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');
const dist = join(root, 'dist');
const publicDir = join(here, 'public');

if (!existsSync(dist)) {
  console.error(
    'dist/ does not exist. Build it first:\n' +
      '  cd app && trunk build --release',
  );
  process.exit(1);
}

const entries = readdirSync(dist);
const indexHtml = entries.find((f) => f === 'index.html');
if (!indexHtml) {
  console.error('dist/index.html is missing; the build did not complete.');
  process.exit(1);
}

// Clear stale hashed assets.
rmSync(publicDir, { recursive: true, force: true });
mkdirSync(publicDir, { recursive: true });

let copied = 0;
for (const name of entries) {
  if (name === 'index.html') continue;
  copyFileSync(join(dist, name), join(publicDir, name));
  copied += 1;
}
// Trunk emits its bootstrap as an *inline* module script. Vite rewrites
// inline module scripts into a virtual `?html-proxy` module and then tries to
// resolve the import at transform time — which fails with a 500, because the
// generated glue lives in public/ and has no existence until it is served.
// The page loads with a 200 and renders nothing, which is exactly the
// failure mode that is invisible without opening the console.
//
// Moving the same code to a file in public/ sidesteps it: Vite serves
// public/ verbatim, so the browser resolves the import itself at runtime.
// Nothing about the Rust build changes.
const html = readFileSync(join(dist, 'index.html'), 'utf8');
const inlineScript = /<script type="module">([\s\S]*?)<\/script>/;
const match = html.match(inlineScript);

if (match) {
  writeFileSync(join(publicDir, 'boot.js'), `${match[1].trim()}\n`, 'utf8');
  const rewritten = html.replace(
    inlineScript,
    '<script type="module" src="./boot.js"></script>',
  );
  writeFileSync(join(here, 'index.html'), rewritten, 'utf8');
  console.log(
    `synced ${copied} asset(s) to bolt/public/, extracted boot.js, ` +
      'and wrote bolt/index.html',
  );
} else {
  // Trunk changed its output shape. Copy verbatim and say so, rather than
  // silently shipping something that will not boot.
  copyFileSync(join(dist, 'index.html'), join(here, 'index.html'));
  console.warn(
    'WARNING: no inline module script found in dist/index.html. Copied it ' +
      'verbatim, but Vite may fail to serve it. Check the browser console.',
  );
}
