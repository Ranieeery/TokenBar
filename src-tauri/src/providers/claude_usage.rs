use crate::i18n::msg;
use crate::config::resolve_data_dir;
use crate::models::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use crate::providers::{apply_auto_reset, compute_critical, output_with_timeout, CREATE_NO_WINDOW};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone};
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug)]
pub enum ClaudeUsageError {
    /// The CLI sent `/usage` to the model as a normal prompt, which spends quota.
    /// Callers must stop polling this way.
    ModelCalled,
    Failed(String),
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
    let (is_pm, body) = match lower.strip_suffix("pm") {
        Some(b) => (true, b),
        None => (false, lower.strip_suffix("am")?),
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

    None
}

fn usage_window(
    text: &str,
    line_prefix: &str,
    id: &str,
    label: &str,
    window_minutes: u32,
    now_local: DateTime<Local>,
) -> Option<UsageWindow> {
    let line = text.lines().map(str::trim).find(|l| l.starts_with(line_prefix))?;
    let used = parse_percent_used(line)?;
    let mut w = UsageWindow {
        id: id.to_string(),
        label: label.to_string(),
        remaining_percent: (100.0 - used).clamp(0.0, 100.0),
        resets_at_unix: parse_reset_unix(line, now_local, window_minutes > 1440),
        window_minutes: Some(window_minutes),
        auto_reset_applied: false,
    };
    apply_auto_reset(&mut w, now_local.timestamp());
    Some(w)
}

pub fn parse_usage_text(
    text: &str,
    now_local: DateTime<Local>,
    enabled: bool,
) -> Option<ProviderSnapshot> {
    let windows: Vec<UsageWindow> = [
        usage_window(text, "Current session", "five_hour", "5h", 300, now_local),
        usage_window(text, "Current week", "seven_day", "7d", 10080, now_local),
    ]
    .into_iter()
    .flatten()
    .collect();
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
        source: Some("claude /usage".to_string()),
        updated_at_unix: Some(now_local.timestamp()),
        is_stale: false,
    })
}

fn called_model(val: &Value) -> bool {
    let positive = |v: Option<&Value>| v.and_then(Value::as_f64).is_some_and(|n| n > 0.0);
    positive(val.get("num_turns"))
        || positive(val.get("total_cost_usd"))
        || positive(val.pointer("/usage/output_tokens"))
}

pub fn parse_usage_output(
    stdout: &str,
    now_local: DateTime<Local>,
    enabled: bool,
) -> Result<ProviderSnapshot, ClaudeUsageError> {
    let val: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| ClaudeUsageError::Failed(msg!("Resposta inválida do claude /usage: {}", "Invalid response from claude /usage: {}", e)))?;
    if called_model(&val) {
        return Err(ClaudeUsageError::ModelCalled);
    }
    let text = val.get("result").and_then(Value::as_str).unwrap_or("");
    // The CLI can fall back to saved bars when its own fetch fails; those are not a new reading
    if text.to_ascii_lowercase().contains("last-known usage") {
        return Err(ClaudeUsageError::Failed(
            msg!("O Claude Code não conseguiu atualizar os limites.", "Claude Code could not refresh the limits."),
        ));
    }
    parse_usage_text(text, now_local, enabled).ok_or_else(|| {
        ClaudeUsageError::Failed(msg!("Não foi possível ler os limites em claude /usage.", "Could not read the limits from claude /usage."))
    })
}

