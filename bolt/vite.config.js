// SPDX-License-Identifier: AGPL-3.0-only

import { defineConfig } from 'vite';

export default defineConfig({
  // Relative asset resolution, so the same output works from bolt.new's
  // preview host, from GitHub Pages at a subpath, and from a file server.
  base: './',

  server: {
    // WebContainer serves .wasm fine, but only with the right content type.
    headers: {
      'Cache-Control': 'no-store',
    },
  },

  build: {
    // Nothing to bundle: everything in public/ is already built. Copying it
    // through untouched is the whole job.
    assetsInlineLimit: 0,
  },
});
