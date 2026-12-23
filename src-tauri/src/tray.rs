use crate::i18n::{self, BackendStrings};
use crate::models::{AppSnapshot, BarWindowMode, PercentMode, SettingsPatch, ThemeKind};
use crate::win32::tray_icon::{render_tray_icon, TRAY_ICON_SIZE};
use crate::win32::PanelSource;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

pub struct TrayHandles {
    pub open_item: MenuItem<Wry>,
    pub refresh_item: MenuItem<Wry>,
    pub bar_mode_submenu: Submenu<Wry>,
    pub always_visible: CheckMenuItem<Wry>,
    pub autostart: CheckMenuItem<Wry>,
    pub notifications: CheckMenuItem<Wry>,
    pub notify_on_reset: CheckMenuItem<Wry>,
    pub bar_mode_auto: CheckMenuItem<Wry>,
    pub bar_mode_5h: CheckMenuItem<Wry>,
    pub bar_mode_7d: CheckMenuItem<Wry>,
    pub toggle_claude: CheckMenuItem<Wry>,
    pub toggle_codex: CheckMenuItem<Wry>,
    pub toggle_antigravity: CheckMenuItem<Wry>,
    pub toggle_opencode: CheckMenuItem<Wry>,
    pub quit_item: MenuItem<Wry>,
}

fn enabled_bar_values(snapshot: &AppSnapshot) -> Vec<Option<f64>> {
    snapshot
        .providers
        .iter()
        .filter(|p| p.enabled)
        .map(|p| p.critical_remaining)
        .collect()
}

fn notifications_label(s: &BackendStrings, mode: PercentMode) -> &'static str {
    match mode {
        PercentMode::Remaining => s.notifications_remaining,
        PercentMode::Used => s.notifications_used,
    }
}

fn format_tooltip(snapshot: &AppSnapshot) -> String {
    let s = i18n::strings(snapshot.locale);
    let mode = snapshot.settings.percent_mode;
    // Windows cuts tray tooltips at 127 characters: keep the title short
    let mut lines = vec![match mode {
        PercentMode::Remaining => s.tooltip_title_remaining.to_string(),
        PercentMode::Used => s.tooltip_title_used.to_string(),
    }];
    for p in &snapshot.providers {
        if !p.enabled {
            lines.push(format!("{}: {}", p.tag, s.tooltip_hidden));
        } else if let Some(pct) = p.critical_remaining {
            let win = p
                .critical_window_label
                .as_deref()
                .map(|w| format!(" ({})", w))
                .unwrap_or_default();
            lines.push(format!("{}: {:.0}%{}", p.tag, mode.shown(pct).round(), win));
        } else {
            lines.push(format!("{}: --", p.tag));
        }
    }
    lines.join("\n")
}

