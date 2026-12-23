use crate::i18n::msg;
use crate::models::UpdateInfo;
use serde_json::Value;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO_PREFIX: &str = "https://github.com/Ranieeery/TokenBar/";
pub const GITHUB_LATEST_PAGE_URL: &str = "https://github.com/Ranieeery/TokenBar/releases/latest";
const GITHUB_LATEST_API_URL: &str =
    "https://api.github.com/repos/Ranieeery/TokenBar/releases/latest";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = stripped.split(['-', '+']).next()?.trim();
    if core.is_empty() {
        return None;
    }

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

fn sanitize_release_url(url: Option<&str>) -> String {
    match url {
        Some(u)
            if u.to_ascii_lowercase()
                .starts_with(&GITHUB_REPO_PREFIX.to_ascii_lowercase())
                && !u.chars().any(|c| c.is_whitespace() || c.is_control()) =>
        {
            u.to_string()
        }
        _ => GITHUB_LATEST_PAGE_URL.to_string(),
    }
}

pub fn parse_github_latest_release(
    raw: &str,
    current_version: &str,
    now_unix: i64,
) -> Result<UpdateInfo, String> {
    let value: Value =
        serde_json::from_str(raw).map_err(|e| msg!("JSON inválido do GitHub: {}", "Invalid GitHub JSON: {}", e))?;
    let tag_name = value
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| msg!("Resposta sem tag_name.", "Missing tag_name in release response."))?;

    let latest_clean = tag_name
        .strip_prefix('v')
        .or_else(|| tag_name.strip_prefix('V'))
        .unwrap_or(tag_name)
        .to_string();

    let update_available = is_newer_version(current_version, &latest_clean);
    let release_url = sanitize_release_url(value.get("html_url").and_then(Value::as_str));

    Ok(UpdateInfo {
        current_version: current_version.to_string(),
        latest_version: Some(latest_clean),
        update_available,
        release_url: Some(release_url),
        checked_at_unix: Some(now_unix),
        checking: false,
        error: None,
    })
}

pub async fn check_latest_release(now_unix: i64) -> Result<UpdateInfo, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| msg!("Erro no cliente HTTP: {}", "HTTP client error: {}", e))?;

    let response = client
        .get(GITHUB_LATEST_API_URL)
        .header("User-Agent", format!("TokenBar/{}", CURRENT_VERSION))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| msg!("Erro de rede: {}", "Network error: {}", e))?;

    let status = response.status();
    if status.as_u16() == 404 {
        return Err(msg!("Nenhuma versão publicada.", "No published releases found."));
    }
    if !status.is_success() {
        return Err(format!("GitHub HTTP {}", status.as_u16()));
    }

    let body = response
        .text()
        .await
        .map_err(|e| msg!("Falha ao ler a resposta: {}", "Failed reading response: {}", e))?;

    parse_github_latest_release(&body, CURRENT_VERSION, now_unix)
}

pub fn open_github_release_url(url: Option<&str>) -> Result<(), String> {
    let target = sanitize_release_url(url);
    Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", &target])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| msg!("Falha ao abrir o navegador: {}", "Failed to open browser: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("0.1.1", "v0.1.2"));
        assert!(!is_newer_version("0.1.1", "v0.1.1"));
        assert!(!is_newer_version("0.1.1", "v0.1.0"));
        assert!(is_newer_version("0.1.9", "0.2.0"));
        assert!(is_newer_version("0.1.9", "v0.1.10"));
        assert!(is_newer_version("0.1.1", "v1.0.0"));
        assert!(!is_newer_version("0.1.1", "invalid"));
    }

    #[test]
    fn parses_github_release_payload() {
        let newer = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/Ranieeery/TokenBar/releases/tag/v0.2.0"
        }"#;
        let info = parse_github_latest_release(newer, "0.1.1", 1_700_000_000).unwrap();
        assert!(info.update_available);
        assert_eq!(info.current_version, "0.1.1");
        assert_eq!(info.latest_version.as_deref(), Some("0.2.0"));
        assert_eq!(
            info.release_url.as_deref(),
            Some("https://github.com/Ranieeery/TokenBar/releases/tag/v0.2.0")
        );
        assert_eq!(info.checked_at_unix, Some(1_700_000_000));
        assert!(!info.checking);
        assert!(info.error.is_none());

        let same = r#"{
            "tag_name": "v0.1.1",
            "html_url": "https://evil.example.com/phish"
        }"#;
        let info_same = parse_github_latest_release(same, "0.1.1", 1_700_000_123).unwrap();
        assert!(!info_same.update_available);
        assert_eq!(info_same.latest_version.as_deref(), Some("0.1.1"));
        assert_eq!(
            info_same.release_url.as_deref(),
            Some(GITHUB_LATEST_PAGE_URL)
        );
    }
}
