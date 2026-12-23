use crate::i18n::msg;
use crate::alerts::AlertTracker;
use crate::config::{
    clear_opencode_api_key as clear_opencode_key_file, load_opencode_api_key, resolve_claude_dir,
    resolve_codex_sessions_dir, resolve_data_dir, save_opencode_api_key, save_settings,
    migrate_opencode_api_key,
};
use crate::i18n;
use crate::models::{
    AppSettings, AppSnapshot, ClaudeIntegrationStatus, ProviderId, ProviderSnapshot,
    ProviderStatus, SettingsPatch, SystemTheme, UpdateInfo,
};
use crate::providers::antigravity::{find_agy_exe, poll_agy_usage};
use crate::providers::claude::{
    detect_integration, find_claude_exe, install_integration, poll_claude_plan,
    read_cached_statusline, uninstall_integration,
};
use crate::providers::claude_usage::{poll_claude_usage, ClaudeUsageError};
use crate::providers::opencode::poll_opencode_go;
use crate::providers::codex::{
    find_codex_exe, poll_codex_app_server, read_latest_rollout_snapshot,
};
use crate::providers::{now_unix, refresh_snapshot_timers};
use crate::tray::{sync_tray, TrayHandles};
use crate::win32::{
    detect_system_theme, ensure_panel_topmost_no_resize, enumerate_monitors,
    hide_panel as win32_hide_panel, position_and_show_panel, PanelSource,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_notification::NotificationExt;

pub struct AppState {
    pub data_dir: PathBuf,
    pub claude_dir: PathBuf,
    pub codex_sessions_dir: PathBuf,
    pub settings: Arc<RwLock<AppSettings>>,
    pub floating_state: Arc<RwLock<bool>>,
    pub theme_state: Arc<RwLock<SystemTheme>>,
    pub claude_snap: RwLock<ProviderSnapshot>,
    pub claude_plan: RwLock<Option<String>>,
    pub claude_usage_busy: Arc<AtomicBool>,
    pub codex_snap: RwLock<ProviderSnapshot>,
    pub agy_snap: RwLock<ProviderSnapshot>,
    pub opencode_snap: RwLock<ProviderSnapshot>,
    pub claude_integration: RwLock<ClaudeIntegrationStatus>,
    pub alerts: RwLock<AlertTracker>,
    pub refreshing: RwLock<bool>,
    pub update_info: RwLock<UpdateInfo>,
    pub panel_last_opened: RwLock<Option<Instant>>,
    pub tray: RwLock<Option<TrayHandles>>,
}

impl AppState {
    pub fn build_snapshot(&self) -> AppSnapshot {
        let now = now_unix();
        let settings = self.settings.read().map(|s| s.clone()).unwrap_or_default();
        let is_floating = self.floating_state.read().map(|f| *f).unwrap_or(false);
        let refreshing = self.refreshing.read().map(|r| *r).unwrap_or(false);
        let claude_integration = self
            .claude_integration
            .read()
            .map(|c| c.clone())
            .unwrap_or_default();

        let mut cld = self
            .claude_snap
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| ProviderSnapshot::empty(ProviderId::Claude, settings.providers.claude, ProviderStatus::NotConfigured, None));
        let mut cdx = self
            .codex_snap
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| ProviderSnapshot::empty(ProviderId::Codex, settings.providers.codex, ProviderStatus::AwaitingData, None));
        let mut agy = self
            .agy_snap
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| ProviderSnapshot::empty(ProviderId::Antigravity, settings.providers.antigravity, ProviderStatus::AwaitingData, None));
        let mut opc = self
            .opencode_snap
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| ProviderSnapshot::empty(ProviderId::Opencode, settings.providers.opencode, ProviderStatus::NotConfigured, None));

        cld.enabled = settings.providers.claude;
        if cld.plan_type.is_none() {
            cld.plan_type = self.claude_plan.read().ok().and_then(|p| p.clone());
        }
        cdx.enabled = settings.providers.codex;
        agy.enabled = settings.providers.antigravity;
        opc.enabled = settings.providers.opencode;

        refresh_snapshot_timers(&mut cld, now, settings.bar_window_mode);
        refresh_snapshot_timers(&mut cdx, now, settings.bar_window_mode);
        refresh_snapshot_timers(&mut agy, now, settings.bar_window_mode);
        refresh_snapshot_timers(&mut opc, now, settings.bar_window_mode);

        let opencode_configured = load_opencode_api_key(&self.data_dir).is_some();
        let theme = self.theme_state.read().map(|t| *t).unwrap_or_default();
        let locale = i18n::resolve_locale(settings.language);
        i18n::set_locale(locale);
        let update = self
            .update_info
            .read()
            .map(|u| u.clone())
            .unwrap_or_else(|_| UpdateInfo::initial(crate::updater::CURRENT_VERSION));

        AppSnapshot {
            providers: vec![cld, cdx, agy, opc],
            settings,
            claude_integration,
            opencode_configured,
            monitors: enumerate_monitors(),
            theme,
            locale,
            is_floating,
            refreshing,
            update,
        }
    }
}

