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
  shownPercent,
} from "../shared/format";
import { ui } from "../shared/i18n";
import type {
  AppSnapshot,
  BarWindowMode,
  LanguagePreference,
  MonitorMode,
  PercentMode,
  ProviderSnapshot,
  ResolvedLocale,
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
let lastHtml = "";
let pointerPressed = false;
let renderPending = false;

function currentLocale(): ResolvedLocale {
  return snapshot?.locale ?? "en";
}

function currentPercentMode(): PercentMode {
  return snapshot?.settings.percent_mode ?? "remaining";
}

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

function renderWindowRow(w: UsageWindow, nowUnix: number, locale: ResolvedLocale): string {
  const s = ui(locale);
  const level = getLevel(w.remaining_percent);
  const pct = shownPercent(w.remaining_percent, currentPercentMode());
  const fillW = pct > 0 ? Math.max(pct, 2.5) : 0;
  const rawReset = formatCountdown(w.resets_at_unix, nowUnix, w.auto_reset_applied, locale);
  const isSpecial =
    w.auto_reset_applied ||
    !w.resets_at_unix ||
    rawReset === "Resetting…" ||
    rawReset === "Resetando…";
  const resetText = isSpecial ? rawReset : s.resetPrefix(rawReset);

  return `
    <div class="window-row level-${level}">
      <div class="window-line">
        <span class="window-left">
          <span class="window-label">${escapeHtml(w.label)}</span>
          <span class="window-reset tabular">${escapeHtml(resetText)}</span>
        </span>
        <span class="window-pct tabular">${formatPercent(pct)}</span>
      </div>
      <div class="meter-track">
        <div class="meter-fill" style="width:${fillW.toFixed(1)}%"></div>
      </div>
    </div>
  `;
}

function formatProviderMeta(
  p: ProviderSnapshot,
  nowUnix: number,
  locale: ResolvedLocale,
): { html: string; stale: boolean } {
  const s = ui(locale);
  const plan = p.plan_type
    ? p.plan_type.charAt(0).toUpperCase() + p.plan_type.slice(1)
    : "";
  const ageTip = p.updated_at_unix
    ? s.lastReadTooltip(
        formatShortClock(p.updated_at_unix, locale),
        formatRelativeAge(p.updated_at_unix, nowUnix, locale),
      )
    : "";
  // An "ok" snapshot carrying a message means the latest poll failed and these are older numbers
  const pollError = p.status === "ok" ? (p.status_message ?? "") : "";
  const title = [plan, ageTip, pollError].filter(Boolean).join(" · ");

  if (p.status === "ok" && (p.is_stale || pollError)) {
    return {
      html: `<span class="stale-indicator"></span><span title="${escapeHtml(title)}">${escapeHtml(formatRelativeAge(p.updated_at_unix, nowUnix, locale))}</span>`,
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

function renderProviderSection(
  p: ProviderSnapshot,
  snap: AppSnapshot,
  nowUnix: number,
  locale: ResolvedLocale,
): string {
  const s = ui(locale);
  const needsClaudeSetup =
    p.id === "claude" && !snap.claude_integration.installed && p.status !== "ok";
  const needsOpencodeSetup =
    p.id === "opencode" && !snap.opencode_configured && p.status !== "ok";
  const meta =
    !needsClaudeSetup && !needsOpencodeSetup
      ? formatProviderMeta(p, nowUnix, locale)
      : { html: "", stale: false };

  let contentHtml = "";
  if (needsClaudeSetup) {
    contentHtml = `
      <div class="inline-note">${s.claudeSetupNote}</div>
      <button class="btn-accent" data-action="install-claude">
        ${escapeHtml(s.claudeSetupBtn)}
      </button>
    `;
  } else if (needsOpencodeSetup) {
    contentHtml = `
      <div class="inline-note">${s.opencodeCardNote}</div>
      <button class="btn-standard" data-action="open-settings">
        ${escapeHtml(s.opencodeCardBtn)}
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
                  ${g.windows.map((w) => renderWindowRow(w, nowUnix, locale)).join("")}
                </div>
              </div>
            `,
            )
            .join("")}
        </div>
      `;
    } else {
      contentHtml = `<div class="window-list">${p.windows.map((w) => renderWindowRow(w, nowUnix, locale)).join("")}</div>`;
    }
  } else {
    const cls = p.status === "error" ? "inline-note error" : "inline-note";
    contentHtml = `<div class="${cls}">${escapeHtml(p.status_message ?? s.awaitingFirstRead)}</div>`;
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

function renderUsageView(snap: AppSnapshot, locale: ResolvedLocale): string {
  const s = ui(locale);
  const nowUnix = Math.floor(Date.now() / 1000);
  const enabled = snap.providers.filter((p) => p.enabled);

  if (enabled.length === 0) {
    return `
      <div class="empty-state">
        <p>${escapeHtml(s.noActiveProviders)}</p>
        <button class="btn-standard" data-action="open-settings">${escapeHtml(s.openSettings)}</button>
      </div>
    `;
  }

  return enabled.map((p) => renderProviderSection(p, snap, nowUnix, locale)).join("");
}

const BAR_MODES: [BarWindowMode, string][] = [
  ["auto", "Auto"],
  ["five_hour", "5h"],
  ["seven_day", "7d"],
];

function renderBarModeButtons(active: BarWindowMode, locale: ResolvedLocale): string {
  const barModeTips = ui(locale).barModeTips[currentPercentMode()];
  return BAR_MODES.map(
    ([mode, label]) =>
      `<button class="seg-opt${mode === active ? " active" : ""}" data-bar-mode="${mode}" title="${escapeHtml(barModeTips[mode])}">${label}</button>`,
  ).join("");
}

function renderSettingsView(snap: AppSnapshot, locale: ResolvedLocale): string {
  const t = ui(locale);
  const st = snap.settings;
  const ci = snap.claude_integration;
  const hasSecondary = snap.monitors.length > 1;

  const claudeStatus = ci.installed
    ? ci.chained_previous
      ? t.claudeConnectedChained
      : t.claudeConnected
    : t.claudeNotConfigured;

  const upd = snap.update;
  const updateStatusLine = upd.checking
    ? t.checkingUpdates
    : upd.update_available && upd.latest_version
      ? t.updateAvailableShort(upd.latest_version)
      : upd.error
        ? t.updateCheckError(upd.error)
        : upd.checked_at_unix !== null
          ? t.upToDate
          : "";

  return `
    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.activeProviders)}</div>
      ${snap.providers
        .map(
          (p) => `
          <div class="setting-row">
            <div class="setting-label">
              <strong>${escapeHtml(p.display_name)}</strong>
            </div>
            <label class="win-switch" title="${escapeHtml(p.enabled ? t.hideAndPause : t.enableProvider)}">
              <input type="checkbox" data-toggle-provider="${p.id}" ${p.enabled ? "checked" : ""} />
              <span class="win-switch-track"></span>
            </label>
          </div>
        `,
        )
        .join("")}
    </section>

    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.taskbarSection)}</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.position)}</strong>
        </div>
        <div class="seg-control">
          <button class="seg-opt${st.taskbar_position === "left" ? " active" : ""}" data-position="left">${escapeHtml(t.left)}</button>
          <button class="seg-opt${st.taskbar_position === "right" ? " active" : ""}" data-position="right">${escapeHtml(t.right)}</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.barWindow)}</strong>
          <small>${escapeHtml(t.barModeTips[st.percent_mode][st.bar_window_mode])}</small>
        </div>
        <div class="seg-control">
          ${renderBarModeButtons(st.bar_window_mode, locale)}
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.horizontalOffset)}</strong>
          <small>${escapeHtml(t.offsetSub)}</small>
        </div>
        <div class="stepper-row">
          <button
            class="icon-action stepper-reset${st.offset_x === 0 ? " is-hidden" : ""}"
            id="offset-reset"
            title="${escapeHtml(t.resetOffset)}"
            aria-label="${escapeHtml(t.resetOffset)}"
          >
            ${ICON_REFRESH}
          </button>
          <div class="stepper">
            <button class="stepper-btn" id="offset-dec" title="${escapeHtml(t.decOffset)}" aria-label="${escapeHtml(t.decOffset)}">−</button>
            <span class="stepper-value">
              <input
                type="number"
                class="stepper-input tabular"
                id="offset-input"
                min="-800"
                max="800"
                value="${st.offset_x}"
                aria-label="${escapeHtml(t.offsetAria)}"
              />
              <span class="stepper-unit">px</span>
            </span>
            <button class="stepper-btn" id="offset-inc" title="${escapeHtml(t.incOffset)}" aria-label="${escapeHtml(t.incOffset)}">+</button>
          </div>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.monitor)}</strong>
          <small>${escapeHtml(t.monitorsDetected(snap.monitors.length))}</small>
        </div>
        <select class="select-input" id="monitor-select">
          <option value="primary"${st.monitor_mode === "primary" ? " selected" : ""}>${escapeHtml(t.monitorPrimary)}</option>
          <option value="secondary"${st.monitor_mode === "secondary" ? " selected" : ""}${!hasSecondary ? " disabled" : ""}>${escapeHtml(t.monitorSecondary)}</option>
          <option value="all"${st.monitor_mode === "all" ? " selected" : ""}${!hasSecondary ? " disabled" : ""}>${escapeHtml(t.monitorAll)}</option>
        </select>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.alwaysVisible)}</strong>
          <small>${escapeHtml(t.alwaysVisibleSub)}</small>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="always-visible-toggle" ${st.always_visible ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.systemSection)}</div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.language)}</strong>
        </div>
        <select class="select-input" id="language-select">
          <option value="auto"${st.language === "auto" ? " selected" : ""}>${escapeHtml(t.languageAuto)}</option>
          <option value="en"${st.language === "en" ? " selected" : ""}>English</option>
          <option value="pt_br"${st.language === "pt_br" ? " selected" : ""}>Português (BR)</option>
        </select>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.percentShown)}</strong>
          <small>${escapeHtml(t.percentShownSub)}</small>
        </div>
        <div class="seg-control">
          <button class="seg-opt${st.percent_mode === "remaining" ? " active" : ""}" data-percent-mode="remaining">${escapeHtml(t.percentOptions.remaining)}</button>
          <button class="seg-opt${st.percent_mode === "used" ? " active" : ""}" data-percent-mode="used">${escapeHtml(t.percentOptions.used)}</button>
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.startWithWindows)}</strong>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="autostart-toggle" ${st.autostart_enabled ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.lowAlert(Math.round(st.notification_threshold), st.percent_mode))}</strong>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="notifications-toggle" ${st.notifications_enabled ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>

      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.resetAlert)}</strong>
          <small>${escapeHtml(t.resetAlertSub)}</small>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="notify-reset-toggle" ${st.notify_on_reset ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.claudeIntegration)}</div>
      <div class="inline-note">${escapeHtml(claudeStatus)}</div>
      ${ci.last_backup_path ? `<div class="path-chip">${escapeHtml(ci.last_backup_path)}</div>` : ""}
      <div class="btn-row">
        ${
          ci.installed
            ? `<button class="btn-standard" data-action="install-claude">${escapeHtml(t.reconfigure)}</button>
               <button class="btn-standard" data-action="uninstall-claude">${escapeHtml(t.restoreOriginal)}</button>`
            : `<button class="btn-accent" data-action="install-claude">${escapeHtml(t.claudeSetupBtn)}</button>`
        }
      </div>
      <div class="setting-row">
        <div class="setting-label">
          <strong>${escapeHtml(t.claudeUsageLabel)}</strong>
          <small>${escapeHtml(t.claudeUsageSub)}</small>
        </div>
        <label class="win-switch">
          <input type="checkbox" id="claude-usage-toggle" ${st.claude_usage_fallback ? "checked" : ""} />
          <span class="win-switch-track"></span>
        </label>
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.opencodeSection)}</div>
      <div class="inline-note">
        ${escapeHtml(snap.opencode_configured ? t.opencodeSavedNote : t.opencodeEmptyNote)}
      </div>
      <input
        type="password"
        class="text-input"
        id="opencode-key-input"
        placeholder="${escapeHtml(snap.opencode_configured ? t.opencodePlaceholderReplace : t.opencodePlaceholderNew)}"
        autocomplete="off"
      />
      <div class="btn-row">
        <button class="btn-accent" id="opencode-save-btn">${escapeHtml(t.saveKey)}</button>
        ${
          snap.opencode_configured
            ? `<button class="btn-standard" id="opencode-clear-btn">${escapeHtml(t.remove)}</button>`
            : ""
        }
      </div>
    </section>

    <section class="settings-group">
      <div class="settings-heading">${escapeHtml(t.aboutSection)}</div>
      <div class="setting-row">
        <div class="setting-label">
          <strong>TokenBar v${escapeHtml(upd.current_version)}</strong>
          ${updateStatusLine ? `<small>${escapeHtml(updateStatusLine)}</small>` : ""}
        </div>
      </div>
      <div class="btn-row">
        <button class="btn-standard" id="check-updates-btn" ${upd.checking ? "disabled" : ""}>
          ${escapeHtml(upd.checking ? t.checkingUpdates : t.checkUpdates)}
        </button>
        ${
          upd.update_available
            ? `<button class="btn-accent" data-action="open-release">${escapeHtml(t.downloadUpdate)}</button>`
            : ""
        }
      </div>
    </section>
  `;
}

/** Finds the same control again after the markup is replaced. */
function focusLocator(el: Element | null): { selector: string; index: number } | null {
  if (!el || !root.contains(el)) return null;
  const selector = el.id
    ? `#${CSS.escape(el.id)}`
    : [...el.attributes]
        .filter((a) => a.name.startsWith("data-"))
        .map((a) => `[${a.name}="${CSS.escape(a.value)}"]`)
        .join("");
  if (!selector) return null;
  return { selector, index: [...root.querySelectorAll(selector)].indexOf(el) };
}

