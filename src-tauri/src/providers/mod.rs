pub mod antigravity;
pub mod claude;
pub mod claude_usage;
pub mod codex;
pub mod opencode;

use crate::models::{BarWindowMode, ProviderGroup, ProviderSnapshot, UsageWindow};
use chrono::DateTime;
use serde_json::Value;
use std::env;
use std::path::PathBuf;
use std::process::Output;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const STALE_SECONDS: i64 = 1800; // 30 min

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn system_time_to_unix(st: SystemTime) -> i64 {
    st.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn find_exe_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Runs `cmd` to completion, killing it on timeout. Returns `None` if it timed out.
pub async fn output_with_timeout(
    cmd: &mut tokio::process::Command,
    timeout: Duration,
) -> Option<std::io::Result<Output>> {
    // Without kill_on_drop, tokio leaves the child running once the timed-out future is dropped
    cmd.kill_on_drop(true);
    tokio::time::timeout(timeout, cmd.output()).await.ok()
}

pub fn parse_timestamp_unix(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(if i > 1_000_000_000_000 { i / 1000 } else { i })
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return None;
                }
                let secs = if f > 1_000_000_000_000.0 {
                    f / 1000.0
                } else {
                    f
                };
                Some(secs.round() as i64)
            } else {
                None
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
                return Some(dt.timestamp());
            }
            if let Ok(secs) = trimmed.parse::<i64>() {
                return Some(if secs > 1_000_000_000_000 {
                    secs / 1000
                } else {
                    secs
                });
            }
            None
        }
        _ => None,
    }
}

pub fn apply_auto_reset(window: &mut UsageWindow, now: i64) -> bool {
    if let Some(resets_at) = window.resets_at_unix {
        if resets_at <= now {
            window.remaining_percent = 100.0;
            window.resets_at_unix = None;
            window.auto_reset_applied = true;
            return true;
        }
    }
    false
}

fn is_5h_window(w: &UsageWindow) -> bool {
    let id = w.id.to_ascii_lowercase();
    w.label.eq_ignore_ascii_case("5h")
        || id.contains("five_hour")
        || id.contains("5h")
        || id == "primary"
        || id == "rolling"
        || w.window_minutes.is_some_and(|m| (280..=320).contains(&m))
}

fn is_7d_window(w: &UsageWindow) -> bool {
    let id = w.id.to_ascii_lowercase();
    w.label.eq_ignore_ascii_case("7d")
        || id.contains("seven_day")
        || id.contains("weekly")
        || id == "secondary"
        || w.window_minutes.is_some_and(|m| (9900..=10200).contains(&m))
}

fn is_30d_window(w: &UsageWindow) -> bool {
    let id = w.id.to_ascii_lowercase();
    w.label.eq_ignore_ascii_case("30d")
        || id == "monthly"
        || w.window_minutes.is_some_and(|m| m >= 40000)
}

fn is_exhausted(w: &UsageWindow) -> bool {
    w.remaining_percent <= 0.01 && !w.auto_reset_applied
}

pub fn compute_critical(
    windows: &[UsageWindow],
    groups: &[ProviderGroup],
) -> (Option<f64>, Option<String>) {
    let mut best: Option<(f64, String, bool)> = None;

    let mut consider = |w: &UsageWindow, label: String| {
        let is_week = is_7d_window(w);
        let should_replace = match &best {
            None => true,
            Some((pct, _, prev_is_week)) => {
                w.remaining_percent < *pct - 0.001
                    || ((w.remaining_percent - *pct).abs() <= 0.001 && is_week && !*prev_is_week)
            }
        };
        if should_replace {
            best = Some((w.remaining_percent, label, is_week));
        }
    };

    for w in windows {
        consider(w, w.label.clone());
    }
    for g in groups {
        for w in &g.windows {
            consider(w, format!("{} {}", g.short_name, w.label));
        }
    }

    match best {
        Some((pct, label, _)) => (Some(pct), Some(label)),
        None => (None, None),
    }
}

