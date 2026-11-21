//! NX2 Station without a window: the DNS + HTTP services of the
//! desktop application, driven from a web page. Made for a server or
//! a container; see `Dockerfile` and the README.
//!
//! Environment:
//! - `NX2_WEB_ADDR`: where the page listens (default `0.0.0.0:8080`).
//! - `NX2_PASSWORD`: asks for this password (HTTP Basic, any user).
//! - `NX2_ANSWER_IP`: the address consoles must use as their DNS; in
//!   a container with its own network this is the host's, which
//!   nothing inside can see.
//! - `NX2_AUTOSTART=0`: do not start DNS + HTTP with the program.

// The modules below are the desktop application's own files; this
// build uses part of each, and what it leaves is not dead there.
#![allow(dead_code)]

#[path = "../banned.rs"]
mod banned;
#[path = "../i18n.rs"]
mod i18n;
#[path = "../locals.rs"]
mod locals;
#[path = "../neighbors.rs"]
mod neighbors;
#[path = "../runner/mod.rs"]
mod runner;
#[path = "../theme_choice.rs"]
mod theme_choice;
#[path = "../upstream.rs"]
mod upstream;
/// `settings.json` names the theme by this path in the desktop build.
mod ui {
    pub mod theme {
        pub use crate::theme_choice::ThemeChoice;
    }
}

mod http;
mod state;

use state::Core;
use std::{
    net::TcpListener,
    sync::{Arc, Mutex},
};

fn main() -> std::process::ExitCode {
    // A browser orders right-to-left text by itself.
    i18n::keep_reading_order();
    let addr = std::env::var("NX2_WEB_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let password = std::env::var("NX2_PASSWORD")
        .ok()
        .filter(|password| !password.is_empty());
    let listener = match TcpListener::bind(&addr) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("NX2 Station: cannot open the web page on {addr}: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut core = Core::load();
    if std::env::var("NX2_AUTOSTART").as_deref() != Ok("0")
        && let Err(error) = core.start()
    {
        // The page shows it too; the log says it for `docker logs`.
        eprintln!("NX2 Station: {}", Core::say(i18n::Language::En, &error));
        core.report(error);
    }
    let ban_update = core.ban_update();
    let core = Arc::new(Mutex::new(core));
    if let Some(update) = ban_update {
        let core = core.clone();
        // Refresh the 90DNS list in the background; a failure only
        // keeps the list the program started with.
        let _ = std::thread::Builder::new()
            .name("nx2station-banupdate".into())
            .spawn(move || {
                let fetch = runner::fetch::HttpClient::new();
                if let Some(etag) = banned::update(&fetch, &update.etag, &update.file, &update.live)
                {
                    core.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .store_ban_etag(etag);
                }
            });
    }
    println!(
        "NX2 Station {}: web page on http://{addr}{}",
        env!("CARGO_PKG_VERSION"),
        if password.is_some() {
            " (password required)"
        } else {
            " (no password: set NX2_PASSWORD to ask for one)"
        }
    );
    http::run(listener, core, password);
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
