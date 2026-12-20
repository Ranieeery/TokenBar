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
  TaskbarPosition,
  UsageWindow,
} from "../shared/types";

const root = document.getElementById("panel-root")!;

let snapshot: AppSnapshot | null = null;
let activeTab: "usage" | "settings" = "usage";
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

function renderWindowRow(w: UsageWindow, nowUnix: number): string {
  const level = getLevel(w.remaining_percent);
  const pct = Math.max(0, Math.min(100, w.remaining_percent));
  const fillW = pct > 0 ? Math.max(pct, 3) : 0;
  const resetText = formatCountdown(w.resets_at_unix, nowUnix, w.auto_reset_applied);

  return `
    <div class="window-row level-${level}">
      <div class="window-meta">
        <span class="window-label">${escapeHtml(w.label)}</span>
        <span class="window-right">
          <span class="window-reset tabular">${escapeHtml(resetText)}</span>
          <span class="window-pct tabular">${formatPercent(w.remaining_percent)}</span>
        </span>
      </div>
      <div class="bar-track">
        <div class="bar-fill" style="width:${fillW.toFixed(1)}%"></div>
      </div>
    </div>
  `;
}

function renderProviderCard(p: ProviderSnapshot, snap: AppSnapshot, nowUnix: number): string {
  const level = p.status === "ok" ? getLevel(p.critical_remaining) : "muted";
  const badges: string[] = [];
  if (p.plan_type) {
    badges.push(`<span class="meta-badge">${escapeHtml(p.plan_type)}</span>`);
  }
  if (p.is_stale && p.status === "ok") {
    badges.push(`<span class="meta-badge stale">última ${escapeHtml(formatRelativeAge(p.updated_at_unix, nowUnix))}</span>`);
  }

  let bodyHtml = "";
  if (!p.enabled) {
    bodyHtml = `<div class="status-note">Provedor pausado e oculto da barra de tarefas.</div>`;
  } else if (p.id === "claude" && !snap.claude_integration.installed) {
    bodyHtml = `
      <div class="status-note">
        Integração oficial via hook <code>statusLine</code>. Cria backup automático do
        <code>settings.json</code> e preserva seus hooks/statusLine existentes.
      </div>
      <button class="primary-btn" data-action="install-claude">
        Configurar Claude Code (1 clique)
      </button>
    `;
  } else if (p.status === "ok") {
    if (p.groups.length > 0) {
      bodyHtml = p.groups
        .map(
          (g) => `
          <div class="group-block">
            <div class="group-title">${escapeHtml(g.short_name)}</div>
            <div class="window-list">
              ${g.windows.map((w) => renderWindowRow(w, nowUnix)).join("")}
            </div>
          </div>
        `,
        )
        .join("");
    } else {
      bodyHtml = `<div class="window-list">${p.windows.map((w) => renderWindowRow(w, nowUnix)).join("")}</div>`;
    }
  } else {
    const cls = p.status === "error" ? "status-note error" : "status-note";
    bodyHtml = `<div class="${cls}">${escapeHtml(p.status_message ?? "Aguardando primeira leitura…")}</div>`;
  }

  const ageStr = p.updated_at_unix
    ? `Atualizado ${formatRelativeAge(p.updated_at_unix, nowUnix)} (${formatShortClock(p.updated_at_unix)})`
    : "Sem leitura recente";
  const sourceStr = p.source ? escapeHtml(p.source) : "";

  return `
    <section class="card level-${level}${!p.enabled ? " is-disabled" : ""}">
      <div class="card-head">
        <div class="card-title-group">
          <span class="tag-pill">${escapeHtml(p.tag)}</span>
          <span class="card-name">${escapeHtml(p.display_name)}</span>
          ${badges.join("")}
        </div>
        <label class="switch" title="${p.enabled ? "Ocultar e pausar" : "Ativar provedor"}">
          <input type="checkbox" data-toggle-provider="${p.id}" ${p.enabled ? "checked" : ""} />
          <span class="switch-track"></span>
        </label>
      </div>
      ${bodyHtml}
      ${
        p.enabled && p.status === "ok"
          ? `<div class="card-foot"><span>${escapeHtml(ageStr)}</span><span>${sourceStr}</span></div>`
          : ""
      }
    </section>
  `;
}

