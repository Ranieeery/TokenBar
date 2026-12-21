import "../shared/tokens.css";
import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  escapeHtml,
  formatCountdown,
  formatPercent,
  formatRelativeAge,
  formatShortClock,
  getLevel,
} from "../shared/format";
import type {
  AppSnapshot,
  BarWindowMode,
  MonitorMode,
  ProviderSnapshot,
  SettingsPatch,
  SystemTheme,
  TaskbarPosition,
  UsageWindow,
} from "../shared/types";

const root = document.getElementById("panel-root")!;

const ICON_REFRESH = `<svg class="icon-svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M13 8a5 5 0 1 1-1.46-3.54"/><path d="M13 2.5v2.75h-2.75"/></svg>`;
const ICON_BACK = `<svg class="icon-svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.5 3.5 5 8l4.5 4.5"/></svg>`;
const ICON_PIN = `<svg class="icon-svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M9.8 2.6 13.4 6.2 11.9 7.7 9.9 7.1 7.1 9.9 7.7 11.9 6.2 13.4 4.1 11.3 2 14l2.7-2.1L2.6 9.8 4.1 8.3 6.1 8.9 8.9 6.1 8.3 4.1z"/></svg>`;
const ICON_SETTINGS = `<svg class="icon-svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="8" r="2.1"/><path d="M6.7 2.2h2.6l.4 1.5c.4.15.77.36 1.1.63l1.5-.42 1.3 2.25-1.1 1.09c.05.24.08.49.08.75s-.03.51-.08.75l1.1 1.09-1.3 2.25-1.5-.42c-.33.27-.7.48-1.1.63l-.4 1.5H6.7l-.4-1.5a4.8 4.8 0 0 1-1.1-.63l-1.5.42-1.3-2.25 1.1-1.09A4.6 4.6 0 0 1 3.42 8c0-.26.03-.51.08-.75L2.4 6.16l1.3-2.25 1.5.42c.33-.27.7-.48 1.1-.63l.4-1.5Z"/></svg>`;

let snapshot: AppSnapshot | null = null;
let activeView: "usage" | "settings" = "usage";
let lastRenderedView: "usage" | "settings" = "usage";
let panelOrigin = "bottom-right";
let isOpen = true;
let banner: { text: string; kind: "ok" | "err" } | null = null;
let bannerTimer: number | null = null;

function showBanner(text: string, kind: "ok" | "err"): void {
  banner = { text, kind };
  if (bannerTimer !== null) {
    window.clearTimeout(bannerTimer);
  }
  bannerTimer = window.setTimeout(() => {
    banner = null;
    render();
  }, 4000);
  render();
}

function getLatestUpdateUnix(snap: AppSnapshot): number | null {
  let latest: number | null = null;
  for (const p of snap.providers) {
    if (p.enabled && p.updated_at_unix && (latest === null || p.updated_at_unix > latest)) {
      latest = p.updated_at_unix;
    }
  }
  return latest;
}

function renderWindowRow(w: UsageWindow, nowUnix: number): string {
  const level = getLevel(w.remaining_percent);
  const pct = Math.max(0, Math.min(100, w.remaining_percent));
  const fillW = pct > 0 ? Math.max(pct, 2.5) : 0;
  const rawReset = formatCountdown(w.resets_at_unix, nowUnix, w.auto_reset_applied);
  const resetText =
    w.auto_reset_applied || !w.resets_at_unix || rawReset === "Resetando…"
      ? rawReset
      : `em ${rawReset}`;

  return `
    <div class="window-row level-${level}">
      <div class="window-line">
        <span class="window-left">
          <span class="window-label">${escapeHtml(w.label)}</span>
          <span class="window-reset tabular">${escapeHtml(resetText)}</span>
        </span>
        <span class="window-pct tabular">${formatPercent(w.remaining_percent)}</span>
      </div>
      <div class="meter-track">
        <div class="meter-fill" style="width:${fillW.toFixed(1)}%"></div>
      </div>
    </div>
  `;
}

