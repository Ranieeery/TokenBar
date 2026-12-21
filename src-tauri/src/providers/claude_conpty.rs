use crate::config::resolve_home_dir;
use crate::models::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use crate::providers::{apply_auto_reset, compute_critical};
use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveDate, NaiveTime, TimeZone};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// Strips ANSI/VT100 escape sequences, turning cursor-forward (`ESC[...C`)
/// into a single space so adjacent TUI words do not glue together.
pub fn strip_ansi(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            i += 1;
            if i >= bytes.len() {
                break;
            }
            match bytes[i] {
                b'[' => {
                    // CSI sequence: params (0x30-0x3F), intermediates (0x20-0x2F), final (0x40-0x7E)
                    i += 1;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    if i < bytes.len() {
                        if bytes[i] == b'C' {
                            out.push(' ');
                        }
                        i += 1;
                    }
                }
                b']' => {
                    // OSC sequence terminated by BEL (0x07) or ST (ESC \)
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == 0x07 {
                            i += 1;
                            break;
                        }
                        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                _ => {
                    // 2-byte escape sequence
                    i += 1;
                }
            }
            continue;
        }

        let slice = &raw[i..];
        if let Some(ch) = slice.chars().next() {
            if ch == '\r' {
                out.push(' ');
            } else if ch == '\n' || !ch.is_control() {
                out.push(ch);
            }
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    // Collapse repeated horizontal whitespace while preserving line breaks
    let mut collapsed = String::with_capacity(out.len());
    let mut last_space = false;
    for ch in out.chars() {
        if ch == ' ' || ch == '\t' {
            if !last_space {
                collapsed.push(' ');
                last_space = true;
            }
        } else {
            collapsed.push(ch);
            last_space = false;
        }
    }
    collapsed
}

fn parse_percent_used(section: &str) -> Option<f64> {
    let lower = section.to_ascii_lowercase();
    let idx = lower.find("% used")?;
    let before = section[..idx].trim_end();
    let num_str: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if num_str.is_empty() {
        return None;
    }
    num_str.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_12h_time(token: &str) -> Option<(u32, u32)> {
    let lower = token.trim().trim_end_matches(',').to_ascii_lowercase();
    let (is_pm, body) = if let Some(b) = lower.strip_suffix("pm") {
        (true, b)
    } else if let Some(b) = lower.strip_suffix("am") {
        (false, b)
    } else {
        return None;
    };

    let (hour_str, min_str) = match body.split_once(':') {
        Some((h, m)) => (h, m),
        None => (body, "0"),
    };
    let mut hour = hour_str.parse::<u32>().ok()?;
    let min = min_str.parse::<u32>().ok()?;
    if hour == 0 || hour > 12 || min >= 60 {
        return None;
    }
    if is_pm && hour < 12 {
        hour += 12;
    } else if !is_pm && hour == 12 {
        hour = 0;
    }
    Some((hour, min))
}

fn parse_month_abbrev(token: &str) -> Option<u32> {
    match token.trim().to_ascii_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
}

fn resolve_local_unix(date: NaiveDate, hour: u32, min: u32) -> Option<i64> {
    let time = NaiveTime::from_hms_opt(hour, min, 0)?;
    let naive = date.and_time(time);
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp())
}

fn parse_reset_unix(section: &str, now_local: DateTime<Local>, is_weekly: bool) -> Option<i64> {
    let lower = section.to_ascii_lowercase();
    let idx = lower.find("resets ")?;
    let after = section[idx + "resets ".len()..].trim_start();
    // Stop at parenthetical timezone or bullet/newline
    let end = after
        .find(['(', '·', '\n'])
        .unwrap_or(after.len());
    let phrase = after[..end].trim();
    let tokens: Vec<&str> = phrase.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    // Time-only format: "11pm" or "11:30pm"
    if let Some((hour, min)) = parse_12h_time(tokens[0]) {
        let mut date = now_local.date_naive();
        let mut ts = resolve_local_unix(date, hour, min)?;
        if ts <= now_local.timestamp() - 120 {
            date = date.succ_opt()?;
            ts = resolve_local_unix(date, hour, min)?;
        }
        return Some(ts);
    }

    // Month + Day + Time format: "Dec 25, 10am" or "Jan 2, 10:30am"
    if tokens.len() >= 3 {
        let month = parse_month_abbrev(tokens[0])?;
        let day = tokens[1].trim_end_matches(',').parse::<u32>().ok()?;
        let (hour, min) = parse_12h_time(tokens[2])?;

        let mut year = now_local.year();
        let date = NaiveDate::from_ymd_opt(year, month, day)?;
        let mut ts = resolve_local_unix(date, hour, min)?;
        let threshold = if is_weekly { 86_400 } else { 120 };
        if ts <= now_local.timestamp() - threshold {
            year += 1;
            let next_date = NaiveDate::from_ymd_opt(year, month, day)?;
            ts = resolve_local_unix(next_date, hour, min)?;
        }
        return Some(ts);
    }

    let _ = ChronoDuration::zero();
    None
}

fn slice_between<'a>(text: &'a str, start_marker: &str, end_markers: &[&str]) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let start_idx = lower.find(&start_marker.to_ascii_lowercase())?;
    let rest = &text[start_idx..];
    let rest_lower = rest.to_ascii_lowercase();

    let mut end_idx = rest.len().min(320);
    for marker in end_markers {
        if let Some(pos) = rest_lower[start_marker.len()..].find(&marker.to_ascii_lowercase()) {
            let candidate = start_marker.len() + pos;
            if candidate < end_idx {
                end_idx = candidate;
            }
        }
    }
    Some(&rest[..end_idx])
}