pub fn emit_and_sync(app: &AppHandle) -> AppSnapshot {
    let state = app.state::<AppState>();
    let snapshot = state.build_snapshot();

    // Evaluate threshold alerts
    let pending_alerts = if let Ok(mut alerts) = state.alerts.write() {
        alerts.evaluate(
            &snapshot.providers,
            &snapshot.settings,
            snapshot.locale,
            &state.data_dir,
        )
    } else {
        Vec::new()
    };

    for alert in pending_alerts {
        let _ = app
            .notification()
            .builder()
            .title(&alert.title)
            .body(&alert.body)
            .show();
    }

    if let Ok(guard) = state.tray.read() {
        if let Some(handles) = guard.as_ref() {
            sync_tray(app, handles, &snapshot);
        }
    };

    let _ = app.emit("tokenbar://snapshot", &snapshot);
    snapshot
}

pub fn sync_tray_only(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snapshot = state.build_snapshot();
    if let Ok(guard) = state.tray.read() {
        if let Some(handles) = guard.as_ref() {
            sync_tray(app, handles, &snapshot);
        }
    };
}

pub fn current_settings(app: &AppHandle) -> AppSettings {
    app.state::<AppState>()
        .settings
        .read()
        .map(|s| s.clone())
        .unwrap_or_default()
}

/// The saved statusLine can be hours older than a `/usage` reading: never go back in time.
fn store_claude_disk_reading(state: &AppState, snap: ProviderSnapshot) {
    if let Ok(mut g) = state.claude_snap.write() {
        if should_replace_claude_reading(&g, &snap) {
            *g = snap;
        }
    }
}

fn should_replace_claude_reading(current: &ProviderSnapshot, new: &ProviderSnapshot) -> bool {
    current.status != ProviderStatus::Ok
        || (new.status == ProviderStatus::Ok && new.updated_at_unix >= current.updated_at_unix)
}

pub fn reload_claude_from_disk(app: &AppHandle) {
    let state = app.state::<AppState>();
    let enabled = current_settings(app).providers.claude;
    if !enabled {
        return;
    }
    let integration = detect_integration(&state.claude_dir, &state.data_dir);
    let snap = read_cached_statusline(&state.data_dir, integration.installed, enabled, now_unix());
    if let Ok(mut g) = state.claude_integration.write() {
        *g = integration;
    }
    store_claude_disk_reading(&state, snap);
    let _ = emit_and_sync(app);
}

pub fn reload_codex_from_sessions(app: &AppHandle) {
    let state = app.state::<AppState>();
    let enabled = current_settings(app).providers.codex;
    if !enabled {
        return;
    }
    if let Some(snap) = read_latest_rollout_snapshot(&state.codex_sessions_dir, now_unix(), enabled) {
        if let Ok(mut g) = state.codex_snap.write() {
            // Only replace if newer than or equal to current snapshot
            let current_ts = g.updated_at_unix.unwrap_or(0);
            let new_ts = snap.updated_at_unix.unwrap_or(0);
            if g.status != ProviderStatus::Ok || new_ts >= current_ts {
                *g = snap;
            }
        }
        let _ = emit_and_sync(app);
    }
}

