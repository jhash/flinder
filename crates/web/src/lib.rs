#![recursion_limit = "256"]

pub mod amounts;
pub mod app;
pub mod charts;
#[cfg(feature = "ssr")]
pub mod chat;
#[cfg(feature = "ssr")]
pub mod chat_stream;
pub mod combobox;
pub mod inputs;
#[cfg(feature = "ssr")]
pub mod jobs;
pub mod markdown;
#[cfg(feature = "ssr")]
pub mod mcp_http;
pub mod pages;
pub mod prefs_form;
#[cfg(feature = "ssr")]
pub mod refine;
#[cfg(feature = "ssr")]
mod server;
pub mod times_input;
pub mod weighting;

#[cfg(feature = "ssr")]
pub use server::{installed_site_root, serve};

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(app::App);
}
