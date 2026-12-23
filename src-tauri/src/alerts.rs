use crate::config::{load_alert_state, save_alert_state, ArmedResetWindow, PersistedAlertState};
use crate::i18n::{format_low_alert, format_reset_alert};
use crate::models::{AppSettings, ProviderSnapshot, ProviderStatus, ResolvedLocale, UsageWindow};
use crate::providers::now_unix;
use std::path::Path;

/// Providers report the same reset a few seconds apart between polls (Codex does), and the Claude
/// fallback only knows it to the minute. The shortest window is 5 h, so this cannot merge cycles.
const RESET_TOLERANCE_SECONDS: i64 = 600;

/// An unknown reset time counts as the same cycle: a real reset is caught by the quota recovering.
fn is_same_cycle(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() <= RESET_TOLERANCE_SECONDS,
        _ => true,
    }
}

#[derive(Debug, Clone)]
pub struct PendingAlert {
    pub title: String,
    pub body: String,
}

pub struct AlertTracker {
    state: PersistedAlertState,
}

impl AlertTracker {
    pub fn load(data_dir: &Path) -> Self {
        Self {
            state: load_alert_state(data_dir),
        }
    }

    pub fn evaluate(
        &mut self,
        providers: &[ProviderSnapshot],
        settings: &AppSettings,
        locale: ResolvedLocale,
        data_dir: &Path,
    ) -> Vec<PendingAlert> {
        let mut to_notify = Vec::new();
        let mut dirty = false;
        let threshold = settings.notification_threshold;
        let now = now_unix();

        for provider in providers {
            if !provider.enabled || provider.status != ProviderStatus::Ok {
                continue;
            }

            let mut check_window = |window: &UsageWindow, display_label: String| {
                let win_key = format!("{}:{}", provider.tag, window.id);
                let prefix = format!("{}:", win_key);
                let low_key = format!("{}{}", prefix, window.resets_at_unix.unwrap_or(0));

                // A reading older than the one that armed this window (e.g. the saved statusLine
                // at startup) can look recovered. Only the armed cycle's own end proves a reset.
                let recovery_is_outdated = if window.auto_reset_applied {
                    self.state
                        .armed_reset_windows
                        .get(&win_key)
                        .and_then(|armed| armed.resets_at_unix)
                        .is_some_and(|t| t > now + RESET_TOLERANCE_SECONDS)
                } else {
                    provider.is_stale && window.remaining_percent > threshold
                };
                if recovery_is_outdated {
                    return;
                }

                // Recovery check: fires once if this window was previously armed (<= threshold)
                if window.auto_reset_applied || window.remaining_percent >= 90.0 {
                    if self.state.armed_reset_windows.remove(&win_key).is_some() {
                        dirty = true;
                        if settings.notifications_enabled && settings.notify_on_reset {
                            let pct = window.remaining_percent.round().clamp(0.0, 100.0) as i32;
                            let (title, body) = format_reset_alert(
                                locale,
                                &provider.display_name,
                                &display_label,
                                pct,
                                settings.percent_mode,
                            );
                            to_notify.push(PendingAlert { title, body });
                        }
                    }

                    let before = self.state.notified_low_keys.len();
                    self.state.notified_low_keys.retain(|k| !k.starts_with(&prefix));
                    if self.state.notified_low_keys.len() != before {
                        dirty = true;
                    }
                    return;
                }

                // Clear low-key dedup once it recovers significantly above threshold
                if window.remaining_percent > (threshold + 10.0) {
                    let before = self.state.notified_low_keys.len();
                    self.state.notified_low_keys.retain(|k| !k.starts_with(&prefix));
                    if self.state.notified_low_keys.len() != before {
                        dirty = true;
                    }
                    return;
                }

                // Drop this window's keys from older cycles
                let mut already_notified = false;
                let mut learned_reset = false;
                let before = self.state.notified_low_keys.len();
                self.state.notified_low_keys.retain(|k| {
                    let Some(stored) = k.strip_prefix(&prefix) else {
                        return true;
                    };
                    let stored = stored.parse::<i64>().ok().filter(|t| *t != 0);
                    if !is_same_cycle(stored, window.resets_at_unix) {
                        return false;
                    }
                    already_notified = true;
                    // Swap a key saved without a reset time for one that can expire
                    learned_reset |= stored.is_none() && window.resets_at_unix.is_some();
                    stored.is_some() || window.resets_at_unix.is_none()
                });
                if learned_reset {
                    self.state.notified_low_keys.insert(low_key.clone());
                }
                if learned_reset || self.state.notified_low_keys.len() != before {
                    dirty = true;
                }

                if window.remaining_percent <= threshold {
                    // Arm recovery notification regardless of whether low alert already fired
                    let should_arm = match self.state.armed_reset_windows.get(&win_key) {
                        None => true,
                        Some(prev) => !is_same_cycle(prev.resets_at_unix, window.resets_at_unix),
                    };
                    if should_arm {
                        self.state.armed_reset_windows.insert(
                            win_key,
                            ArmedResetWindow {
                                resets_at_unix: window.resets_at_unix,
                                last_remaining: window.remaining_percent,
                            },
                        );
                        dirty = true;
                    }

                    if settings.notifications_enabled && !already_notified {
                        self.state.notified_low_keys.insert(low_key);
                        dirty = true;

                        let pct = window.remaining_percent.round().clamp(0.0, 100.0) as i32;
                        let (title, body) = format_low_alert(
                            locale,
                            &provider.display_name,
                            &display_label,
                            pct,
                            threshold.round() as i32,
                            settings.percent_mode,
                        );
                        to_notify.push(PendingAlert { title, body });
                    }
                }
            };

            for w in &provider.windows {
                check_window(w, w.label.clone());
            }
            for g in &provider.groups {
                for w in &g.windows {
                    check_window(w, format!("{} ({})", g.short_name, w.label));
                }
            }
        }

        if dirty {
            let _ = save_alert_state(data_dir, &self.state);
        }

        to_notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ProviderId, UsageWindow};
    use tempfile::tempdir;

