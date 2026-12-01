//! GNOME Terminal, on Linux. One `gnome-terminal-server` process, which the
//! desktop's session starts through D-Bus, runs all of its windows and tabs,
//! and starts each tab's shell directly. The `gnome-terminal` command only
//! asks that server to open a window or a tab, and ends. GNOME Terminal sets
//! `GNOME_TERMINAL_SERVICE` and `GNOME_TERMINAL_SCREEN` in the tab, and it
//! doesn't bring back its own tabs, so kaeru reopens them.

use std::path::Path;

use anyhow::Result;

use super::{Env, TabToOpen, TerminalAdapter, launch};
use crate::engine::rules::TerminalShape;
use crate::procs::ProcInfo;

/// The adapter for GNOME Terminal.
pub struct GnomeTerminal;

impl TerminalAdapter for GnomeTerminal {
    fn id(&self) -> &'static str {
        "gnome-terminal"
    }

    fn name(&self) -> &'static str {
        "GNOME Terminal"
    }

    fn shape(&self) -> TerminalShape {
        TerminalShape::Tabs
    }

    fn find(&self, env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo> {
        // kaeru opens GNOME Terminal's tabs only on Linux so far.
        if cfg!(target_os = "linux") {
            server_of(env, lineage)
        } else {
            None
        }
    }

    fn reopen(&self, exe: Option<&Path>, tabs: &[TabToOpen]) -> Result<()> {
        let program = launch::beside(exe, "gnome-terminal");
        for tab in tabs {
            launch::run(&program, &new_tab_arguments(tab))?;
        }
        Ok(())
    }
}

/// Returns GNOME Terminal's server from a shell's lineage (nearest first),
/// or `None` when the shell isn't one of its tabs. Programs started from a
/// tab inherit its variables, so the shell's parent has to be the server.
/// Linux keeps only the first 15 characters of a process's name, such as
/// `gnome-terminal-`, so the server is known by its executable too.
fn server_of(env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo> {
    if !env.contains_key("GNOME_TERMINAL_SERVICE") {
        return None;
    }
    let parent = lineage.get(1)?;
    let by_exe = parent
        .exe
        .as_deref()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "gnome-terminal-server");
    (by_exe || parent.name.starts_with("gnome-terminal-")).then(|| parent.clone())
}

/// Returns the arguments of `gnome-terminal` that open one tab, in the
/// window that the picker runs in, which `gnome-terminal` finds from the
/// tab's variables, in the tab's folder.
fn new_tab_arguments(tab: &TabToOpen) -> Vec<String> {
    let mut args = vec!["--tab".into(), format!("--working-directory={}", tab.cwd)];
    let command = launch::command(tab);
    if !command.is_empty() {
        args.push("--".into());
        args.extend(command);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{fake::FakeTable, lineage};

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn tab_env() -> Env {
        Env::from([("GNOME_TERMINAL_SERVICE".to_string(), ":1.21".to_string())])
    }

    /// A tab's shell (40), started by the server (20), which the user's
    /// systemd (10) started, and a shell inside the tab (50).
    fn tab_table() -> FakeTable {
        FakeTable::new(&[
            (50, Some(40), "bash", Some(500)),
            (40, Some(20), "bash", Some(400)),
            (20, Some(10), "gnome-terminal-", Some(200)),
            (10, Some(1), "systemd", Some(100)),
        ])
        .with_exe(20, "/usr/libexec/gnome-terminal-server")
    }

    #[test]
    fn the_server_that_started_a_tab_s_shell_is_the_terminal() {
        let found = server_of(&tab_env(), &lineage(&tab_table(), 40));
        assert_eq!(found.map(|process| process.pid), Some(20));
        let tracked = GnomeTerminal
            .find(&tab_env(), &lineage(&tab_table(), 40))
            .is_some();
        assert_eq!(tracked, cfg!(target_os = "linux"));
    }

    #[test]
    fn a_shell_inside_a_tab_or_outside_gnome_terminal_is_not_a_tab() {
        assert!(server_of(&tab_env(), &lineage(&tab_table(), 50)).is_none());
        assert!(server_of(&Env::new(), &lineage(&tab_table(), 40)).is_none());
    }

    fn tab(cwd: &str, run: &[&str]) -> TabToOpen {
        TabToOpen {
            title: "web-ui".into(),
            cwd: cwd.into(),
            shell: Some("bash".into()),
            run: run.iter().map(|word| word.to_string()).collect(),
            ..TabToOpen::default()
        }
    }

    #[test]
    fn a_plain_tab_opens_in_its_folder() {
        let folder = "/home/demo/code/it's my 프로젝트";
        assert_eq!(
            new_tab_arguments(&tab(folder, &[])),
            ["--tab", &format!("--working-directory={folder}")]
        );
    }

    #[test]
    fn an_agent_tab_starts_its_shell_with_the_code_that_resumes_it() {
        let folder = "/home/demo/code/web ui";
        assert_eq!(
            new_tab_arguments(&tab(folder, &["claude", "--resume", ID])),
            [
                "--tab".to_string(),
                format!("--working-directory={folder}"),
                "--".into(),
                "env".into(),
                format!("KAERU_RUN=cd -- '{folder}' && claude --resume {ID}"),
                "bash".into(),
            ]
        );
    }
}