pub fn build_tray(
    app: &AppHandle,
    initial: &AppSnapshot,
) -> Result<TrayHandles, Box<dyn std::error::Error>> {
    let s = i18n::strings(initial.locale);
    let open_item = MenuItem::with_id(app, "open_panel", s.open_panel, true, None::<&str>)?;
    let refresh_item = MenuItem::with_id(app, "refresh_now", s.refresh_now, true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let always_visible = CheckMenuItem::with_id(
        app,
        "always_visible",
        s.always_visible,
        true,
        initial.settings.always_visible,
        None::<&str>,
    )?;
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        s.autostart,
        true,
        initial.settings.autostart_enabled,
        None::<&str>,
    )?;
    let notifications = CheckMenuItem::with_id(
        app,
        "notifications",
        notifications_label(&s, initial.settings.percent_mode),
        true,
        initial.settings.notifications_enabled,
        None::<&str>,
    )?;
    let notify_on_reset = CheckMenuItem::with_id(
        app,
        "notify_on_reset",
        s.notify_on_reset,
        true,
        initial.settings.notify_on_reset,
        None::<&str>,
    )?;
    let bar_mode_auto = CheckMenuItem::with_id(
        app,
        "bar_mode_auto",
        s.bar_mode_auto,
        true,
        initial.settings.bar_window_mode == BarWindowMode::Auto,
        None::<&str>,
    )?;
    let bar_mode_5h = CheckMenuItem::with_id(
        app,
        "bar_mode_5h",
        s.bar_mode_5h,
        true,
        initial.settings.bar_window_mode == BarWindowMode::FiveHour,
        None::<&str>,
    )?;
    let bar_mode_7d = CheckMenuItem::with_id(
        app,
        "bar_mode_7d",
        s.bar_mode_7d,
        true,
        initial.settings.bar_window_mode == BarWindowMode::SevenDay,
        None::<&str>,
    )?;
    let bar_mode_submenu = Submenu::with_items(
        app,
        s.bar_window_submenu,
        true,
        &[&bar_mode_auto, &bar_mode_5h, &bar_mode_7d],
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let toggle_claude = CheckMenuItem::with_id(
        app,
        "toggle_claude",
        "Claude Code (CLD)",
        true,
        initial.settings.providers.claude,
        None::<&str>,
    )?;
    let toggle_codex = CheckMenuItem::with_id(
        app,
        "toggle_codex",
        "ChatGPT / Codex (CDX)",
        true,
        initial.settings.providers.codex,
        None::<&str>,
    )?;
    let toggle_antigravity = CheckMenuItem::with_id(
        app,
        "toggle_antigravity",
        "Antigravity (AGY)",
        true,
        initial.settings.providers.antigravity,
        None::<&str>,
    )?;
    let toggle_opencode = CheckMenuItem::with_id(
        app,
        "toggle_opencode",
        "OpenCode Go (OPC)",
        true,
        initial.settings.providers.opencode,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", s.quit, true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &refresh_item,
            &sep1,
            &bar_mode_submenu,
            &always_visible,
            &autostart,
            &notifications,
            &notify_on_reset,
            &sep2,
            &toggle_claude,
            &toggle_codex,
            &toggle_antigravity,
            &toggle_opencode,
            &sep3,
            &quit_item,
        ],
    )?;

    let rgba = render_tray_icon(
        &enabled_bar_values(initial),
        initial.settings.percent_mode,
        initial.theme.taskbar == ThemeKind::Light,
    );
    let icon = Image::new_owned(rgba, TRAY_ICON_SIZE as u32, TRAY_ICON_SIZE as u32);

    let _tray = TrayIconBuilder::with_id("tokenbar-tray")
        .icon(icon)
        .tooltip(format_tooltip(initial))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let app_handle = app.clone();
            match event.id.as_ref() {
                "open_panel" => {
                    crate::commands::toggle_panel_internal(&app_handle, PanelSource::Tray, None);
                }
                "refresh_now" => {
                    tauri::async_runtime::spawn(async move {
                        let _ = crate::commands::refresh_now_internal(&app_handle).await;
                    });
                }
                "always_visible" => {
                    let current = crate::commands::current_settings(&app_handle);
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            always_visible: Some(!current.always_visible),
                            ..Default::default()
                        },
                    );
                }
                "autostart" => {
                    let current = crate::commands::current_settings(&app_handle);
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            autostart_enabled: Some(!current.autostart_enabled),
                            ..Default::default()
                        },
                    );
                }
                "notifications" => {
                    let current = crate::commands::current_settings(&app_handle);
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            notifications_enabled: Some(!current.notifications_enabled),
                            ..Default::default()
                        },
                    );
                }
                "notify_on_reset" => {
                    let current = crate::commands::current_settings(&app_handle);
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            notify_on_reset: Some(!current.notify_on_reset),
                            ..Default::default()
                        },
                    );
                }
                "bar_mode_auto" => {
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            bar_window_mode: Some(BarWindowMode::Auto),
                            ..Default::default()
                        },
                    );
                }
                "bar_mode_5h" => {
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            bar_window_mode: Some(BarWindowMode::FiveHour),
                            ..Default::default()
                        },
                    );
                }
                "bar_mode_7d" => {
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            bar_window_mode: Some(BarWindowMode::SevenDay),
                            ..Default::default()
                        },
                    );
                }
                "toggle_claude" => {
                    let mut providers = crate::commands::current_settings(&app_handle).providers;
                    providers.claude = !providers.claude;
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            providers: Some(providers),
                            ..Default::default()
                        },
                    );
                }
                "toggle_codex" => {
                    let mut providers = crate::commands::current_settings(&app_handle).providers;
                    providers.codex = !providers.codex;
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            providers: Some(providers),
                            ..Default::default()
                        },
                    );
                }
                "toggle_antigravity" => {
                    let mut providers = crate::commands::current_settings(&app_handle).providers;
                    providers.antigravity = !providers.antigravity;
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            providers: Some(providers),
                            ..Default::default()
                        },
                    );
                }
                "toggle_opencode" => {
                    let mut providers = crate::commands::current_settings(&app_handle).providers;
                    providers.opencode = !providers.opencode;
                    let _ = crate::commands::update_settings_internal(
                        &app_handle,
                        SettingsPatch {
                            providers: Some(providers),
                            ..Default::default()
                        },
                    );
                }
                "quit" => {
                    app_handle.exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // Pressing the button already closed an open panel
                if crate::win32::panel_just_closed_by_click() {
                    return;
                }
                let app = tray.app_handle().clone();
                crate::commands::toggle_panel_internal(&app, PanelSource::Tray, None);
            }
        })
        .build(app)?;

    Ok(TrayHandles {
        open_item,
        refresh_item,
        bar_mode_submenu,
        always_visible,
        autostart,
        notifications,
        notify_on_reset,
        bar_mode_auto,
        bar_mode_5h,
        bar_mode_7d,
        toggle_claude,
        toggle_codex,
        toggle_antigravity,
        toggle_opencode,
        quit_item,
    })
}

