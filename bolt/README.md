<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# bolt.new shell

This directory is a static host for the prebuilt Groma bundle. **It contains
no Rust and it does not build any Rust.**

That is not a stylistic choice. bolt.new runs on StackBlitz WebContainer,
which executes JavaScript and WebAssembly only. `rustc`, `cargo`, `trunk` and
`wasm-bindgen-cli` are native binaries; they will not install or run there.
The wasm is built by GitHub Actions (or locally with `trunk build --release`)
and the output is committed to `dist/` at the repository root.

## Refreshing it

From the repository root, after a `trunk build --release`:

```sh
node bolt/sync.mjs
```

That copies `dist/*.wasm`, `dist/*.js` and `dist/*.css` into `bolt/public/`
and `dist/index.html` to `bolt/index.html`. The filenames are content-hashed
by Trunk, so stale assets are removed rather than accumulating.

## Running it

```sh
cd bolt
npm install
npm run dev
```

`vite` is the only dependency, and it is only serving files.

## If this is more trouble than it is worth

GitHub Pages is the primary deployment and is wired up in
`.github/workflows/build.yml`. This shell exists so the project can be opened
and previewed in bolt.new; nothing depends on it. Delete the directory and
the project is unaffected.
