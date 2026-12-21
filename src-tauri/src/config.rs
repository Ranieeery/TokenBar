use crate::i18n::msg;
use crate::models::AppSettings;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmedResetWindow {
    pub resets_at_unix: Option<i64>,
    pub last_remaining: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PersistedAlertState {
    pub notified_low_keys: HashSet<String>,
    pub armed_reset_windows: HashMap<String, ArmedResetWindow>,
}

pub fn resolve_data_dir() -> PathBuf {
    if let Ok(override_dir) = env::var("TOKENBAR_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("TokenBar");
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        return PathBuf::from(home).join(".tokenbar");
    }
    PathBuf::from(".tokenbar")
}

pub fn resolve_home_dir() -> PathBuf {
    env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn resolve_claude_dir() -> PathBuf {
    resolve_home_dir().join(".claude")
}

pub fn resolve_codex_sessions_dir() -> PathBuf {
    if let Some(codex_home) = env::var_os("CODEX_HOME") {
        let p = PathBuf::from(codex_home).join("sessions");
        return p;
    }
    resolve_home_dir().join(".codex").join("sessions")
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| msg!("Falha ao criar pasta {:?}: {}", "Could not create folder {:?}: {}", parent, e))?;
    }

    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);

    fs::write(&tmp_path, bytes).map_err(|e| msg!("Falha ao gravar arquivo temporário: {}", "Could not write temporary file: {}", e))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        // Fallback if target is transiently locked on Windows
        let write_res = fs::write(path, bytes);
        let _ = fs::remove_file(&tmp_path);
        write_res.map_err(|e| msg!("Falha ao mover {:?}: {} / {}", "Could not move {:?}: {} / {}", path, err, e))?;
    }
    Ok(())
}

pub fn load_settings(data_dir: &Path) -> AppSettings {
    let path = data_dir.join("settings.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppSettings::default();
    };
    serde_json::from_str::<AppSettings>(&raw).unwrap_or_default()
}

pub fn save_settings(data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    let path = data_dir.join("settings.json");
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| msg!("Falha ao serializar configurações: {}", "Could not serialize settings: {}", e))?;
    atomic_write_bytes(&path, &json)
}

pub fn load_alert_state(data_dir: &Path) -> PersistedAlertState {
    let state_path = data_dir.join("alert_state.json");
    if let Ok(raw) = fs::read_to_string(&state_path) {
        if let Ok(parsed) = serde_json::from_str::<PersistedAlertState>(&raw) {
            return parsed;
        }
    }
    // Backwards-compatible fallback from v1 notified_alerts.json
    let legacy_path = data_dir.join("notified_alerts.json");
    if let Ok(raw) = fs::read_to_string(&legacy_path) {
        if let Ok(keys) = serde_json::from_str::<HashSet<String>>(&raw) {
            return PersistedAlertState {
                notified_low_keys: keys,
                armed_reset_windows: HashMap::new(),
            };
        }
    }
    PersistedAlertState::default()
}

pub fn save_alert_state(data_dir: &Path, state: &PersistedAlertState) -> Result<(), String> {
    let path = data_dir.join("alert_state.json");
    let json = serde_json::to_vec_pretty(state)
        .map_err(|e| msg!("Falha ao serializar estado de alertas: {}", "Could not serialize alert state: {}", e))?;
    atomic_write_bytes(&path, &json)
}

const OPENCODE_KEY_FILENAME: &str = "opencode_key.dat";
/// Plain-text key file written up to 0.1.4
const LEGACY_OPENCODE_KEY_FILENAME: &str = "opencode_key.txt";

/// Encrypts or decrypts with DPAPI, tied to the current Windows user.
fn dpapi(input: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let blob_in = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr() as *mut u8,
    };
    let mut blob_out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `blob_in` points at `input` for the whole call, and Windows allocates `blob_out`,
    // which is copied and then released exactly once.
    unsafe {
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        if encrypt {
            CryptProtectData(&blob_in, None, None, None, None, flags, &mut blob_out)
        } else {
            CryptUnprotectData(&blob_in, None, None, None, None, flags, &mut blob_out)
        }
        .map_err(|e| msg!("Falha na criptografia do Windows: {}", "Windows encryption failed: {}", e))?;
        let bytes = std::slice::from_raw_parts(blob_out.pbData, blob_out.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(blob_out.pbData as *mut _));
        Ok(bytes)
    }
}

