use crate::config::{load_notified_alerts, save_notified_alerts};
use crate::models::{AppSettings, ProviderSnapshot, ProviderStatus, UsageWindow};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct PendingAlert {
    pub title: String,
    pub body: String,
}

pub struct AlertTracker {
    notified_keys: HashSet<String>,
}

impl AlertTracker {
    pub fn load(data_dir: &Path) -> Self {
        Self {
            notified_keys: load_notified_alerts(data_dir),
        }
    }

    pub fn evaluate(
        &mut self,
        providers: &[ProviderSnapshot],
        settings: &AppSettings,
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
                let prefix = format!("{}:{}:", provider.tag, window.id);
                let key = format!("{}{}", prefix, window.resets_at_unix.unwrap_or(0));

                if window.auto_reset_applied || window.remaining_percent > (threshold + 10.0) {
                    let before = self.notified_keys.len();
                    self.notified_keys.retain(|k| !k.starts_with(&prefix));
                    if self.notified_keys.len() != before {
                        dirty = true;
                    }
                    return;
                }

                // Clear older cycle keys for this window id if resets_at changed
                let before = self.notified_keys.len();
                self.notified_keys
                    .retain(|k| !k.starts_with(&prefix) || k == &key);
                if self.notified_keys.len() != before {
                    dirty = true;
                }

                if settings.notifications_enabled
                    && window.remaining_percent <= threshold
                    && !self.notified_keys.contains(&key)
                {
                    self.notified_keys.insert(key);
                    dirty = true;

                    let pct = window.remaining_percent.round().clamp(0.0, 100.0) as i32;
                    to_notify.push(PendingAlert {
                        title: format!("TokenBar — {} em {}%", provider.display_name, pct),
                        body: format!(
                            "A janela {} atingiu {}% restante (alerta ≤ {}%).",
                            display_label,
                            pct,
                            threshold.round() as i32
                        ),
                    });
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
            let _ = save_notified_alerts(data_dir, &self.notified_keys);
        }

        to_notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ProviderId, UsageWindow};
    use tempfile::tempdir;

    fn make_snap(pct: f64, resets_at: Option<i64>) -> ProviderSnapshot {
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
                auto_reset_applied: false,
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

        let first = tracker.evaluate(&[make_snap(14.0, Some(1000))], &settings, tmp.path());
        assert_eq!(first.len(), 1);

        // Same cycle -> deduplicated
        let second = tracker.evaluate(&[make_snap(10.0, Some(1000))], &settings, tmp.path());
        assert!(second.is_empty());

        // New reset window -> fires again
        let third = tracker.evaluate(&[make_snap(12.0, Some(2000))], &settings, tmp.path());
        assert_eq!(third.len(), 1);

        // Muted notifications -> suppressed
        let mut muted = settings.clone();
        muted.notifications_enabled = false;
        let fourth = tracker.evaluate(&[make_snap(5.0, Some(3000))], &muted, tmp.path());
        assert!(fourth.is_empty());
    }
}
