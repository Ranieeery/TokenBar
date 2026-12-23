use crate::i18n::msg;
use crate::config::{atomic_write_bytes, resolve_home_dir};
use crate::models::{
    ClaudeIntegrationStatus, ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow,
};
use crate::providers::{
    apply_auto_reset, compute_critical, find_exe_in_path, output_with_timeout,
    parse_timestamp_unix, system_time_to_unix, STALE_SECONDS, CREATE_NO_WINDOW,
};
use chrono::Local;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub const STATUSLINE_FILENAME: &str = "claude-statusline.json";
pub const CHAINED_COMMAND_FILENAME: &str = "claude-chained-command.txt";
pub const ORIGINAL_STATUSLINE_FILENAME: &str = "claude-original-statusline.json";
const RECONNECT_FILENAME: &str = "claude-reconnect-after-upgrade";
const RECONNECT_WINDOW: Duration = Duration::from_secs(3600);
pub const HOOK_ARG: &str = "--claude-hook";

pub fn statusline_output_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STATUSLINE_FILENAME)
}

pub fn format_hook_command(app_exe: &Path) -> String {
    let normalized = app_exe.to_string_lossy().replace('\\', "/");
    format!("\"{}\" {}", normalized, HOOK_ARG)
}

fn is_tokenbar_statusline(val: &Value) -> bool {
    val.get("command")
        .and_then(Value::as_str)
        .is_some_and(|cmd| {
            let lower = cmd.to_ascii_lowercase();
            lower.contains(HOOK_ARG) || lower.contains("tokenbar-hook")
        })
}

fn extract_exe_from_command(cmd: &str) -> Option<PathBuf> {
    let trimmed = cmd.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(PathBuf::from(&rest[..end]));
    }
    trimmed.split_whitespace().next().map(PathBuf::from)
}

fn find_latest_backup(claude_dir: &Path) -> Option<String> {
    let entries = fs::read_dir(claude_dir).ok()?;
    let mut backups: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|s| s.starts_with("settings.json.tokenbar-backup-"))
        })
        .collect();
    backups.sort();
    backups.pop().map(|p| p.to_string_lossy().to_string())
}

pub fn detect_integration(claude_dir: &Path, data_dir: &Path) -> ClaudeIntegrationStatus {
    let settings_path = claude_dir.join("settings.json");
    let settings_exists = settings_path.is_file();
    let chained_previous = data_dir
        .join(CHAINED_COMMAND_FILENAME)
        .is_file()
        && fs::read_to_string(data_dir.join(CHAINED_COMMAND_FILENAME))
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);

    let configured_cmd = if settings_exists {
        fs::read_to_string(&settings_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v.get("statusLine").cloned())
            .filter(is_tokenbar_statusline)
            .and_then(|sl| sl.get("command").and_then(Value::as_str).map(ToOwned::to_owned))
    } else {
        None
    };

    let installed = configured_cmd.is_some();
    let hook_path = configured_cmd.unwrap_or_else(|| {
        std::env::current_exe()
            .map(|p| format_hook_command(&p))
            .unwrap_or_else(|_| format!("tokenbar.exe {}", HOOK_ARG))
    });

    ClaudeIntegrationStatus {
        installed,
        hook_path,
        settings_exists,
        chained_previous,
        last_backup_path: find_latest_backup(claude_dir),
    }
}

