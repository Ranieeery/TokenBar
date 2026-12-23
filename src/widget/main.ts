import "../shared/tokens.css";
import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { escapeHtml, formatPercent, formatRelativeAge, getLevel, shownPercent } from "../shared/format";
import { ui } from "../shared/i18n";
import type { AppSnapshot, PercentMode, ProviderSnapshot, ResolvedLocale, SystemTheme } from "../shared/types";

const root = document.getElementById("widget-root")!;
const currentWindow = getCurrentWindow();

let snapshot: AppSnapshot | null = null;
let floating = false;
let hiding = false;

function buildTooltip(
  p: ProviderSnapshot,
  nowUnix: number,
  locale: ResolvedLocale,
  mode: PercentMode,
): string {
  const s = ui(locale);
  const pct =
    p.critical_remaining === null
      ? "--"
      : `${formatPercent(shownPercent(p.critical_remaining, mode))} ${s.percentWord[mode]}`;
  const win = p.critical_window_label ? ` (${p.critical_window_label})` : "";
  const age = p.updated_at_unix ? ` • ${formatRelativeAge(p.updated_at_unix, nowUnix, locale)}` : "";
  const stale = p.is_stale ? ` • ${s.staleTooltip}` : "";
  const pollError = p.status === "ok" && p.status_message ? ` • ${p.status_message}` : "";
  return `${p.display_name}: ${pct}${win}${age}${stale}${pollError}`;
}

function render(): void {
  const locale: ResolvedLocale = snapshot?.locale ?? "en";
  const s = ui(locale);
  document.documentElement.lang = s.htmlLang;

  if (!snapshot) {
    root.innerHTML = `<div class="bar-strip${floating ? " floating" : ""}${hiding ? " is-hiding" : ""}" role="button" tabindex="0" aria-label="${escapeHtml(s.openTokenbar)}"><div class="chip empty-chip">TokenBar</div></div>`;
    return;
  }

  const nowUnix = Math.floor(Date.now() / 1000);
  const enabled = snapshot.providers.filter((p) => p.enabled);
  const mode = snapshot.settings.percent_mode;
  const isFloat = floating || snapshot.is_floating;
  root.classList.toggle("align-right", snapshot.settings.taskbar_position === "right");

  if (enabled.length === 0) {
    root.innerHTML = `
      <div class="bar-strip${isFloat ? " floating" : ""}${hiding ? " is-hiding" : ""}" role="button" tabindex="0" aria-label="${escapeHtml(s.openTokenbar)}">
        <div class="chip empty-chip">TokenBar</div>
      </div>
    `;
    bindClick();
    return;
  }

  const chipsHtml = enabled
    .map((p) => {
      const hasValue = p.critical_remaining !== null && p.status === "ok";
      const pctNum = hasValue ? shownPercent(p.critical_remaining!, mode) : 0;
      const level = hasValue ? getLevel(p.critical_remaining) : "muted";
      const pctLabel = hasValue ? formatPercent(pctNum) : "--";
      const fillWidth = hasValue ? Math.max(pctNum, pctNum > 0 ? 4 : 0) : 0;
      const staleDot =
        p.is_stale && p.status === "ok"
          ? `<span class="stale-dot" title="${escapeHtml(s.staleTooltip)}"></span>`
          : "";

      return `
        <div class="chip level-${level}" title="${escapeHtml(buildTooltip(p, nowUnix, locale, mode))}">
          <div class="chip-top">
            <span class="chip-tag-wrap">
              <span class="chip-tag">${escapeHtml(p.tag)}</span>
              ${staleDot}
            </span>
            <span class="chip-pct">${pctLabel}</span>
          </div>
          <div class="chip-track">
            <div class="chip-fill" style="width:${fillWidth.toFixed(1)}%"></div>
          </div>
        </div>
      `;
    })
    .join("");

  root.innerHTML = `
    <div class="bar-strip${isFloat ? " floating" : ""}${hiding ? " is-hiding" : ""}" role="button" tabindex="0" aria-label="${escapeHtml(s.openPanel)}">
      ${chipsHtml}
    </div>
  `;
  bindClick();
}

function bindClick(): void {
  const strip = root.querySelector(".bar-strip");
  if (!strip) return;
  strip.addEventListener("click", () => {
    void invoke("toggle_panel", {
      source: "widget",
      windowLabel: currentWindow.label,
    });
  });
}

function applyTheme(theme: SystemTheme): void {
  document.documentElement.dataset.theme = theme.taskbar;
}

async function boot(): Promise<void> {
  try {
    snapshot = await invoke<AppSnapshot>("get_snapshot");
    floating = snapshot.is_floating;
    applyTheme(snapshot.theme);
  } catch (err) {
    console.error("Failed to fetch snapshot:", err);
  }
  render();

  await listen<AppSnapshot>("tokenbar://snapshot", (event) => {
    snapshot = event.payload;
    floating = event.payload.is_floating;
    applyTheme(event.payload.theme);
    render();
  });

  await listen<SystemTheme>("tokenbar://theme", (event) => {
    applyTheme(event.payload);
  });

  await listen<boolean>("tokenbar://floating", (event) => {
    floating = event.payload;
    render();
  });

  await listen<boolean>("tokenbar://widget-visible", (event) => {
    hiding = !event.payload;
    const strip = root.querySelector(".bar-strip");
    if (strip) {
      strip.classList.toggle("is-hiding", hiding);
    }
  });
}

void boot();
