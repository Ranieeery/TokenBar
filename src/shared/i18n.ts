import type { BarWindowMode, PercentMode, ResolvedLocale } from "./types";

export interface UiStrings {
  htmlLang: string;
  openTokenbar: string;
  openPanel: string;
  staleTooltip: string;
  updatedPrefix: string;
  loading: string;
  awaitingFirstRead: string;
  noActiveProviders: string;
  openSettings: string;
  settings: string;
  back: string;
  refreshNow: string;
  alwaysVisible: string;
  alwaysVisibleSub: string;
  alwaysVisibleTip: string;
  barModeTips: Record<PercentMode, Record<BarWindowMode, string>>;
  percentShown: string;
  percentShownSub: string;
  percentOptions: Record<PercentMode, string>;
  percentWord: Record<PercentMode, string>;
  activeProviders: string;
  hideAndPause: string;
  enableProvider: string;
  taskbarSection: string;
  position: string;
  left: string;
  right: string;
  barWindow: string;
  horizontalOffset: string;
  offsetSub: string;
  resetOffset: string;
  decOffset: string;
  incOffset: string;
  offsetAria: string;
  monitor: string;
  monitorsDetected: (n: number) => string;
  monitorPrimary: string;
  monitorSecondary: string;
  monitorAll: string;
  systemSection: string;
  language: string;
  languageAuto: string;
  startWithWindows: string;
  lowAlert: (threshold: number, mode: PercentMode) => string;
  resetAlert: string;
  resetAlertSub: string;
  claudeIntegration: string;
  claudeConnected: string;
  claudeConnectedChained: string;
  claudeNotConfigured: string;
  claudeSetupNote: string;
  claudeSetupBtn: string;
  claudeUsageLabel: string;
  claudeUsageSub: string;
  reconfigure: string;
  restoreOriginal: string;
  claudeInstalledToast: string;
  claudeRestoredToast: string;
  opencodeSection: string;
  opencodeSavedNote: string;
  opencodeEmptyNote: string;
  opencodeCardNote: string;
  opencodeCardBtn: string;
  opencodePlaceholderNew: string;
  opencodePlaceholderReplace: string;
  saveKey: string;
  remove: string;
  opencodeInvalidToast: string;
  opencodeSavedToast: string;
  opencodeRemovedToast: string;
  saveError: (err: string) => string;
  refreshError: (err: string) => string;
  lastReadTooltip: (time: string, age: string) => string;
  resetPrefix: (countdown: string) => string;
  updateAvailable: (ver: string) => string;
  downloadUpdate: string;
  aboutSection: string;
  checkUpdates: string;
  checkingUpdates: string;
  upToDate: string;
  updateAvailableShort: (ver: string) => string;
  updateCheckError: (err: string) => string;
}