pub async fn poll_claude_plan_and_update(app: &AppHandle) {
    if !current_settings(app).providers.claude {
        return;
    }
    let Some(exe) = find_claude_exe() else {
        return;
    };
    if let Some(plan) = poll_claude_plan(&exe).await {
        let state = app.state::<AppState>();
        let changed = if let Ok(mut g) = state.claude_plan.write() {
            if g.as_deref() != Some(plan.as_str()) {
                *g = Some(plan);
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            let _ = emit_and_sync(app);
        }
    }
}

/// Kept 1 min below the 10 min poll interval in `lib.rs`: a reading is stamped when the CLI finishes,
/// a few seconds after its tick, so an equal limit would skip every other poll.
const CLAUDE_USAGE_FALLBACK_STALE_SECS: i64 = 540;

fn is_claude_reading_fresh(snap: &ProviderSnapshot, now: i64, force: bool) -> bool {
    if snap.status != ProviderStatus::Ok {
        return false;
    }
    let Some(ts) = snap.updated_at_unix else {
        return false;
    };
    let age = now - ts;
    if force {
        // Skip a redundant CLI launch if statusLine just updated moments ago
        snap.source.as_deref() == Some("statusLine") && age < 45
    } else {
        age < CLAUDE_USAGE_FALLBACK_STALE_SECS
    }
}

struct BusyGuard(Arc<AtomicBool>);
impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Returns whether the CLI ran, even if it failed.
pub async fn poll_claude_usage_fallback(app: &AppHandle, force: bool) -> bool {
    let settings = current_settings(app);
    let enabled = settings.providers.claude;
    if !enabled || !settings.claude_usage_fallback {
        return false;
    }

    let now = now_unix();
    let (skip, busy_flag) = {
        let state = app.state::<AppState>();
        let snap = state.claude_snap.read().ok();
        let is_fresh = snap.as_ref().is_some_and(|s| is_claude_reading_fresh(s, now, force));
        (is_fresh, state.claude_usage_busy.clone())
    };

    if skip {
        return false;
    }
    if busy_flag
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    let _guard = BusyGuard(busy_flag);

    let Some(exe) = find_claude_exe() else {
        return false;
    };
    let started_at = now_unix();

    let result = poll_claude_usage(&exe, enabled).await;
    let state = app.state::<AppState>();
    if matches!(result, Err(ClaudeUsageError::ModelCalled)) {
        // This CLI version spends quota on `/usage`: turn the fallback off, also across restarts
        let disabled = state.settings.write().ok().map(|mut s| {
            s.claude_usage_fallback = false;
            s.clone()
        });
        if let Some(s) = disabled {
            let _ = save_settings(&state.data_dir, &s);
        }
    }
    if let Ok(mut g) = state.claude_snap.write() {
        // Don't overwrite a fresher reading that arrived while the CLI was running
        let newer_exists = g.status == ProviderStatus::Ok
            && g.updated_at_unix.is_some_and(|ts| ts >= started_at);
        match result {
            Ok(snap) if !newer_exists => *g = snap,
            Err(err) if !newer_exists => {
                g.status_message = Some(match err {
                    ClaudeUsageError::ModelCalled => {
                        msg!("Leitura via /usage desligada: esta versão do Claude Code gastaria cota.", "Reading via /usage turned off: this Claude Code version would spend quota.")
                    }
                    ClaudeUsageError::Failed(msg) => msg,
                });
            }
            _ => {}
        }
    }
    let _ = emit_and_sync(app);
    true
}

pub async fn poll_codex_rpc_and_update(app: &AppHandle) {
    let enabled = current_settings(app).providers.codex;
    if !enabled {
        return;
    }
    let state = app.state::<AppState>();
    let Some(exe) = find_codex_exe() else {
        if let Ok(mut g) = state.codex_snap.write() {
            if g.status != ProviderStatus::Ok {
                *g = ProviderSnapshot::empty(
                    ProviderId::Codex,
                    enabled,
                    ProviderStatus::Error,
                    Some(msg!("Executável codex.exe não encontrado.", "codex.exe not found.")),
                );
            }
        }
        let _ = emit_and_sync(app);
        return;
    };

    match poll_codex_app_server(&exe, now_unix(), enabled).await {
        Ok(snap) => {
            if let Ok(mut g) = state.codex_snap.write() {
                *g = snap;
            }
        }
        Err(err) => {
            if let Ok(mut g) = state.codex_snap.write() {
                if g.status != ProviderStatus::Ok {
                    *g = ProviderSnapshot::empty(
                        ProviderId::Codex,
                        enabled,
                        ProviderStatus::Error,
                        Some(err),
                    );
                } else {
                    g.status_message = Some(err);
                }
            }
        }
    }
    let _ = emit_and_sync(app);
}

pub async fn poll_agy_and_update(app: &AppHandle) {
    let enabled = current_settings(app).providers.antigravity;
    if !enabled {
        return;
    }
    let state = app.state::<AppState>();
    let Some(exe) = find_agy_exe() else {
        if let Ok(mut g) = state.agy_snap.write() {
            *g = ProviderSnapshot::empty(
                ProviderId::Antigravity,
                enabled,
                ProviderStatus::Error,
                Some(msg!("Executável agy.exe não encontrado.", "agy.exe not found.")),
            );
        }
        let _ = emit_and_sync(app);
        return;
    };

    match poll_agy_usage(&exe, now_unix(), enabled).await {
        Ok(snap) => {
            if let Ok(mut g) = state.agy_snap.write() {
                *g = snap;
            }
        }
        Err(err) => {
            if let Ok(mut g) = state.agy_snap.write() {
                if g.status != ProviderStatus::Ok {
                    *g = ProviderSnapshot::empty(
                        ProviderId::Antigravity,
                        enabled,
                        ProviderStatus::Error,
                        Some(err),
                    );
                } else {
                    g.status_message = Some(err);
                }
            }
        }
    }
    let _ = emit_and_sync(app);
}

pub async fn poll_opencode_and_update(app: &AppHandle) {
    let enabled = current_settings(app).providers.opencode;
    if !enabled {
        return;
    }
    let state = app.state::<AppState>();
    let Some(api_key) = load_opencode_api_key(&state.data_dir) else {
        if let Ok(mut g) = state.opencode_snap.write() {
            *g = ProviderSnapshot::empty(
                ProviderId::Opencode,
                enabled,
                ProviderStatus::NotConfigured,
                Some(msg!("Configure sua API key do OpenCode Go em Ajustes.", "Add your OpenCode Go API key in Settings.")),
            );
        }
        let _ = emit_and_sync(app);
        return;
    };

    match poll_opencode_go(&api_key, now_unix(), enabled).await {
        Ok(snap) => {
            if let Ok(mut g) = state.opencode_snap.write() {
                *g = snap;
            }
        }
        Err(err) => {
            if let Ok(mut g) = state.opencode_snap.write() {
                if g.status != ProviderStatus::Ok {
                    *g = ProviderSnapshot::empty(
                        ProviderId::Opencode,
                        enabled,
                        ProviderStatus::Error,
                        Some(err),
                    );
                } else {
                    g.status_message = Some(err);
                }
            }
        }
    }
    let _ = emit_and_sync(app);
}

pub async fn refresh_now_internal(app: &AppHandle) -> Result<AppSnapshot, String> {
    {
        let state = app.state::<AppState>();
        if let Ok(mut r) = state.refreshing.write() {
            *r = true;
        };
    }
    let _ = emit_and_sync(app);

    let settings = current_settings(app);
    if settings.providers.claude {
        reload_claude_from_disk(app);
    }

    let app_cld = app.clone();
    let app_cdx = app.clone();
    let app_agy = app.clone();
    let app_opc = app.clone();
    let cld_task = tokio::spawn(async move {
        if settings.providers.claude {
            poll_claude_plan_and_update(&app_cld).await;
            poll_claude_usage_fallback(&app_cld, true).await;
        }
    });
    let cdx_task = tokio::spawn(async move {
        if settings.providers.codex {
            reload_codex_from_sessions(&app_cdx);
            poll_codex_rpc_and_update(&app_cdx).await;
        }
    });
    let agy_task = tokio::spawn(async move {
        if settings.providers.antigravity {
            poll_agy_and_update(&app_agy).await;
        }
    });
    let opc_task = tokio::spawn(async move {
        if settings.providers.opencode {
            poll_opencode_and_update(&app_opc).await;
        }
    });

    let _ = tokio::join!(cld_task, cdx_task, agy_task, opc_task);

    {
        let state = app.state::<AppState>();
        if let Ok(mut r) = state.refreshing.write() {
            *r = false;
        };
    }
    Ok(emit_and_sync(app))
}

pub fn toggle_panel_internal(app: &AppHandle, source: PanelSource, widget_label: Option<&str>) {
    let state = app.state::<AppState>();
    let Some(panel) = app.get_webview_window("panel") else {
        return;
    };

    let visible = panel.is_visible().unwrap_or(false);
    let recently_opened = state
        .panel_last_opened
        .read()
        .ok()
        .and_then(|g| *g)
        .is_some_and(|t| t.elapsed() < Duration::from_millis(220));

    if visible && !recently_opened {
        win32_hide_panel(app);
        return;
    }

    let origin = position_and_show_panel(app, source, widget_label);
    if let Ok(mut g) = state.panel_last_opened.write() {
        *g = Some(Instant::now());
    }
    let _ = app.emit("tokenbar://panel-open", origin);
    ensure_panel_topmost_no_resize(app);
}

fn apply_settings_patch(settings: &mut AppSettings, patch: SettingsPatch) {
    if let Some(p) = patch.providers {
        settings.providers = p;
    }
    if let Some(pos) = patch.taskbar_position {
        settings.taskbar_position = pos;
    }
    if let Some(bm) = patch.bar_window_mode {
        settings.bar_window_mode = bm;
    }
    if let Some(pm) = patch.percent_mode {
        settings.percent_mode = pm;
    }
    if let Some(off) = patch.offset_x {
        settings.offset_x = off.clamp(-800, 800);
    }
    if let Some(av) = patch.always_visible {
        settings.always_visible = av;
    }
    if let Some(mm) = patch.monitor_mode {
        settings.monitor_mode = mm;
    }
    if let Some(ae) = patch.autostart_enabled {
        settings.autostart_enabled = ae;
        settings.autostart_initialized = true;
    }
    if let Some(ne) = patch.notifications_enabled {
        settings.notifications_enabled = ne;
    }
    if let Some(nr) = patch.notify_on_reset {
        settings.notify_on_reset = nr;
    }
    if let Some(lang) = patch.language {
        settings.language = lang;
    }
    if let Some(cf) = patch.claude_usage_fallback {
        settings.claude_usage_fallback = cf;
    }
}

pub fn update_settings_internal(app: &AppHandle, patch: SettingsPatch) -> Result<AppSnapshot, String> {
    let state = app.state::<AppState>();
    let autostart_changed: Option<bool>;

    let (prev_claude, prev_codex, prev_agy, prev_opc, prev_usage_fallback, language_changed, next_settings) = {
        let mut guard = state
            .settings
            .write()
            .map_err(|_| msg!("Falha ao travar configurações.", "Could not lock settings."))?;
        let prev_claude = guard.providers.claude;
        let prev_codex = guard.providers.codex;
        let prev_agy = guard.providers.antigravity;
        let prev_opc = guard.providers.opencode;
        let prev_usage_fallback = guard.claude_usage_fallback;

        let language_changed = patch.language.is_some_and(|l| l != guard.language);
        autostart_changed = patch.autostart_enabled.filter(|&ae| ae != guard.autostart_enabled);
        apply_settings_patch(&mut guard, patch);

        let clone = guard.clone();
        (prev_claude, prev_codex, prev_agy, prev_opc, prev_usage_fallback, language_changed, clone)
    };

    if let Some(enable) = autostart_changed {
        let autolaunch = app.autolaunch();
        let res = if enable {
            if cfg!(debug_assertions) {
                eprintln!("Ignorando autostart.enable() em build de debug.");
                Ok(())
            } else {
                autolaunch.enable()
            }
        } else {
            autolaunch.disable()
        };
        if let Err(err) = res {
            eprintln!("Falha ao atualizar autostart: {}", err);
        }
    }

    save_settings(&state.data_dir, &next_settings)?;

    if language_changed {
        // Stored provider messages were built in the old language: collect them again
        i18n::set_locale(i18n::resolve_locale(next_settings.language));
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = refresh_now_internal(&handle).await;
        });
    }

    // Kick off immediate collection if a provider was just re-enabled
    let claude_enabled = !prev_claude && next_settings.providers.claude;
    if claude_enabled {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            reload_claude_from_disk(&handle);
            poll_claude_plan_and_update(&handle).await;
            poll_claude_usage_fallback(&handle, false).await;
        });
    }
    if !prev_codex && next_settings.providers.codex {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            reload_codex_from_sessions(&handle);
            poll_codex_rpc_and_update(&handle).await;
        });
    }
    if !prev_agy && next_settings.providers.antigravity {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            poll_agy_and_update(&handle).await;
        });
    }
    if !prev_opc && next_settings.providers.opencode {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            poll_opencode_and_update(&handle).await;
        });
    }
    if !claude_enabled
        && !prev_usage_fallback
        && next_settings.claude_usage_fallback
        && next_settings.providers.claude
    {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            poll_claude_usage_fallback(&handle, false).await;
        });
    }

    Ok(emit_and_sync(app))
}

