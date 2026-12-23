use crate::models::{LanguagePreference, PercentMode, ResolvedLocale};
use std::sync::atomic::{AtomicBool, Ordering};

static LOCALE_IS_PT_BR: AtomicBool = AtomicBool::new(false);

/// Sets the language `msg!` uses for messages built away from the settings (providers, config).
pub fn set_locale(locale: ResolvedLocale) {
    LOCALE_IS_PT_BR.store(locale == ResolvedLocale::PtBr, Ordering::Relaxed);
}

pub fn is_pt_br() -> bool {
    LOCALE_IS_PT_BR.load(Ordering::Relaxed)
}

/// `msg!("texto {}", "text {}", arg)`: formats the PT-BR or the EN template with the same args.
macro_rules! msg {
    ($pt:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_pt_br() {
            format!($pt $(, $arg)*)
        } else {
            format!($en $(, $arg)*)
        }
    };
}
pub(crate) use msg;

pub struct BackendStrings {
    pub open_panel: &'static str,
    pub refresh_now: &'static str,
    pub bar_window_submenu: &'static str,
    pub bar_mode_auto: &'static str,
    pub bar_mode_5h: &'static str,
    pub bar_mode_7d: &'static str,
    pub always_visible: &'static str,
    pub autostart: &'static str,
    pub notifications_remaining: &'static str,
    pub notifications_used: &'static str,
    pub notify_on_reset: &'static str,
    pub quit: &'static str,
    pub tooltip_title_remaining: &'static str,
    pub tooltip_title_used: &'static str,
    pub tooltip_hidden: &'static str,
}

pub fn strings(locale: ResolvedLocale) -> BackendStrings {
    match locale {
        ResolvedLocale::PtBr => BackendStrings {
            open_panel: "Abrir painel",
            refresh_now: "Atualizar agora",
            bar_window_submenu: "Janela na barra",
            bar_mode_auto: "Auto (mais crítico)",
            bar_mode_5h: "5 horas (5h)",
            bar_mode_7d: "7 dias (7d)",
            always_visible: "Sempre visível (ignorar Auto-Hide)",
            autostart: "Iniciar com o Windows",
            notifications_remaining: "Notificações (≤ 15% restante)",
            notifications_used: "Notificações (≥ 85% usado)",
            notify_on_reset: "Avisar quando limite voltar",
            quit: "Sair",
            tooltip_title_remaining: "TokenBar — % restante",
            tooltip_title_used: "TokenBar — % usado",
            tooltip_hidden: "oculto",
        },
        ResolvedLocale::En => BackendStrings {
            open_panel: "Open panel",
            refresh_now: "Refresh now",
            bar_window_submenu: "Bar window",
            bar_mode_auto: "Auto (most critical)",
            bar_mode_5h: "5 hours (5h)",
            bar_mode_7d: "7 days (7d)",
            always_visible: "Always visible (ignore Auto-Hide)",
            autostart: "Start with Windows",
            notifications_remaining: "Low quota alerts (≤ 15% left)",
            notifications_used: "Low quota alerts (≥ 85% used)",
            notify_on_reset: "Notify when limit resets",
            quit: "Quit",
            tooltip_title_remaining: "TokenBar — % left",
            tooltip_title_used: "TokenBar — % used",
            tooltip_hidden: "hidden",
        },
    }
}

/// `pct` and `threshold` are remaining percentages, whatever `mode` shows.
pub fn format_low_alert(
    locale: ResolvedLocale,
    provider_name: &str,
    display_label: &str,
    pct: i32,
    threshold: i32,
    mode: PercentMode,
) -> (String, String) {
    if mode == PercentMode::Used {
        let (used, limit) = (100 - pct, 100 - threshold);
        return match locale {
            ResolvedLocale::PtBr => (
                format!("TokenBar — {} com {}% usado", provider_name, used),
                format!("A janela {} atingiu {}% usado (alerta ≥ {}%).", display_label, used, limit),
            ),
            ResolvedLocale::En => (
                format!("TokenBar — {} at {}% used", provider_name, used),
                format!("{} window reached {}% used (alert ≥ {}%).", display_label, used, limit),
            ),
        };
    }
    match locale {
        ResolvedLocale::PtBr => (
            format!("TokenBar — {} em {}%", provider_name, pct),
            format!(
                "A janela {} atingiu {}% restante (alerta ≤ {}%).",
                display_label, pct, threshold
            ),
        ),
        ResolvedLocale::En => (
            format!("TokenBar — {} at {}%", provider_name, pct),
            format!(
                "{} window reached {}% remaining (alert ≤ {}%).",
                display_label, pct, threshold
            ),
        ),
    }
}

