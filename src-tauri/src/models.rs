use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Claude,
    Codex,
    Antigravity,
    Opencode,
}

impl ProviderId {
    pub fn tag(self) -> &'static str {
        match self {
            ProviderId::Claude => "CLD",
            ProviderId::Codex => "CDX",
            ProviderId::Antigravity => "AGY",
            ProviderId::Opencode => "OPC",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderId::Claude => "Claude Code",
            ProviderId::Codex => "ChatGPT / Codex",
            ProviderId::Antigravity => "Antigravity",
            ProviderId::Opencode => "OpenCode Go",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageWindow {
    pub id: String,
    pub label: String,
    pub remaining_percent: f64,
    pub resets_at_unix: Option<i64>,
    pub window_minutes: Option<u32>,
    pub auto_reset_applied: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderGroup {
    pub name: String,
    pub short_name: String,
    pub description: Option<String>,
    pub windows: Vec<UsageWindow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStatus {
    Ok,
    AwaitingData,
    NotConfigured,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderSnapshot {
    pub id: ProviderId,
    pub tag: String,
    pub display_name: String,
    pub enabled: bool,
    pub status: ProviderStatus,
    pub status_message: Option<String>,
    pub critical_remaining: Option<f64>,
    pub critical_window_label: Option<String>,
    pub windows: Vec<UsageWindow>,
    pub groups: Vec<ProviderGroup>,
    pub plan_type: Option<String>,
    pub source: Option<String>,
    pub updated_at_unix: Option<i64>,
    pub is_stale: bool,
}

impl ProviderSnapshot {
    pub fn empty(id: ProviderId, enabled: bool, status: ProviderStatus, message: Option<String>) -> Self {
        Self {
            id,
            tag: id.tag().to_string(),
            display_name: id.display_name().to_string(),
            enabled,
            status,
            status_message: message,
            critical_remaining: None,
            critical_window_label: None,
            windows: Vec::new(),
            groups: Vec::new(),
            plan_type: None,
            source: None,
            updated_at_unix: None,
            is_stale: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClaudeIntegrationStatus {
    pub installed: bool,
    pub hook_path: String,
    pub settings_exists: bool,
    pub chained_previous: bool,
    pub last_backup_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskbarPosition {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MonitorMode {
    #[default]
    Primary,
    Secondary,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BarWindowMode {
    #[default]
    Auto,
    FiveHour,
    SevenDay,
}

/// Which side of a limit the percentages show. Display only: limits are always stored as remaining.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PercentMode {
    #[default]
    Remaining,
    Used,
}

impl PercentMode {
    pub fn shown(self, remaining: f64) -> f64 {
        match self {
            Self::Remaining => remaining,
            Self::Used => 100.0 - remaining,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SystemTheme {
    pub app: ThemeKind,
    pub taskbar: ThemeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LanguagePreference {
    #[default]
    Auto,
    En,
    PtBr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedLocale {
    #[default]
    En,
    PtBr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderToggles {
    pub claude: bool,
    pub codex: bool,
    pub antigravity: bool,
    #[serde(default)]
    pub opencode: bool,
}

impl Default for ProviderToggles {
    fn default() -> Self {
        Self {
            claude: true,
            codex: true,
            antigravity: true,
            opencode: false,
        }
    }
}

impl ProviderToggles {
    pub fn enabled_count(&self) -> usize {
        [self.claude, self.codex, self.antigravity, self.opencode]
            .into_iter()
            .filter(|&v| v)
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub providers: ProviderToggles,
    pub taskbar_position: TaskbarPosition,
    pub bar_window_mode: BarWindowMode,
    pub percent_mode: PercentMode,
    pub offset_x: i32,
    pub always_visible: bool,
    pub monitor_mode: MonitorMode,
    pub autostart_enabled: bool,
    pub autostart_initialized: bool,
    pub notifications_enabled: bool,
    pub notify_on_reset: bool,
    pub notification_threshold: f64,
    pub language: LanguagePreference,
    #[serde(alias = "claude_conpty_fallback")] // name used up to 0.1.4
    pub claude_usage_fallback: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            providers: ProviderToggles::default(),
            taskbar_position: TaskbarPosition::Left,
            bar_window_mode: BarWindowMode::Auto,
            percent_mode: PercentMode::Remaining,
            offset_x: 0,
            always_visible: false,
            monitor_mode: MonitorMode::Primary,
            autostart_enabled: true,
            autostart_initialized: false,
            notifications_enabled: true,
            notify_on_reset: true,
            notification_threshold: 15.0,
            language: LanguagePreference::Auto,
            claude_usage_fallback: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SettingsPatch {
    pub providers: Option<ProviderToggles>,
    pub taskbar_position: Option<TaskbarPosition>,
    pub bar_window_mode: Option<BarWindowMode>,
    pub percent_mode: Option<PercentMode>,
    pub offset_x: Option<i32>,
    pub always_visible: Option<bool>,
    pub monitor_mode: Option<MonitorMode>,
    pub autostart_enabled: Option<bool>,
    pub notifications_enabled: Option<bool>,
    pub notify_on_reset: Option<bool>,
    pub language: Option<LanguagePreference>,
    pub claude_usage_fallback: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub is_primary: bool,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub checked_at_unix: Option<i64>,
    pub checking: bool,
    pub error: Option<String>,
}

impl UpdateInfo {
    pub fn initial(current_version: impl Into<String>) -> Self {
        Self {
            current_version: current_version.into(),
            latest_version: None,
            update_available: false,
            release_url: None,
            checked_at_unix: None,
            checking: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub providers: Vec<ProviderSnapshot>,
    pub settings: AppSettings,
    pub claude_integration: ClaudeIntegrationStatus,
    pub opencode_configured: bool,
    pub monitors: Vec<MonitorInfo>,
    pub theme: SystemTheme,
    pub locale: ResolvedLocale,
    pub is_floating: bool,
    pub refreshing: bool,
    pub update: UpdateInfo,
}
