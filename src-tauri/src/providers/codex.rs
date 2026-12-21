use crate::i18n::msg;
use crate::models::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use crate::providers::{
    apply_auto_reset, compute_critical, find_exe_in_path, parse_timestamp_unix,
    system_time_to_unix, CREATE_NO_WINDOW,
};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const MAX_ROLLOUT_FILES_TO_SCAN: usize = 20;
const TAIL_BYTES_LIMIT: u64 = 512 * 1024; // 512 KB tail read per JSONL

#[cfg(windows)]
fn find_codex_msix_exe() -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_READ, REG_SZ, REG_VALUE_TYPE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe {
        let base_path = wide(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(base_path.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }

        let mut matches: Vec<(String, PathBuf)> = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut name_buf = vec![0u16; 512];
            let mut name_len = name_buf.len() as u32;
            let status = RegEnumKeyExW(
                hkey,
                idx,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            );
            if status.is_err() {
                break;
            }
            idx += 1;

            let subkey_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !subkey_name.starts_with("OpenAI.Codex_") {
                continue;
            }

            let sub_wide = wide(&subkey_name);
            let mut sub_key = HKEY::default();
            if RegOpenKeyExW(hkey, PCWSTR(sub_wide.as_ptr()), 0, KEY_READ, &mut sub_key).is_ok() {
                let val_name = wide("PackageRootFolder");
                let mut val_type = REG_VALUE_TYPE(0);
                let mut buf = vec![0u16; 1024];
                let mut buf_bytes = (buf.len() * 2) as u32;
                if RegQueryValueExW(
                    sub_key,
                    PCWSTR(val_name.as_ptr()),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr() as *mut u8),
                    Some(&mut buf_bytes),
                )
                .is_ok()
                    && val_type == REG_SZ
                {
                    let len = (buf_bytes as usize / 2).saturating_sub(1);
                    let root = String::from_utf16_lossy(&buf[..len]);
                    let root_path = PathBuf::from(root);
                    let candidates = [
                        root_path.join("app").join("resources").join("codex.exe"),
                        root_path.join("resources").join("codex.exe"),
                    ];
                    for cand in candidates {
                        if cand.is_file() {
                            matches.push((subkey_name.clone(), cand));
                            break;
                        }
                    }
                }
                let _ = RegCloseKey(sub_key);
            }
        }
        let _ = RegCloseKey(hkey);

        matches.sort_by(|a, b| b.0.cmp(&a.0));
        matches.into_iter().next().map(|(_, p)| p)
    }
}

#[cfg(not(windows))]
fn find_codex_msix_exe() -> Option<PathBuf> {
    None
}

pub fn find_codex_exe() -> Option<PathBuf> {
    if let Some(p) = find_exe_in_path("codex.exe") {
        return Some(p);
    }
    find_codex_msix_exe()
}

fn label_for_minutes(minutes: Option<u32>, fallback: &str) -> String {
    match minutes {
        Some(m) if (280..=320).contains(&m) => "5h".to_string(),
        Some(m) if (9900..=10200).contains(&m) => "7d".to_string(),
        Some(m) if m >= 1440 => format!("{}d", m / 1440),
        Some(m) if m >= 60 => format!("{}h", m / 60),
        Some(m) => format!("{}m", m),
        None => fallback.to_string(),
    }
}

fn parse_window_object(
    obj: &Value,
    id: &str,
    fallback_label: &str,
    camel_case: bool,
    now: i64,
) -> Option<UsageWindow> {
    let used = if camel_case {
        obj.get("usedPercent").or_else(|| obj.get("used_percent"))
    } else {
        obj.get("used_percent").or_else(|| obj.get("usedPercent"))
    }
    .and_then(Value::as_f64)?;

    let mins = if camel_case {
        obj.get("windowDurationMins")
            .or_else(|| obj.get("window_minutes"))
    } else {
        obj.get("window_minutes")
            .or_else(|| obj.get("windowDurationMins"))
    }
    .and_then(Value::as_u64)
    .map(|v| v as u32);

    let resets = if camel_case {
        obj.get("resetsAt").or_else(|| obj.get("resets_at"))
    } else {
        obj.get("resets_at").or_else(|| obj.get("resetsAt"))
    }
    .and_then(parse_timestamp_unix);

    let mut w = UsageWindow {
        id: id.to_string(),
        label: label_for_minutes(mins, fallback_label),
        remaining_percent: (100.0 - used).clamp(0.0, 100.0),
        resets_at_unix: resets,
        window_minutes: mins,
        auto_reset_applied: false,
    };
    apply_auto_reset(&mut w, now);
    Some(w)
}