pub fn format_reset_alert(
    locale: ResolvedLocale,
    provider_name: &str,
    display_label: &str,
    pct: i32,
    mode: PercentMode,
) -> (String, String) {
    let used = 100 - pct;
    match locale {
        ResolvedLocale::PtBr => (
            format!("TokenBar — {} ({}) resetado", provider_name, display_label),
            match mode {
                PercentMode::Remaining => format!("O limite {} voltou para {}% restante.", display_label, pct),
                PercentMode::Used => format!("O limite {} voltou para {}% usado.", display_label, used),
            },
        ),
        ResolvedLocale::En => (
            format!("TokenBar — {} ({}) reset", provider_name, display_label),
            match mode {
                PercentMode::Remaining => format!("{} limit is back to {}% remaining.", display_label, pct),
                PercentMode::Used => format!("{} limit is back to {}% used.", display_label, used),
            },
        ),
    }
}

pub fn parse_locale_name(name: &str) -> ResolvedLocale {
    let lower = name.trim().to_ascii_lowercase();
    if lower.starts_with("pt") {
        ResolvedLocale::PtBr
    } else {
        ResolvedLocale::En
    }
}

#[cfg(windows)]
pub fn detect_system_locale() -> ResolvedLocale {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
        REG_VALUE_TYPE,
    };

    let sub_w: Vec<u16> = r"Control Panel\International"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val_w: Vec<u16> = "LocaleName"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return ResolvedLocale::En;
        }

        let mut val_type = REG_VALUE_TYPE(0);
        let mut buf = vec![0u16; 128];
        let mut bytes = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut bytes),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);

        if ok && val_type == REG_SZ && bytes >= 2 {
            let len = (bytes as usize / 2).saturating_sub(1);
            let name = String::from_utf16_lossy(&buf[..len]);
            return parse_locale_name(&name);
        }
    }
    ResolvedLocale::En
}

#[cfg(not(windows))]
pub fn detect_system_locale() -> ResolvedLocale {
    ResolvedLocale::En
}

pub fn resolve_locale(pref: LanguagePreference) -> ResolvedLocale {
    match pref {
        LanguagePreference::Auto => detect_system_locale(),
        LanguagePreference::En => ResolvedLocale::En,
        LanguagePreference::PtBr => ResolvedLocale::PtBr,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locale_names() {
        assert_eq!(parse_locale_name("pt-BR"), ResolvedLocale::PtBr);
        assert_eq!(parse_locale_name("pt_PT"), ResolvedLocale::PtBr);
        assert_eq!(parse_locale_name("en-US"), ResolvedLocale::En);
        assert_eq!(parse_locale_name("es-ES"), ResolvedLocale::En);
    }

    #[test]
    fn msg_follows_the_current_locale() {
        set_locale(ResolvedLocale::PtBr);
        assert_eq!(msg!("Falha: {}", "Failed: {}", 7), "Falha: 7");
        set_locale(ResolvedLocale::En);
        assert_eq!(msg!("Falha: {}", "Failed: {}", 7), "Failed: 7");
    }

    #[test]
    fn formats_localized_alerts() {
        let (t_en, b_en) = format_reset_alert(ResolvedLocale::En, "Codex", "5h", 100, PercentMode::Remaining);
        assert!(t_en.contains("reset"));
        assert!(b_en.contains("100% remaining"));

        let (t_pt, b_pt) = format_low_alert(ResolvedLocale::PtBr, "Codex", "5h", 12, 15, PercentMode::Remaining);
        assert!(t_pt.contains("em 12%"));
        assert!(b_pt.contains("restante"));

        let (title, body) = format_low_alert(ResolvedLocale::PtBr, "Codex", "5h", 12, 15, PercentMode::Used);
        assert!(title.contains("88% usado"));
        assert!(body.contains("88% usado") && body.contains("≥ 85%"));
        let (_, body) = format_reset_alert(ResolvedLocale::En, "Codex", "5h", 100, PercentMode::Used);
        assert!(body.contains("0% used"));
    }
}
