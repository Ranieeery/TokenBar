pub mod antigravity;
pub mod claude;
pub mod codex;

use crate::models::{ProviderGroup, ProviderSnapshot, UsageWindow};
use chrono::DateTime;
use serde_json::Value;
use std::env;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CLAUDE_STALE_SECONDS: i64 = 1800; // 30 min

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

pub fn compute_critical(
    windows: &[UsageWindow],
    groups: &[ProviderGroup],
) -> (Option<f64>, Option<String>) {
    let mut best: Option<(f64, String)> = None;

    for w in windows {
        let should_replace = match &best {
            None => true,
            Some((pct, _)) => w.remaining_percent < *pct,
        };
        if should_replace {
            best = Some((w.remaining_percent, w.label.clone()));
        }
    }

    for g in groups {
        for w in &g.windows {
            let should_replace = match &best {
                None => true,
                Some((pct, _)) => w.remaining_percent < *pct,
            };
            if should_replace {
                best = Some((w.remaining_percent, format!("{} {}", g.short_name, w.label)));
            }
        }
    }

    match best {
        Some((pct, label)) => (Some(pct), Some(label)),
        None => (None, None),
    }
}

pub fn refresh_snapshot_timers(snapshot: &mut ProviderSnapshot, now: i64, mark_claude_stale: bool) {
    let mut changed = false;
    for w in &mut snapshot.windows {
        if apply_auto_reset(w, now) {
            changed = true;
        }
    }
    for g in &mut snapshot.groups {
        for w in &mut g.windows {
            if apply_auto_reset(w, now) {
                changed = true;
            }
        }
    }
    if changed {
        let (crit_pct, crit_lbl) = compute_critical(&snapshot.windows, &snapshot.groups);
        snapshot.critical_remaining = crit_pct;
        snapshot.critical_window_label = crit_lbl;
    }
    if mark_claude_stale {
        snapshot.is_stale = snapshot
            .updated_at_unix
            .is_some_and(|ts| (now - ts) > CLAUDE_STALE_SECONDS);
    }
}