fn extract_rate_limits_snapshot(
    rate_limits: &Value,
    updated_at: i64,
    now: i64,
    source: &str,
    camel_case: bool,
    enabled: bool,
) -> Option<ProviderSnapshot> {
    let mut windows = Vec::new();
    if let Some(primary) = rate_limits.get("primary").filter(|v| !v.is_null()) {
        if let Some(w) = parse_window_object(primary, "primary", "5h", camel_case, now) {
            windows.push(w);
        }
    }
    if let Some(secondary) = rate_limits.get("secondary").filter(|v| !v.is_null()) {
        if let Some(w) = parse_window_object(secondary, "secondary", "7d", camel_case, now) {
            windows.push(w);
        }
    }

    if windows.is_empty() {
        return None;
    }

    let plan_type = rate_limits
        .get("planType")
        .or_else(|| rate_limits.get("plan_type"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    let (critical_remaining, critical_window_label) = compute_critical(&windows, &[]);

    Some(ProviderSnapshot {
        id: ProviderId::Codex,
        tag: ProviderId::Codex.tag().to_string(),
        display_name: ProviderId::Codex.display_name().to_string(),
        enabled,
        status: ProviderStatus::Ok,
        status_message: None,
        critical_remaining,
        critical_window_label,
        windows,
        groups: Vec::new(),
        plan_type,
        source: Some(source.to_string()),
        updated_at_unix: Some(updated_at),
        is_stale: false,
    })
}

pub fn parse_rollout_tail(
    content: &str,
    file_mtime_unix: i64,
    now: i64,
    enabled: bool,
) -> Option<ProviderSnapshot> {
    let mut fallback: Option<ProviderSnapshot> = None;

    for line in content.lines().rev() {
        if !line.contains("\"token_count\"") || !line.contains("\"rate_limits\"") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let payload = val.get("payload")?;
        if payload.get("type").and_then(Value::as_str) != Some("token_count") {
            continue;
        }
        let Some(rl) = payload.get("rate_limits").filter(|v| v.is_object()) else {
            continue;
        };
        let has_window = rl.get("primary").is_some_and(|v| v.is_object())
            || rl.get("secondary").is_some_and(|v| v.is_object());
        if !has_window {
            continue;
        }

        let ts = val
            .get("timestamp")
            .and_then(parse_timestamp_unix)
            .unwrap_or(file_mtime_unix);

        let limit_id = rl.get("limit_id").and_then(Value::as_str).unwrap_or("");
        if let Some(snap) =
            extract_rate_limits_snapshot(rl, ts, now, "sessão", false, enabled)
        {
            if limit_id == "codex" {
                return Some(snap);
            }
            if fallback.is_none() {
                fallback = Some(snap);
            }
        }
    }

    fallback
}

fn collect_rollout_files(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            collect_rollout_files(&path, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|s| s.starts_with("rollout-") && s.ends_with(".jsonl"))
        {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((mtime, path));
        }
    }
}

fn read_tail_string(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).to_string();
    if start > 0 {
        // Drop potentially truncated first line
        if let Some(pos) = text.find('\n') {
            return Some(text[pos + 1..].to_string());
        }
    }
    Some(text)
}

pub fn read_latest_rollout_snapshot(
    sessions_dir: &Path,
    now: i64,
    enabled: bool,
) -> Option<ProviderSnapshot> {
    if !sessions_dir.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    collect_rollout_files(sessions_dir, &mut files);
    files.sort_by_key(|(mtime, _)| std::cmp::Reverse(*mtime));

    for (mtime, path) in files.into_iter().take(MAX_ROLLOUT_FILES_TO_SCAN) {
        let mtime_unix = system_time_to_unix(mtime);
        let Some(tail) = read_tail_string(&path, TAIL_BYTES_LIMIT) else {
            continue;
        };
        if let Some(snap) = parse_rollout_tail(&tail, mtime_unix, now, enabled) {
            return Some(snap);
        }
    }
    None
}

pub fn parse_app_server_response(
    raw: &str,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| msg!("Resposta inválida do Codex app-server: {}", "Invalid response from Codex app-server: {}", e))?;
    if let Some(err) = val.get("error") {
        return Err(msg!("Codex app-server retornou erro: {}", "Codex app-server returned an error: {}", err));
    }
    let rl = val
        .get("result")
        .and_then(|r| r.get("rateLimits"))
        .ok_or_else(|| msg!("Resposta do Codex app-server sem rateLimits.", "Codex app-server response has no rateLimits."))?;

    extract_rate_limits_snapshot(rl, now, now, "app-server", true, enabled)
        .ok_or_else(|| msg!("Sem janelas de limite em rateLimits.", "No limit windows in rateLimits."))
}