fn load_saved_opencode_key(data_dir: &Path) -> Option<String> {
    let encrypted = fs::read(data_dir.join(OPENCODE_KEY_FILENAME)).ok()?;
    let key = String::from_utf8(dpapi(&encrypted, false).ok()?).ok()?;
    Some(key.trim().to_string()).filter(|k| !k.is_empty())
}

/// Moves a plain-text key from older versions into the encrypted file. The old file is only
/// removed once the encrypted copy reads back correctly.
pub fn migrate_opencode_api_key(data_dir: &Path) {
    let legacy_path = data_dir.join(LEGACY_OPENCODE_KEY_FILENAME);
    let Ok(raw) = fs::read_to_string(&legacy_path) else {
        return;
    };
    let key = raw.trim();
    if load_saved_opencode_key(data_dir).is_some()
        || key.is_empty()
        || (save_opencode_api_key(data_dir, key).is_ok()
            && load_saved_opencode_key(data_dir).as_deref() == Some(key))
    {
        let _ = fs::remove_file(&legacy_path);
    }
}

pub fn load_opencode_api_key(data_dir: &Path) -> Option<String> {
    load_saved_opencode_key(data_dir)
        .or_else(|| fs::read_to_string(data_dir.join(LEGACY_OPENCODE_KEY_FILENAME)).ok())
        .or_else(|| env::var("OPENCODE_API_KEY").ok())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

pub fn save_opencode_api_key(data_dir: &Path, key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(msg!("Informe uma API key válida do OpenCode Go.", "Enter a valid OpenCode Go API key."));
    }
    let encrypted = dpapi(trimmed.as_bytes(), true)?;
    atomic_write_bytes(&data_dir.join(OPENCODE_KEY_FILENAME), &encrypted)
}

pub fn clear_opencode_api_key(data_dir: &Path) -> Result<(), String> {
    for name in [OPENCODE_KEY_FILENAME, LEGACY_OPENCODE_KEY_FILENAME] {
        let path = data_dir.join(name);
        if path.is_file() {
            fs::remove_file(&path)
                .map_err(|e| msg!("Falha ao remover chave do OpenCode: {}", "Could not remove the OpenCode key: {}", e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn opencode_key_is_encrypted_on_disk() {
        let tmp = tempdir().unwrap();
        save_opencode_api_key(tmp.path(), "  sk-test-123 ").unwrap();
        let raw = fs::read(tmp.path().join(OPENCODE_KEY_FILENAME)).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"sk-test"));
        assert_eq!(load_opencode_api_key(tmp.path()).as_deref(), Some("sk-test-123"));

        clear_opencode_api_key(tmp.path()).unwrap();
        assert!(load_saved_opencode_key(tmp.path()).is_none());
        assert!(save_opencode_api_key(tmp.path(), "  ").is_err());
    }

    #[test]
    fn plain_text_opencode_key_is_migrated() {
        let tmp = tempdir().unwrap();
        let legacy = tmp.path().join(LEGACY_OPENCODE_KEY_FILENAME);
        fs::write(&legacy, "sk-old\n").unwrap();
        migrate_opencode_api_key(tmp.path());
        assert!(!legacy.exists());
        assert_eq!(load_saved_opencode_key(tmp.path()).as_deref(), Some("sk-old"));

        // Nothing to migrate: the saved key stays
        migrate_opencode_api_key(tmp.path());
        assert_eq!(load_saved_opencode_key(tmp.path()).as_deref(), Some("sk-old"));
    }

    #[test]
    fn settings_survive_a_round_trip_and_bad_files() {
        let tmp = tempdir().unwrap();
        assert_eq!(load_settings(tmp.path()).offset_x, 0);

        let settings = AppSettings { offset_x: 42, claude_usage_fallback: true, ..Default::default() };
        save_settings(tmp.path(), &settings).unwrap();
        let loaded = load_settings(tmp.path());
        assert_eq!(loaded.offset_x, 42);
        assert!(loaded.claude_usage_fallback);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1, "temp file left behind");

        fs::write(tmp.path().join("settings.json"), "{broken").unwrap();
        assert_eq!(load_settings(tmp.path()).offset_x, 0);
    }

    #[test]
    fn reads_the_fallback_setting_saved_by_older_versions() {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join("settings.json"), r#"{"claude_conpty_fallback": true}"#).unwrap();
        assert!(load_settings(tmp.path()).claude_usage_fallback);
    }
}
