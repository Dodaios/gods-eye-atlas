//! The desktop app: the server of `atlas serve`, and one window that shows its page.
//!
//! The page is a visitor like any browser. The app has no Tauri commands of its own, and no
//! capability opens the built-in ones.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod secrets;
mod server;

use anyhow::Context;
use server::Server;
use std::path::Path;
use std::sync::Mutex;
use tauri::http::Response;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::window::Color;
use tauri::{App, AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder};
use tracing_subscriber::fmt::writer::MakeWriterExt;

const TITLE: &str = "God's Eye Atlas";
const WINDOW: &str = "main";
const BACKGROUND: Color = Color(0x0c, 0x12, 0x1b, 0xff);

/// Why the app could not start; shown in its window.
struct Problem(String);

fn main() -> tauri::Result<()> {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| bring_to_front(app)))
        .register_uri_scheme_protocol("problem", |ctx, _| problem_page(ctx.app_handle()))
        .setup(|app| {
            if let Err(e) = start(app) {
                tracing::error!("{e:#}");
                app.manage(Problem(format!("{e:#}")));
                let page = WebviewUrl::CustomProtocol("problem://localhost/".parse()?);
                WebviewWindowBuilder::new(app, WINDOW, page).title(TITLE).inner_size(640., 360.).background_color(BACKGROUND).build()?;
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| {
        if let RunEvent::Exit = event {
            let server = app.try_state::<Mutex<Option<Server>>>().and_then(|s| s.lock().ok()?.take());
            if let Some(s) = server {
                tauri::async_runtime::block_on(s.stop());
            }
        }
    });
    Ok(())
}

fn start(app: &mut App) -> anyhow::Result<()> {
    let own_dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&own_dir).with_context(|| own_dir.display().to_string())?;
    // It holds the log and the browser storage of the page.
    #[cfg(unix)]
    std::fs::set_permissions(&own_dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    log_to(&own_dir)?;
    let web_dir = app.path().resource_dir()?.join("web");
    let server = tauri::async_runtime::block_on(Server::start(web_dir, &own_dir.join("port")))?;
    open_window(app, server.address.clone())?;
    app.manage(Mutex::new(Some(server)));
    Ok(())
}

/// A window has no terminal, so the log also goes into a file. The one before is kept.
fn log_to(dir: &Path) -> anyhow::Result<()> {
    let path = dir.join("app.log");
    let _ = std::fs::rename(&path, dir.join("app.previous.log"));
    let file = std::fs::File::create(&path).with_context(|| path.display().to_string())?;
    let filter = tracing_subscriber::EnvFilter::try_from_env("ATLAS_LOG").unwrap_or_else(|_| "info".into());
    let out = std::io::stderr.and(Mutex::new(file));
    let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(out).with_env_filter(filter).try_init();
    Ok(())
}

fn open_window(app: &App, address: Url) -> tauri::Result<()> {
    let own = address.origin();
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::External(address))
        .title(TITLE)
        .inner_size(1440., 900.)
        .min_inner_size(360., 600.)
        .background_color(BACKGROUND)
        // Otherwise Tauri takes over what is dragged into the page.
        .disable_drag_drop_handler()
        .on_navigation(move |url| {
            let stays = url.origin() == own;
            if !stays {
                open_outside(url);
            }
            stays
        })
        .on_new_window(|url, _| {
            open_outside(&url);
            NewWindowResponse::Deny
        })
        // Without a handler some systems drop downloads. The files go to the downloads folder.
        .on_download(|_, event| {
            if let DownloadEvent::Finished { success: false, url, .. } = event {
                tracing::warn!("{} could not be saved", url.path());
            }
            true
        })
        .build()?;
    Ok(())
}

/// Shows a link to another website in the browser of the system.
fn open_outside(url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return tracing::warn!("a link with the scheme {} was not opened", url.scheme());
    }
    if let Err(e) = open::that_detached(url.as_str()) {
        tracing::warn!("no browser could be started: {e}");
    }
}

fn bring_to_front(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn problem_page(app: &AppHandle) -> Response<Vec<u8>> {
    let reason = app.try_state::<Problem>().map(|p| p.0.clone()).unwrap_or_default();
    let reason = reason.replace('&', "&amp;").replace('<', "&lt;");
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{TITLE}</title>\
         <style>body{{background:#0c121b;color:#f3ead7;font:16px/1.5 system-ui;margin:2rem}}</style>\
         <h1>The app could not start</h1><p id=reason>{reason}</p><p>Your data was not changed.</p>"
    );
    let mut r = Response::new(page.into_bytes());
    r.headers_mut().insert("content-type", tauri::http::HeaderValue::from_static("text/html; charset=utf-8"));
    r
}
