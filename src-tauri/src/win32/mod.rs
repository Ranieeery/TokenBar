pub mod tray_icon;

use crate::models::{AppSettings, MonitorInfo, MonitorMode, SystemTheme, TaskbarPosition, ThemeKind};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSource {
    Widget,
    Tray,
}

pub const WIDGET_HEIGHT: i32 = 38;
pub const PANEL_WIDTH: i32 = 352;
pub const PANEL_HEIGHT: i32 = 496;

pub fn widget_width_for_count(enabled_count: usize) -> i32 {
    if enabled_count <= 1 {
        84
    } else {
        (enabled_count as i32) * 74 + 10
    }
}

/// How long the panel stays open without being used, focused or not.
const PANEL_IDLE_CLOSE: Duration = Duration::from_secs(3);

/// Clicks this soon after a screen capture still belong to the capture.
const CAPTURE_SETTLE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy)]
struct PanelWatch {
    capturing: bool,
    /// Time since the screen capture was last in front, if it was.
    since_capture: Option<Duration>,
    clicked_outside: bool,
    /// Time since the panel was last used: mouse or keyboard input on it, or a capture.
    unused_for: Duration,
}

/// Whether an open panel should close: at once on a click outside of it, or after
/// some seconds without use. Never while the Windows screen capture is
/// open, so the panel can be captured.
fn panel_should_close(w: PanelWatch) -> bool {
    if w.capturing {
        return false;
    }
    let click_counts = w.since_capture.is_none_or(|t| t >= CAPTURE_SETTLE);
    (w.clicked_outside && click_counts) || w.unused_for >= PANEL_IDLE_CLOSE
}

