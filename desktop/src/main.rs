//! 番茄阅读器 - the desktop shell.
//!
//! This binary is deliberately thin. It owns exactly three things that cannot
//! live inside the shared core:
//!
//!   1. a runtime directory, so the single executable has somewhere to keep the
//!      device pool, the decrypted-image cache and the log file;
//!   2. a window, which points straight at the loopback origin;
//!   3. the embedded asset table, so a fresh machine needs nothing beside the
//!      executable.
//!
//! Everything else - every endpoint, the Web bridge, the static file rules and
//! the session capability - is `fqapi_core`, the same crate the Android edition
//! links through flutter_rust_bridge. Pointing the window at the loopback
//! origin rather than shipping a second copy of the UI through Tauri's asset
//! protocol keeps the browser context same-origin with the API, which is why no
//! CORS exception and no token ever reaches the page.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::{Path, PathBuf};

use tauri::Manager;

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

/// Opens an external URL in the system default browser. Short-drama playback
/// lives on the official H5 page (the stream itself is only obtainable by the
/// official player SDK), so the desktop UI hands the page off instead of
/// embedding a player that cannot resolve a stream.
#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) URLs are allowed".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &url])
            .spawn()
            .map_err(|e| format!("open browser: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("xdg-open")
            .arg(&url)
            .spawn()
            .map_err(|e| format!("open browser: {e}"))?;
    }
    Ok(())
}

/// Mirrors the `port` the Android edition ships in `config.json`.
const DEFAULT_PORT: u16 = 8080;
/// How many consecutive ports to try before giving up on a stable origin.
const FALLBACK_PORTS: u16 = 8;