function releasePointer(): void {
  pointerPressed = false;
  if (!renderPending) return;
  // The click event fires right after pointerup: let it reach its button first
  window.setTimeout(() => {
    if (renderPending && !pointerPressed) render();
  }, 0);
}

function render(): void {
  // Replacing a button between press and release would swallow the click
  if (pointerPressed) {
    renderPending = true;
    return;
  }
  renderPending = false;

  const locale = currentLocale();
  const t = ui(locale);
  document.documentElement.lang = t.htmlLang;

  const sameView = lastRenderedView === activeView;
  const prevScroll = sameView
    ? (root.querySelector<HTMLElement>(".panel-scroll")?.scrollTop ?? 0)
    : 0;
  const prevKeyDraft = sameView
    ? (root.querySelector<HTMLInputElement>("#opencode-key-input")?.value ?? "")
    : "";
  const focused = sameView ? focusLocator(document.activeElement) : null;

  const nowUnix = Math.floor(Date.now() / 1000);
  const refreshing = snapshot?.refreshing ?? false;
  const barMode = snapshot?.settings.bar_window_mode ?? "auto";
  const alwaysVisible = snapshot?.settings.always_visible ?? false;

  const latestTs = snapshot ? getLatestUpdateUnix(snapshot) : null;
  const headerMeta = latestTs
    ? `${t.updatedPrefix} ${formatRelativeAge(latestTs, nowUnix, locale)} · % ${t.percentWord[currentPercentMode()]}`
    : "";

  const headerHtml =
    activeView === "settings"
      ? `
        <header class="panel-header">
          <div class="header-left">
            <button class="icon-action" id="back-btn" title="${escapeHtml(t.back)}" aria-label="${escapeHtml(t.back)}">
              ${ICON_BACK}
            </button>
            <span class="panel-title">${escapeHtml(t.settings)}</span>
          </div>
        </header>
      `
      : `
        <header class="panel-header">
          <div class="header-left">
            <span class="panel-title">TokenBar</span>
            ${headerMeta ? `<span class="header-meta tabular">${escapeHtml(headerMeta)}</span>` : ""}
          </div>
          <button class="icon-action${refreshing ? " spinning" : ""}" id="refresh-btn" ${refreshing ? "disabled" : ""} title="${escapeHtml(t.refreshNow)}" aria-label="${escapeHtml(t.refreshNow)}">
            ${ICON_REFRESH}
          </button>
        </header>
      `;

  const bodyContent = snapshot
    ? activeView === "usage"
      ? renderUsageView(snapshot, locale)
      : renderSettingsView(snapshot, locale)
    : `<div class="empty-state"><p>${escapeHtml(t.loading)}</p></div>`;

  const bannerHtml = banner
    ? `<div class="toast-banner${banner.kind === "ok" ? " ok" : ""}">${escapeHtml(banner.text)}</div>`
    : "";

  const updateBannerHtml =
    snapshot?.update.update_available && snapshot.update.latest_version
      ? `<div class="update-banner">
          <span class="update-banner-text">${escapeHtml(t.updateAvailable(snapshot.update.latest_version))}</span>
          <button class="btn-accent btn-sm" data-action="open-release">${escapeHtml(t.downloadUpdate)}</button>
        </div>`
      : "";

  const footerHtml = `
    <footer class="panel-footer">
      <div class="seg-control">
        ${renderBarModeButtons(barMode, locale)}
      </div>
      <div class="footer-tools">
        <button class="icon-action${alwaysVisible ? " is-active" : ""}" id="pin-btn" title="${escapeHtml(t.alwaysVisibleTip)}" aria-label="${escapeHtml(t.alwaysVisible)}" aria-pressed="${alwaysVisible}">
          ${ICON_PIN}
        </button>
        <button class="icon-action${activeView === "settings" ? " is-active" : ""}" id="settings-btn" title="${escapeHtml(t.settings)}" aria-label="${escapeHtml(t.settings)}" aria-pressed="${activeView === "settings"}">
          ${ICON_SETTINGS}
        </button>
      </div>
    </footer>
  `;

  const html = `
    <div class="panel-shell${isOpen ? " is-open" : ""}" data-origin="${panelOrigin}">
      ${headerHtml}
      <main class="panel-scroll">
        ${bodyContent}
      </main>
      ${bannerHtml}
      ${updateBannerHtml}
      ${footerHtml}
    </div>
  `;
  if (html === lastHtml) return;
  lastHtml = html;
  root.innerHTML = html;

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
    if (focused) {
      root
        .querySelectorAll<HTMLElement>(focused.selector)
        [focused.index]?.focus({ preventScroll: true });
    }
  }
}

