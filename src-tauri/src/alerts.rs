use crate::config::{load_alert_state, save_alert_state, ArmedResetWindow, PersistedAlertState};
use crate::i18n::{format_low_alert, format_reset_alert};
use crate::models::{AppSettings, ProviderSnapshot, ProviderStatus, ResolvedLocale, UsageWindow};
use std::path::Path;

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

        for provider in providers {
            if !provider.enabled || provider.status != ProviderStatus::Ok {
                continue;
            }

            let mut check_window = |window: &UsageWindow, display_label: String| {
                let win_key = format!("{}:{}", provider.tag, window.id);
                let prefix = format!("{}:", win_key);
                let low_key = format!("{}{}", prefix, window.resets_at_unix.unwrap_or(0));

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

                // Clear older cycle keys for this window id if resets_at changed
                let before = self.state.notified_low_keys.len();
                self.state
                    .notified_low_keys
                    .retain(|k| !k.starts_with(&prefix) || k == &low_key);
                if self.state.notified_low_keys.len() != before {
                    dirty = true;
                }

                if window.remaining_percent <= threshold {
                    // Arm recovery notification regardless of whether low alert already fired
                    let should_arm = match self.state.armed_reset_windows.get(&win_key) {
                        None => true,
                        Some(prev) => prev.resets_at_unix != window.resets_at_unix,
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

                    if settings.notifications_enabled
                        && !self.state.notified_low_keys.contains(&low_key)
                    {
                        self.state.notified_low_keys.insert(low_key);
                        dirty = true;

                        let pct = window.remaining_percent.round().clamp(0.0, 100.0) as i32;
                        let (title, body) = format_low_alert(
                            locale,
                            &provider.display_name,
                            &display_label,
                            pct,
                            threshold.round() as i32,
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
        let mut settings = AppSettings::default();
        settings.notify_on_reset = false;
        let mut tracker = AlertTracker::load(tmp.path());

        let _ = tracker.evaluate(&[make_snap(5.0, Some(5000), false)], &settings, ResolvedLocale::En, tmp.path());
        let recovery = tracker.evaluate(&[make_snap(100.0, None, true)], &settings, ResolvedLocale::En, tmp.path());
        assert!(recovery.is_empty());
    }
}