pub fn repair_hook_path_if_missing(
    claude_dir: &Path,
    data_dir: &Path,
    app_exe: &Path,
) -> Option<ClaudeIntegrationStatus> {
    let settings_path = claude_dir.join("settings.json");
    let raw = fs::read_to_string(&settings_path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let sl = val.get("statusLine")?;
    if !is_tokenbar_statusline(sl) {
        return None;
    }
    let cmd = sl.get("command").and_then(Value::as_str)?;
    let exe_in_cfg = extract_exe_from_command(cmd)?;
    if exe_in_cfg.is_file() {
        return None;
    }
    install_integration(claude_dir, data_dir, app_exe).ok()
}

pub fn install_integration(
    claude_dir: &Path,
    data_dir: &Path,
    app_exe: &Path,
) -> Result<ClaudeIntegrationStatus, String> {
    if !app_exe.is_file() {
        return Err(msg!(
            "Executável do TokenBar não encontrado em {:?}.",
            "TokenBar executable not found at {:?}.",
            app_exe
        ));
    }

    fs::create_dir_all(data_dir)
        .map_err(|e| msg!("Falha ao criar pasta de dados {:?}: {}", "Could not create data folder {:?}: {}", data_dir, e))?;
    fs::create_dir_all(claude_dir)
        .map_err(|e| msg!("Falha ao criar pasta Claude {:?}: {}", "Could not create Claude folder {:?}: {}", claude_dir, e))?;

    let settings_path = claude_dir.join("settings.json");
    let mut root_obj = if settings_path.is_file() {
        let raw = fs::read_to_string(&settings_path)
            .map_err(|e| msg!("Falha ao ler {:?}: {}", "Could not read {:?}: {}", settings_path, e))?;

        let timestamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
        let backup_path = claude_dir.join(format!("settings.json.tokenbar-backup-{}.json", timestamp));
        fs::write(&backup_path, raw.as_bytes())
            .map_err(|e| msg!("Falha ao criar backup {:?}: {}", "Could not create backup {:?}: {}", backup_path, e))?;

        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| msg!("settings.json inválido (abortando sem alterar): {}", "Invalid settings.json (left unchanged): {}", e))?;
        match parsed {
            Value::Object(map) => map,
            _ => return Err(msg!("settings.json não é um objeto JSON.", "settings.json is not a JSON object.")),
        }
    } else {
        serde_json::Map::new()
    };

    // Preserve and chain any existing non-TokenBar statusLine command
    if let Some(existing_sl) = root_obj.get("statusLine").cloned() {
        if !is_tokenbar_statusline(&existing_sl) {
            let orig_json = serde_json::to_vec_pretty(&existing_sl)
                .map_err(|e| msg!("Falha ao serializar statusLine original: {}", "Could not serialize the original statusLine: {}", e))?;
            atomic_write_bytes(&data_dir.join(ORIGINAL_STATUSLINE_FILENAME), &orig_json)?;

            if let Some(cmd) = existing_sl.get("command").and_then(Value::as_str) {
                if !cmd.trim().is_empty() {
                    atomic_write_bytes(
                        &data_dir.join(CHAINED_COMMAND_FILENAME),
                        cmd.trim().as_bytes(),
                    )?;
                }
            }
        }
    }

    let hook_cmd = format_hook_command(app_exe);
    root_obj.insert(
        "statusLine".to_string(),
        json!({
            "type": "command",
            "command": hook_cmd,
        }),
    );

    let updated = serde_json::to_vec_pretty(&Value::Object(root_obj))
        .map_err(|e| msg!("Falha ao serializar settings.json: {}", "Could not serialize settings.json: {}", e))?;
    atomic_write_bytes(&settings_path, &updated)?;

    Ok(detect_integration(claude_dir, data_dir))
}

