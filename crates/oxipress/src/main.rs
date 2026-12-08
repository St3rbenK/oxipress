#![forbid(unsafe_code)]
//! Thin Oxipress (`oxipress`) executable entry point.
//!
//! All core WordPress runtime code lives in `oxipress-runtime` with zero
//! dependencies on compiled-in plugins or classic themes, so editing any
//! plugin (`oxipress-cf`, `oxipress-security`, `oxipress-woo`, etc.) only recompiles that
//! plugin and this thin binary instead of the core runtime.

use std::sync::Arc;
use oxipress_runtime::{Ctx, RuntimeExtensions};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod auto_extensions {
    include!(concat!(env!("OUT_DIR"), "/auto_extensions.rs"));
}

/// Compiled-in classic themes (ADR 0014).
static CLASSIC_THEMES: [&dyn oxipress_theme::classic::Theme<Ctx>; 1] =
    [&oxipress_theme_twentytwentyone::THEME];

fn compiled_plugins() -> Arc<oxipress_sdk::PluginRegistry<Ctx>> {
    let mut registry = oxipress_sdk::PluginRegistry::new();
    registry
        .register(Arc::new(oxipress_plugin_cf::OxipressCfPlugin))
        .expect("register Oxipress Custom Fields plugin");
    registry
        .register(Arc::new(oxipress_plugin_security::OxipressSecurityPlugin))
        .expect("register Oxipress Security plugin");
    Arc::new(registry)
}

#[cfg(feature = "cli")]
const CLI_MAIN: Option<fn(Vec<String>) -> i32> = Some(oxipress_cli::main);
#[cfg(not(feature = "cli"))]
const CLI_MAIN: Option<fn(Vec<String>) -> i32> = None;

#[cfg(feature = "xmlrpc")]
const XMLRPC_SERVE: Option<oxipress_runtime::RequestHandler> = Some(oxipress_xmlrpc::serve);
#[cfg(not(feature = "xmlrpc"))]
const XMLRPC_SERVE: Option<oxipress_runtime::RequestHandler> = None;

#[tokio::main]
async fn main() {
    let extensions = RuntimeExtensions {
        plugins: compiled_plugins(),
        classic_themes: &CLASSIC_THEMES,
        discovered_plugins: auto_extensions::DISCOVERED_PLUGINS,
        discovered_themes: auto_extensions::DISCOVERED_THEMES,
        cli_main: CLI_MAIN,
        xmlrpc_serve: XMLRPC_SERVE,
        extra_admin_screens: oxipress_admin_screens::SCREENS,
        extra_admin_ajax: Some(oxipress_admin_screens::serve_ajax),
    };
    if let Err(error) = oxipress_runtime::run_cli(extensions).await {
        eprintln!("oxipress: {error}");
        std::process::exit(1);
    }
}