pub fn parse_usage_screen(
    raw: &str,
    now_local: DateTime<Local>,
    enabled: bool,
) -> Option<ProviderSnapshot> {
    let clean = strip_ansi(raw);
    let now_unix = now_local.timestamp();
    let mut windows = Vec::new();

    if let Some(sec) = slice_between(
        &clean,
        "Current session",
        &["Current week", "Usage credits", "What's contributing"],
    ) {
        if let Some(used) = parse_percent_used(sec) {
            let mut w = UsageWindow {
                id: "five_hour".to_string(),
                label: "5h".to_string(),
                remaining_percent: (100.0 - used).clamp(0.0, 100.0),
                resets_at_unix: parse_reset_unix(sec, now_local, false),
                window_minutes: Some(300),
                auto_reset_applied: false,
            };
            apply_auto_reset(&mut w, now_unix);
            windows.push(w);
        }
    }

    if let Some(sec) = slice_between(
        &clean,
        "Current week",
        &["What's contributing", "Usage credits", "Fast mode draws"],
    ) {
        if let Some(used) = parse_percent_used(sec) {
            let mut w = UsageWindow {
                id: "seven_day".to_string(),
                label: "7d".to_string(),
                remaining_percent: (100.0 - used).clamp(0.0, 100.0),
                resets_at_unix: parse_reset_unix(sec, now_local, true),
                window_minutes: Some(10080),
                auto_reset_applied: false,
            };
            apply_auto_reset(&mut w, now_unix);
            windows.push(w);
        }
    }

    if windows.is_empty() {
        return None;
    }

    let (critical_remaining, critical_window_label) = compute_critical(&windows, &[]);

    Some(ProviderSnapshot {
        id: ProviderId::Claude,
        tag: ProviderId::Claude.tag().to_string(),
        display_name: ProviderId::Claude.display_name().to_string(),
        enabled,
        status: ProviderStatus::Ok,
        status_message: None,
        critical_remaining,
        critical_window_label,
        windows,
        groups: Vec::new(),
        plan_type: None,
        source: Some("conpty".to_string()),
        updated_at_unix: Some(now_unix),
        is_stale: false,
    })
}