/// The capture overlay is a topmost window; the Snipping Tool editor, which
/// runs from the same executable, is not.
fn is_capture_overlay(exe: &str, topmost: bool) -> bool {
    match exe {
        "screenclippinghost.exe" => true,
        "snippingtool.exe" => topmost,
        _ => false,
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, BOOL, HMODULE, HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute,
        DWMSBT_TRANSIENTWINDOW, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_SYSTEMBACKDROP_TYPE,
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND,
    };
    use windows::Win32::UI::Controls::MARGINS;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFOEXW,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        REG_DWORD, REG_VALUE_TYPE,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetCursorPos,
        GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsWindow, IsWindowVisible, MsgWaitForMultipleObjects,
        PeekMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        WindowFromPoint, EVENT_OBJECT_LOCATIONCHANGE, GA_ROOTOWNER, GWL_EXSTYLE, GWL_STYLE, GW_HWNDPREV, HWND_TOPMOST, MSG,
        OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING,
        SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
        WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    const MONITORINFOF_PRIMARY: u32 = 1;
    const FADE_OUT_MS: u64 = 95;
    const BURST_IDLE_MS: u32 = 140;
    const BURST_ACTIVE_MS: u32 = 16;

    static MOTION_DIRTY: AtomicBool = AtomicBool::new(false);
    static BURST_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
    static THREAD_START_EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

    fn monotonic_ms() -> u64 {
        THREAD_START_EPOCH
            .get_or_init(Instant::now)
            .elapsed()
            .as_millis() as u64
    }

    fn bump_burst(duration_ms: u64) {
        let target = monotonic_ms().saturating_add(duration_ms);
        let mut current = BURST_UNTIL_MS.load(Ordering::Relaxed);
        while target > current {
            match BURST_UNTIL_MS.compare_exchange_weak(
                current,
                target,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        _id_child: i32,
        _id_event_thread: u32,
        _dwms_event_time: u32,
    ) {
        if event != EVENT_OBJECT_LOCATIONCHANGE || id_object != OBJID_WINDOW.0 || hwnd.0.is_null() {
            return;
        }
        let cls = window_class_name(hwnd);
        if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
            MOTION_DIRTY.store(true, Ordering::Release);
            bump_burst(500);
        }
    }

    pub fn raw_hwnd_to_win(window: &tauri::WebviewWindow) -> Option<HWND> {
        let hwnd = window.hwnd().ok()?;
        Some(HWND(hwnd.0))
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

    fn read_personalize_dword(key: HKEY, value_name: &str) -> Option<u32> {
        let name_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut val_type = REG_VALUE_TYPE(0);
        let mut data: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            RegQueryValueExW(
                key,
                windows::core::PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut size),
            )
            .is_ok()
        };
        if ok && val_type == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }

    pub fn detect_system_theme() -> SystemTheme {
        let mut theme = SystemTheme::default();
        let sub_w: Vec<u16> =
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
        let mut hkey = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                windows::core::PCWSTR(sub_w.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_ok()
        } {
            if let Some(v) = read_personalize_dword(hkey, "AppsUseLightTheme") {
                theme.app = if v == 1 { ThemeKind::Light } else { ThemeKind::Dark };
            }
            if let Some(v) = read_personalize_dword(hkey, "SystemUsesLightTheme") {
                theme.taskbar = if v == 1 { ThemeKind::Light } else { ThemeKind::Dark };
            }
            unsafe {
                let _ = RegCloseKey(hkey);
            }
        }
        theme
    }

    pub fn apply_panel_theme_hwnd(window: &tauri::WebviewWindow, theme: ThemeKind) {
        let Some(hwnd) = raw_hwnd_to_win(window) else {
            return;
        };
        unsafe {
            let dark = BOOL(if theme == ThemeKind::Dark { 1 } else { 0 });
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const c_void,
                std::mem::size_of_val(&dark) as u32,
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

            let backdrop = DWMSBT_TRANSIENTWINDOW;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &backdrop as *const _ as *const c_void,
                std::mem::size_of_val(&backdrop) as u32,
            );

            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        apply_panel_theme_hwnd(window, detect_system_theme().app);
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

    fn get_taskbar_visual_rect(hwnd: HWND) -> Option<RECT> {
        let mut rect = RECT::default();
        let res = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut _ as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
        };
        if res.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
            return Some(rect);
        }
        get_rect(hwnd)
    }

    fn get_tray_notify_rect(taskbar: HWND) -> Option<RECT> {
        let notify = unsafe { FindWindowExW(taskbar, HWND::default(), w!("TrayNotifyWnd"), None).ok()? };
        if notify.0.is_null() {
            return None;
        }
        get_taskbar_visual_rect(notify)
    }

    fn process_exe_name(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || len == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit(['\\', '/'])
                .next()
                .map(|s| s.to_ascii_lowercase())
        }
    }

    fn is_capture_overlay_active(own_pid: u32) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() || !IsWindowVisible(fg).as_bool() {
                return false;
            }
            let mut fg_pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut fg_pid));
            if fg_pid == own_pid || fg_pid == 0 {
                return false;
            }
            matches!(
                process_exe_name(fg_pid).as_deref(),
                Some("screenclippinghost.exe")
            )
        }
    }

    fn is_monitor_fullscreen(mon: &RawMonitor, own_pid: u32) -> bool {
        if is_capture_overlay_active(own_pid) {
            return true;
        }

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

    fn is_window_above(target: HWND, reference: HWND) -> bool {
        let mut cur = reference;
        for _ in 0..64 {
            let Ok(prev) = (unsafe { GetWindow(cur, GW_HWNDPREV) }) else {
                return false;
            };
            if prev.0.is_null() {
                return false;
            }
            if prev == target {
                return true;
            }
            cur = prev;
        }
        false
    }

    fn insert_after_for_taskbar(widget_hwnd: HWND, tb_hwnd: Option<HWND>) -> HWND {
        if let Some(tb) = tb_hwnd {
            if let Ok(prev) = unsafe { GetWindow(tb, GW_HWNDPREV) } {
                if !prev.0.is_null() && prev != widget_hwnd {
                    return prev;
                }
            }
        }
        HWND_TOPMOST
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_widget_rect(
        hwnd: HWND,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        tb_hwnd: Option<HWND>,
        need_zorder: bool,
        currently_visible: bool,
    ) {
        unsafe {
            if !currently_visible {
                let after = insert_after_for_taskbar(hwnd, tb_hwnd);
                let _ = SetWindowPos(
                    hwnd,
                    after,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOSENDCHANGING,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            } else if need_zorder {
                let after = insert_after_for_taskbar(hwnd, tb_hwnd);
                let _ = SetWindowPos(
                    hwnd,
                    after,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            } else {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
    }

    fn emit_widget_visible(app: &AppHandle, label: &str, visible: bool) {
        let _ = app.emit_to(label, "tokenbar://widget-visible", visible);
    }

    fn hide_widget(hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    fn install_taskbar_hook() -> (Option<HWINEVENTHOOK>, HWND, u32) {
        unsafe {
            let tray = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default();
            if tray.0.is_null() {
                return (None, HWND::default(), 0);
            }
            let mut tray_pid = 0u32;
            GetWindowThreadProcessId(tray, Some(&mut tray_pid));
            if tray_pid == 0 {
                return (None, tray, 0);
            }
            let hook = SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                HMODULE::default(),
                Some(win_event_proc),
                tray_pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            if hook.is_invalid() {
                (None, tray, tray_pid)
            } else {
                (Some(hook), tray, tray_pid)
            }
        }
    }

    fn pump_thread_messages() {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn cursor_near_bottom_edge(monitors: &[RawMonitor]) -> bool {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        monitors.iter().any(|m| {
            let left = m.info.left;
            let right = left + m.info.width;
            let bottom = m.info.top + m.info.height;
            pt.x >= left && pt.x <= right && pt.y >= bottom - 8 && pt.y <= bottom + 2
        })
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
            .inner_size(232.0, 38.0)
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
        fading_out: bool,
        hide_deadline: Option<Instant>,
        rect: (i32, i32, i32, i32),
    }

    pub fn spawn_positioner_thread(
        app: AppHandle,
        settings_provider: Arc<RwLock<AppSettings>>,
        floating_state: Arc<RwLock<bool>>,
        theme_state: Arc<RwLock<SystemTheme>>,
    ) {
        std::thread::spawn(move || {
            let own_pid = unsafe { GetCurrentProcessId() };
            let mut primary_track = WindowTracking::default();
            let mut secondary_track = WindowTracking::default();
            let mut last_floating = false;
            let mut last_theme = detect_system_theme();
            let mut last_theme_check = Instant::now();

            // Configure initial windows
            if let Some(w) = app.get_webview_window("widget") {
                configure_widget_hwnd(&w);
            }
            if let Some(p) = app.get_webview_window("panel") {
                configure_panel_hwnd(&p);
            }

            let (mut hook_handle, mut hooked_tray, mut hooked_pid) = install_taskbar_hook();
            let mut last_hook_check = Instant::now();

            loop {
                let now_ms = monotonic_ms();
                let burst_active = now_ms < BURST_UNTIL_MS.load(Ordering::Relaxed);
                let pending_fade =
                    primary_track.hide_deadline.is_some() || secondary_track.hide_deadline.is_some();
                let wait_ms = if burst_active || pending_fade {
                    BURST_ACTIVE_MS
                } else {
                    BURST_IDLE_MS
                };

                unsafe {
                    let _ = MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
                }
                pump_thread_messages();
                let _motion_fired = MOTION_DIRTY.swap(false, Ordering::AcqRel);

                // Poll Windows Light/Dark theme once per second for live switching
                if last_theme_check.elapsed() >= Duration::from_secs(1) {
                    last_theme_check = Instant::now();
                    let next_theme = detect_system_theme();
                    if next_theme != last_theme {
                        last_theme = next_theme;
                        if let Ok(mut tg) = theme_state.write() {
                            *tg = next_theme;
                        }
                        if let Some(p) = app.get_webview_window("panel") {
                            apply_panel_theme_hwnd(&p, next_theme.app);
                        }
                        let _ = app.emit("tokenbar://theme", next_theme);
                        crate::commands::sync_tray_only(&app);
                    }
                }

                // Re-hook if explorer.exe restarted or initial hook wasn't available
                if last_hook_check.elapsed() >= Duration::from_secs(2) {
                    last_hook_check = Instant::now();
                    let tray_alive = !hooked_tray.0.is_null()
                        && unsafe { IsWindow(hooked_tray) }.as_bool()
                        && {
                            let mut cur_pid = 0u32;
                            unsafe { GetWindowThreadProcessId(hooked_tray, Some(&mut cur_pid)) };
                            cur_pid == hooked_pid && cur_pid != 0
                        };
                    if !tray_alive || hook_handle.is_none() {
                        if let Some(h) = hook_handle.take() {
                            unsafe {
                                let _ = UnhookWinEvent(h);
                            }
                        }
                        let next = install_taskbar_hook();
                        hook_handle = next.0;
                        hooked_tray = next.1;
                        hooked_pid = next.2;
                    }
                }

                let settings = match settings_provider.read() {
                    Ok(s) => s.clone(),
                    Err(_) => continue,
                };

                let monitors = enum_raw_monitors();
                if monitors.is_empty() {
                    continue;
                }

                if !settings.always_visible && cursor_near_bottom_edge(&monitors) {
                    bump_burst(400);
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
                        if track.visible || track.fading_out {
                            hide_widget(hwnd);
                            track.visible = false;
                            track.fading_out = false;
                            track.hide_deadline = None;
                        }
                        return;
                    }
                    let Some(mon) = mon_opt else {
                        if track.visible || track.fading_out {
                            hide_widget(hwnd);
                            track.visible = false;
                            track.fading_out = false;
                            track.hide_deadline = None;
                        }
                        return;
                    };

                    // Fullscreen hide is immediate (no fade delay)
                    if is_monitor_fullscreen(mon, own_pid) {
                        if track.visible || track.fading_out {
                            hide_widget(hwnd);
                            track.visible = false;
                            track.fading_out = false;
                            track.hide_deadline = None;
                        }
                        return;
                    }

                    let mon_bottom = mon.info.top + mon.info.height;
                    let tb_hwnd = find_taskbar_for_monitor(mon.hmon, mon.info.is_primary, &secondaries);
                    let tb_rect = tb_hwnd.and_then(get_taskbar_visual_rect);

                    let visible_px = tb_rect.map(|r| mon_bottom - r.top).unwrap_or(0);
                    let taskbar_visible = visible_px >= 14;

                    let (should_show, y, is_floating) = if settings.always_visible {
                        if let (true, Some(r)) = (taskbar_visible, tb_rect) {
                            let tb_full_h = (r.bottom - r.top).clamp(WIDGET_HEIGHT, 96);
                            (true, r.top + (tb_full_h - widget_h) / 2, false)
                        } else {
                            (true, mon_bottom - widget_h - 6, true)
                        }
                    } else if taskbar_visible || panel_open {
                        let (top, tb_full_h) = if let Some(r) = tb_rect {
                            let fh = (r.bottom - r.top).clamp(WIDGET_HEIGHT, 96);
                            (r.top, fh)
                        } else {
                            (mon_bottom - 48, 48)
                        };
                        (true, top + (tb_full_h - widget_h) / 2, false)
                    } else {
                        let fade_y = tb_rect
                            .map(|r| {
                                let fh = (r.bottom - r.top).clamp(WIDGET_HEIGHT, 96);
                                r.top + (fh - widget_h) / 2
                            })
                            .unwrap_or(mon_bottom - widget_h);
                        (false, fade_y, false)
                    };

                    if !should_show {
                        if track.visible {
                            if !track.fading_out {
                                track.fading_out = true;
                                track.hide_deadline =
                                    Some(Instant::now() + Duration::from_millis(FADE_OUT_MS));
                                emit_widget_visible(&app, label, false);
                                bump_burst(250);
                            }

                            if let Some(deadline) = track.hide_deadline {
                                if Instant::now() >= deadline {
                                    hide_widget(hwnd);
                                    track.visible = false;
                                    track.fading_out = false;
                                    track.hide_deadline = None;
                                    return;
                                }
                                // Keep tracking downward glide during fade window
                                let base_x = track.rect.0;
                                let glide_rect = (base_x, y, widget_w, widget_h);
                                if track.rect != glide_rect {
                                    apply_widget_rect(
                                        hwnd,
                                        base_x,
                                        y,
                                        widget_w,
                                        widget_h,
                                        tb_hwnd,
                                        false,
                                        true,
                                    );
                                    track.rect = glide_rect;
                                }
                            }
                        }
                        return;
                    }

                    // Cancels pending fade-out if taskbar comes right back up
                    if track.fading_out {
                        track.fading_out = false;
                        track.hide_deadline = None;
                        emit_widget_visible(&app, label, true);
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
                    let behind_taskbar =
                        track.visible && tb_hwnd.is_some_and(|tb| !is_window_above(hwnd, tb));

                    if rect_changed {
                        bump_burst(300);
                    }

                    if !track.visible || rect_changed || behind_taskbar {
                        let was_hidden = !track.visible;
                        let need_zorder = !track.visible || behind_taskbar;
                        apply_widget_rect(
                            hwnd,
                            x,
                            y,
                            widget_w,
                            widget_h,
                            tb_hwnd,
                            need_zorder,
                            track.visible,
                        );
                        track.visible = true;
                        track.rect = new_rect;
                        if was_hidden {
                            emit_widget_visible(&app, label, true);
                        }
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
        watch_open_panel(app);
        origin
    }

    pub fn hide_panel(app: &AppHandle) {
        if let Some(panel) = app.get_webview_window("panel") {
            let _ = panel.hide();
        }
    }

    fn window_pid(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid
    }

    fn is_capturing_screen() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return false;
            }
            let topmost = (GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            process_exe_name(window_pid(fg)).is_some_and(|exe| is_capture_overlay(&exe, topmost))
        }
    }

    /// Whether a mouse button is down now, and whether one was pressed since the last call.
    fn mouse_buttons() -> (bool, bool) {
        let mut down = false;
        let mut pressed = false;
        for key in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON] {
            let state = unsafe { GetAsyncKeyState(key.0 as i32) } as u16;
            down |= state & 0x8000 != 0;
            pressed |= state & 1 != 0;
        }
        (down, down || pressed)
    }

    /// Changes with every mouse or keyboard input, in any window.
    fn last_input_tick() -> u32 {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let _ = unsafe { GetLastInputInfo(&mut info) };
        info.dwTime
    }

    fn pointer_position() -> POINT {
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        pt
    }

    /// Whether the pointer is over the panel and whether it is over any of our windows:
    /// the bar and the tray menu handle their own clicks, and a dropdown list of the
    /// panel is a separate WebView2 window.
    fn pointer_target(panel: HWND, pt: POINT) -> (bool, bool) {
        unsafe {
            let root = GetAncestor(WindowFromPoint(pt), GA_ROOTOWNER);
            if root == panel {
                return (true, true);
            }
            let pid = window_pid(root);
            let dropdown = process_exe_name(pid).as_deref() == Some("msedgewebview2.exe");
            (dropdown, dropdown || pid == GetCurrentProcessId())
        }
    }

    static PANEL_WATCH_ID: AtomicU64 = AtomicU64::new(0);
    /// When a click outside last closed the panel, in `monotonic_ms`.
    static CLICK_CLOSED_MS: AtomicU64 = AtomicU64::new(0);

    /// Whether the click being handled is the one that has just closed the panel, so
    /// that clicking the tray icon closes it instead of opening it again.
    pub fn panel_just_closed_by_click() -> bool {
        let closed = CLICK_CLOSED_MS.load(Ordering::Acquire);
        closed != 0 && monotonic_ms().saturating_sub(closed) < 500
    }

    /// Follows an open panel until it closes. See `panel_should_close`.
    fn watch_open_panel(app: &AppHandle) {
        let id = PANEL_WATCH_ID.fetch_add(1, Ordering::AcqRel) + 1;
        let app = app.clone();
        std::thread::spawn(move || {
            let Some(hwnd) = app.get_webview_window("panel").and_then(|p| raw_hwnd_to_win(&p))
            else {
                return;
            };
            // Clicks from before the panel opened don't count
            let (mut was_down, _) = mouse_buttons();
            let mut last_input = last_input_tick();
            let mut last_pointer = pointer_position();
            let mut last_used = Instant::now();
            let mut last_capture: Option<Instant> = None;
            loop {
                std::thread::sleep(Duration::from_millis(30));
                let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
                if !visible || PANEL_WATCH_ID.load(Ordering::Acquire) != id {
                    return;
                }

                let (down, pressed) = mouse_buttons();
                let clicked = pressed && !was_down;
                was_down = down;

                let capturing = is_capturing_screen();
                if capturing {
                    last_capture = Some(Instant::now());
                }
                let pointer = pointer_position();
                let (over_panel, over_own_window) = pointer_target(hwnd, pointer);
                let focused = unsafe { GetForegroundWindow() } == hwnd;
                let input = last_input_tick();
                // Input with the pointer still and elsewhere is typing in the focused panel
                let used = input != last_input
                    && (over_panel || (focused && pointer == last_pointer));
                last_input = input;
                last_pointer = pointer;
                if capturing || used {
                    last_used = Instant::now();
                }

                let clicked_outside = clicked && !over_own_window;
                if panel_should_close(PanelWatch {
                    capturing,
                    since_capture: last_capture.map(|t| t.elapsed()),
                    clicked_outside,
                    unused_for: last_used.elapsed(),
                }) {
                    if clicked_outside {
                        CLICK_CLOSED_MS.store(monotonic_ms(), Ordering::Release);
                    }
                    hide_panel(&app);
                    return;
                }
            }
        });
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

    pub fn detect_system_theme() -> SystemTheme {
        SystemTheme::default()
    }

    pub fn spawn_positioner_thread(
        _app: AppHandle,
        _settings_provider: Arc<RwLock<AppSettings>>,
        _floating_state: Arc<RwLock<bool>>,
        _theme_state: Arc<RwLock<SystemTheme>>,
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

    pub fn panel_just_closed_by_click() -> bool {
        false
    }

    pub fn configure_widget_hwnd(_window: &tauri::WebviewWindow) {}
    pub fn configure_panel_hwnd(_window: &tauri::WebviewWindow) {}
    pub fn ensure_panel_topmost_no_resize(_app: &AppHandle) {}
}

pub use platform::{
    configure_panel_hwnd, configure_widget_hwnd, detect_system_theme,
    ensure_panel_topmost_no_resize, enumerate_monitors, hide_panel, panel_just_closed_by_click,
    position_and_show_panel, spawn_positioner_thread,
};

#[cfg(test)]
mod tests {
    use super::*;

    const IN_USE: PanelWatch = PanelWatch {
        capturing: false,
        since_capture: None,
        clicked_outside: false,
        unused_for: Duration::ZERO,
    };

    #[test]
    fn panel_closes_at_once_on_a_click_outside() {
        assert!(!panel_should_close(IN_USE));
        assert!(panel_should_close(PanelWatch { clicked_outside: true, ..IN_USE }));
    }

    #[test]
    fn unused_panel_closes_after_three_seconds() {
        let unused = |ms| PanelWatch { unused_for: Duration::from_millis(ms), ..IN_USE };
        assert!(!panel_should_close(unused(2_900)));
        assert!(panel_should_close(unused(3_000)));
    }

    #[test]
    fn panel_stays_open_during_a_screen_capture() {
        assert!(!panel_should_close(PanelWatch {
            capturing: true,
            since_capture: Some(Duration::ZERO),
            clicked_outside: true,
            unused_for: Duration::from_secs(60),
        }));
    }

    #[test]
    fn the_click_that_ends_a_capture_does_not_close_the_panel() {
        let click = |ms| PanelWatch {
            since_capture: Some(Duration::from_millis(ms)),
            clicked_outside: true,
            ..IN_USE
        };
        assert!(!panel_should_close(click(30)));
        assert!(panel_should_close(click(1_000)));
    }

    #[test]
    fn only_the_capture_overlay_counts_as_a_capture() {
        assert!(is_capture_overlay("snippingtool.exe", true));
        assert!(is_capture_overlay("screenclippinghost.exe", false));
        assert!(!is_capture_overlay("snippingtool.exe", false));
        assert!(!is_capture_overlay("explorer.exe", true));
    }
}