function formatProviderMeta(p: ProviderSnapshot, nowUnix: number): { html: string; stale: boolean } {
  const plan = p.plan_type
    ? p.plan_type.charAt(0).toUpperCase() + p.plan_type.slice(1)
    : "";
  const ageTip = p.updated_at_unix
    ? `Última leitura às ${formatShortClock(p.updated_at_unix)} (${formatRelativeAge(p.updated_at_unix, nowUnix)})`
    : "";
  const title = [plan, ageTip].filter(Boolean).join(" · ");

  if (p.status === "ok" && p.is_stale) {
    return {
      html: `<span class="stale-indicator"></span><span title="${escapeHtml(title)}">${escapeHtml(formatRelativeAge(p.updated_at_unix, nowUnix))}</span>`,
      stale: true,
    };
  }
  if (!plan) {
    return { html: "", stale: false };
  }
  return {
    html: `<span title="${escapeHtml(title)}">${escapeHtml(plan)}</span>`,
    stale: false,
  };
}

function renderProviderSection(p: ProviderSnapshot, snap: AppSnapshot, nowUnix: number): string {
  const needsClaudeSetup =
    p.id === "claude" && !snap.claude_integration.installed && p.status !== "ok";
  const needsOpencodeSetup =
    p.id === "opencode" && !snap.opencode_configured && p.status !== "ok";
  const meta =
    !needsClaudeSetup && !needsOpencodeSetup
      ? formatProviderMeta(p, nowUnix)
      : { html: "", stale: false };

  let contentHtml = "";
  if (needsClaudeSetup) {
    contentHtml = `
      <div class="inline-note">
        Integração oficial via <code>statusLine</code>. Faz backup automático do
        <code>settings.json</code> e preserva seus hooks existentes.
      </div>
      <button class="btn-accent" data-action="install-claude">
        Configurar Claude Code
      </button>
    `;
  } else if (needsOpencodeSetup) {
    contentHtml = `
      <div class="inline-note">
        Cole sua API key oficial do OpenCode Go em Ajustes para acompanhar cotas <code>5h</code>, <code>7d</code> e <code>30d</code>.
      </div>
      <button class="btn-standard" data-action="open-settings">
        Configurar OpenCode Go
      </button>
    `;
  } else if (p.status === "ok") {
    if (p.groups.length > 0) {
      contentHtml = `
        <div class="subgroup-list">
          ${p.groups
            .map(
              (g) => `
              <div class="subgroup">
                <div class="subgroup-label">${escapeHtml(g.short_name)}</div>
                <div class="window-list">
                  ${g.windows.map((w) => renderWindowRow(w, nowUnix)).join("")}
                </div>
              </div>
            `,
            )
            .join("")}
        </div>
      `;
    } else {
      contentHtml = `<div class="window-list">${p.windows.map((w) => renderWindowRow(w, nowUnix)).join("")}</div>`;
    }
  } else {
    const cls = p.status === "error" ? "inline-note error" : "inline-note";
    contentHtml = `<div class="${cls}">${escapeHtml(p.status_message ?? "Aguardando primeira leitura…")}</div>`;
  }

  return `
    <section class="provider-section">
      <div class="section-head">
        <span class="provider-name">${escapeHtml(p.display_name)}</span>
        ${meta.html ? `<span class="provider-meta${meta.stale ? " stale" : ""}">${meta.html}</span>` : ""}
      </div>
      ${contentHtml}
    </section>
  `;
}

function renderUsageView(snap: AppSnapshot): string {
  const nowUnix = Math.floor(Date.now() / 1000);
  const enabled = snap.providers.filter((p) => p.enabled);

  if (enabled.length === 0) {
    return `
      <div class="empty-state">
        <p>Nenhum provedor ativo no momento.</p>
        <button class="btn-standard" data-action="open-settings">Abrir Ajustes</button>
      </div>
    `;
  }

  return enabled.map((p) => renderProviderSection(p, snap, nowUnix)).join("");
}