pub fn uninstall_integration(
    claude_dir: &Path,
    data_dir: &Path,
) -> Result<ClaudeIntegrationStatus, String> {
    let settings_path = claude_dir.join("settings.json");
    if settings_path.is_file() {
        let raw = fs::read_to_string(&settings_path)
            .map_err(|e| msg!("Falha ao ler {:?}: {}", "Could not read {:?}: {}", settings_path, e))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| msg!("settings.json inválido: {}", "Invalid settings.json: {}", e))?;
        let mut root_obj = match parsed {
            Value::Object(map) => map,
            _ => return Err(msg!("settings.json não é um objeto JSON.", "settings.json is not a JSON object.")),
        };

        // Someone may have replaced our statusLine since: never overwrite theirs
        if root_obj.get("statusLine").is_some_and(is_tokenbar_statusline) {
            let timestamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
            let backup_path = claude_dir.join(format!("settings.json.tokenbar-backup-{}.json", timestamp));
            let _ = fs::write(&backup_path, raw.as_bytes());

            let orig_path = data_dir.join(ORIGINAL_STATUSLINE_FILENAME);
            if orig_path.is_file() {
                let orig_raw = fs::read_to_string(&orig_path)
                    .map_err(|e| msg!("Falha ao ler backup do statusLine: {}", "Could not read the statusLine backup: {}", e))?;
                let orig_val: Value = serde_json::from_str(&orig_raw)
                    .map_err(|e| msg!("Backup do statusLine inválido: {}", "Invalid statusLine backup: {}", e))?;
                root_obj.insert("statusLine".to_string(), orig_val);
            } else {
                root_obj.remove("statusLine");
            }

            let updated = serde_json::to_vec_pretty(&Value::Object(root_obj))
                .map_err(|e| msg!("Falha ao serializar settings.json: {}", "Could not serialize settings.json: {}", e))?;
            atomic_write_bytes(&settings_path, &updated)?;
        }
    }

    let _ = fs::remove_file(data_dir.join(ORIGINAL_STATUSLINE_FILENAME));
    let _ = fs::remove_file(data_dir.join(CHAINED_COMMAND_FILENAME));

    Ok(detect_integration(claude_dir, data_dir))
}

/// Called by the uninstaller. Restores the original statusLine if the hook points at `app_exe`.
pub fn disconnect_for_uninstall(claude_dir: &Path, data_dir: &Path, app_exe: &Path) -> Result<(), String> {
    let status = detect_integration(claude_dir, data_dir);
    let ours = format_hook_command(app_exe);
    if !status.installed || !status.hook_path.eq_ignore_ascii_case(&ours) {
        return Ok(());
    }
    uninstall_integration(claude_dir, data_dir)?;
    atomic_write_bytes(&data_dir.join(RECONNECT_FILENAME), b"")
}

/// Manual upgrades run the old uninstaller first. If that just happened, connect again.
pub fn reconnect_after_upgrade(
    claude_dir: &Path,
    data_dir: &Path,
    app_exe: &Path,
) -> Option<ClaudeIntegrationStatus> {
    let marker = data_dir.join(RECONNECT_FILENAME);
    let age = fs::metadata(&marker).ok()?.modified().ok()?.elapsed().unwrap_or_default();
    let _ = fs::remove_file(&marker);
    if age > RECONNECT_WINDOW {
        return None;
    }
    install_integration(claude_dir, data_dir, app_exe).ok()
}

fn parse_claude_window(obj: &Value, id: &str, label: &str, window_minutes: u32, now: i64) -> Option<UsageWindow> {
    let used_pct = obj.get("used_percentage").and_then(Value::as_f64)?;
    let remaining = (100.0 - used_pct).clamp(0.0, 100.0);
    let resets_at = obj.get("resets_at").and_then(parse_timestamp_unix);

    let mut w = UsageWindow {
        id: id.to_string(),
        label: label.to_string(),
        remaining_percent: remaining,
        resets_at_unix: resets_at,
        window_minutes: Some(window_minutes),
        auto_reset_applied: false,
    };
    apply_auto_reset(&mut w, now);
    Some(w)
}

/// When the limits really arrived. Claude Code also redraws an idle statusLine (a window expired, the
/// permission mode changed...) with the limits of its last request, so the file time can be hours late.
fn last_request_unix(statusline: &Value) -> Option<i64> {
    let cache = statusline.get("prompt_cache")?;
    let ttl = match cache.get("ttl")?.as_str()? {
        "5m" => 300,
        "1h" => 3600,
        _ => return None,
    };
    Some(cache.get("expires_at")?.as_i64()? - ttl)
}

