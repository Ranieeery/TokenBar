export type ProviderId = "claude" | "codex" | "antigravity" | "opencode";
export type ProviderStatus = "ok" | "awaiting_data" | "not_configured" | "error";
export type TaskbarPosition = "left" | "right";
export type MonitorMode = "primary" | "secondary" | "all";
export type BarWindowMode = "auto" | "five_hour" | "seven_day";
export type PercentMode = "remaining" | "used";
export type ThemeKind = "dark" | "light";
export type LanguagePreference = "auto" | "en" | "pt_br";
export type ResolvedLocale = "en" | "pt_br";

export interface SystemTheme {
  app: ThemeKind;
  taskbar: ThemeKind;
}

export interface UsageWindow {
  id: string;
  label: string;
  remaining_percent: number;
  resets_at_unix: number | null;
  window_minutes: number | null;
  auto_reset_applied: boolean;
}

export interface ProviderGroup {
  name: string;
  short_name: string;
  description: string | null;
  windows: UsageWindow[];
}

export interface ProviderSnapshot {
  id: ProviderId;
  tag: string;
  display_name: string;
  enabled: boolean;
  status: ProviderStatus;
  status_message: string | null;
  critical_remaining: number | null;
  critical_window_label: string | null;
  windows: UsageWindow[];
  groups: ProviderGroup[];
  plan_type: string | null;
  source: string | null;
  updated_at_unix: number | null;
  is_stale: boolean;
}

export interface ClaudeIntegrationStatus {
  installed: boolean;
  hook_path: string;
  settings_exists: boolean;
  chained_previous: boolean;
  last_backup_path: string | null;
}

export interface ProviderToggles {
  claude: boolean;
  codex: boolean;
  antigravity: boolean;
  opencode: boolean;
}

export interface AppSettings {
  providers: ProviderToggles;
  taskbar_position: TaskbarPosition;
  bar_window_mode: BarWindowMode;
  percent_mode: PercentMode;
  offset_x: number;
  always_visible: boolean;
  monitor_mode: MonitorMode;
  autostart_enabled: boolean;
  autostart_initialized: boolean;
  notifications_enabled: boolean;
  notify_on_reset: boolean;
  notification_threshold: number;
  language: LanguagePreference;
  claude_usage_fallback: boolean;
}

export interface SettingsPatch {
  providers?: ProviderToggles;
  taskbar_position?: TaskbarPosition;
  bar_window_mode?: BarWindowMode;
  percent_mode?: PercentMode;
  offset_x?: number;
  always_visible?: boolean;
  monitor_mode?: MonitorMode;
  autostart_enabled?: boolean;
  notifications_enabled?: boolean;
  notify_on_reset?: boolean;
  language?: LanguagePreference;
  claude_usage_fallback?: boolean;
}

export interface MonitorInfo {
  index: number;
  name: string;
  is_primary: boolean;
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface UpdateInfo {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  release_url: string | null;
  checked_at_unix: number | null;
  checking: boolean;
  error: string | null;
}

export interface AppSnapshot {
  providers: ProviderSnapshot[];
  settings: AppSettings;
  claude_integration: ClaudeIntegrationStatus;
  opencode_configured: boolean;
  monitors: MonitorInfo[];
  theme: SystemTheme;
  locale: ResolvedLocale;
  is_floating: boolean;
  refreshing: boolean;
  update: UpdateInfo;
}
