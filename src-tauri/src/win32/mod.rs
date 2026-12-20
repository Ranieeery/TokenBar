pub mod tray_icon;

use crate::models::{AppSettings, MonitorInfo, MonitorMode, TaskbarPosition};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSource {
    Widget,
    Tray,
}

pub const WIDGET_HEIGHT: i32 = 40;
pub const PANEL_WIDTH: i32 = 376;
pub const PANEL_HEIGHT: i32 = 556;

pub fn widget_width_for_count(enabled_count: usize) -> i32 {
    match enabled_count {
        3 => 252,
        2 => 172,
        _ => 92,
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use windows::core::w;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFOEXW,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
        WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    const MONITORINFOF_PRIMARY: u32 = 1;

    pub fn raw_hwnd_to_win(window: &tauri::WebviewWindow) -> Option<HWND> {
        let hwnd = window.hwnd().ok()?;
        Some(HWND(hwnd.0 as *mut c_void))
    }

    pub fn configure_widget_hwnd(window: &tauri::WebviewWindow) {
        let Some(hwnd) = raw_hwnd_to_win(window) else {
            return;
        };
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let desired =
                ex | (WS_EX_NOACTIVATE.0 as isize) | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_TOPMOST.0 as isize);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);

            let corner = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                std::mem::size_of_val(&corner) as u32,
            );
        }
    }

    pub fn configure_panel_hwnd(window: &tauri::WebviewWindow) {
        let Some(hwnd) = raw_hwnd_to_win(window) else {
            return;
        };
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let desired = ex | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_TOPMOST.0 as isize);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired);

            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                std::mem::size_of_val(&corner) as u32,
            );
        }
    }

    #[derive(Clone)]
    struct RawMonitor {
        hmon: isize,
        info: MonitorInfo,
    }

    fn enum_raw_monitors() -> Vec<RawMonitor> {
        unsafe extern "system" fn cb(
            hmon: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            data: LPARAM,
        ) -> BOOL {
            let list = &mut *(data.0 as *mut Vec<RawMonitor>);
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
                let r = mi.monitorInfo.rcMonitor;
                let is_primary = (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
                let end = mi
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(mi.szDevice.len());
                let raw_name = String::from_utf16_lossy(&mi.szDevice[..end]);
                let index = list.len();
                let label = if is_primary {
                    format!("Monitor {} (Principal)", index + 1)
                } else {
                    format!("Monitor {} ({})", index + 1, raw_name.trim_start_matches(r"\\.\"))
                };
                list.push(RawMonitor {
                    hmon: hmon.0 as isize,
                    info: MonitorInfo {
                        index,
                        name: label,
                        is_primary,
                        left: r.left,
                        top: r.top,
                        width: r.right - r.left,
                        height: r.bottom - r.top,
                    },
                });
            }
            BOOL(1)
        }

        let mut list: Vec<RawMonitor> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(cb),
                LPARAM(&mut list as *mut _ as isize),
            );
        }
        // Sort primary first, then left-to-right
        list.sort_by(|a, b| {
            b.info
                .is_primary
                .cmp(&a.info.is_primary)
                .then(a.info.left.cmp(&b.info.left))
        });
        for (idx, m) in list.iter_mut().enumerate() {
            m.info.index = idx;
            if m.info.is_primary {
                m.info.name = format!("Monitor {} (Principal)", idx + 1);
            } else {
                m.info.name = format!("Monitor {} (Secundário)", idx + 1);
            }
        }
        list
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        enum_raw_monitors().into_iter().map(|m| m.info).collect()
    }

    fn window_class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    fn find_secondary_taskbars() -> Vec<(isize, HWND)> {
        unsafe extern "system" fn cb(hwnd: HWND, data: LPARAM) -> BOOL {
            let out = &mut *(data.0 as *mut Vec<(isize, HWND)>);
            let cls = window_class_name(hwnd);
            if cls == "Shell_SecondaryTrayWnd" {
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                out.push((hmon.0 as isize, hwnd));
            }
            BOOL(1)
        }

        let mut out: Vec<(isize, HWND)> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
        }
        out
    }

    fn find_taskbar_for_monitor(hmon: isize, is_primary: bool, secondaries: &[(isize, HWND)]) -> Option<HWND> {
        if is_primary {
            let primary = unsafe { FindWindowW(w!("Shell_TrayWnd"), None).ok()? };
            if !primary.0.is_null() {
                return Some(primary);
            }
        }
        secondaries
            .iter()
            .find(|(m, _)| *m == hmon)
            .map(|(_, hwnd)| *hwnd)
    }

    fn get_rect(hwnd: HWND) -> Option<RECT> {
        let mut rect = RECT::default();
        unsafe {
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                Some(rect)
            } else {
                None
            }
        }
    }

    fn get_tray_notify_rect(taskbar: HWND) -> Option<RECT> {
        let notify = unsafe { FindWindowExW(taskbar, HWND::default(), w!("TrayNotifyWnd"), None).ok()? };
        if notify.0.is_null() {
            return None;
        }
        get_rect(notify)
    }

    fn is_monitor_fullscreen(mon: &RawMonitor, own_pid: u32) -> bool {
        unsafe {
            if let Ok(state) = SHQueryUserNotificationState() {
                if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                    let fg = GetForegroundWindow();
                    if !fg.0.is_null() {
                        let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                        if fg_mon.0 as isize == mon.hmon {
                            return true;
                        }
                    }
                }
            }

            let fg = GetForegroundWindow();
            if fg.0.is_null() || !IsWindowVisible(fg).as_bool() {
                return false;
            }

            let mut fg_pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            if fg_pid == own_pid {
                return false;
            }

            let fg_mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            if fg_mon.0 as isize != mon.hmon {
                return false;
            }

            let cls = window_class_name(fg);
            if matches!(
                cls.as_str(),
                "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
            ) {
                return false;
            }

            let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
            if (style & WS_CAPTION.0) != 0 {
                return false;
            }

            let Some(r) = get_rect(fg) else {
                return false;
            };
            let m = &mon.info;
            r.left <= m.left + 1
                && r.top <= m.top + 1
                && r.right >= (m.left + m.width - 1)
                && r.bottom >= (m.top + m.height - 1)
        }
    }

    fn apply_widget_rect(
        hwnd: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        reassert_topmost: bool,
        currently_visible: bool,
    ) {
        unsafe {
            if !currently_visible {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            } else if reassert_topmost {
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            }
        }
    }

    fn hide_widget(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    fn ensure_secondary_window(app: &AppHandle) {
        if app.get_webview_window("widget-secondary").is_some() {
            return;
        }
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.get_webview_window("widget-secondary").is_some() {
                return;
            }
            if let Ok(win) = WebviewWindowBuilder::new(
                &handle,
                "widget-secondary",
                WebviewUrl::App("widget.html".into()),
            )
            .title("TokenBar")
            .inner_size(252.0, 40.0)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false)
            .build()
            {
                configure_widget_hwnd(&win);
            }
        });
    }

    #[derive(Default)]
    struct WindowTracking {
        visible: bool,
        rect: (i32, i32, i32, i32),
        last_topmost: Option<Instant>,
    }

    pub fn spawn_positioner_thread(
        app: AppHandle,
        settings_provider: Arc<RwLock<AppSettings>>,
        floating_state: Arc<RwLock<bool>>,
    ) {
        std::thread::spawn(move || {
            let own_pid = unsafe { GetCurrentProcessId() };
            let mut primary_track = WindowTracking::default();
            let mut secondary_track = WindowTracking::default();
            let mut last_floating = false;

            // Configure initial windows
            if let Some(w) = app.get_webview_window("widget") {
                configure_widget_hwnd(&w);
            }
            if let Some(p) = app.get_webview_window("panel") {
                configure_panel_hwnd(&p);
            }

            loop {
                std::thread::sleep(Duration::from_millis(75));

                let settings = match settings_provider.read() {
                    Ok(s) => s.clone(),
                    Err(_) => continue,
                };

                let monitors = enum_raw_monitors();
                if monitors.is_empty() {
                    continue;
                }
                let secondaries = find_secondary_taskbars();

                let panel_open = app
                    .get_webview_window("panel")
                    .and_then(|p| p.is_visible().ok())
                    .unwrap_or(false);

                let widget_w = widget_width_for_count(settings.providers.enabled_count());
                let widget_h = WIDGET_HEIGHT;

                let primary_mon = monitors.iter().find(|m| m.info.is_primary).or(monitors.first());
                let secondary_mon = monitors.iter().find(|m| !m.info.is_primary);

                let show_primary = matches!(settings.monitor_mode, MonitorMode::Primary | MonitorMode::All);
                let show_secondary = matches!(settings.monitor_mode, MonitorMode::Secondary | MonitorMode::All)
                    && secondary_mon.is_some();

                // Fallback to primary if user selected Secondary but only 1 monitor is connected
                let effective_primary = show_primary
                    || (settings.monitor_mode == MonitorMode::Secondary && secondary_mon.is_none());

                let mut any_floating = false;

                let update_one = |label: &str,
                                  mon_opt: Option<&RawMonitor>,
                                  want_show: bool,
                                  track: &mut WindowTracking,
                                  any_floating_ref: &mut bool| {
                    let Some(win) = app.get_webview_window(label) else {
                        return;
                    };
                    let Some(hwnd) = raw_hwnd_to_win(&win) else {
                        return;
                    };

                    if !want_show {
                        if track.visible {
                            hide_widget(hwnd);
                            track.visible = false;
                        }
                        return;
                    }
                    let Some(mon) = mon_opt else {
                        if track.visible {
                            hide_widget(hwnd);
                            track.visible = false;
                        }
                        return;
                    };

                    if is_monitor_fullscreen(mon, own_pid) {
                        if track.visible {
                            hide_widget(hwnd);
                            track.visible = false;
                        }
                        return;
                    }

                    let mon_bottom = mon.info.top + mon.info.height;
                    let tb_hwnd = find_taskbar_for_monitor(mon.hmon, mon.info.is_primary, &secondaries);
                    let tb_rect = tb_hwnd.and_then(get_rect);

                    let taskbar_visible = tb_rect
                        .map(|r| (mon_bottom - r.top) >= 12)
                        .unwrap_or(false);

                    let (should_show, y, is_floating) = if settings.always_visible {
                        if let (true, Some(r)) = (taskbar_visible, tb_rect) {
                            let tb_h = (mon_bottom - r.top).clamp(WIDGET_HEIGHT, 96);
                            (true, r.top + (tb_h - widget_h) / 2, false)
                        } else {
                            (true, mon_bottom - widget_h - 6, true)
                        }
                    } else if taskbar_visible || panel_open {
                        let top = tb_rect.map(|r| r.top).unwrap_or(mon_bottom - 48);
                        let tb_h = (mon_bottom - top).clamp(WIDGET_HEIGHT, 96);
                        (true, top + (tb_h - widget_h) / 2, false)
                    } else {
                        (false, 0, false)
                    };

                    if !should_show {
                        if track.visible {
                            hide_widget(hwnd);
                            track.visible = false;
                        }
                        return;
                    }

                    if is_floating {
                        *any_floating_ref = true;
                    }

                    let base_x = match settings.taskbar_position {
                        TaskbarPosition::Left => mon.info.left + 12,
                        TaskbarPosition::Right => {
                            if let Some(tb) = tb_hwnd {
                                if let Some(notify_r) = get_tray_notify_rect(tb) {
                                    notify_r.left - widget_w - 8
                                } else {
                                    mon.info.left + mon.info.width - 220 - widget_w
                                }
                            } else {
                                mon.info.left + mon.info.width - 220 - widget_w
                            }
                        }
                    };
                    let min_x = mon.info.left + 4;
                    let max_x = mon.info.left + mon.info.width - widget_w - 4;
                    let x = (base_x + settings.offset_x).clamp(min_x, max_x.max(min_x));

                    let new_rect = (x, y, widget_w, widget_h);
                    let rect_changed = track.rect != new_rect;
                    let topmost_due = track
                        .last_topmost
                        .map(|t| t.elapsed() >= Duration::from_millis(300))
                        .unwrap_or(true);

                    if !track.visible || rect_changed || topmost_due {
                        apply_widget_rect(
                            hwnd,
                            x,
                            y,
                            widget_w,
                            widget_h,
                            rect_changed || topmost_due,
                            track.visible,
                        );
                        track.visible = true;
                        track.rect = new_rect;
                        track.last_topmost = Some(Instant::now());
                    }
                };

                update_one("widget", primary_mon, effective_primary, &mut primary_track, &mut any_floating);

                if show_secondary {
                    ensure_secondary_window(&app);
                }
                update_one(
                    "widget-secondary",
                    secondary_mon,
                    show_secondary,
                    &mut secondary_track,
                    &mut any_floating,
                );

                if any_floating != last_floating {
                    last_floating = any_floating;
                    if let Ok(mut fg) = floating_state.write() {
                        *fg = any_floating;
                    }
                    let _ = app.emit("tokenbar://floating", any_floating);
                }
            }
        });
    }

    pub fn position_and_show_panel(
        app: &AppHandle,
        source: PanelSource,
        widget_label: Option<&str>,
    ) -> &'static str {
        let Some(panel) = app.get_webview_window("panel") else {
            return "bottom-right";
        };
        configure_panel_hwnd(&panel);

        let monitors = enum_raw_monitors();
        let primary = monitors
            .iter()
            .find(|m| m.info.is_primary)
            .or_else(|| monitors.first());

        let (mut x, mut y, origin) = match (source, widget_label) {
            (PanelSource::Widget, Some(lbl)) => {
                if let Some(w_win) = app.get_webview_window(lbl) {
                    if let Some(w_hwnd) = raw_hwnd_to_win(&w_win) {
                        if let Some(wr) = get_rect(w_hwnd) {
                            let hmon = unsafe { MonitorFromWindow(w_hwnd, MONITOR_DEFAULTTONEAREST) };
                            let mon = monitors
                                .iter()
                                .find(|m| m.hmon == hmon.0 as isize)
                                .or(primary);
                            let px = if let Some(m) = mon {
                                wr.left.clamp(
                                    m.info.left + 8,
                                    (m.info.left + m.info.width - PANEL_WIDTH - 8).max(m.info.left + 8),
                                )
                            } else {
                                wr.left
                            };
                            let py = wr.top - PANEL_HEIGHT - 8;
                            let orig = if let Some(m) = mon {
                                if wr.left > m.info.left + m.info.width / 2 {
                                    "bottom-right"
                                } else {
                                    "bottom-left"
                                }
                            } else {
                                "bottom-left"
                            };
                            (px, py, orig)
                        } else {
                            (12, 460, "bottom-left")
                        }
                    } else {
                        (12, 460, "bottom-left")
                    }
                } else {
                    (12, 460, "bottom-left")
                }
            }
            _ => {
                if let Some(m) = primary {
                    let px = m.info.left + m.info.width - PANEL_WIDTH - 12;
                    let py = m.info.top + m.info.height - 56 - PANEL_HEIGHT;
                    (px, py, "bottom-right")
                } else {
                    (100, 100, "bottom-right")
                }
            }
        };

        if let Some(m) = primary {
            if y < m.info.top + 8 && source == PanelSource::Tray {
                y = m.info.top + 8;
            }
            if x < m.info.left + 8 && source == PanelSource::Tray {
                x = m.info.left + 8;
            }
        }

        if let Some(p_hwnd) = raw_hwnd_to_win(&panel) {
            unsafe {
                let _ = SetWindowPos(
                    p_hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    PANEL_WIDTH,
                    PANEL_HEIGHT,
                    SWP_SHOWWINDOW,
                );
            }
        }
        let _ = panel.show();
        let _ = panel.set_focus();
        origin
    }

    pub fn hide_panel(app: &AppHandle) {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.hide();
        }
    }

    pub fn ensure_panel_topmost_no_resize(app: &AppHandle) {
        if let Some(panel) = app.get_webview_window("panel") {
            if let Some(hwnd) = raw_hwnd_to_win(&panel) {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        Vec::new()
    }

    pub fn spawn_positioner_thread(
        _app: AppHandle,
        _settings_provider: Arc<RwLock<AppSettings>>,
        _floating_state: Arc<RwLock<bool>>,
    ) {
    }

    pub fn position_and_show_panel(
        app: &AppHandle,
        _source: PanelSource,
        _widget_label: Option<&str>,
    ) -> &'static str {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.show();
            let _ = panel.set_focus();
        }
        "bottom-right"
    }

    pub fn hide_panel(app: &AppHandle) {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.hide();
        }
    }

    pub fn configure_widget_hwnd(_window: &tauri::WebviewWindow) {}
    pub fn configure_panel_hwnd(_window: &tauri::WebviewWindow) {}
    pub fn ensure_panel_topmost_no_resize(_app: &AppHandle) {}
}

pub use platform::{
    configure_panel_hwnd, configure_widget_hwnd, ensure_panel_topmost_no_resize,
    enumerate_monitors, hide_panel, position_and_show_panel, spawn_positioner_thread,
};
