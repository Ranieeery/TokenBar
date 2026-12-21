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
        fs::create_dir_all(parent).map_err(|e| format!("Falha ao criar pasta {:?}: {}", parent, e))?;
    }

    let tmp_name = format!(
        "{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);

    fs::write(&tmp_path, bytes).map_err(|e| format!("Falha ao gravar arquivo temporário: {}", e))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        // Fallback if target is transiently locked on Windows
        let write_res = fs::write(path, bytes);
        let _ = fs::remove_file(&tmp_path);
        write_res.map_err(|e| format!("Falha ao mover {:?}: {} / {}", path, err, e))?;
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
        .map_err(|e| format!("Falha ao serializar configurações: {}", e))?;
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
        .map_err(|e| format!("Falha ao serializar estado de alertas: {}", e))?;
    atomic_write_bytes(&path, &json)
}

pub fn load_opencode_api_key(data_dir: &Path) -> Option<String> {
    let path = data_dir.join("opencode_key.txt");
    if let Ok(raw) = fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Ok(env_key) = env::var("OPENCODE_API_KEY") {
        let trimmed = env_key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

pub fn save_opencode_api_key(data_dir: &Path, key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("Informe uma API key válida do OpenCode Go.".to_string());
    }
    atomic_write_bytes(&data_dir.join("opencode_key.txt"), trimmed.as_bytes())
}

pub fn clear_opencode_api_key(data_dir: &Path) -> Result<(), String> {
    let path = data_dir.join("opencode_key.txt");
    if path.is_file() {
        fs::remove_file(&path)
            .map_err(|e| format!("Falha ao remover chave do OpenCode: {}", e))?;
    }
    Ok(())
}