pub async fn poll_codex_app_server(
    codex_exe: &Path,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let mut cmd = Command::new(codex_exe);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| msg!("Falha ao iniciar codex.exe app-server: {}", "Could not start codex.exe app-server: {}", e))?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| msg!("Falha ao abrir stdin do codex app-server.", "Could not open codex app-server stdin."))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| msg!("Falha ao abrir stdout do codex app-server.", "Could not open codex app-server stdout."))?;

    let rpc_fut = async {
        let mut reader = BufReader::new(stdout).lines();

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "clientInfo": { "name": "tokenbar", "version": "0.1.0" } }
        });
        stdin
            .write_all(format!("{}\n", init_req).as_bytes())
            .await
            .map_err(|e| msg!("Falha ao enviar initialize: {}", "Could not send initialize: {}", e))?;
        stdin
            .flush()
            .await
            .map_err(|e| msg!("Falha ao flush initialize: {}", "Could not flush initialize: {}", e))?;

        // Wait for id: 1
        loop {
            let line = reader
                .next_line()
                .await
                .map_err(|e| msg!("Erro lendo stdout (init): {}", "Error reading stdout (init): {}", e))?
                .ok_or_else(|| msg!("codex app-server encerrou antes do initialize.", "codex app-server exited before initialize."))?;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v.get("id").and_then(Value::as_i64) == Some(1) {
                    break;
                }
            }
        }

        let initialized = json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} });
        let read_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "account/rateLimits/read",
            "params": {}
        });
        stdin
            .write_all(format!("{}\n{}\n", initialized, read_req).as_bytes())
            .await
            .map_err(|e| msg!("Falha ao enviar rateLimits/read: {}", "Could not send rateLimits/read: {}", e))?;
        stdin
            .flush()
            .await
            .map_err(|e| msg!("Falha ao flush rateLimits/read: {}", "Could not flush rateLimits/read: {}", e))?;

        // Wait for id: 2, skipping async notifications
        loop {
            let line = reader
                .next_line()
                .await
                .map_err(|e| msg!("Erro lendo stdout (rateLimits): {}", "Error reading stdout (rateLimits): {}", e))?
                .ok_or_else(|| msg!("codex app-server encerrou antes da resposta.", "codex app-server exited before responding."))?;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v.get("id").and_then(Value::as_i64) == Some(2) {
                    return parse_app_server_response(&line, now, enabled);
                }
            }
        }
    };

    let result = tokio::time::timeout(Duration::from_secs(12), rpc_fut).await;
    let _ = child.kill().await;

    match result {
        Ok(res) => res,
        Err(_) => Err(msg!("Tempo esgotado consultando codex app-server.", "Timed out querying codex app-server.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_parser_skips_null_premium_and_picks_codex() {
        let lines = [
            r#"{"timestamp":"2026-12-20T21:49:59.588Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":95.0,"window_minutes":300,"resets_at":2000010000},"secondary":{"used_percent":61.0,"window_minutes":10080,"resets_at":2000500000},"plan_type":"plus"}}}"#,
            r#"{"timestamp":"2026-12-20T21:50:32.766Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"used_percent":96.0,"window_minutes":300,"resets_at":2000010000},"secondary":{"used_percent":61.0,"window_minutes":10080,"resets_at":2000500000},"plan_type":"plus"}}}"#,
            r#"{"timestamp":"2026-12-20T21:50:32.952Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"premium","primary":null,"secondary":null,"plan_type":"plus"}}}"#,
        ]
        .join("\n");

        let snap = parse_rollout_tail(&lines, 1999999999, 2000000000, true).unwrap();
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert_eq!(snap.plan_type.as_deref(), Some("plus"));
        assert!((snap.windows[0].remaining_percent - 4.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 39.0).abs() < 0.01);
        assert!((snap.critical_remaining.unwrap() - 4.0).abs() < 0.01);
    }

    #[test]
    fn parses_app_server_camel_case_response() {
        let resp = r#"{"id":2,"result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":2000010000},"secondary":{"usedPercent":62,"windowDurationMins":10080,"resetsAt":2000500000},"planType":"plus"}}}"#;
        let snap = parse_app_server_response(resp, 2000000000, true).unwrap();
        assert_eq!(snap.source.as_deref(), Some("app-server"));
        assert_eq!(snap.plan_type.as_deref(), Some("plus"));
        assert!((snap.windows[0].remaining_percent - 0.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 38.0).abs() < 0.01);
        assert_eq!(snap.windows[0].label, "5h");
        assert_eq!(snap.windows[1].label, "7d");
    }

    #[test]
    fn app_server_auto_resets_expired_window() {
        let resp = r#"{"id":2,"result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":80,"windowDurationMins":300,"resetsAt":1999990000},"secondary":{"usedPercent":40,"windowDurationMins":10080,"resetsAt":2000500000},"planType":"plus"}}}"#;
        let snap = parse_app_server_response(resp, 2000000000, true).unwrap();
        assert!(snap.windows[0].auto_reset_applied);
        assert!((snap.windows[0].remaining_percent - 100.0).abs() < 0.01);
        assert!((snap.critical_remaining.unwrap() - 60.0).abs() < 0.01);
    }
}
