// SPDX-License-Identifier: AGPL-3.0-only

//! The browser boundary: downloads, local storage, and the URL fragment.
//!
//! Everything here touches `web-sys` and nothing here decides anything. The
//! strings being downloaded were built in `groma-core` and the state being
//! encoded was packed there too; this module only hands bytes to the
//! platform.
//!
//! Every function returns `Option` or `Result` rather than unwrapping. A
//! browser can refuse `localStorage` outright — Safari in private mode
//! throws on access, and enterprise policy can disable it — and a panic in
//! wasm would freeze the page with nothing the user can act on.

use wasm_bindgen::{JsCast, JsValue};

/// The key under which the working state is kept.
pub const STORAGE_KEY: &str = "groma.state.v1";

fn window() -> Option<web_sys::Window> {
    web_sys::window()
}

/// Read the URL fragment, without the leading `#`.
#[must_use]
pub fn read_fragment() -> Option<String> {
    let hash = window()?.location().hash().ok()?;
    let trimmed = hash.trim_start_matches('#').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Replace the URL fragment without adding a history entry.
///
/// `replaceState` rather than assigning to `location.hash`, so that dragging
/// a slider does not fill the back button with hundreds of entries.
pub fn write_fragment(fragment: &str) {
    let Some(window) = window() else { return };
    let Ok(history) = window.history() else {
        return;
    };
    let url = format!("#{fragment}");
    // A failure here is not worth surfacing: the app still works, the link
    // just is not updated. Some embedding contexts forbid history access.
    let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url));
}

/// Local storage handle, if the browser will give us one.
fn storage() -> Option<web_sys::Storage> {
    window()?.local_storage().ok().flatten()
}

/// Read a value from local storage.
#[must_use]
pub fn load(key: &str) -> Option<String> {
    storage()?.get_item(key).ok().flatten()
}

/// Write a value to local storage. Returns whether it stuck.
pub fn save(key: &str, value: &str) -> bool {
    let Some(storage) = storage() else {
        return false;
    };
    // Quota exceeded throws. A sounding is small, but the quota may already
    // be full of something else.
    storage.set_item(key, value).is_ok()
}

/// Remove a value from local storage.
pub fn clear(key: &str) {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(key);
    }
}

/// Offer `contents` to the user as a file download.
///
/// Returns false if the browser refused any step, so the caller can tell the
/// user rather than leaving them wondering why nothing happened.
pub fn download(filename: &str, contents: &str, mime: &str) -> bool {
    let Some(window) = window() else {
        return false;
    };
    let Some(document) = window.document() else {
        return false;
    };

    let parts = js_sys::Array::new();
    parts.push(&JsValue::from_str(contents));

    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);

    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options) else {
        return false;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return false;
    };

    let anchor = match document
        .create_element("a")
        .ok()
        .and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
    {
        Some(a) => a,
        None => {
            let _ = web_sys::Url::revoke_object_url(&url);
            return false;
        }
    };

    anchor.set_href(&url);
    anchor.set_download(filename);
    // Not attached to the document: a detached anchor still dispatches a
    // click in every current browser, and this avoids a visible flash.
    anchor.click();

    // The object URL holds the blob alive until revoked; the click has
    // already been dispatched synchronously, so this is safe here.
    let _ = web_sys::Url::revoke_object_url(&url);
    true
}

/// An ISO-8601 timestamp for the export header.
///
/// `groma-core` has no clock by design, so the time is fetched here and
/// passed in.
#[must_use]
pub fn timestamp() -> String {
    let date = js_sys::Date::new_0();
    date.to_iso_string().as_string().unwrap_or_default()
}

/// The current page URL with the fragment replaced, for the share link.
#[must_use]
pub fn share_url(fragment: &str) -> Option<String> {
    let location = window()?.location();
    let origin = location.origin().ok()?;
    let pathname = location.pathname().ok()?;
    Some(format!("{origin}{pathname}#{fragment}"))
}