async function applySettings(patch: SettingsPatch): Promise<void> {
  try {
    snapshot = await invoke<AppSnapshot>("update_settings", { patch });
    render();
  } catch (err) {
    showBanner(ui(currentLocale()).saveError(String(err)), "err");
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
      showBanner(ui(currentLocale()).refreshError(String(err)), "err");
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
        showBanner(ui(currentLocale()).claudeInstalledToast, "ok");
      } catch (err) {
        showBanner(String(err), "err");
      }
    });
  });

  root.querySelectorAll<HTMLButtonElement>('[data-action="uninstall-claude"]').forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        snapshot = await invoke<AppSnapshot>("uninstall_claude_hook");
        showBanner(ui(currentLocale()).claudeRestoredToast, "ok");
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

  root.querySelectorAll<HTMLButtonElement>("[data-percent-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      void applySettings({ percent_mode: btn.dataset.percentMode as PercentMode });
    });
  });

  const clampOffset = (v: number): number =>
    Math.max(-800, Math.min(800, Math.round(Number.isFinite(v) ? v : 0)));

  const stepFromEvent = (ev: MouseEvent | KeyboardEvent): number =>
    ev.shiftKey ? 1 : ev.ctrlKey ? 16 : 4;

  const commitOffset = (next: number): void => {
    const clamped = clampOffset(next);
    if (!snapshot) return;
    if (clamped === snapshot.settings.offset_x) {
      if (offsetInput) offsetInput.value = String(clamped);
      return;
    }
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

  const languageSelect = root.querySelector<HTMLSelectElement>("#language-select");
  languageSelect?.addEventListener("change", () => {
    void applySettings({ language: languageSelect.value as LanguagePreference });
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

  const claudeUsageToggle = root.querySelector<HTMLInputElement>("#claude-usage-toggle");
  claudeUsageToggle?.addEventListener("change", () => {
    void applySettings({ claude_usage_fallback: claudeUsageToggle.checked });
  });

  const opencodeInput = root.querySelector<HTMLInputElement>("#opencode-key-input");
  root.querySelector<HTMLButtonElement>("#opencode-save-btn")?.addEventListener("click", async () => {
    const key = opencodeInput?.value.trim() ?? "";
    if (!key) {
      showBanner(ui(currentLocale()).opencodeInvalidToast, "err");
      return;
    }
    try {
      snapshot = await invoke<AppSnapshot>("set_opencode_api_key", { key });
      showBanner(ui(currentLocale()).opencodeSavedToast, "ok");
    } catch (err) {
      showBanner(String(err), "err");
    }
  });
  root.querySelector<HTMLButtonElement>("#opencode-clear-btn")?.addEventListener("click", async () => {
    try {
      snapshot = await invoke<AppSnapshot>("clear_opencode_api_key");
      showBanner(ui(currentLocale()).opencodeRemovedToast, "ok");
    } catch (err) {
      showBanner(String(err), "err");
    }
  });

  root.querySelector<HTMLButtonElement>("#check-updates-btn")?.addEventListener("click", async () => {
    try {
      snapshot = await invoke<AppSnapshot>("check_for_updates");
      render();
    } catch (err) {
      showBanner(ui(currentLocale()).updateCheckError(String(err)), "err");
    }
  });

  root.querySelectorAll<HTMLButtonElement>('[data-action="open-release"]').forEach((btn) => {
    btn.addEventListener("click", () => {
      void invoke("open_release_page", { url: snapshot?.update.release_url ?? null });
    });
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
    activeView = "usage";
    isOpen = false;
    pointerPressed = false;
    lastHtml = ""; // Always redraw, so the opening animation restarts
    render();
    requestAnimationFrame(() => {
      isOpen = true;
      const shell = root.querySelector(".panel-shell");
      shell?.classList.add("is-open");
    });
  });

  window.addEventListener("pointerdown", () => {
    pointerPressed = true;
  });
  for (const type of ["pointerup", "pointercancel", "blur", "change"]) {
    window.addEventListener(type, releasePointer);
  }
  // A native <select> popup can take the pointerup
  window.addEventListener("pointermove", (event) => {
    if (pointerPressed && event.buttons === 0) releasePointer();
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
