use crate::i18n::msg;
use crate::models::{ProviderId, ProviderSnapshot, ProviderStatus, UsageWindow};
use crate::providers::{apply_auto_reset, compute_critical, parse_timestamp_unix};
use serde_json::Value;
use std::time::Duration;

pub const OPENCODE_GO_USAGE_URL: &str = "https://opencode.ai/zen/go/v1/usage";

fn parse_bucket(
    obj: &Value,
    id: &str,
    label: &str,
    window_minutes: u32,
    now: i64,
) -> Option<UsageWindow> {
    let status = obj.get("status").and_then(Value::as_str).unwrap_or("");
    let used_pct = obj
        .get("percent")
        .and_then(Value::as_f64)
        .or_else(|| {
            if status.eq_ignore_ascii_case("rate-limited") {
                Some(100.0)
            } else {
                None
            }
        })?;

    let resets_at = obj
        .get("resetsAt")
        .or_else(|| obj.get("resets_at"))
        .and_then(parse_timestamp_unix);

    let mut w = UsageWindow {
        id: id.to_string(),
        label: label.to_string(),
        remaining_percent: (100.0 - used_pct).clamp(0.0, 100.0),
        resets_at_unix: resets_at,
        window_minutes: Some(window_minutes),
        auto_reset_applied: false,
    };
    apply_auto_reset(&mut w, now);
    Some(w)
}

pub fn parse_opencode_usage_json(
    raw: &str,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| msg!("Resposta inválida do OpenCode Go: {}", "Invalid response from OpenCode Go: {}", e))?;
    let usage = val.get("usage").unwrap_or(&val);

    let mut windows = Vec::new();
    if let Some(rolling) = usage.get("rolling").filter(|v| v.is_object()) {
        if let Some(w) = parse_bucket(rolling, "rolling", "5h", 300, now) {
            windows.push(w);
        }
    }
    if let Some(weekly) = usage.get("weekly").filter(|v| v.is_object()) {
        if let Some(w) = parse_bucket(weekly, "weekly", "7d", 10080, now) {
            windows.push(w);
        }
    }
    if let Some(monthly) = usage.get("monthly").filter(|v| v.is_object()) {
        if let Some(w) = parse_bucket(monthly, "monthly", "30d", 43200, now) {
            windows.push(w);
        }
    }

    if windows.is_empty() {
        return Err(msg!("Resposta do OpenCode Go sem janelas de uso.", "OpenCode Go response has no usage windows."));
    }

    let (critical_remaining, critical_window_label) = compute_critical(&windows, &[]);

    Ok(ProviderSnapshot {
        id: ProviderId::Opencode,
        tag: ProviderId::Opencode.tag().to_string(),
        display_name: ProviderId::Opencode.display_name().to_string(),
        enabled,
        status: ProviderStatus::Ok,
        status_message: None,
        critical_remaining,
        critical_window_label,
        windows,
        groups: Vec::new(),
        plan_type: Some("Go".to_string()),
        source: Some("opencode-go".to_string()),
        updated_at_unix: Some(now),
        is_stale: false,
    })
}

pub async fn poll_opencode_go(
    api_key: &str,
    now: i64,
    enabled: bool,
) -> Result<ProviderSnapshot, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| msg!("Falha ao inicializar cliente HTTP: {}", "Could not start the HTTP client: {}", e))?;

    let resp = client
        .get(OPENCODE_GO_USAGE_URL)
        .bearer_auth(api_key.trim())
        .send()
        .await
        .map_err(|e| msg!("Falha de rede consultando OpenCode Go: {}", "Network error querying OpenCode Go: {}", e))?;

    let status = resp.status();
    if status.as_u16() == 401 {
        return Err(msg!("Chave da API OpenCode inválida.", "Invalid OpenCode API key."));
    }
    if status.as_u16() == 403 {
        return Err(msg!("Chave sem assinatura OpenCode Go ativa.", "This key has no active OpenCode Go subscription."));
    }
    if !status.is_success() {
        return Err(msg!("OpenCode Go retornou HTTP {}.", "OpenCode Go returned HTTP {}.", status.as_u16()));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| msg!("Erro lendo resposta do OpenCode Go: {}", "Error reading the OpenCode Go response: {}", e))?;
    parse_opencode_usage_json(&body, now, enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::BarWindowMode;
    use crate::providers::compute_selected_window;

    #[test]
    fn parses_opencode_go_usage_payload() {
        let sample = r#"{
            "usage": {
                "rolling": { "status": "ok", "percent": 30, "resetsAt": "2033-05-19T15:00:00.000Z" },
                "weekly": { "status": "rate-limited", "percent": 100, "resetsAt": "2033-05-23T00:00:00.000Z" },
                "monthly": { "status": "ok", "percent": 50, "resetsAt": "2033-06-01T00:00:00.000Z" }
            }
        }"#;

        let snap = parse_opencode_usage_json(sample, 1_800_000_000, true).unwrap();
        assert_eq!(snap.status, ProviderStatus::Ok);
        assert_eq!(snap.tag, "OPC");
        assert_eq!(snap.plan_type.as_deref(), Some("Go"));
        assert_eq!(snap.windows.len(), 3);
        assert!((snap.windows[0].remaining_percent - 70.0).abs() < 0.01);
        assert!((snap.windows[1].remaining_percent - 0.0).abs() < 0.01);
        assert!((snap.windows[2].remaining_percent - 50.0).abs() < 0.01);

        // Weekly == 0% must override 5h mode
        let (pct, lbl) = compute_selected_window(&snap.windows, &[], BarWindowMode::FiveHour);
        assert_eq!(pct, Some(0.0));
        assert_eq!(lbl.as_deref(), Some("7d"));
    }

    #[test]
    fn auto_resets_expired_opencode_window() {
        let sample = r#"{
            "usage": {
                "rolling": { "status": "rate-limited", "percent": 100, "resetsAt": "2020-01-01T00:00:00.000Z" },
                "weekly": { "status": "ok", "percent": 20, "resetsAt": "2033-05-23T00:00:00.000Z" }
            }
        }"#;
        let snap = parse_opencode_usage_json(sample, 1_800_000_000, true).unwrap();
        assert!(snap.windows[0].auto_reset_applied);
        assert!((snap.windows[0].remaining_percent - 100.0).abs() < 0.01);
        assert!((snap.critical_remaining.unwrap() - 80.0).abs() < 0.01);
    }
}