    fn make_snap(pct: f64, resets_at: Option<i64>, auto_reset: bool) -> ProviderSnapshot {
        ProviderSnapshot {
            id: ProviderId::Codex,
            tag: "CDX".to_string(),
            display_name: "ChatGPT / Codex".to_string(),
            enabled: true,
            status: ProviderStatus::Ok,
            status_message: None,
            critical_remaining: Some(pct),
            critical_window_label: Some("5h".to_string()),
            windows: vec![UsageWindow {
                id: "primary".to_string(),
                label: "5h".to_string(),
                remaining_percent: pct,
                resets_at_unix: resets_at,
                window_minutes: Some(300),
                auto_reset_applied: auto_reset,
            }],
            groups: Vec::new(),
            plan_type: None,
            source: None,
            updated_at_unix: Some(100),
            is_stale: false,
        }
    }

    #[test]
    fn alerts_once_per_cycle_and_rearms_on_new_reset() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings::default();
        let mut tracker = AlertTracker::load(tmp.path());

        let first = tracker.evaluate(&[make_snap(14.0, Some(1000), false)], &settings, ResolvedLocale::En, tmp.path());
        assert_eq!(first.len(), 1);

        // Same cycle -> deduplicated
        let second = tracker.evaluate(&[make_snap(10.0, Some(1000), false)], &settings, ResolvedLocale::En, tmp.path());
        assert!(second.is_empty());

        // New reset window -> fires again
        let third = tracker.evaluate(&[make_snap(12.0, Some(2000), false)], &settings, ResolvedLocale::En, tmp.path());
        assert_eq!(third.len(), 1);

