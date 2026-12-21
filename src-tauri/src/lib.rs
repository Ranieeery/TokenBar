mod alerts;
mod commands;
mod config;
mod hook_cli;
mod i18n;
mod models;
mod providers;
mod tray;
mod updater;
mod win32;

pub use hook_cli::{run_claude_hook_cli, run_uninstall_claude_hook_cli};

use commands::{
    check_for_updates, check_for_updates_internal, clear_opencode_api_key, current_settings,
    emit_and_sync, get_snapshot, hide_panel, init_defaults_and_data_dir, install_claude_hook,
    make_initial_state, open_release_page, poll_agy_and_update, poll_claude_usage_fallback,
    poll_claude_plan_and_update, poll_codex_rpc_and_update, poll_opencode_and_update, refresh_now,
    reload_claude_from_disk, reload_codex_from_sessions, set_opencode_api_key, toggle_panel,
    uninstall_claude_hook, update_settings, AppState,
};
#[cfg(not(debug_assertions))]
use config::save_settings;
use notify::{Event, RecursiveMode, Watcher};
use providers::claude::STATUSLINE_FILENAME;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::{Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
#[cfg(not(debug_assertions))]
use tauri_plugin_autostart::ManagerExt;
use tray::build_tray;
use win32::{configure_panel_hwnd, configure_widget_hwnd, hide_panel as win32_hide_panel, spawn_positioner_thread};

/// Calls `reload` for matching events at most once per `interval`. Events inside the interval
/// are coalesced into one trailing reload, so the last write of a burst is never missed.
fn run_throttled_reloads(
    rx: mpsc::Receiver<notify::Result<Event>>,
    interval: Duration,
    is_match: impl Fn(&str) -> bool,
    mut reload: impl FnMut(),
) {
    let hits = |res: notify::Result<Event>| {
        res.is_ok_and(|event| {
            event
                .paths
                .iter()
                .any(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&is_match))
        })
    };
    while let Ok(res) = rx.recv() {
        if !hits(res) {
            continue;
        }
        loop {
            reload();
            let deadline = Instant::now() + interval;
            let mut pending = false;
            while let Ok(res) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                pending |= hits(res);
                if Instant::now() >= deadline {
                    break;
                }
            }
            if !pending {
                break;
            }
        }
    }
}

fn spawn_claude_watcher(app: tauri::AppHandle) {
    let data_dir = app.state::<AppState>().data_dir.clone();
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&data_dir);
        let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
        let Ok(mut watcher) = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        }) else {
            return;
        };
        if watcher.watch(&data_dir, RecursiveMode::NonRecursive).is_err() {
            return;
        }

        run_throttled_reloads(
            rx,
            Duration::from_millis(200),
            |name| name.eq_ignore_ascii_case(STATUSLINE_FILENAME),
            || reload_claude_from_disk(&app),
        );
    });
}

fn spawn_codex_watcher(app: tauri::AppHandle) {
    let sessions_dir = app.state::<AppState>().codex_sessions_dir.clone();
    std::thread::spawn(move || {
        if !sessions_dir.is_dir() {
            return;
        }
        let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
        let Ok(mut watcher) = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        }) else {
            return;
        };
        if watcher.watch(&sessions_dir, RecursiveMode::Recursive).is_err() {
            return;
        }

        run_throttled_reloads(
            rx,
            Duration::from_millis(500),
            |name| name.starts_with("rollout-") && name.ends_with(".jsonl"),
            || reload_codex_from_sessions(&app),
        );
    });
}