const EN: UiStrings = {
  htmlLang: "en",
  openTokenbar: "Open TokenBar",
  openPanel: "Open TokenBar panel",
  staleTooltip: "stale (>30m)",
  updatedPrefix: "Updated",
  loading: "Loading data…",
  awaitingFirstRead: "Waiting for first reading…",
  noActiveProviders: "No active providers right now.",
  openSettings: "Open Settings",
  settings: "Settings",
  back: "Back",
  refreshNow: "Refresh now",
  alwaysVisible: "Always visible",
  alwaysVisibleSub: "Ignore Auto-Hide (hides in fullscreen)",
  alwaysVisibleTip: "Always visible (ignore Auto-Hide)",
  barModeTips: {
    remaining: {
      auto: "Shows the lowest limit",
      five_hour: "Shows the 5h limit, or 0% while 7d is used up",
      seven_day: "Shows the 7d limit",
    },
    used: {
      auto: "Shows the most used limit",
      five_hour: "Shows the 5h limit, or 100% while 7d is used up",
      seven_day: "Shows the 7d limit",
    },
  },
  percentShown: "Percentage shown",
  percentShownSub: "In the bar, panel and alerts",
  percentOptions: { remaining: "Left", used: "Used" },
  percentWord: { remaining: "left", used: "used" },
  activeProviders: "Active providers",
  hideAndPause: "Hide and pause",
  enableProvider: "Enable provider",
  taskbarSection: "Taskbar",
  position: "Position",
  left: "Left",
  right: "Right",
  barWindow: "Bar window",
  horizontalOffset: "Horizontal offset",
  offsetSub: "±4 px (Shift: 1 px · Ctrl: 16 px)",
  resetOffset: "Reset offset (0 px)",
  decOffset: "Decrease offset",
  incOffset: "Increase offset",
  offsetAria: "Horizontal offset in pixels",
  monitor: "Monitor",
  monitorsDetected: (n) => `${n} detected`,
  monitorPrimary: "Primary",
  monitorSecondary: "Secondary",
  monitorAll: "Both",
  systemSection: "System & alerts",
  language: "Language",
  languageAuto: "Auto (Windows)",
  startWithWindows: "Start with Windows",
  lowAlert: (th, mode) =>
    mode === "used" ? `Low quota alert (≥ ${100 - th}% used)` : `Low quota alert (≤ ${th}% left)`,
  resetAlert: "Notify when limit resets",
  resetAlertSub: "One-time toast after 5h or 7d resets",
  claudeIntegration: "Claude Code integration",
  claudeConnected: "Connected",
  claudeConnectedChained: "Connected (chained with previous statusLine)",
  claudeNotConfigured: "Not configured",
  claudeSetupNote:
    "Official <code>statusLine</code> integration. Creates an automatic backup of <code>settings.json</code> and preserves existing hooks.",
  claudeSetupBtn: "Set up Claude Code",
  claudeUsageLabel: "CLI /usage fallback (opt-in)",
  claudeUsageSub: "Runs claude -p \"/usage\" to track Claude Desktop too",
  reconfigure: "Reconfigure",
  restoreOriginal: "Restore original",
  claudeInstalledToast: "Claude Code configured! Backup saved in ~/.claude.",
  claudeRestoredToast: "Original Claude Code statusLine restored.",
  opencodeSection: "OpenCode Go (optional)",
  opencodeSavedNote: "Key stored on this PC, encrypted for your Windows user.",
  opencodeEmptyNote:
    "Paste your official OpenCode Go API key (Free plans have no fixed quota).",
  opencodeCardNote:
    "Add your OpenCode Go API key in Settings to track <code>5h</code>, <code>7d</code>, and <code>30d</code> quotas.",
  opencodeCardBtn: "Configure OpenCode Go",
  opencodePlaceholderNew: "sk-…",
  opencodePlaceholderReplace: "New key to replace…",
  saveKey: "Save key",
  remove: "Remove",
  opencodeInvalidToast: "Paste a valid OpenCode Go API key.",
  opencodeSavedToast: "OpenCode Go key saved and enabled.",
  opencodeRemovedToast: "OpenCode Go key removed.",
  saveError: (err) => `Failed to save setting: ${err}`,
  refreshError: (err) => `Failed to refresh: ${err}`,
  lastReadTooltip: (time, age) => `Last read at ${time} (${age})`,
  resetPrefix: (c) => `in ${c}`,
  updateAvailable: (ver) => `Update available: v${ver}`,
  downloadUpdate: "Download",
  aboutSection: "About & updates",
  checkUpdates: "Check for updates",
  checkingUpdates: "Checking…",
  upToDate: "Up to date",
  updateAvailableShort: (ver) => `v${ver} available`,
  updateCheckError: (err) => `Could not check: ${err}`,
};