        // Muted notifications -> suppressed
        let mut muted = settings.clone();
        muted.notifications_enabled = false;
        let fourth = tracker.evaluate(&[make_snap(5.0, Some(3000), false)], &muted, ResolvedLocale::En, tmp.path());
        assert!(fourth.is_empty());
    }

    #[test]
    fn reset_time_jitter_does_not_repeat_the_low_alert() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings::default();
        let mut tracker = AlertTracker::load(tmp.path());
        let mut count = |reset: Option<i64>| {
            tracker
                .evaluate(&[make_snap(5.0, reset, false)], &settings, ResolvedLocale::En, tmp.path())
                .len()
        };

        assert_eq!(count(None), 1);
        // Same cycle: reset time learned later, jittering, or missing from one reading
        for reset in [Some(1797902347), Some(1797902348), Some(1797902341), None, Some(1797902347)] {
            assert_eq!(count(reset), 0, "{reset:?}");
        }
        // Next 5 h cycle
        assert_eq!(count(Some(1797902347 + 18_000)), 1);
    }

    #[test]
    fn fires_one_reset_recovery_toast_after_exhaustion_and_persists() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings::default();
        let mut tracker = AlertTracker::load(tmp.path());

        // Fresh 100% never triggers recovery
        assert!(tracker
            .evaluate(&[make_snap(100.0, None, false)], &settings, ResolvedLocale::PtBr, tmp.path())
            .is_empty());

        // Cross <= 15% -> low alert + arms recovery
        let low = tracker.evaluate(&[make_snap(0.0, Some(5000), false)], &settings, ResolvedLocale::PtBr, tmp.path());
        assert_eq!(low.len(), 1);

        // Reload from disk -> armed state must survive restarts
        let mut reloaded = AlertTracker::load(tmp.path());
        let recovery = reloaded.evaluate(&[make_snap(100.0, None, true)], &settings, ResolvedLocale::PtBr, tmp.path());
        assert_eq!(recovery.len(), 1);
        assert!(recovery[0].title.contains("resetado"));

        // One-shot: subsequent 100% evaluations do not re-fire
        assert!(reloaded
            .evaluate(&[make_snap(100.0, None, true)], &settings, ResolvedLocale::PtBr, tmp.path())
            .is_empty());
    }

    #[test]
    fn respects_notify_on_reset_toggle() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings { notify_on_reset: false, ..Default::default() };
        let mut tracker = AlertTracker::load(tmp.path());

        let _ = tracker.evaluate(&[make_snap(5.0, Some(5000), false)], &settings, ResolvedLocale::En, tmp.path());
        let recovery = tracker.evaluate(&[make_snap(100.0, None, true)], &settings, ResolvedLocale::En, tmp.path());
        assert!(recovery.is_empty());
    }

    #[test]
    fn outdated_reading_does_not_fake_a_reset() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings::default();
        let mut tracker = AlertTracker::load(tmp.path());
        let mut alert_count = |snap: ProviderSnapshot| {
            tracker.evaluate(&[snap], &settings, ResolvedLocale::En, tmp.path()).len()
        };
        let stale = |pct, reset, auto| ProviderSnapshot { is_stale: true, ..make_snap(pct, reset, auto) };
        let resets_at = now_unix() + 9000;

        assert_eq!(alert_count(make_snap(10.0, Some(resets_at), false)), 1);

        // Older readings: one whose own cycle already ended, and two from earlier in the week
        for old in [
            stale(100.0, None, true),
            stale(95.0, Some(resets_at), false),
            stale(56.0, Some(resets_at), false),
        ] {
            assert_eq!(alert_count(old), 0);
            assert_eq!(alert_count(make_snap(10.0, Some(resets_at), false)), 0);
        }

        // A current reading that recovered still notifies, once
        assert_eq!(alert_count(make_snap(100.0, Some(resets_at + 18_000), false)), 1);
        assert_eq!(alert_count(make_snap(100.0, Some(resets_at + 18_000), false)), 0);
    }

    #[test]
    fn stale_reading_still_notifies_when_its_own_cycle_ends() {
        let tmp = tempdir().unwrap();
        let settings = AppSettings::default();
        let mut tracker = AlertTracker::load(tmp.path());
        let ended = now_unix() - 5;
        tracker.evaluate(&[make_snap(10.0, Some(ended), false)], &settings, ResolvedLocale::En, tmp.path());
        let snap = ProviderSnapshot { is_stale: true, ..make_snap(100.0, None, true) };
        assert_eq!(tracker.evaluate(&[snap], &settings, ResolvedLocale::En, tmp.path()).len(), 1);
    }
}