pub fn compute_selected_window(
    windows: &[UsageWindow],
    groups: &[ProviderGroup],
    mode: BarWindowMode,
) -> (Option<f64>, Option<String>) {
    match mode {
        BarWindowMode::Auto => compute_critical(windows, groups),
        BarWindowMode::SevenDay => {
            let mut best: Option<(f64, String)> = None;
            let mut consider = |w: &UsageWindow, label: String| {
                if !is_7d_window(w) {
                    return;
                }
                let should_replace = match &best {
                    None => true,
                    Some((pct, _)) => w.remaining_percent < *pct,
                };
                if should_replace {
                    best = Some((w.remaining_percent, label));
                }
            };
            for w in windows {
                consider(w, w.label.clone());
            }
            for g in groups {
                for w in &g.windows {
                    consider(w, format!("{} {}", g.short_name, w.label));
                }
            }
            match best {
                Some((pct, label)) => (Some(pct), Some(label)),
                None => compute_critical(windows, groups),
            }
        }
        BarWindowMode::FiveHour => {
            if !groups.is_empty() {
                let mut best: Option<(f64, String)> = None;
                for g in groups {
                    // If weekly quota in this group is exhausted, override to 0% until reset
                    let candidate = if let Some(w7) = g.windows.iter().find(|w| is_7d_window(w) && is_exhausted(w)) {
                        Some((0.0, format!("{} {}", g.short_name, w7.label)))
                    } else if let Some(w5) = g.windows.iter().find(|w| is_5h_window(w)) {
                        Some((w5.remaining_percent, format!("{} {}", g.short_name, w5.label)))
                    } else {
                        g.windows
                            .iter()
                            .min_by(|a, b| a.remaining_percent.total_cmp(&b.remaining_percent))
                            .map(|w| (w.remaining_percent, format!("{} {}", g.short_name, w.label)))
                    };

                    if let Some((pct, label)) = candidate {
                        let should_replace = match &best {
                            None => true,
                            Some((prev, _)) => pct < *prev,
                        };
                        if should_replace {
                            best = Some((pct, label));
                        }
                    }
                }
                return match best {
                    Some((pct, label)) => (Some(pct), Some(label)),
                    None => compute_critical(windows, groups),
                };
            }

            // Flat windows (Claude / Codex / OpenCode): 7d == 0% or 30d == 0% overrides 5h until reset
            if let Some(w_block) = windows
                .iter()
                .find(|w| (is_7d_window(w) || is_30d_window(w)) && is_exhausted(w))
            {
                return (Some(0.0), Some(w_block.label.clone()));
            }
            if let Some(w5) = windows.iter().find(|w| is_5h_window(w)) {
                return (Some(w5.remaining_percent), Some(w5.label.clone()));
            }
            compute_critical(windows, groups)
        }
    }
}