pub async fn check_for_updates_internal(app: &AppHandle, manual: bool) -> AppSnapshot {
    {
        let state = app.state::<AppState>();
        if let Ok(mut g) = state.update_info.write() {
            g.checking = true;
            g.error = None;
        };
    }
    if manual {
        let _ = emit_and_sync(app);
    }

    let result = crate::updater::check_latest_release(now_unix()).await;
    {
        let state = app.state::<AppState>();
        if let Ok(mut g) = state.update_info.write() {
            match result {
                Ok(info) => {
                    *g = info;
                }
                Err(err) => {
                    g.checking = false;
                    g.checked_at_unix = Some(now_unix());
                    g.error = if manual { Some(err) } else { None };
                }
            }
        };
    }

    emit_and_sync(app)
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> AppSnapshot {
    state.build_snapshot()
}

#[tauri::command]
pub async fn refresh_now(app: AppHandle) -> Result<AppSnapshot, String> {
    refresh_now_internal(&app).await
}

#[tauri::command]
pub fn toggle_panel(app: AppHandle, source: String, window_label: Option<String>) {
    let src = if source.eq_ignore_ascii_case("widget") {
        PanelSource::Widget
    } else {
        PanelSource::Tray
    };
    toggle_panel_internal(&app, src, window_label.as_deref());
}

#[tauri::command]
pub fn hide_panel(app: AppHandle) {
    win32_hide_panel(&app);
}

#[tauri::command]
pub fn update_settings(app: AppHandle, patch: SettingsPatch) -> Result<AppSnapshot, String> {
    update_settings_internal(&app, patch)
}

#[tauri::command]
pub fn install_claude_hook(app: AppHandle) -> Result<AppSnapshot, String> {
    let state = app.state::<AppState>();
    let app_exe = std::env::current_exe()
        .map_err(|e| msg!("Não foi possível localizar o executável do TokenBar: {}", "Could not locate the TokenBar executable: {}", e))?;
    let status = install_integration(&state.claude_dir, &state.data_dir, &app_exe)?;
    if let Ok(mut g) = state.claude_integration.write() {
        *g = status.clone();
    }
    let enabled = current_settings(&app).providers.claude;
    let snap = read_cached_statusline(&state.data_dir, status.installed, enabled, now_unix());
    store_claude_disk_reading(&state, snap);
    Ok(emit_and_sync(&app))
}

#[tauri::command]
pub fn uninstall_claude_hook(app: AppHandle) -> Result<AppSnapshot, String> {
    let state = app.state::<AppState>();
    let status = uninstall_integration(&state.claude_dir, &state.data_dir)?;
    if let Ok(mut g) = state.claude_integration.write() {
        *g = status.clone();
    }
    let enabled = current_settings(&app).providers.claude;
    let snap = read_cached_statusline(&state.data_dir, status.installed, enabled, now_unix());
    store_claude_disk_reading(&state, snap);
    Ok(emit_and_sync(&app))
}

#[tauri::command]
pub async fn set_opencode_api_key(app: AppHandle, key: String) -> Result<AppSnapshot, String> {
    {
        let state = app.state::<AppState>();
        save_opencode_api_key(&state.data_dir, &key)?;
    }

    let mut providers = current_settings(&app).providers;
    if !providers.opencode {
        providers.opencode = true;
        let _ = update_settings_internal(
            &app,
            SettingsPatch {
                providers: Some(providers),
                ..Default::default()
            },
        )?;
    }

    poll_opencode_and_update(&app).await;
    Ok(app.state::<AppState>().build_snapshot())
}

#[tauri::command]
pub fn clear_opencode_api_key(app: AppHandle) -> Result<AppSnapshot, String> {
    let state = app.state::<AppState>();
    clear_opencode_key_file(&state.data_dir)?;
    let enabled = current_settings(&app).providers.opencode;
    if let Ok(mut g) = state.opencode_snap.write() {
        *g = ProviderSnapshot::empty(
            ProviderId::Opencode,
            enabled,
            ProviderStatus::NotConfigured,
            Some(msg!("Configure sua API key do OpenCode Go em Ajustes.", "Add your OpenCode Go API key in Settings.")),
        );
    }
    Ok(emit_and_sync(&app))
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> AppSnapshot {
    check_for_updates_internal(&app, true).await
}

#[tauri::command]
pub fn open_release_page(url: Option<String>) -> Result<(), String> {
    crate::updater::open_github_release_url(url.as_deref())
}

pub fn make_initial_state() -> AppState {
    let data_dir = resolve_data_dir();
    let claude_dir = resolve_claude_dir();
    let codex_sessions_dir = resolve_codex_sessions_dir();
    let settings = crate::config::load_settings(&data_dir);
    i18n::set_locale(i18n::resolve_locale(settings.language));
    let now = now_unix();

    let claude_integration = detect_integration(&claude_dir, &data_dir);
    let claude_snap = read_cached_statusline(
        &data_dir,
        claude_integration.installed,
        settings.providers.claude,
        now,
    );
    let codex_snap = read_latest_rollout_snapshot(&codex_sessions_dir, now, settings.providers.codex)
        .unwrap_or_else(|| {
            ProviderSnapshot::empty(
                ProviderId::Codex,
                settings.providers.codex,
                ProviderStatus::AwaitingData,
                Some(msg!("Carregando limites do Codex...", "Loading Codex limits...")),
            )
        });
    let agy_snap = ProviderSnapshot::empty(
        ProviderId::Antigravity,
        settings.providers.antigravity,
        ProviderStatus::AwaitingData,
        Some(msg!("Carregando limites do Antigravity...", "Loading Antigravity limits...")),
    );
    migrate_opencode_api_key(&data_dir);
    let opencode_configured = load_opencode_api_key(&data_dir).is_some();
    let opencode_snap = ProviderSnapshot::empty(
        ProviderId::Opencode,
        settings.providers.opencode,
        if opencode_configured {
            ProviderStatus::AwaitingData
        } else {
            ProviderStatus::NotConfigured
        },
        Some(
            if opencode_configured {
                msg!("Carregando limites do OpenCode Go...", "Loading OpenCode Go limits...")
            } else {
                msg!("Configure sua API key do OpenCode Go em Ajustes.", "Add your OpenCode Go API key in Settings.")
            },
        ),
    );
    let alerts = AlertTracker::load(&data_dir);

    AppState {
        data_dir,
        claude_dir,
        codex_sessions_dir,
        settings: Arc::new(RwLock::new(settings)),
        floating_state: Arc::new(RwLock::new(false)),
        theme_state: Arc::new(RwLock::new(detect_system_theme())),
        claude_snap: RwLock::new(claude_snap),
        claude_plan: RwLock::new(None),
        claude_usage_busy: Arc::new(AtomicBool::new(false)),
        codex_snap: RwLock::new(codex_snap),
        agy_snap: RwLock::new(agy_snap),
        opencode_snap: RwLock::new(opencode_snap),
        claude_integration: RwLock::new(claude_integration),
        alerts: RwLock::new(alerts),
        refreshing: RwLock::new(false),
        update_info: RwLock::new(UpdateInfo::initial(crate::updater::CURRENT_VERSION)),
        panel_last_opened: RwLock::new(None),
        tray: RwLock::new(None),
    }
}

pub fn init_defaults_and_data_dir(app: &AppHandle) {
    let _ = resolve_data_dir();
    let _ = std::fs::create_dir_all(app.state::<AppState>().data_dir.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{LanguagePreference, PercentMode};

    #[test]
    fn settings_patch_changes_only_what_it_names() {
        let mut settings = AppSettings::default();
        apply_settings_patch(
            &mut settings,
            SettingsPatch {
                offset_x: Some(5000),
                language: Some(LanguagePreference::PtBr),
                autostart_enabled: Some(false),
                percent_mode: Some(PercentMode::Used),
                ..Default::default()
            },
        );
        assert_eq!(settings.offset_x, 800); // clamped
        assert_eq!(settings.language, LanguagePreference::PtBr);
        assert_eq!(settings.percent_mode, PercentMode::Used);
        assert!(!settings.autostart_enabled);
        assert!(settings.autostart_initialized);

        let defaults = AppSettings::default();
        assert_eq!(settings.notifications_enabled, defaults.notifications_enabled);
        assert_eq!(settings.claude_usage_fallback, defaults.claude_usage_fallback);
        assert_eq!(settings.providers.claude, defaults.providers.claude);
    }

    #[test]
    fn claude_fallback_runs_only_when_the_reading_is_old() {
        let mut snap =
            ProviderSnapshot::empty(ProviderId::Claude, true, ProviderStatus::AwaitingData, None);
        snap.updated_at_unix = Some(1000);
        assert!(!is_claude_reading_fresh(&snap, 1001, false));

        snap.status = ProviderStatus::Ok;
        snap.source = Some("claude /usage".to_string());
        assert!(is_claude_reading_fresh(&snap, 1539, false));
        // Next 10 min tick after a reading that took the full 20 s CLI timeout
        assert!(!is_claude_reading_fresh(&snap, 1580, false));

        // A manual refresh only trusts a statusLine reading from the last few seconds
        assert!(!is_claude_reading_fresh(&snap, 1001, true));
        snap.source = Some("statusLine".to_string());
        assert!(is_claude_reading_fresh(&snap, 1044, true));
        assert!(!is_claude_reading_fresh(&snap, 1045, true));
    }

    #[test]
    fn saved_statusline_never_replaces_a_newer_claude_reading() {
        let reading = |status, ts| {
            let mut s = ProviderSnapshot::empty(ProviderId::Claude, true, status, None);
            s.updated_at_unix = ts;
            s
        };
        let current = reading(ProviderStatus::Ok, Some(1000));
        assert!(!should_replace_claude_reading(&current, &reading(ProviderStatus::Ok, Some(999))));
        assert!(!should_replace_claude_reading(&current, &reading(ProviderStatus::AwaitingData, None)));
        assert!(should_replace_claude_reading(&current, &reading(ProviderStatus::Ok, Some(1000))));

        let waiting = reading(ProviderStatus::AwaitingData, None);
        assert!(should_replace_claude_reading(&waiting, &reading(ProviderStatus::Ok, Some(1))));
    }
}