pub fn sync_tray(app: &AppHandle, handles: &TrayHandles, snapshot: &AppSnapshot) {
    let s = i18n::strings(snapshot.locale);
    let _ = handles.open_item.set_text(s.open_panel);
    let _ = handles.refresh_item.set_text(s.refresh_now);
    let _ = handles.bar_mode_submenu.set_text(s.bar_window_submenu);
    let _ = handles.bar_mode_auto.set_text(s.bar_mode_auto);
    let _ = handles.bar_mode_5h.set_text(s.bar_mode_5h);
    let _ = handles.bar_mode_7d.set_text(s.bar_mode_7d);
    let _ = handles.always_visible.set_text(s.always_visible);
    let _ = handles.autostart.set_text(s.autostart);
    let _ = handles
        .notifications
        .set_text(notifications_label(&s, snapshot.settings.percent_mode));
    let _ = handles.notify_on_reset.set_text(s.notify_on_reset);
    let _ = handles.quit_item.set_text(s.quit);

    let _ = handles
        .always_visible
        .set_checked(snapshot.settings.always_visible);
    let _ = handles
        .autostart
        .set_checked(snapshot.settings.autostart_enabled);
    let _ = handles
        .notifications
        .set_checked(snapshot.settings.notifications_enabled);
    let _ = handles
        .notify_on_reset
        .set_checked(snapshot.settings.notify_on_reset);
    let _ = handles
        .bar_mode_auto
        .set_checked(snapshot.settings.bar_window_mode == BarWindowMode::Auto);
    let _ = handles
        .bar_mode_5h
        .set_checked(snapshot.settings.bar_window_mode == BarWindowMode::FiveHour);
    let _ = handles
        .bar_mode_7d
        .set_checked(snapshot.settings.bar_window_mode == BarWindowMode::SevenDay);
    let _ = handles
        .toggle_claude
        .set_checked(snapshot.settings.providers.claude);
    let _ = handles
        .toggle_codex
        .set_checked(snapshot.settings.providers.codex);
    let _ = handles
        .toggle_antigravity
        .set_checked(snapshot.settings.providers.antigravity);
    let _ = handles
        .toggle_opencode
        .set_checked(snapshot.settings.providers.opencode);

    if let Some(tray) = app.tray_by_id("tokenbar-tray") {
        let rgba = render_tray_icon(
            &enabled_bar_values(snapshot),
            snapshot.settings.percent_mode,
            snapshot.theme.taskbar == ThemeKind::Light,
        );
        let icon = Image::new_owned(rgba, TRAY_ICON_SIZE as u32, TRAY_ICON_SIZE as u32);
        let _ = tray.set_icon(Some(icon));
        let _ = tray.set_tooltip(Some(format_tooltip(snapshot)));
    }
}