pub fn refresh_snapshot_timers(
    snapshot: &mut ProviderSnapshot,
    now: i64,
    mode: BarWindowMode,
) {
    for w in &mut snapshot.windows {
        apply_auto_reset(w, now);
    }
    for g in &mut snapshot.groups {
        for w in &mut g.windows {
            apply_auto_reset(w, now);
        }
    }
    let (sel_pct, sel_lbl) = compute_selected_window(&snapshot.windows, &snapshot.groups, mode);
    snapshot.critical_remaining = sel_pct;
    snapshot.critical_window_label = sel_lbl;
    snapshot.is_stale = snapshot
        .updated_at_unix
        .is_some_and(|ts| (now - ts) > STALE_SECONDS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ProviderId, ProviderStatus};

    fn win(id: &str, label: &str, pct: f64, mins: u32, resets_at: Option<i64>) -> UsageWindow {
        UsageWindow {
            id: id.to_string(),
            label: label.to_string(),
            remaining_percent: pct,
            resets_at_unix: resets_at,
            window_minutes: Some(mins),
            auto_reset_applied: false,
        }
    }

    #[test]
    fn bar_mode_selects_auto_5h_or_7d() {
        let windows = vec![
            win("primary", "5h", 82.0, 300, Some(2000010000)),
            win("secondary", "7d", 34.0, 10080, Some(2000500000)),
        ];

        let (pct, lbl) = compute_selected_window(&windows, &[], BarWindowMode::Auto);
        assert_eq!(pct, Some(34.0));
        assert_eq!(lbl.as_deref(), Some("7d"));

        let (pct, lbl) = compute_selected_window(&windows, &[], BarWindowMode::FiveHour);
        assert_eq!(pct, Some(82.0));
        assert_eq!(lbl.as_deref(), Some("5h"));

        let (pct, lbl) = compute_selected_window(&windows, &[], BarWindowMode::SevenDay);
        assert_eq!(pct, Some(34.0));
        assert_eq!(lbl.as_deref(), Some("7d"));
    }

    #[test]
    fn weekly_exhausted_overrides_5h_mode_until_reset() {
        let mut snap = ProviderSnapshot {
            id: ProviderId::Codex,
            tag: "CDX".to_string(),
            display_name: "Codex".to_string(),
            enabled: true,
            status: ProviderStatus::Ok,
            status_message: None,
            critical_remaining: None,
            critical_window_label: None,
            windows: vec![
                win("primary", "5h", 95.0, 300, Some(2000010000)),
                win("secondary", "7d", 0.0, 10080, Some(2000050000)),
            ],
            groups: Vec::new(),
            plan_type: None,
            source: None,
            updated_at_unix: Some(2000000000),
            is_stale: false,
        };

        // Before weekly reset: 7d == 0% overrides 5h == 95%
        refresh_snapshot_timers(&mut snap, 2000000000, BarWindowMode::FiveHour);
        assert_eq!(snap.critical_remaining, Some(0.0));
        assert_eq!(snap.critical_window_label.as_deref(), Some("7d"));
        assert!(!snap.is_stale);

        // After weekly reset passes: auto-reset clears 7d override -> shows 5h again
        refresh_snapshot_timers(&mut snap, 2000060000, BarWindowMode::FiveHour);
        assert_eq!(snap.critical_remaining, Some(100.0));
        assert_eq!(snap.critical_window_label.as_deref(), Some("5h"));
        // The last reading is >30 min old, so the inferred 100% must be flagged for any provider
        assert!(snap.is_stale);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn output_with_timeout_kills_the_child() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("survived.txt");
        let mut cmd = tokio::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-Command"])
            .arg("Start-Sleep -Seconds 3; Set-Content -LiteralPath $env:TB_MARKER -Value x")
            .env("TB_MARKER", &marker)
            .creation_flags(CREATE_NO_WINDOW);

        let out = output_with_timeout(&mut cmd, Duration::from_millis(500)).await;
        assert!(out.is_none());
        tokio::time::sleep(Duration::from_secs(8)).await;
        assert!(!marker.exists(), "child kept running after the timeout");
    }

    #[test]
    fn weekly_exhausted_override_works_for_grouped_provider() {
        let groups = vec![
            ProviderGroup {
                name: "Gemini Models".to_string(),
                short_name: "Gemini".to_string(),
                description: None,
                windows: vec![
                    win("gemini-5h", "5h", 90.0, 300, Some(2000010000)),
                    win("gemini-weekly", "7d", 0.0, 10080, Some(2000500000)),
                ],
            },
            ProviderGroup {
                name: "Claude and GPT models".to_string(),
                short_name: "Claude / GPT".to_string(),
                description: None,
                windows: vec![
                    win("3p-5h", "5h", 100.0, 300, None),
                    win("3p-weekly", "7d", 100.0, 10080, None),
                ],
            },
        ];

        let (pct, lbl) = compute_selected_window(&[], &groups, BarWindowMode::FiveHour);
        assert_eq!(pct, Some(0.0));
        assert_eq!(lbl.as_deref(), Some("Gemini 7d"));
    }
}
