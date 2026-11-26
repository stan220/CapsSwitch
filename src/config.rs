#[cfg(windows)]
use std::fs;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SwitchMethod {
    WinApi,
    AltShift,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Config {
    pub(crate) method: SwitchMethod,
    pub(crate) overlay: bool,
    pub(crate) autostart: bool,
    pub(crate) tray: bool,
    pub(crate) hide_system_indicator: bool,
}

impl Config {
    #[cfg(windows)]
    pub(crate) fn load() -> Self {
        let config = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|dir| dir.join("config.toml")))
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();

        Self::from_str(&config)
    }

    fn from_str(config: &str) -> Self {
        Self {
            method: match read_value(config, "method").as_deref() {
                Some("alt_shift") => SwitchMethod::AltShift,
                _ => SwitchMethod::WinApi,
            },
            overlay: read_value(config, "overlay").as_deref() != Some("false"),
            autostart: read_value(config, "autostart").as_deref() != Some("false"),
            tray: read_value(config, "tray").as_deref() != Some("false"),
            hide_system_indicator: read_value(config, "hide_system_indicator").as_deref()
                == Some("true"),
        }
    }
}

fn read_value(config: &str, name: &str) -> Option<String> {
    config.lines().find_map(|line| {
        let line = line.split('#').next()?.trim();
        let (key, value) = line.split_once('=')?;

        (key.trim() == name).then(|| {
            value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{Config, SwitchMethod};

    #[test]
    fn defaults_match_existing_behavior() {
        let config = Config::from_str("");

        assert_eq!(config.method, SwitchMethod::WinApi);
        assert!(config.overlay);
        assert!(config.autostart);
        assert!(config.tray);
        assert!(!config.hide_system_indicator);
    }

    #[test]
    fn reads_tray_and_system_indicator_options() {
        let config = Config::from_str("tray = false\nhide_system_indicator = true\n");

        assert!(!config.tray);
        assert!(config.hide_system_indicator);
    }

    #[test]
    fn ignores_comments_and_malformed_lines() {
        let config = Config::from_str(
            "# tray = false\ntray = no\nhide_system_indicator\nunrelated = true\n",
        );

        assert!(config.tray);
        assert!(!config.hide_system_indicator);
    }
}
