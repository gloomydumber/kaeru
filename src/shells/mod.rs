//! Shell snippets: `kaeru init <shell>` prints the code that one line in your
//! profile loads, and `kaeru shell start` is what that code runs.
//!
//! A snippet registers its tab once, when the shell starts, and keeps the
//! tab's folder up to date. The shell writes the folder itself, so that no
//! process starts on each prompt.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};

use crate::engine::note::{Note, ShellNote};
use crate::engine::rules::SingleWindowClose;
use crate::os;
use crate::procs::system::SystemTable;
use crate::store::{self, Store};
use crate::terminals::{self, Env};

/// The PowerShell snippet. It is plain ASCII, because PowerShell reads what
/// `kaeru init` prints in the console's code page.
const POWERSHELL: &str = include_str!("powershell.ps1");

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

/// Prints the snippet for `shell`.
///
/// # Errors
///
/// Fails for a shell whose snippet is not built yet.
pub fn print_init(shell: Shell) -> Result<()> {
    match shell {
        Shell::Powershell => {
            print!("{POWERSHELL}");
            Ok(())
        }
        _ => bail!(
            "`kaeru init {}` is not built yet. See the roadmap in README.md.",
            shell.name()
        ),
    }
}

/// Records a shell that started in a tab, for `kaeru shell start`. It prints
/// the path of the tab's `.cwd` file for the snippet. It never fails the
/// shell: problems go to the log.
pub fn start(pid: u32) -> ExitCode {
    if let Ok(store) = Store::open() {
        match record(&store, pid) {
            Ok(cwd_file) => println!("{}", cwd_file.display()),
            Err(error) => store.log(&format!("shell start: {error:#}")),
        }
    }
    ExitCode::SUCCESS
}

/// Writes the note of the shell with the id `pid`, unless it has one, and
/// deletes the notes of closed tabs. Returns the path of the shell's `.cwd`
/// file.
fn record(store: &Store, pid: u32) -> Result<PathBuf> {
    let mut table = SystemTable::snapshot();
    let lineage = table.lineage(pid);
    let shell = lineage
        .first()
        .filter(|process| process.pid == pid)
        .context("the shell's process is gone")?;
    let process = shell
        .to_ref()
        .context("the shell's start time can't be read")?;
    let env: Env = std::env::vars().collect();
    let session = os::session_id()?;
    let note = Note::Shell(ShellNote {
        process,
        shell: shell_name(&shell.name),
        cwd: std::env::current_dir()?.display().to_string(),
        terminal: terminals::terminal_ref(&terminals::all(), &env, &lineage),
        session: session.clone(),
        offered: false,
    });
    let path = store.path_of(&note);
    // A shell that loads its profile again keeps its note, and with it what
    // kaeru already knows about the tab.
    if !path.exists() {
        store.save(&note)?;
    }
    store::review(store, &table, &session, SingleWindowClose::default());
    Ok(store::cwd_file(&path))
}

/// Returns the name kaeru stores for a shell's executable: its file name,
/// without `.exe`, such as `powershell` or `pwsh`.
pub fn shell_name(executable: &str) -> String {
    let path = Path::new(executable);
    let is_exe = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    let name = if is_exe {
        path.file_stem()
    } else {
        path.file_name()
    };
    name.map_or_else(
        || executable.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_names_drop_the_exe_extension() {
        assert_eq!(shell_name("powershell.exe"), "powershell");
        assert_eq!(shell_name("pwsh.EXE"), "pwsh");
        assert_eq!(shell_name("zsh"), "zsh");
    }

    #[test]
    fn the_powershell_snippet_is_ascii_and_starts_the_tab() {
        assert!(POWERSHELL.is_ascii());
        assert!(POWERSHELL.contains("kaeru shell start --pid $PID"));
    }

    #[test]
    fn other_snippets_are_not_built_yet() {
        assert!(print_init(Shell::Bash).is_err());
    }
}
