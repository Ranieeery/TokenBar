import type { PercentMode, ResolvedLocale } from "./types";

export type StatusLevel = "ok" | "warn" | "crit" | "muted";

/** Colors always follow what is left, whichever side the numbers show. */
export function getLevel(pct: number | null | undefined): StatusLevel {
  if (pct === null || pct === undefined || Number.isNaN(pct)) {
    return "muted";
  }
  if (pct <= 20) return "crit";
  if (pct <= 45) return "warn";
  return "ok";
}

export function shownPercent(remaining: number, mode: PercentMode): number {
  const left = Math.max(0, Math.min(100, remaining));
  return mode === "used" ? 100 - left : left;
}

export function formatPercent(pct: number | null | undefined): string {
  if (pct === null || pct === undefined || Number.isNaN(pct)) {
    return "--";
  }
  return `${Math.round(Math.max(0, Math.min(100, pct)))}%`;
}

export function formatCountdown(
  resetsAtUnix: number | null,
  nowUnix: number,
  autoResetApplied = false,
  locale: ResolvedLocale = "en",
): string {
  if (autoResetApplied) {
    return locale === "pt_br" ? "Resetado" : "Reset";
  }
  if (!resetsAtUnix) {
    return locale === "pt_br" ? "Sem ciclo ativo" : "No active cycle";
  }
  const diff = resetsAtUnix - nowUnix;
  if (diff <= 0) {
    return locale === "pt_br" ? "Resetando…" : "Resetting…";
  }
  if (diff < 60) {
    return "< 1m";
  }
  const totalMins = Math.floor(diff / 60);
  const days = Math.floor(totalMins / 1440);
  const hours = Math.floor((totalMins % 1440) / 60);
  const mins = totalMins % 60;

  if (days > 0) {
    return `${days}d ${hours}h`;
  }
  if (hours > 0) {
    return `${hours}h ${mins}m`;
  }
  return `${mins}m`;
}

export function formatRelativeAge(
  updatedAtUnix: number | null,
  nowUnix: number,
  locale: ResolvedLocale = "en",
): string {
  if (!updatedAtUnix) {
    return locale === "pt_br" ? "sem leitura" : "no data";
  }
  const diff = Math.max(0, nowUnix - updatedAtUnix);
  if (diff < 45) {
    return locale === "pt_br" ? "agora" : "just now";
  }
  if (diff < 3600) {
    const mins = Math.floor(diff / 60);
    return locale === "pt_br" ? `há ${mins}m` : `${mins}m ago`;
  }
  const hours = Math.floor(diff / 3600);
  const mins = Math.floor((diff % 3600) / 60);
  if (hours < 24) {
    if (locale === "pt_br") {
      return mins > 0 ? `há ${hours}h ${mins}m` : `há ${hours}h`;
    }
    return mins > 0 ? `${hours}h ${mins}m ago` : `${hours}h ago`;
  }
  const days = Math.floor(hours / 24);
  return locale === "pt_br" ? `há ${days}d` : `${days}d ago`;
}

export function formatShortClock(
  unix: number | null,
  locale: ResolvedLocale = "en",
): string {
  if (!unix) return "";
  try {
    return new Date(unix * 1000).toLocaleTimeString(
      locale === "pt_br" ? "pt-BR" : "en-US",
      {
        hour: "2-digit",
        minute: "2-digit",
      },
    );
  } catch {
    return "";
  }
}

export function escapeHtml(str: string): string {
  return str
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}
