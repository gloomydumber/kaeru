//! Shell snippets: `kaeru init <shell>` prints the code that one line in your
//! profile loads.
//!
//! A snippet registers its tab once, when the shell starts, and keeps the
//! tab's folder up to date. The shell writes the folder itself, so that no
//! process starts on each prompt.

use anyhow::{Result, bail};

/// A shell that `kaeru init` can print a snippet for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Shell {
    Powershell,
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// Returns the shell's name, as `kaeru init` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Shell::Powershell => "powershell",
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
        }
    }
}

/// Prints the snippet for `shell`. The snippets are not built yet, so for now
/// it fails with a message that says so.
pub fn print_init(shell: Shell) -> Result<()> {
    bail!(
        "`kaeru init {}` is not built yet. See the roadmap in README.md.",
        shell.name()
    )
}