pub fn parse_claude_statusline(
    raw: &str,
    file_mtime_unix: i64,
    now: i64,
    enabled: bool,
) -> ProviderSnapshot {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return ProviderSnapshot::empty(
            ProviderId::Claude,
            enabled,
            ProviderStatus::Error,
            Some(msg!("JSON inválido no statusLine do Claude.", "Invalid JSON in Claude's statusLine.")),
        );
    };

    let Some(rate_limits) = val.get("rate_limits") else {
        return ProviderSnapshot::empty(
            ProviderId::Claude,
            enabled,
            ProviderStatus::AwaitingData,
            Some(msg!("Aguardando dados de limite no próximo prompt do Claude Code.", "Waiting for limit data from your next Claude Code prompt.")),
        );
    };

    let mut windows = Vec::new();
    if let Some(five) = rate_limits.get("five_hour") {
        if let Some(w) = parse_claude_window(five, "five_hour", "5h", 300, now) {
            windows.push(w);
        }
    }
    if let Some(seven) = rate_limits.get("seven_day") {
        if let Some(w) = parse_claude_window(seven, "seven_day", "7d", 10080, now) {
            windows.push(w);
        }
    }

    if windows.is_empty() {
        return ProviderSnapshot::empty(
            ProviderId::Claude,
            enabled,
            ProviderStatus::AwaitingData,
            Some(msg!("Sem janelas de rate limit no último evento.", "No rate limit windows in the last event.")),
        );
    }

    let (critical_remaining, critical_window_label) = compute_critical(&windows, &[]);
    let updated_at = last_request_unix(&val).map_or(file_mtime_unix, |ts| ts.min(file_mtime_unix));
    let is_stale = (now - updated_at) > STALE_SECONDS;

    ProviderSnapshot {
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
        source: Some("statusLine".to_string()),
        updated_at_unix: Some(updated_at),
        is_stale,
    }
}

pub fn find_claude_exe() -> Option<PathBuf> {
    let local_bin = resolve_home_dir().join(".local").join("bin").join("claude.exe");
    if local_bin.is_file() {
        return Some(local_bin);
    }
    find_exe_in_path("claude.exe")
}

pub fn parse_claude_auth_plan(raw: &str) -> Option<String> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let raw_plan = val
        .get("planTier")
        .or_else(|| val.get("subscriptionType"))
        .and_then(Value::as_str)?
        .trim();
    if raw_plan.is_empty() {
        return None;
    }
    let mut chars = raw_plan.chars();
    let first = chars.next()?.to_uppercase().collect::<String>();
    Some(format!("{}{}", first, chars.as_str()))
}

pub async fn poll_claude_plan(claude_exe: &Path) -> Option<String> {
    let mut cmd = Command::new(claude_exe);
    cmd.arg("auth")
        .arg("status")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = output_with_timeout(&mut cmd, Duration::from_secs(10))
        .await?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_claude_auth_plan(&stdout)
}

