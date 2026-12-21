use crate::i18n::msg;
use crate::models::{ProviderGroup, ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use crate::providers::{
    apply_auto_reset, compute_critical, find_exe_in_path, output_with_timeout, parse_timestamp_unix,
    CREATE_NO_WINDOW,
};
use serde_json::Value;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub fn find_agy_exe() -> Option<PathBuf> {
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let candidate = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    find_exe_in_path("agy.exe")
}

fn short_group_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if lower.contains("gemini") {
        "Gemini".to_string()
    } else if lower.contains("claude") && lower.contains("gpt") {
        "Claude / GPT".to_string()
    } else if lower.contains("claude") {
        "Claude".to_string()
    } else {
        name.to_string()
    }
}

fn bucket_label(window_key: &str, id: &str) -> (String, Option<u32>, u8) {
    let key = window_key.to_ascii_lowercase();
    let id_lower = id.to_ascii_lowercase();
    if key == "5h" || id_lower.ends_with("-5h") {
        ("5h".to_string(), Some(300), 0)
    } else if key == "weekly" || key == "7d" || id_lower.ends_with("-weekly") {
        ("7d".to_string(), Some(10080), 1)
    } else {
        (window_key.to_string(), None, 2)
    }
}

pub fn parse_agy_usage_json(
    raw: &str,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| msg!("JSON inválido do agy usage: {}", "Invalid JSON from agy usage: {}", e))?;

    let groups_val = val
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(Value::as_array)
        .ok_or_else(|| msg!("Saída do agy usage sem command.data.groups.", "agy usage output has no command.data.groups."))?;

    let mut groups = Vec::new();
    for g in groups_val {
        let name = g
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Grupo")
            .to_string();
        let short = short_group_name(&name);
        let description = g
            .get("description")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);

        let mut ranked_windows: Vec<(u8, UsageWindow)> = Vec::new();
        if let Some(buckets) = g.get("buckets").and_then(Value::as_array) {
            for b in buckets {
                let id = b
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("bucket")
                    .to_string();
                let window_key = b.get("window").and_then(Value::as_str).unwrap_or(&id);
                let Some(frac) = b.get("remaining_fraction").and_then(Value::as_f64) else {
                    continue;
                };
                let (label, mins, rank) = bucket_label(window_key, &id);
                let resets_at = b.get("reset_time").and_then(parse_timestamp_unix);

                let mut w = UsageWindow {
                    id,
                    label,
                    remaining_percent: (frac * 100.0).clamp(0.0, 100.0),
                    resets_at_unix: resets_at,
                    window_minutes: mins,
                    auto_reset_applied: false,
                };
                apply_auto_reset(&mut w, now);
                ranked_windows.push((rank, w));
            }
        }
        ranked_windows.sort_by_key(|(rank, _)| *rank);
        let windows: Vec<UsageWindow> = ranked_windows.into_iter().map(|(_, w)| w).collect();

        if !windows.is_empty() {
            groups.push(ProviderGroup {
                name,
                short_name: short,
                description,
                windows,
            });
        }
    }

    if groups.is_empty() {
        return Err(msg!("Nenhum grupo de uso retornado pelo agy usage.", "agy usage returned no usage groups."));
    }

    let (critical_remaining, critical_window_label) = compute_critical(&[], &groups);

    Ok(ProviderSnapshot {
        id: ProviderId::Antigravity,
        tag: ProviderId::Antigravity.tag().to_string(),
        display_name: ProviderId::Antigravity.display_name().to_string(),
        enabled,
        status: ProviderStatus::Ok,
        status_message: None,
        critical_remaining,
        critical_window_label,
        windows: Vec::new(),
        groups,
        plan_type: None,
        source: Some("agy usage".to_string()),
        updated_at_unix: Some(now),
        is_stale: false,
    })
}

async fn run_agy_command(agy_exe: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(agy_exe);
    // Every ~15 min agy spawns a console-less `--bg-updater`, whose `agy --version` child then
    // opens a visible terminal. CREATE_NO_WINDOW does not reach that grandchild.
    cmd.args(args)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    output_with_timeout(&mut cmd, Duration::from_secs(15))
        .await
        .ok_or_else(|| msg!("Tempo esgotado executando agy usage --json.", "Timed out running agy usage --json."))?
        .map_err(|e| msg!("Falha ao executar agy.exe: {}", "Could not run agy.exe: {}", e))
}

pub async fn poll_agy_usage(
    agy_exe: &Path,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let mut output = run_agy_command(agy_exe, &["--no-server", "usage", "--json"]).await?;

    if !output.status.success() {
        let stderr_lower = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        let unknown_flag = stderr_lower.contains("flag provided but not defined")
            || stderr_lower.contains("unknown flag")
            || stderr_lower.contains("unknown option")
            || stderr_lower.contains("unexpected argument");
        if unknown_flag {
            output = run_agy_command(agy_exe, &["usage", "--json"]).await?;
        }
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(msg!("agy usage falhou: {}", "agy usage failed: {}", stderr.trim()));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_agy_usage_json(&stdout, now, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "live smoke test requiring authenticated local agy.exe"]
    async fn live_agy_usage_smoke() {
        let exe = find_agy_exe().expect("agy.exe not found locally");
        let snap = poll_agy_usage(&exe, crate::providers::now_unix(), true)
            .await
            .expect("agy usage failed");
        assert_eq!(snap.status, ProviderStatus::Ok);
    }

    #[test]
    fn parses_real_agy_usage_schema() {
        let sample = r#"{
            "status":"SUCCESS",
            "command":{
                "name":"usage",
                "data":{
                    "groups":[
                        {
                            "name":"Gemini Models",
                            "description":"Gemini group",
                            "buckets":[
                                {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.3059,"reset_time":"2033-05-20T19:44:21Z"},
                                {"id":"gemini-5h","window":"5h","remaining_fraction":0.8727,"reset_time":"2033-05-19T02:59:20Z"}
                            ]
                        },
                        {
                            "name":"Claude and GPT models",
                            "buckets":[
                                {"id":"3p-weekly","window":"weekly","remaining_fraction":1},
                                {"id":"3p-5h","window":"5h","remaining_fraction":1}
                            ]
                        }
                    ]
                }
            }
        }"#;

        let snap = parse_agy_usage_json(sample, 1800000000, true).unwrap();
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.groups[0].short_name, "Gemini");
        // Sorted 5h first, then 7d
        assert_eq!(snap.groups[0].windows[0].label, "5h");
        assert_eq!(snap.groups[0].windows[1].label, "7d");
        assert!((snap.groups[0].windows[1].remaining_percent - 30.59).abs() < 0.05);
        assert_eq!(snap.groups[1].short_name, "Claude / GPT");
        assert!(snap.groups[1].windows[0].resets_at_unix.is_none());
        assert!((snap.critical_remaining.unwrap() - 30.59).abs() < 0.05);
        assert_eq!(snap.critical_window_label.as_deref(), Some("Gemini 7d"));
    }
}