function renderSettingsView(snap: AppSnapshot): string {
  const s = snap.settings;
  const ci = snap.claude_integration;
  const hasSecondary = snap.monitors.length > 1;

  const claudeStatus = ci.installed
    ? ci.chained_previous
      ? "Conectado (encadeado com statusLine anterior)"
      : "Conectado"
    : "Não configurado";

  return `
    <section class="settings-group">
      <div class="settings-heading">Provedores ativos</div>
      ${snap.providers
        .map(
          (p) => `
          <div class="setting-row">
            <div class="setting-label">
              <strong>${escapeHtml(p.display_name)}</strong>
            </div>
            <label class="win-switch" title="${p.enabled ? "Ocultar e pausar" : "Ativar provedor"}">
              <input type="checkbox" data-toggle-provider="${p.id}" ${p.enabled ? "checked" : ""} />
              <span class="win-switch-track"></span>
            </label>
          </div>
        `,
        )
        .join("")}
    </section>

    <section class="settings-group">
      <div class="settings-heading">Barra de tarefas</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Posição</strong>
        </div>
        <div class="seg-control">
          <button class="seg-opt${s.taskbar_position === "left" ? " active" : ""}" data-position="left">Esquerda</button>
          <button class="seg-opt${s.taskbar_position === "right" ? " active" : ""}" data-position="right">Direita</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Janela na barra</strong>
          <small>Se 7d zerar, exibe 0% até o reset</small>
        </div>
        <div class="seg-control">
          <button class="seg-opt${s.bar_window_mode === "auto" ? " active" : ""}" data-bar-mode="auto">Auto</button>
          <button class="seg-opt${s.bar_window_mode === "five_hour" ? " active" : ""}" data-bar-mode="five_hour">5h</button>
          <button class="seg-opt${s.bar_window_mode === "seven_day" ? " active" : ""}" data-bar-mode="seven_day">7d</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Offset horizontal</strong>
          <small>±4 px (Shift: 1 px · Ctrl: 16 px)</small>
        </div>
        <div class="stepper-row">
          <button
            class="icon-action stepper-reset${s.offset_x === 0 ? " is-hidden" : ""}"
            id="offset-reset"
            title="Zerar offset (0 px)"
            aria-label="Zerar offset"
          >
            ${ICON_REFRESH}
          </button>
          <div class="stepper">
            <button class="stepper-btn" id="offset-dec" title="Diminuir offset" aria-label="Diminuir offset">−</button>
            <span class="stepper-value">
              <input
                type="number"
                class="stepper-input tabular"
                id="offset-input"
                min="-800"
                max="800"
                value="${s.offset_x}"
                aria-label="Offset horizontal em pixels"
              />
              <span class="stepper-unit">px</span>
            </span>
            <button class="stepper-btn" id="offset-inc" title="Aumentar offset" aria-label="Aumentar offset">+</button>
          </div>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Monitor</strong>
          <small>${snap.monitors.length} detectado(s)</small>
        </div>
        <select class="select-input" id="monitor-select">
          <option value="primary"${s.monitor_mode === "primary" ? " selected" : ""}>Principal</option>
          <option value="secondary"${s.monitor_mode === "secondary" ? " selected" : ""}${!hasSecondary ? " disabled" : ""}>Secundário</option>
          <option value="all"${s.monitor_mode === "all" ? " selected" : ""}${!hasSecondary ? " disabled" : ""}>Ambos</option>
        </select>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Sempre visível</strong>
          <small>Ignora Auto-Hide (oculta em tela cheia)</small>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="always-visible-toggle" ${s.always_visible ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">Sistema e alertas</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Iniciar com o Windows</strong>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="autostart-toggle" ${s.autostart_enabled ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Alerta de limite baixo (≤ ${Math.round(s.notification_threshold)}%)</strong>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="notifications-toggle" ${s.notifications_enabled ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Avisar quando o limite voltar</strong>
          <small>Toast único após resetar 5h ou 7d</small>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="notify-reset-toggle" ${s.notify_on_reset ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">Integração Claude Code</div>
      <div class="inline-note">${escapeHtml(claudeStatus)}</div>
      ${ci.last_backup_path ? `<div class="path-chip">${escapeHtml(ci.last_backup_path)}</div>` : ""}
      <div class="btn-row">
        ${
          ci.installed
            ? `<button class="btn-standard" data-action="install-claude">Reconfigurar</button>
               <button class="btn-standard" data-action="uninstall-claude">Restaurar original</button>`
            : `<button class="btn-accent" data-action="install-claude">Configurar Claude Code</button>`
        }
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">OpenCode Go (opcional)</div>
      <div class="inline-note">
        ${
          snap.opencode_configured
            ? "Chave salva localmente em %LOCALAPPDATA%\\TokenBar."
            : "Cole sua API key oficial do OpenCode Go (planos Free não possuem cota fixa)."
        }
      </div>
      <input
        type="password"
        class="text-input"
        id="opencode-key-input"
        placeholder="${snap.opencode_configured ? "Nova chave para substituir…" : "sk-…"}"
        autocomplete="off"
      />
      <div class="btn-row">
        <button class="btn-accent" id="opencode-save-btn">Salvar chave</button>
        ${
          snap.opencode_configured
            ? `<button class="btn-standard" id="opencode-clear-btn">Remover</button>`
            : ""
        }
      </div>
    </section>
  `;
}