pub fn read_cached_statusline(
    data_dir: &Path,
    installed: bool,
    enabled: bool,
    now: i64,
) -> ProviderSnapshot {
    let path = statusline_output_path(data_dir);
    if !path.is_file() {
        let (status, msg) = if installed {
            (
                ProviderStatus::AwaitingData,
                Some(msg!("Conectado! Envie um prompt no Claude Code para receber a primeira leitura.", "Connected! Send a prompt in Claude Code to get the first reading.")),
            )
        } else {
            (
                ProviderStatus::NotConfigured,
                Some(msg!("Integração não configurada. Use o botão de 1 clique abaixo.", "Integration not set up. Use the 1-click button below.")),
            )
        };
        return ProviderSnapshot::empty(ProviderId::Claude, enabled, status, msg);
    }

    let Ok(raw) = fs::read_to_string(&path) else {
        return ProviderSnapshot::empty(
            ProviderId::Claude,
            enabled,
            ProviderStatus::Error,
            Some(msg!("Não foi possível ler claude-statusline.json.", "Could not read claude-statusline.json.")),
        );
    };
    let mtime = fs::metadata(&path)
        .and_then(|m| m.modified())
        .map(system_time_to_unix)
        .unwrap_or(now);

    parse_claude_statusline(&raw, mtime, now, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_statusline_and_computes_critical() {
        let sample = r#"{
            "model": {"display_name": "Claude Opus"},
            "rate_limits": {
                "five_hour": {"used_percentage": 62.5, "resets_at": 2000005000},
                "seven_day": {"used_percentage": 20.0, "resets_at": "2033-05-20T00:00:00Z"}
            }
        }"#;
        let snap = parse_claude_statusline(sample, 2000000000, 2000000100, true);
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert!(!snap.is_stale);
        assert_eq!(snap.windows.len(), 2);
        assert!((snap.windows[0].remaining_percent - 37.5).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 80.0).abs() < 0.01);
        assert!((snap.critical_remaining.unwrap() - 37.5).abs() < 0.01);
        assert_eq!(snap.critical_window_label.as_deref(), Some("5h"));
    }

    #[test]
    fn auto_resets_expired_window_and_flags_stale() {
        let sample = r#"{
            "rate_limits": {
                "five_hour": {"used_percentage": 95.0, "resets_at": 1999999000},
                "seven_day": {"used_percentage": 30.0, "resets_at": 2000500000}
            }
        }"#;
        let snap = parse_claude_statusline(sample, 1999990000, 2000000000, true);
        assert!(snap.is_stale);
        assert!(snap.windows[0].auto_reset_applied);
        assert!((snap.windows[0].remaining_percent - 100.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 70.0).abs() < 0.01);
        assert!((snap.critical_remaining.unwrap() - 70.0).abs() < 0.01);
    }

    #[test]
    fn redrawn_statusline_keeps_the_time_of_its_last_request() {
        // An idle terminal redraws when its 5h window expires: same old 7d limit, 5h dropped
        let sample = |expires_at: &str| {
            format!(
                r#"{{"prompt_cache": {{"warm": false, "ttl": "1h", "expires_at": {expires_at}}},
                "rate_limits": {{"seven_day": {{"used_percentage": 62, "resets_at": 2000500000}}}}}}"#
            )
        };
        let read = |expires_at: &str| {
            parse_claude_statusline(&sample(expires_at), 2000000000, 2000000010, true)
        };
        let old = read("1999980000");
        assert_eq!(old.updated_at_unix, Some(1999976400));
        assert!(old.is_stale);

        // Unknown request time, or one after the file was written: keep the file time
        assert_eq!(read("null").updated_at_unix, Some(2000000000));
        assert_eq!(read("2000009999").updated_at_unix, Some(2000000000));
    }

    #[test]
    fn install_preserves_orca_hooks_chains_statusline_and_restores() {
        let tmp = tempdir().unwrap();
        let claude_dir = tmp.path().join(".claude");
        let data_dir = tmp.path().join("TokenBar");
        let fake_app_exe = tmp.path().join("tokenbar.exe");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(&fake_app_exe, b"MZ-fake").unwrap();

        let original_cmd = r#"input=$(cat); echo "$input" | jq -r '.model.display_name'"#;
        let original_settings = json!({
            "model": "opus",
            "hooks": {
                "SessionStart": [{
                    "hooks": [{"type": "command", "command": "C:/Users/test/.orca/orca-agent-hook.exe claude"}]
                }]
            },
            "statusLine": {
                "type": "command",
                "command": original_cmd
            }
        });
        fs::write(
            claude_dir.join("settings.json"),
            serde_json::to_string_pretty(&original_settings).unwrap(),
        )
        .unwrap();

        let status = install_integration(&claude_dir, &data_dir, &fake_app_exe).unwrap();
        assert!(status.installed);
        assert!(status.chained_previous);
        assert!(status.last_backup_path.is_some());
        assert!(status.hook_path.contains("--claude-hook"));

        // Chained command preserved
        let chained = fs::read_to_string(data_dir.join(CHAINED_COMMAND_FILENAME)).unwrap();
        assert_eq!(chained, original_cmd);

        // Orca hooks and model untouched
        let updated: Value = serde_json::from_str(
            &fs::read_to_string(claude_dir.join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(updated["model"], "opus");
        assert_eq!(updated["hooks"], original_settings["hooks"]);
        assert!(updated["statusLine"]["command"]
            .as_str()
            .unwrap()
            .contains("--claude-hook"));

        // Existing valid exe should NOT trigger repair
        let new_exe = tmp.path().join("installed").join("tokenbar.exe");
        fs::create_dir_all(new_exe.parent().unwrap()).unwrap();
        fs::write(&new_exe, b"MZ-new").unwrap();
        assert!(repair_hook_path_if_missing(&claude_dir, &data_dir, &new_exe).is_none());

        // Once old exe disappears, repair updates to new exe while keeping chained statusLine
        fs::remove_file(&fake_app_exe).unwrap();
        let repaired = repair_hook_path_if_missing(&claude_dir, &data_dir, &new_exe).unwrap();
        assert!(repaired.installed);
        assert!(repaired.chained_previous);
        assert!(repaired.hook_path.contains("installed/tokenbar.exe"));

        // Restore original
        let after = uninstall_integration(&claude_dir, &data_dir).unwrap();
        assert!(!after.installed);
        assert!(!after.chained_previous);
        let restored: Value = serde_json::from_str(
            &fs::read_to_string(claude_dir.join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(restored["statusLine"]["command"], original_cmd);
        assert_eq!(restored["hooks"], original_settings["hooks"]);
    }

    #[test]
    fn uninstaller_restores_statusline_and_an_upgrade_reconnects() {
        let tmp = tempdir().unwrap();
        let claude_dir = tmp.path().join(".claude");
        let data_dir = tmp.path().join("TokenBar");
        let exe = tmp.path().join("tokenbar.exe");
        let settings_path = claude_dir.join("settings.json");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(&exe, b"MZ").unwrap();
        fs::write(&settings_path, r#"{"statusLine":{"type":"command","command":"mine"}}"#).unwrap();
        let command = || {
            let raw = fs::read_to_string(&settings_path).unwrap();
            serde_json::from_str::<Value>(&raw).unwrap()["statusLine"]["command"]
                .as_str()
                .unwrap()
                .to_string()
        };

        install_integration(&claude_dir, &data_dir, &exe).unwrap();

        // Uninstalling another copy (e.g. portable vs. installed) changes nothing
        disconnect_for_uninstall(&claude_dir, &data_dir, &tmp.path().join("other.exe")).unwrap();
        assert!(command().contains(HOOK_ARG));

        disconnect_for_uninstall(&claude_dir, &data_dir, &exe).unwrap();
        assert_eq!(command(), "mine");

        // The new version starts right after: connected again, still chained, only once
        let status = reconnect_after_upgrade(&claude_dir, &data_dir, &exe).unwrap();
        assert!(status.installed && status.chained_previous);
        assert!(reconnect_after_upgrade(&claude_dir, &data_dir, &exe).is_none());
    }

    #[test]
    fn restoring_keeps_a_statusline_set_by_someone_else() {
        let tmp = tempdir().unwrap();
        let claude_dir = tmp.path().join(".claude");
        let data_dir = tmp.path().join("TokenBar");
        let settings_path = claude_dir.join("settings.json");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        let newer = r#"{"statusLine":{"type":"command","command":"newer"}}"#;
        fs::write(&settings_path, newer).unwrap();
        fs::write(data_dir.join(ORIGINAL_STATUSLINE_FILENAME), r#"{"command":"old"}"#).unwrap();

        uninstall_integration(&claude_dir, &data_dir).unwrap();
        assert_eq!(fs::read_to_string(&settings_path).unwrap(), newer);
    }

    #[test]
    fn parses_claude_auth_status_plan() {
        let sample = r#"{
            "loggedIn": true,
            "authMethod": "claude.ai",
            "subscriptionType": "pro",
            "planTier": "pro"
        }"#;
        assert_eq!(parse_claude_auth_plan(sample).as_deref(), Some("Pro"));

        let fallback = r#"{"loggedIn": true, "subscriptionType": "max"}"#;
        assert_eq!(parse_claude_auth_plan(fallback).as_deref(), Some("Max"));

        assert!(parse_claude_auth_plan(r#"{"loggedIn": false}"#).is_none());
    }
}