const PT_BR: UiStrings = {
  htmlLang: "pt-BR",
  openTokenbar: "Abrir TokenBar",
  openPanel: "Abrir painel do TokenBar",
  staleTooltip: "sem leitura há >30 min",
  updatedPrefix: "Atualizado",
  loading: "Carregando dados…",
  awaitingFirstRead: "Aguardando primeira leitura…",
  noActiveProviders: "Nenhum provedor ativo no momento.",
  openSettings: "Abrir Ajustes",
  settings: "Ajustes",
  back: "Voltar",
  refreshNow: "Atualizar agora",
  alwaysVisible: "Sempre visível",
  alwaysVisibleSub: "Ignora Auto-Hide (oculta em tela cheia)",
  alwaysVisibleTip: "Sempre visível (ignorar Auto-Hide)",
  barModeTips: {
    remaining: {
      auto: "Mostra o limite mais baixo",
      five_hour: "Mostra o limite de 5h, ou 0% se o de 7d zerar",
      seven_day: "Mostra o limite de 7d",
    },
    used: {
      auto: "Mostra o limite mais usado",
      five_hour: "Mostra o limite de 5h, ou 100% se o de 7d esgotar",
      seven_day: "Mostra o limite de 7d",
    },
  },
  percentShown: "Porcentagem exibida",
  percentShownSub: "Na barra, no painel e nos avisos",
  percentOptions: { remaining: "Restante", used: "Usado" },
  percentWord: { remaining: "restante", used: "usado" },
  activeProviders: "Provedores ativos",
  hideAndPause: "Ocultar e pausar",
  enableProvider: "Ativar provedor",
  taskbarSection: "Barra de tarefas",
  position: "Posição",
  left: "Esquerda",
  right: "Direita",
  barWindow: "Janela na barra",
  horizontalOffset: "Offset horizontal",
  offsetSub: "±4 px (Shift: 1 px · Ctrl: 16 px)",
  resetOffset: "Zerar offset (0 px)",
  decOffset: "Diminuir offset",
  incOffset: "Aumentar offset",
  offsetAria: "Offset horizontal em pixels",
  monitor: "Monitor",
  monitorsDetected: (n) => `${n} detectado(s)`,
  monitorPrimary: "Principal",
  monitorSecondary: "Secundário",
  monitorAll: "Ambos",
  systemSection: "Sistema e alertas",
  language: "Idioma",
  languageAuto: "Auto (Windows)",
  startWithWindows: "Iniciar com o Windows",
  lowAlert: (th, mode) =>
    mode === "used"
      ? `Alerta de limite baixo (≥ ${100 - th}% usado)`
      : `Alerta de limite baixo (≤ ${th}% restante)`,
  resetAlert: "Avisar quando o limite voltar",
  resetAlertSub: "Toast único após resetar 5h ou 7d",
  claudeIntegration: "Integração Claude Code",
  claudeConnected: "Conectado",
  claudeConnectedChained: "Conectado (encadeado com statusLine anterior)",
  claudeNotConfigured: "Não configurado",
  claudeSetupNote:
    "Integração oficial via <code>statusLine</code>. Faz backup automático do <code>settings.json</code> e preserva seus hooks existentes.",
  claudeSetupBtn: "Configurar Claude Code",
  claudeUsageLabel: "Fallback via CLI /usage (opcional)",
  claudeUsageSub: "Executa claude -p \"/usage\" para acompanhar também o Claude Desktop",
  reconfigure: "Reconfigurar",
  restoreOriginal: "Restaurar original",
  claudeInstalledToast: "Claude Code configurado! Backup salvo em ~/.claude.",
  claudeRestoredToast: "statusLine original do Claude Code restaurado.",
  opencodeSection: "OpenCode Go (opcional)",
  opencodeSavedNote: "Chave salva neste PC, criptografada para o seu usuário do Windows.",
  opencodeEmptyNote:
    "Cole sua API key oficial do OpenCode Go (planos Free não possuem cota fixa).",
  opencodeCardNote:
    "Cole sua API key oficial do OpenCode Go em Ajustes para acompanhar cotas <code>5h</code>, <code>7d</code> e <code>30d</code>.",
  opencodeCardBtn: "Configurar OpenCode Go",
  opencodePlaceholderNew: "sk-…",
  opencodePlaceholderReplace: "Nova chave para substituir…",
  saveKey: "Salvar chave",
  remove: "Remover",
  opencodeInvalidToast: "Cole uma API key válida do OpenCode Go.",
  opencodeSavedToast: "Chave do OpenCode Go salva e ativada.",
  opencodeRemovedToast: "Chave do OpenCode Go removida.",
  saveError: (err) => `Erro ao salvar ajuste: ${err}`,
  refreshError: (err) => `Erro ao atualizar: ${err}`,
  lastReadTooltip: (time, age) => `Última leitura às ${time} (${age})`,
  resetPrefix: (c) => `em ${c}`,
  updateAvailable: (ver) => `Atualização disponível: v${ver}`,
  downloadUpdate: "Baixar",
  aboutSection: "Sobre e atualizações",
  checkUpdates: "Verificar atualizações",
  checkingUpdates: "Verificando…",
  upToDate: "Atualizado",
  updateAvailableShort: (ver) => `v${ver} disponível`,
  updateCheckError: (err) => `Não foi possível verificar: ${err}`,
};

export function ui(locale: ResolvedLocale): UiStrings {
  return locale === "pt_br" ? PT_BR : EN;
}