function renderUsageView(snap: AppSnapshot): string {
  const nowUnix = Math.floor(Date.now() / 1000);
  return snap.providers.map((p) => renderProviderCard(p, snap, nowUnix)).join("");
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
    <section class="card">
      <div class="section-title">Barra de tarefas</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Posição</strong>
          <small>Canto onde os chips ficam ancorados</small>
        </div>
        <div class="seg-control">
          <button class="seg-opt${s.taskbar_position === "left" ? " active" : ""}" data-position="left">Esquerda</button>
          <button class="seg-opt${s.taskbar_position === "right" ? " active" : ""}" data-position="right">Direita</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Janela na barra</strong>
          <small>Se 7d zerar, mostra 0% até o reset</small>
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
          <small>Ajuste fino de posição</small>
        </div>
        <div class="range-wrap">
          <input type="range" id="offset-range" min="-300" max="300" step="2" value="${s.offset_x}" />
          <span class="range-val tabular" id="offset-val">${s.offset_x}px</span>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Monitor</strong>
          <small>${snap.monitors.length} monitor(es) detectado(s)</small>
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
        <label class="switch">
          <input type="checkbox" id="always-visible-toggle" ${s.always_visible ? "checked" : ""} />
          <span class="switch-track"></span>
        </label>
      </div>
    </section>

    <section class="card">
      <div class="section-title">Sistema e alertas</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Iniciar com o Windows</strong>
          <small>Ativado via HKCU\\…\\Run</small>
        </div>
        <label class="switch">
          <input type="checkbox" id="autostart-toggle" ${s.autostart_enabled ? "checked" : ""} />
          <span class="switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Notificações (≤ ${Math.round(s.notification_threshold)}%)</strong>
          <small>1 aviso discreto por janela de reset</small>
        </div>
        <label class="switch">
          <input type="checkbox" id="notifications-toggle" ${s.notifications_enabled ? "checked" : ""} />
          <span class="switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>Avisar quando o limite voltar</strong>
          <small>Toast ao resetar 5h ou 7d após esgotar</small>
        </div>
        <label class="switch">
          <input type="checkbox" id="notify-reset-toggle" ${s.notify_on_reset ? "checked" : ""} />
          <span class="switch-track"></span>
        </label>
      </div>
    </section>

    <section class="card">
      <div class="section-title">Integração Claude Code</div>
      <div class="status-note">Status: <strong style="color:var(--text-primary)">${escapeHtml(claudeStatus)}</strong></div>
      ${ci.last_backup_path ? `<div class="path-chip">Backup: ${escapeHtml(ci.last_backup_path)}</div>` : ""}
      <div class="btn-row">
        ${
          ci.installed
            ? `<button class="secondary-btn" data-action="install-claude">Reconfigurar</button>
               <button class="secondary-btn" data-action="uninstall-claude">Restaurar original</button>`
            : `<button class="primary-btn" data-action="install-claude">Configurar Claude Code (1 clique)</button>`
        }
      </div>
    </section>
  `;
}

function render(): void {
  const refreshing = snapshot?.refreshing ?? false;
  const bodyContent = snapshot
    ? activeTab === "usage"
      ? renderUsageView(snapshot)
      : renderSettingsView(snapshot)
    : `<div class="status-note">Carregando dados…</div>`;

  const bannerHtml = banner
    ? `<div class="toast-banner${banner.kind === "ok" ? " ok" : ""}">${escapeHtml(banner.text)}</div>`
    : "";

  root.innerHTML = `
    <div class="panel-shell${isOpen ? " is-open" : ""}" data-origin="${panelOrigin}">
      <header class="panel-header">
        <div class="brand">
          <div class="brand-mark"><span></span><span></span><span></span></div>
          <span class="brand-title">TokenBar</span>
        </div>
        <div class="header-actions">
          <div class="seg-tabs">
            <button class="seg-tab${activeTab === "usage" ? " active" : ""}" data-tab="usage">Uso</button>
            <button class="seg-tab${activeTab === "settings" ? " active" : ""}" data-tab="settings">Ajustes</button>
          </div>
          <button class="icon-btn${refreshing ? " spinning" : ""}" id="refresh-btn" ${refreshing ? "disabled" : ""} title="Atualizar agora">
            <svg class="refresh-icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
              <path d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9" />
              <path d="M13.5 2.5v3h-3" />
            </svg>
            <span>Atualizar</span>
          </button>
        </div>
      </header>
      <main class="panel-scroll">
        ${bodyContent}
      </main>
      ${bannerHtml}
    </div>
  `;

  bindEvents();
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
  root.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      activeTab = btn.dataset.tab === "settings" ? "settings" : "usage";
      render();
    });
  });

  const refreshBtn = root.querySelector<HTMLButtonElement>("#refresh-btn");
  refreshBtn?.addEventListener("click", async () => {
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
      const id = inp.dataset.toggleProvider as "claude" | "codex" | "antigravity";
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

  const offsetRange = root.querySelector<HTMLInputElement>("#offset-range");
  const offsetVal = root.querySelector<HTMLSpanElement>("#offset-val");
  offsetRange?.addEventListener("input", () => {
    if (offsetVal) offsetVal.textContent = `${offsetRange.value}px`;
  });
  offsetRange?.addEventListener("change", () => {
    void applySettings({ offset_x: Number(offsetRange.value) });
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
}

async function boot(): Promise<void> {
  try {
    snapshot = await invoke<AppSnapshot>("get_snapshot");
  } catch (err) {
    console.error("Failed to fetch initial snapshot:", err);
  }
  render();

  await listen<AppSnapshot>("tokenbar://snapshot", (event) => {
    snapshot = event.payload;
    render();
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
      void invoke("hide_panel");
    }
  });

  // Live 1s countdown tick (without polling backend)
  window.setInterval(() => {
    if (document.visibilityState === "visible" && activeTab === "usage" && snapshot) {
      // Only re-render countdowns & relative ages without resetting scroll position
      const scrollEl = root.querySelector(".panel-scroll");
      const scrollTop = scrollEl ? scrollEl.scrollTop : 0;
      render();
      const nextScroll = root.querySelector(".panel-scroll");
      if (nextScroll) nextScroll.scrollTop = scrollTop;
    }
  }, 1000);
}

void boot();