pub async fn poll_claude_usage(
    claude_exe: &Path,
    enabled: bool,
) -> Result<ProviderSnapshot, ClaudeUsageError> {
    let mut cmd = Command::new(claude_exe);
    // `/usage` runs locally. The cheap model and empty tool set only limit the cost if some
    // CLI version treats it as a prompt instead (see ClaudeUsageError::ModelCalled).
    cmd.args(["-p", "/usage", "--output-format", "json", "--safe-mode"])
        .args(["--no-session-persistence", "--model", "haiku", "--tools", ""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let data_dir = resolve_data_dir();
    if data_dir.is_dir() {
        cmd.current_dir(data_dir);
    }

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = output_with_timeout(&mut cmd, Duration::from_secs(20))
        .await
        .ok_or_else(|| ClaudeUsageError::Failed(msg!("Tempo esgotado executando claude /usage.", "Timed out running claude /usage.")))?
        .map_err(|e| ClaudeUsageError::Failed(msg!("Falha ao executar claude.exe: {}", "Could not run claude.exe: {}", e)))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() && stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ClaudeUsageError::Failed(msg!(
            "claude /usage falhou: {}",
            "claude /usage failed: {}",
            stderr.trim()
        )));
    }
    parse_usage_output(&stdout, Local::now(), enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Timelike;

    fn output(result: &str, turns: u32, cost: f64) -> String {
        serde_json::json!({
            "type": "result", "result": result, "num_turns": turns, "total_cost_usd": cost
        })
        .to_string()
    }

    #[test]
    fn parses_live_usage_output() {
        let text = "You are currently using your subscription to power your Claude Code usage\n\n\
            Current session: 4% used · 17m of 5h · resets Dec 21, 10:30pm (America/Sao_Paulo)\n\
            Current week (all models): 32% used · day 4 of 7 · resets Dec 25, 10am (America/Sao_Paulo)\n\n\
            What's contributing to your usage?\n  75%  Start fresh when you switch tasks";
        let now = Local.with_ymd_and_hms(2026, 12, 21, 17, 47, 0).unwrap();
        let snap = parse_usage_output(&output(text, 0, 0.0), now, true).unwrap();
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert_eq!(snap.windows.len(), 2);
        assert!((snap.windows[0].remaining_percent - 96.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 68.0).abs() < 0.01);

        let r5 = Local.timestamp_opt(snap.windows[0].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r5.month(), r5.day(), r5.hour(), r5.minute()), (12, 21, 22, 30));
        let r7 = Local.timestamp_opt(snap.windows[1].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r7.month(), r7.day(), r7.hour()), (12, 25, 10));
    }

    #[test]
    fn flags_output_that_came_from_the_model() {
        let now = Local::now();
        // Even a reply that looks like real limits must be rejected if the model produced it
        for raw in [output("Current session: 4% used", 1, 0.0), output("Hi", 0, 0.27)] {
            assert!(matches!(
                parse_usage_output(&raw, now, true),
                Err(ClaudeUsageError::ModelCalled)
            ));
        }
    }

    #[test]
    fn rejects_saved_or_unreadable_limits() {
        let now = Local::now();
        for raw in [
            output("Showing last-known usage\nCurrent session: 4% used", 0, 0.0),
            output("Not logged in", 0, 0.0),
            "not json".to_string(),
        ] {
            assert!(matches!(
                parse_usage_output(&raw, now, true),
                Err(ClaudeUsageError::Failed(_))
            ));
        }
    }

    #[test]
    fn handles_year_rollover_and_12h_edge_cases() {
        let sample = "Current session: 50% used · resets 12am (UTC)\nCurrent week (all models): 30% used · resets Jan 2, 12:30pm (UTC)\n";
        let now = Local.with_ymd_and_hms(2026, 12, 29, 22, 0, 0).unwrap();
        let snap = parse_usage_text(sample, now, true).unwrap();
        let r5 = Local.timestamp_opt(snap.windows[0].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r5.year(), r5.month(), r5.day(), r5.hour()), (2026, 12, 30, 0));

        let r7 = Local.timestamp_opt(snap.windows[1].resets_at_unix.unwrap(), 0).unwrap();
        assert_eq!((r7.year(), r7.month(), r7.day(), r7.hour(), r7.minute()), (2027, 1, 2, 12, 30));
    }

    #[tokio::test]
    #[ignore = "live smoke test requiring authenticated local claude.exe"]
    async fn live_claude_usage_smoke() {
        let exe = crate::providers::claude::find_claude_exe().expect("claude.exe not found locally");
        let snap = poll_claude_usage(&exe, true).await.expect("claude /usage failed");
        println!(
            "USAGE_OK {:?}",
            snap.windows
                .iter()
                .map(|w| (w.label.as_str(), w.remaining_percent, w.resets_at_unix))
                .collect::<Vec<_>>()
        );
        assert_eq!(snap.windows.len(), 2);
    }
}
