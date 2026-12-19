//! The user's options, which the picker's options screen and
//! `kaeru install` change. They are kept in `config.toml`, whose place
//! docs/architecture.md gives.

use serde::{Deserialize, Serialize};

use crate::engine::rules::SingleWindowClose;

/// The user's options. A missing option has its default value, so that a
/// config file from an older version keeps working.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    /// Whether tabs that ran an agent session are offered, to come back with
    /// the session resumed.
    pub offer_agents: bool,
    /// Whether tabs that ran only a shell are offered.
    pub offer_shells: bool,
    /// Whether the first new tab shows the picker when tabs are waiting.
    /// Without it, new tabs only mention them.
    pub ask_on_start: bool,
    /// What closing a single-window terminal means.
    pub single_window_close: SingleWindowClose,
    /// Whether the tabs that kaeru tracks start Codex with `--no-daemon`, so
    /// that its sessions run in their tab and kaeru knows exactly which tab
    /// each one is in. `kaeru install` asks about it.
    pub codex_no_daemon: bool,
    /// Whether an agent session comes back at the effort level that it used
    /// last, such as `max`. Claude Code and Codex resume a session at their
    /// default level otherwise.
    pub keep_effort: bool,
    /// The folders whose tabs kaeru doesn't remember, as `~/.ssh`: a tab
    /// last in one of them, or in a folder inside one, isn't offered once it
    /// is gone, and its agent session isn't resumed. `~` stands for the home
    /// folder.
    pub never_remember: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            offer_agents: true,
            offer_shells: true,
            ask_on_start: true,
            single_window_close: SingleWindowClose::Forget,
            codex_no_daemon: false,
            keep_effort: true,
            never_remember: vec!["~/.ssh".into()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_options_have_their_defaults() {
        let config: Config = toml::from_str("offer-shells = false").unwrap();
        assert!(config.keep_effort, "an older config file keeps the effort");
        assert_eq!(
            config,
            Config {
                offer_shells: false,
                ..Config::default()
            }
        );
    }

    #[test]
    fn options_survive_a_round_trip_through_toml() {
        let config = Config {
            ask_on_start: false,
            single_window_close: SingleWindowClose::Offer,
            codex_no_daemon: true,
            keep_effort: false,
            ..Config::default()
        };
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("single-window-close = \"offer\""));
        assert!(text.contains("codex-no-daemon = true"));
        assert!(text.contains("keep-effort = false"));
        assert!(text.contains("never-remember = [\"~/.ssh\"]"));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }
}