fn main() {
    migrate_webview_profile();
    tauri::Builder::default()
        // A second launch raises the existing window instead of starting a
        // second loopback listener and a second device pool on the same files.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![open_external])
        .setup(|app| {
            let runtime = runtime_root()?;
            materialize(&runtime)?;
            fqapi_core::core_log::install(&runtime);
            log::info!("tomato-reader runtime dir: {}", runtime.display());

            let runtime_rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("fqapi")
                .build()?;
            let entry = runtime_rt.block_on(boot_core(&runtime))?;
            log::info!("tomato-reader core ready: {entry}");

            // Kept alive for the process lifetime: the core's tokio tasks run on
            // this runtime, and the graceful teardown at exit borrows it.
            app.manage(runtime_rt);

            let window_size_path = runtime.join("window-size.json");
            let saved_size = load_window_size(&window_size_path);
            let mut window_builder = tauri::WebviewWindowBuilder::new(
                app.handle(),
                "main",
                tauri::WebviewUrl::External(
                    entry
                        .parse()
                        .map_err(|e| format!("bad loopback url {entry}: {e}"))?,
                ),
            )
            .title("番茄阅读器")
            .min_inner_size(760.0, 560.0)
            .resizable(true);
            if let Some((width, height)) = saved_size {
                window_builder = window_builder.inner_size(width, height);
            } else {
                window_builder = window_builder.inner_size(1280.0, 840.0);
            }
            let window = window_builder.center().build()?;
            let state_window = window.clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { .. } = event {
                    if let Err(error) = save_window_size(&state_window, &window_size_path) {
                        log::warn!("could not save window size: {error}");
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build tomato-reader")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                // Shut down on the final Exit event only. Handling ExitRequested
                // as well would call shutdown twice (Tauri sends both), and a
                // blocking pool commit in the ExitRequested callback stalls the
                // event loop and makes the window look frozen.
                if let Some(rt) = app_handle.try_state::<tokio::runtime::Runtime>() {
                    let _ = rt.block_on(fqapi_core::api::shutdown());
                }
            }
        });
}

fn load_window_size(path: &Path) -> Option<(f64, f64)> {
    let contents = fs::read_to_string(path).ok()?;
    let state: serde_json::Value = serde_json::from_str(&contents).ok()?;
    let width = state.get("width")?.as_f64()?;
    let height = state.get("height")?.as_f64()?;
    (width >= 760.0 && height >= 560.0).then_some((width, height))
}

fn save_window_size(window: &tauri::WebviewWindow, path: &Path) -> Result<(), String> {
    let physical_size = window.inner_size().map_err(|error| error.to_string())?;
    let scale_factor = window.scale_factor().map_err(|error| error.to_string())?;
    let logical_size = physical_size.to_logical::<f64>(scale_factor);
    let state = serde_json::json!({
        "width": logical_size.width,
        "height": logical_size.height,
    });
    fs::write(path, state.to_string()).map_err(|error| error.to_string())
}

/// Starts the shared core and returns the URL that opens the Web UI.
///
/// The loopback entry URL carries the per-launch capability; the adapter turns
/// it into an HttpOnly session cookie and redirects to `/`, so the capability
/// itself never has to be embedded in any page.
async fn boot_core(runtime: &Path) -> Result<String, String> {
    let config = path_arg(runtime, "config/config.json")?;
    let pool = path_arg(runtime, "config/device_pool.json")?;
    let filter = path_arg(runtime, "config/filter.json")?;
    let root = runtime.to_string_lossy().into_owned();

    // Let the core bind the listener directly instead of pre-probing with a
    // temporary TcpListener (which releases the port before init binds it).
    // A failed init leaves no CORE installed, so retrying on the next candidate
    // is safe and closes the TOCTOU window.
    let configured = configured_port(&config);
    let mut last_err = String::new();
    let mut started = false;
    for offset in 0..FALLBACK_PORTS {
        let candidate = configured.saturating_add(offset);
        match fqapi_core::api::init(
            config.clone(),
            pool.clone(),
            filter.clone(),
            root.clone(),
            candidate,
            String::new(),
        )
        .await
        {
            Ok(_) => {
                started = true;
                break;
            }
            Err(e) => last_err = e,
        }
    }
    if !started {
        log::warn!(
            "ports {}-{} are busy; falling back to an ephemeral port. Session state \
             (reading progress, shelf, preferences) will not carry over. ({last_err})",
            configured,
            configured.saturating_add(FALLBACK_PORTS - 1)
        );
        fqapi_core::api::init(config, pool, filter, root, 0, String::new()).await?;
    }

    let base = fqapi_core::api::base_url().await;
    let capability = fqapi_core::api::session_capability().await;
    if base.is_empty() || capability.is_empty() {
        return Err("core did not report a loopback session".to_string());
    }
    Ok(format!("{base}/_session/{capability}"))
}

/// Reads the configured loopback port (8080 by default).
///
/// The window loads the UI from this origin, which makes the origin part of
/// the app's identity: a different port is a different origin, so the browser
/// hands out a fresh, empty localStorage and every reading position, shelf entry
/// and preference from the last session disappears. The configured port is
/// therefore tried first, then a short run of neighbours, and only if all of
/// them are taken does the OS get to choose - which costs persistence but must
/// never cost a launch.
fn configured_port(config_path: &str) -> u16 {
    std::fs::read_to_string(config_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|cfg| cfg.get("port").and_then(|p| p.as_u64()))
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(DEFAULT_PORT)
}

fn path_arg(runtime: &Path, rel: &str) -> Result<String, String> {
    Ok(runtime.join(rel).to_string_lossy().into_owned())
}

/// The bundle identifier changed with the rename. Tauri keeps the WebView2
/// profile (and therefore localStorage: shelf, prefs, reading progress) under
/// `%LOCALAPPDATA%\<identifier>`. Move the old profile to the new location once
/// so an in-place upgrade does not look like a fresh install.
fn migrate_webview_profile() {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let old = PathBuf::from(&base).join("com.fqapp.pc");
    let new = PathBuf::from(&base).join("com.tomatoreader.pc");
    if new.exists() || !old.is_dir() {
        return;
    }
    if let Err(e) = fs::rename(&old, &new) {
        eprintln!("could not migrate WebView2 profile {}: {e}", old.display());
    }
}

/// Where the app keeps everything it writes.
///
/// Defaults to `%LOCALAPPDATA%\tomatoReader` so the executable itself stays a single
/// portable file that can sit anywhere, including a read-only share. Set
/// `TOMATOREADER_HOME` to relocate it - that is what makes a USB-stick deployment work,
/// and it also makes "uninstall" a folder delete.
fn runtime_root() -> Result<PathBuf, String> {
    // Accept both the new and the pre-rename environment variable. Users with a
    // `FQPC_HOME` script from an older release must not lose their data.
    let home = std::env::var_os("TOMATOREADER_HOME").or_else(|| std::env::var_os("FQPC_HOME"));
    if let Some(dir) = home {
        let dir = dir.to_string_lossy().into_owned();
        if !dir.trim().is_empty() {
            let path = PathBuf::from(&dir);
            // Resolve relative paths against the current directory so the
            // USB-stick deployment semantics do not depend on the caller's CWD.
            return if path.is_absolute() {
                Ok(path)
            } else {
                Ok(std::env::current_dir()
                    .map_err(|e| format!("current dir: {e}"))?
                    .join(path))
            };
        }
    }
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| {
            "LOCALAPPDATA is not set and TOMATOREADER_HOME is not provided".to_string()
        })?;
    let new_dir = base.join("tomatoReader");
    // Migrate the pre-rename data directory (fqapp-pc) once, so an in-place
    // upgrade keeps the device pool, caches and logs.
    let old_dir = base.join("fqapp-pc");
    if !new_dir.exists() && old_dir.is_dir() {
        if let Err(e) = fs::rename(&old_dir, &new_dir) {
            log::warn!("could not migrate old data dir {}: {e}", old_dir.display());
            return Ok(old_dir);
        }
        log::info!("migrated old data dir to {}", new_dir.display());
    }
    Ok(new_dir)
}

/// Writes the embedded assets into `root` and returns how many changed.
///
/// The core serves the Web UI off disk, so the files have to exist there. The
/// split matters: app-owned files (the UI and the filters) are refreshed when
/// their bytes differ, which makes an upgrade take effect and keeps a corrupted
/// copy from surviving; user-editable seeds are only created when missing, so
/// editing `config.json` is not silently undone on the next launch.
fn materialize(root: &Path) -> Result<usize, String> {
    let mut changed = 0usize;
    for (rel, bytes) in EMBEDDED_ASSETS {
        let dest = root.join(rel);
        let owned = OWNED_ASSETS.contains(rel);
        if dest.exists() {
            if !owned {
                continue;
            }
            if fs::read(&dest).map(|old| old == *bytes).unwrap_or(false) {
                continue;
            }
        }
        let parent = dest
            .parent()
            .ok_or_else(|| format!("no parent for {rel}"))?;
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        // Write beside the target and rename, so an interrupted launch cannot
        // leave a half-written HTML file behind.
        // Include a unique suffix: two files sharing a stem (e.g. pc.css and
        // pc.js) would otherwise collide on the same `.tomato-reader-tmp` path.
        let ext = dest.extension().and_then(|e| e.to_str()).unwrap_or("");
        let tmp = dest.with_extension(format!("{ext}.tomato-reader-tmp"));
        fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        fs::rename(&tmp, &dest).map_err(|e| format!("rename {}: {e}", dest.display()))?;
        changed += 1;
    }
    Ok(changed)
}