function render(): void {
  const sameView = lastRenderedView === activeView;
  const prevScroll = sameView
    ? (root.querySelector<HTMLElement>(".panel-scroll")?.scrollTop ?? 0)
    : 0;
  const prevKeyDraft = sameView
    ? (root.querySelector<HTMLInputElement>("#opencode-key-input")?.value ?? "")
    : "";
  const activeElId = sameView
    ? ((document.activeElement as HTMLElement | null)?.id ?? null)
    : null;

  const nowUnix = Math.floor(Date.now() / 1000);
  const refreshing = snapshot?.refreshing ?? false;
  const barMode = snapshot?.settings.bar_window_mode ?? "auto";
  const alwaysVisible = snapshot?.settings.always_visible ?? false;

  const latestTs = snapshot ? getLatestUpdateUnix(snapshot) : null;
  const headerMeta = latestTs ? `Atualizado ${formatRelativeAge(latestTs, nowUnix)}` : "";

  const headerHtml =
    activeView === "settings"
      ? `
        <header class="panel-header">
          <div class="header-left">
            <button class="icon-action" id="back-btn" title="Voltar" aria-label="Voltar">
              ${ICON_BACK}
            </button>
            <span class="panel-title">Ajustes</span>
          </div>
        </header>
      `
      : `
        <header class="panel-header">
          <div class="header-left">
            <span class="panel-title">TokenBar</span>
            ${headerMeta ? `<span class="header-meta tabular">${escapeHtml(headerMeta)}</span>` : ""}
          </div>
          <button class="icon-action${refreshing ? " spinning" : ""}" id="refresh-btn" ${refreshing ? "disabled" : ""} title="Atualizar agora" aria-label="Atualizar agora">
            ${ICON_REFRESH}
          </button>
        </header>
      `;

  const bodyContent = snapshot
    ? activeView === "usage"
      ? renderUsageView(snapshot)
      : renderSettingsView(snapshot)
    : `<div class="empty-state"><p>Carregando dados…</p></div>`;

  const bannerHtml = banner
    ? `<div class="toast-banner${banner.kind === "ok" ? " ok" : ""}">${escapeHtml(banner.text)}</div>`
    : "";

  const footerHtml = `
    <footer class="panel-footer">
      <div class="seg-control" title="Janela exibida na barra (se 7d zerar, mostra 0% até o reset)">
        <button class="seg-opt${barMode === "auto" ? " active" : ""}" data-bar-mode="auto">Auto</button>
        <button class="seg-opt${barMode === "five_hour" ? " active" : ""}" data-bar-mode="five_hour">5h</button>
        <button class="seg-opt${barMode === "seven_day" ? " active" : ""}" data-bar-mode="seven_day">7d</button>
      </div>
      <div class="footer-tools">
        <button class="icon-action${alwaysVisible ? " is-active" : ""}" id="pin-btn" title="Sempre visível (ignorar Auto-Hide)" aria-label="Sempre visível" aria-pressed="${alwaysVisible}">
          ${ICON_PIN}
        </button>
        <button class="icon-action${activeView === "settings" ? " is-active" : ""}" id="settings-btn" title="Ajustes" aria-label="Ajustes" aria-pressed="${activeView === "settings"}">
          ${ICON_SETTINGS}
        </button>
      </div>
    </footer>
  `;

  root.innerHTML = `
    <div class="panel-shell${isOpen ? " is-open" : ""}" data-origin="${panelOrigin}">
      ${headerHtml}
      <main class="panel-scroll">
        ${bodyContent}
      </main>
      ${bannerHtml}
      ${footerHtml}
    </div>
  `;

  bindEvents();
  lastRenderedView = activeView;

  if (sameView) {
    const scrollEl = root.querySelector<HTMLElement>(".panel-scroll");
    if (scrollEl && prevScroll > 0) {
      scrollEl.scrollTop = prevScroll;
    }
    if (prevKeyDraft) {
      const keyInput = root.querySelector<HTMLInputElement>("#opencode-key-input");
      if (keyInput) keyInput.value = prevKeyDraft;
    }
    if (activeElId === "opencode-key-input" || activeElId === "offset-input") {
      const el = root.querySelector<HTMLInputElement>(`#${activeElId}`);
      el?.focus({ preventScroll: true });
    }
  }
}

