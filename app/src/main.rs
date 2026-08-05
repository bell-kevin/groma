// SPDX-License-Identifier: AGPL-3.0-only

//! Entry point. Everything of substance lives in the library beside this.

fn main() {
    #[cfg(feature = "debug-panics")]
    console_error_panic_hook::set_once();

    leptos::mount::mount_to_body(groma_app::app::App);
}