pub fn find_trusted_claude_cwd() -> PathBuf {
    let config_path = resolve_home_dir().join(".claude.json");
    if let Ok(raw) = fs::read_to_string(&config_path) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(projects) = val.get("projects").and_then(Value::as_object) {
                for (path_str, entry) in projects {
                    let trusted = entry
                        .get("hasTrustDialogAccepted")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if trusted {
                        let p = PathBuf::from(path_str);
                        if p.is_dir() {
                            return p;
                        }
                    }
                }
            }
        }
    }
    resolve_home_dir()
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows::Win32::System::Console::{
        ClosePseudoConsole, CreatePseudoConsole, COORD, HPCON,
    };
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
        TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES,
        STARTUPINFOEXW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_all_handle(handle_raw: isize, bytes: &[u8]) {
        let h = HANDLE(handle_raw as *mut c_void);
        let mut written = 0u32;
        unsafe {
            let _ = WriteFile(h, Some(bytes), Some(&mut written), None);
        }
    }

    fn has_complete_usage(clean: &str) -> bool {
        let lower = clean.to_ascii_lowercase();
        lower.contains("current session")
            && lower.contains("current week")
            && lower.matches("% used").count() >= 2
    }

    const SAFE_MODE_ARGS: &str = "--safe-mode --no-chrome";

    fn run_conpty_with_args(
        claude_exe: &Path,
        extra_args: &str,
        enabled: bool,
    ) -> Result<ProviderSnapshot, (String, String)> {
        let cwd = find_trusted_claude_cwd();

        unsafe {
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: std::ptr::null_mut(),
                bInheritHandle: false.into(),
            };

            let mut in_read = HANDLE::default();
            let mut in_write = HANDLE::default();
            CreatePipe(&mut in_read, &mut in_write, Some(&sa), 0)
                .map_err(|e| (format!("Falha ao criar pipe stdin ConPTY: {}", e), String::new()))?;

            let mut out_read = HANDLE::default();
            let mut out_write = HANDLE::default();
            if let Err(e) = CreatePipe(&mut out_read, &mut out_write, Some(&sa), 0) {
                let _ = CloseHandle(in_read);
                let _ = CloseHandle(in_write);
                return Err((format!("Falha ao criar pipe stdout ConPTY: {}", e), String::new()));
            }

            let size = COORD { X: 120, Y: 40 };
            let hpcon: HPCON = match CreatePseudoConsole(size, in_read, out_write, 0) {
                Ok(h) => h,
                Err(e) => {
                    let _ = CloseHandle(in_read);
                    let _ = CloseHandle(in_write);
                    let _ = CloseHandle(out_read);
                    let _ = CloseHandle(out_write);
                    return Err((format!("CreatePseudoConsole falhou: {}", e), String::new()));
                }
            };

            let mut attr_size: usize = 0;
            let _ = InitializeProcThreadAttributeList(
                LPPROC_THREAD_ATTRIBUTE_LIST::default(),
                1,
                0,
                &mut attr_size,
            );
            let mut attr_buf = vec![0u8; attr_size.max(1)];
            let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_buf.as_mut_ptr() as *mut c_void);

            if let Err(e) = InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) {
                ClosePseudoConsole(hpcon);
                let _ = CloseHandle(in_read);
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
                let _ = CloseHandle(out_write);
                return Err((format!("InitializeProcThreadAttributeList falhou: {}", e), String::new()));
            }

            if let Err(e) = UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                Some(hpcon.0 as *const c_void),
                std::mem::size_of::<HPCON>(),
                None,
                None,
            ) {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(hpcon);
                let _ = CloseHandle(in_read);
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
                let _ = CloseHandle(out_write);
                return Err((format!("UpdateProcThreadAttribute falhou: {}", e), String::new()));
            }

            let mut si = STARTUPINFOEXW::default();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            // Critical: empty std handles force child to attach to ConPTY instead of parent pipes;
            // SW_HIDE prevents any hidden window flicker.
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
            si.StartupInfo.wShowWindow = SW_HIDE.0 as u16;
            si.lpAttributeList = attr_list;

            let cmd_line = if extra_args.is_empty() {
                format!("\"{}\"", claude_exe.to_string_lossy())
            } else {
                format!("\"{}\" {}", claude_exe.to_string_lossy(), extra_args)
            };
            let mut cmd_w = wide(&cmd_line);
            let cwd_w = wide(&cwd.to_string_lossy());
            let mut pi = PROCESS_INFORMATION::default();

            let spawn_res = CreateProcessW(
                PCWSTR::null(),
                PWSTR(cmd_w.as_mut_ptr()),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR(cwd_w.as_ptr()),
                &si.StartupInfo,
                &mut pi,
            );

            DeleteProcThreadAttributeList(attr_list);
            let _ = CloseHandle(in_read);
            let _ = CloseHandle(out_write);

            if let Err(e) = spawn_res {
                ClosePseudoConsole(hpcon);
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
                return Err((format!("CreateProcessW para Claude ConPTY falhou: {}", e), String::new()));
            }

            let output_buf = Arc::new(Mutex::new(String::new()));
            let output_clone = output_buf.clone();
            let out_read_raw = out_read.0 as isize;
            let in_write_raw = in_write.0 as isize;
            let write_lock = Arc::new(Mutex::new(()));
            let write_lock_reader = write_lock.clone();

            let reader_thread = std::thread::spawn(move || {
                let h = HANDLE(out_read_raw as *mut c_void);
                let mut buf = [0u8; 4096];
                loop {
                    let mut read = 0u32;
                    let ok = ReadFile(h, Some(&mut buf), Some(&mut read), None);
                    if ok.is_err() || read == 0 {
                        break;
                    }
                    let chunk = String::from_utf8_lossy(&buf[..read as usize]).to_string();
                    let needs_dsr = chunk.contains("\x1b[6n");
                    if let Ok(mut g) = output_clone.lock() {
                        g.push_str(&chunk);
                    }
                    if needs_dsr {
                        if let Ok(_wg) = write_lock_reader.lock() {
                            write_all_handle(in_write_raw, b"\x1b[1;1R");
                        }
                    }
                }
            });

            let start = Instant::now();
            let mut untrusted = false;
            let mut exited_early = false;

            // 1. Wait for Claude Code TUI prompt to render (max 4s)
            while start.elapsed() < Duration::from_secs(4) {
                if WaitForSingleObject(pi.hProcess, 0).0 == 0 {
                    exited_early = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
                let snap = output_buf
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let clean = strip_ansi(&snap);
                let lower = clean.to_ascii_lowercase();
                if lower.contains("trust the files") || lower.contains("do you trust") {
                    untrusted = true;
                    break;
                }
                if clean.contains("Claude Code") && (clean.contains("Try ") || clean.contains('>')) {
                    std::thread::sleep(Duration::from_millis(350));
                    break;
                }
            }

            if !untrusted && !exited_early {
                // 2. Send /usage and confirm
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"/usage");
                }
                std::thread::sleep(Duration::from_millis(350));
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"\r");
                }
                std::thread::sleep(Duration::from_millis(450));
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"\r");
                }

                // 3. Poll until both Current session & Current week percentages are present
                let wait_start = Instant::now();
                let mut seen_complete_at: Option<Instant> = None;
                while wait_start.elapsed() < Duration::from_secs(7)
                    && start.elapsed() < Duration::from_secs(14)
                {
                    if WaitForSingleObject(pi.hProcess, 0).0 == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    let snap = output_buf
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    let clean = strip_ansi(&snap);
                    if has_complete_usage(&clean) {
                        if seen_complete_at.is_none() {
                            seen_complete_at = Some(Instant::now());
                        }
                        let still_refreshing = clean.to_ascii_lowercase().contains("refreshing usage");
                        if !still_refreshing
                            || seen_complete_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(1200))
                        {
                            break;
                        }
                    }
                }
            }

            // 4. Graceful exit so Claude Code does not flag an abnormal renderer shutdown
            if !exited_early {
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"\x1b");
                }
                std::thread::sleep(Duration::from_millis(150));
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"\x03");
                }
                std::thread::sleep(Duration::from_millis(150));
                if let Ok(_wg) = write_lock.lock() {
                    write_all_handle(in_write_raw, b"\x03");
                }
                let wait_res = WaitForSingleObject(pi.hProcess, 500);
                if wait_res.0 != 0 {
                    let _ = TerminateProcess(pi.hProcess, 0);
                }
            }

            let _ = CloseHandle(in_write);
            ClosePseudoConsole(hpcon);
            let _ = CloseHandle(out_read);
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
            let _ = reader_thread.join();

            let captured = output_buf
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let clean_captured = strip_ansi(&captured);

            if untrusted {
                return Err((
                    "Nenhuma pasta confiável encontrada em ~/.claude.json para consultar /usage.".to_string(),
                    clean_captured,
                ));
            }

            parse_usage_screen(&captured, Local::now(), enabled).ok_or_else(|| {
                (
                    "Não foi possível ler os limites na saída de /usage do Claude Code.".to_string(),
                    clean_captured,
                )
            })
        }
    }

    pub fn run_conpty_blocking(claude_exe: &Path, enabled: bool) -> Result<ProviderSnapshot, String> {
        match run_conpty_with_args(claude_exe, SAFE_MODE_ARGS, enabled) {
            Ok(snap) => Ok(snap),
            Err((err, captured)) => {
                let lower = captured.to_ascii_lowercase();
                if lower.contains("unknown option") || lower.contains("unexpected argument") {
                    run_conpty_with_args(claude_exe, "", enabled).map_err(|(e, _)| e)
                } else {
                    Err(err)
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub fn run_conpty_blocking(
        _claude_exe: &Path,
        _enabled: bool,
    ) -> Result<ProviderSnapshot, String> {
        Err("ConPTY está disponível apenas no Windows.".to_string())
    }
}

pub async fn poll_claude_via_conpty(
    claude_exe: &Path,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let exe = claude_exe.to_path_buf();
    tokio::task::spawn_blocking(move || platform::run_conpty_blocking(&exe, enabled))
        .await
        .map_err(|e| format!("Falha na tarefa ConPTY: {}", e))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    #[test]
    fn strips_ansi_preserving_word_boundaries() {
        let raw = "\x1b[38;5;240mCurrent\x1b[1Csession\x1b[2K\x1b]0;title\x07 20%\x1b[1Cused";
        let clean = strip_ansi(raw);
        assert!(clean.contains("Current session"));
        assert!(clean.contains("20% used"));
        assert!(!clean.contains("title"));
    }

    #[test]
    fn parses_live_claude_usage_screen() {
        let sample = r#"
Current session
██████████ ┃ 20% used
Resets 11pm (America/Sao_Paulo) · 2h 37m of 5h
Current week (all models)
█████████ ┃ 18% used
Resets Dec 25, 10am (America/Sao_Paulo) · day 3 of 7
What's contributing to your usage?
"#;
        let now = Local
            .with_ymd_and_hms(2026, 12, 20, 20, 30, 0)
            .unwrap();
        let snap = parse_usage_screen(sample, now, true).unwrap();
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert_eq!(snap.source.as_deref(), Some("conpty"));
        assert_eq!(snap.windows.len(), 2);
        assert!((snap.windows[0].remaining_percent - 80.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 82.0).abs() < 0.01);

        let r5 = Local.timestamp_opt(snap.windows[0].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r5.year(), r5.month(), r5.day(), r5.hour()), (2026, 12, 20, 23));

        let r7 = Local.timestamp_opt(snap.windows[1].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r7.year(), r7.month(), r7.day(), r7.hour()), (2026, 12, 25, 10));
    }

    #[test]
    fn handles_year_rollover_and_12h_edge_cases() {
        let sample = "Current session 50% used Resets 12am (UTC)\nCurrent week (all models) 30% used Resets Jan 2, 12:30pm (UTC)\n";
        let now = Local
            .with_ymd_and_hms(2026, 12, 29, 22, 0, 0)
            .unwrap();
        let snap = parse_usage_screen(sample, now, true).unwrap();
        let r5 = Local.timestamp_opt(snap.windows[0].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r5.year(), r5.month(), r5.day(), r5.hour()), (2026, 12, 30, 0));

        let r7 = Local.timestamp_opt(snap.windows[1].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r7.year(), r7.month(), r7.day(), r7.hour(), r7.minute()), (2027, 1, 2, 12, 30));
    }

    #[test]
    #[ignore = "live smoke test requiring authenticated local claude.exe"]
    fn live_conpty_usage_smoke() {
        let exe = crate::providers::claude::find_claude_exe()
            .expect("claude.exe not found locally");
        let snap = platform::run_conpty_blocking(&exe, true)
            .expect("ConPTY /usage failed");
        println!(
            "CONPTY_OK windows={:?}",
            snap.windows
                .iter()
                .map(|w| (w.label.as_str(), w.remaining_percent))
                .collect::<Vec<_>>()
        );
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert!(snap.windows.len() >= 2);
    }
}