async function applySettings(patch: SettingsPatch): Promise<void> {
  try {
    snapshot = await invoke<AppSnapshot>("update_settings", { patch });
    render();
  } catch (err) {
    showBanner(`Erro ao salvar ajuste: ${String(err)}`, "err");
  }
}

function bindEvents(): void {
  root.querySelector<HTMLButtonElement>("#back-btn")?.addEventListener("click", () => {
    activeView = "usage";
    render();
  });

  root.querySelector<HTMLButtonElement>("#settings-btn")?.addEventListener("click", () => {
    activeView = activeView === "settings" ? "usage" : "settings";
    render();
  });

  root.querySelector<HTMLButtonElement>('[data-action="open-settings"]')?.addEventListener("click", () => {
    activeView = "settings";
    render();
  });

  root.querySelector<HTMLButtonElement>("#pin-btn")?.addEventListener("click", () => {
    if (!snapshot) return;
    void applySettings({ always_visible: !snapshot.settings.always_visible });
  });

  root.querySelector<HTMLButtonElement>("#refresh-btn")?.addEventListener("click", async () => {
    try {
      snapshot = await invoke<AppSnapshot>("refresh_now");
      render();
    } catch (err) {
      showBanner(`Erro ao atualizar: ${String(err)}`, "err");
    }
  });

  root.querySelectorAll<HTMLInputElement>("[data-toggle-provider]").forEach((inp) => {
    inp.addEventListener("change", () => {
      if (!snapshot) return;
      const id = inp.dataset.toggleProvider as "claude" | "codex" | "antigravity" | "opencode";
      const providers = { ...snapshot.settings.providers, [id]: inp.checked };
      void applySettings({ providers });
    });
  });

  root.querySelectorAll<HTMLButtonElement>('[data-action="install-claude"]').forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        snapshot = await invoke<AppSnapshot>("install_claude_hook");
        showBanner("Claude Code configurado! Backup salvo em ~/.claude.", "ok");
      } catch (err) {
        showBanner(String(err), "err");
      }
    });
  });

  root.querySelectorAll<HTMLButtonElement>('[data-action="uninstall-claude"]').forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        snapshot = await invoke<AppSnapshot>("uninstall_claude_hook");
        showBanner("statusLine original do Claude Code restaurado.", "ok");
      } catch (err) {
        showBanner(String(err), "err");
      }
    });
  });

  root.querySelectorAll<HTMLButtonElement>("[data-position]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const pos = btn.dataset.position as TaskbarPosition;
      void applySettings({ taskbar_position: pos });
    });
  });

  root.querySelectorAll<HTMLButtonElement>("[data-bar-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.barMode as BarWindowMode;
      void applySettings({ bar_window_mode: mode });
    });
  });

  const clampOffset = (v: number): number =>
    Math.max(-800, Math.min(800, Math.round(Number.isFinite(v) ? v : 0)));

  const stepFromEvent = (ev: MouseEvent | KeyboardEvent): number =>
    ev.shiftKey ? 1 : ev.ctrlKey ? 16 : 4;

  const commitOffset = (next: number): void => {
    const clamped = clampOffset(next);
    if (!snapshot || clamped === snapshot.settings.offset_x) return;
    void applySettings({ offset_x: clamped });
  };

  const offsetInput = root.querySelector<HTMLInputElement>("#offset-input");
  root.querySelector<HTMLButtonElement>("#offset-dec")?.addEventListener("click", (ev) => {
    const cur = snapshot?.settings.offset_x ?? 0;
    commitOffset(cur - stepFromEvent(ev));
  });
  root.querySelector<HTMLButtonElement>("#offset-inc")?.addEventListener("click", (ev) => {
    const cur = snapshot?.settings.offset_x ?? 0;
    commitOffset(cur + stepFromEvent(ev));
  });
  root.querySelector<HTMLButtonElement>("#offset-reset")?.addEventListener("click", () => {
    commitOffset(0);
  });
  offsetInput?.addEventListener("change", () => {
    commitOffset(Number(offsetInput.value));
  });
  offsetInput?.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      commitOffset(Number(offsetInput.value));
      offsetInput.blur();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      commitOffset((snapshot?.settings.offset_x ?? 0) + stepFromEvent(ev));
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      commitOffset((snapshot?.settings.offset_x ?? 0) - stepFromEvent(ev));
    }
  });

  const monitorSelect = root.querySelector<HTMLSelectElement>("#monitor-select");
  monitorSelect?.addEventListener("change", () => {
    void applySettings({ monitor_mode: monitorSelect.value as MonitorMode });
  });

  const alwaysVisibleToggle = root.querySelector<HTMLInputElement>("#always-visible-toggle");
  alwaysVisibleToggle?.addEventListener("change", () => {
    void applySettings({ always_visible: alwaysVisibleToggle.checked });
  });

  const autostartToggle = root.querySelector<HTMLInputElement>("#autostart-toggle");
  autostartToggle?.addEventListener("change", () => {
    void applySettings({ autostart_enabled: autostartToggle.checked });
  });

  const notificationsToggle = root.querySelector<HTMLInputElement>("#notifications-toggle");
  notificationsToggle?.addEventListener("change", () => {
    void applySettings({ notifications_enabled: notificationsToggle.checked });
  });

  const notifyResetToggle = root.querySelector<HTMLInputElement>("#notify-reset-toggle");
  notifyResetToggle?.addEventListener("change", () => {
    void applySettings({ notify_on_reset: notifyResetToggle.checked });
  });

  const opencodeInput = root.querySelector<HTMLInputElement>("#opencode-key-input");
  root.querySelector<HTMLButtonElement>("#opencode-save-btn")?.addEventListener("click", async () => {
    const key = opencodeInput?.value.trim() ?? "";
    if (!key) {
      showBanner("Cole uma API key válida do OpenCode Go.", "err");
      return;
    }
    try {
      snapshot = await invoke<AppSnapshot>("set_opencode_api_key", { key });
      showBanner("Chave do OpenCode Go salva e ativada.", "ok");
    } catch (err) {
      showBanner(String(err), "err");
    }
  });
  root.querySelector<HTMLButtonElement>("#opencode-clear-btn")?.addEventListener("click", async () => {
    try {
      snapshot = await invoke<AppSnapshot>("clear_opencode_api_key");
      showBanner("Chave do OpenCode Go removida.", "ok");
    } catch (err) {
      showBanner(String(err), "err");
    }
  });
}

