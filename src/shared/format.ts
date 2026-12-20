export type StatusLevel = "ok" | "warn" | "crit" | "muted";

export function getLevel(pct: number | null | undefined): StatusLevel {
  if (pct === null || pct === undefined || Number.isNaN(pct)) {
    return "muted";
  }
  if (pct <= 20) return "crit";
  if (pct <= 45) return "warn";
  return "ok";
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
): string {
  if (autoResetApplied) {
    return "Resetado";
  }
  if (!resetsAtUnix) {
    return "Sem ciclo ativo";
  }
  const diff = resetsAtUnix - nowUnix;
  if (diff <= 0) {
    return "Resetando…";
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

export function formatRelativeAge(updatedAtUnix: number | null, nowUnix: number): string {
  if (!updatedAtUnix) {
    return "sem leitura";
  }
  const diff = Math.max(0, nowUnix - updatedAtUnix);
  if (diff < 45) return "agora";
  if (diff < 3600) {
    const mins = Math.floor(diff / 60);
    return `há ${mins}m`;
  }
  const hours = Math.floor(diff / 3600);
  const mins = Math.floor((diff % 3600) / 60);
  if (hours < 24) {
    return mins > 0 ? `há ${hours}h ${mins}m` : `há ${hours}h`;
  }
  const days = Math.floor(hours / 24);
  return `há ${days}d`;
}

export function formatShortClock(unix: number | null): string {
  if (!unix) return "";
  try {
    return new Date(unix * 1000).toLocaleTimeString("pt-BR", {
      hour: "2-digit",
      minute: "2-digit",
    });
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