fn spawn_background_pollers(app: tauri::AppHandle) {
    // Initial async fetch in parallel
    let app_init_cld = app.clone();
    tauri::async_runtime::spawn(async move {
        poll_claude_plan_and_update(&app_init_cld).await;
        poll_claude_usage_fallback(&app_init_cld, false).await;
    });
    let app_init_cdx = app.clone();
    tauri::async_runtime::spawn(async move {
        poll_codex_rpc_and_update(&app_init_cdx).await;
    });
    let app_init_agy = app.clone();
    tauri::async_runtime::spawn(async move {
        poll_agy_and_update(&app_init_agy).await;
    });
    let app_init_opc = app.clone();
    tauri::async_runtime::spawn(async move {
        poll_opencode_and_update(&app_init_opc).await;
    });

    // Periodic timer tick: re-evaluate auto-resets & Claude >30m stale state every 30s
    let app_tick = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.tick().await;
        loop {
            interval.tick().await;
            let _ = emit_and_sync(&app_tick);
        }
    });

    // Claude `/usage` CLI fallback every 10 minutes (auto-skips if statusLine is fresh)
    let app_cld = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(600));
        interval.tick().await;
        loop {
            interval.tick().await;
            let s = current_settings(&app_cld);
            if s.providers.claude && s.claude_usage_fallback {
                poll_claude_usage_fallback(&app_cld, false).await;
            }
        }
    });

    // Codex app-server every 10 minutes
    let app_cdx = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(600));
        interval.tick().await;
        loop {
            interval.tick().await;
            if current_settings(&app_cdx).providers.codex {
                poll_codex_rpc_and_update(&app_cdx).await;
            }
        }
    });

    // Antigravity usage every 5 minutes
    let app_agy = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(300));
        interval.tick().await;
        loop {
            interval.tick().await;
            if current_settings(&app_agy).providers.antigravity {
                poll_agy_and_update(&app_agy).await;
            }
        }
    });

    // OpenCode Go usage every 5 minutes (only when enabled)
    let app_opc = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(300));
        interval.tick().await;
        loop {
            interval.tick().await;
            if current_settings(&app_opc).providers.opencode {
                poll_opencode_and_update(&app_opc).await;
            }
        }
    });

    // Silent GitHub Releases update check 5s after startup, then every 12h
    let app_upd = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let _ = check_for_updates_internal(&app_upd, false).await;
        let mut interval = tokio::time::interval(Duration::from_secs(12 * 3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            let _ = check_for_updates_internal(&app_upd, false).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = make_initial_state();

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            refresh_now,
            toggle_panel,
            hide_panel,
            update_settings,
            install_claude_hook,
            uninstall_claude_hook,
            set_opencode_api_key,
            clear_opencode_api_key,
            check_for_updates,
            open_release_page
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            init_defaults_and_data_dir(&handle);

            // Reconnect the Claude hook after an upgrade, or repair its path only if an existing
            // TokenBar entry points to a missing exe
            if let Ok(app_exe) = std::env::current_exe() {
                let st = handle.state::<AppState>();
                let repaired = providers::claude::reconnect_after_upgrade(
                    &st.claude_dir,
                    &st.data_dir,
                    &app_exe,
                )
                .or_else(|| {
                    providers::claude::repair_hook_path_if_missing(
                        &st.claude_dir,
                        &st.data_dir,
                        &app_exe,
                    )
                });
                if let Some(repaired) = repaired {
                    if let Ok(mut g) = st.claude_integration.write() {
                        *g = repaired;
                    }
                }
            }

            // Autostart registration (release builds only) — keeps HKCU\...\Run pointing at the active binary
            #[cfg(not(debug_assertions))]
            {
                let st = handle.state::<AppState>();
                let (should_enable, maybe_save) = if let Ok(mut settings) = st.settings.write() {
                    let should_enable = settings.autostart_enabled;
                    let save = if !settings.autostart_initialized {
                        settings.autostart_initialized = true;
                        Some(settings.clone())
                    } else {
                        None
                    };
                    (should_enable, save)
                } else {
                    (false, None)
                };
                if should_enable {
                    let _ = handle.autolaunch().enable();
                }
                if let Some(s) = maybe_save {
                    let _ = save_settings(&st.data_dir, &s);
                }
            }

            if let Some(w) = handle.get_webview_window("widget") {
                configure_widget_hwnd(&w);
            }
            if let Some(p) = handle.get_webview_window("panel") {
                configure_panel_hwnd(&p);
                let panel_app = handle.clone();
                p.on_window_event(move |event| {
                    if let WindowEvent::Focused(false) = event {
                        let recently_opened = panel_app
                            .state::<AppState>()
                            .panel_last_opened
                            .read()
                            .ok()
                            .and_then(|g| *g)
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(220));
                        if !recently_opened {
                            win32_hide_panel(&panel_app);
                        }
                    }
                });
            }

            let initial_snap = handle.state::<AppState>().build_snapshot();
            if let Ok(tray_handles) = build_tray(&handle, &initial_snap) {
                if let Ok(mut g) = handle.state::<AppState>().tray.write() {
                    *g = Some(tray_handles);
                }
            }

            let settings_arc = handle.state::<AppState>().settings.clone();
            let floating_arc = handle.state::<AppState>().floating_state.clone();
            let theme_arc = handle.state::<AppState>().theme_state.clone();
            spawn_positioner_thread(handle.clone(), settings_arc, floating_arc, theme_arc);
            spawn_claude_watcher(handle.clone());
            spawn_codex_watcher(handle.clone());
            spawn_background_pollers(handle.clone());

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running TokenBar");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str) -> notify::Result<Event> {
        Ok(Event::new(notify::EventKind::Any).add_path(name.into()))
    }

    #[test]
    fn throttled_reloads_catch_the_last_write_of_a_burst() {
        let (tx, rx) = mpsc::channel();
        let (seen_tx, seen_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_throttled_reloads(
                rx,
                Duration::from_millis(300),
                |name| name == "hit",
                || seen_tx.send(()).unwrap(),
            );
        });

        // Leading reload is immediate; the rest of the burst collapses into one trailing reload
        tx.send(event("hit")).unwrap();
        seen_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..5 {
            tx.send(event("hit")).unwrap();
        }
        seen_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(seen_rx.recv_timeout(Duration::from_millis(700)).is_err());

        // Unrelated files never trigger a reload
        tx.send(event("other")).unwrap();
        assert!(seen_rx.recv_timeout(Duration::from_millis(400)).is_err());

        drop(tx);
        worker.join().unwrap();
    }
}