function applyTheme(theme: SystemTheme): void {
  document.documentElement.dataset.theme = theme.app;
}

async function boot(): Promise<void> {
  try {
    snapshot = await invoke<AppSnapshot>("get_snapshot");
    applyTheme(snapshot.theme);
  } catch (err) {
    console.error("Failed to fetch initial snapshot:", err);
  }
  render();

  await listen<AppSnapshot>("tokenbar://snapshot", (event) => {
    snapshot = event.payload;
    applyTheme(event.payload.theme);
    render();
  });

  await listen<SystemTheme>("tokenbar://theme", (event) => {
    applyTheme(event.payload);
  });

  await listen<string>("tokenbar://panel-open", (event) => {
    panelOrigin = event.payload || "bottom-right";
    isOpen = false;
    render();
    requestAnimationFrame(() => {
      isOpen = true;
      const shell = root.querySelector(".panel-shell");
      shell?.classList.add("is-open");
    });
  });

  window.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      if (activeView === "settings") {
        activeView = "usage";
        render();
      } else {
        void invoke("hide_panel");
      }
    }
  });

  // Live 1s countdown tick (render preserves scroll position automatically)
  window.setInterval(() => {
    if (document.visibilityState === "visible" && activeView === "usage" && snapshot) {
      render();
    }
  }, 1000);
}

void boot();
