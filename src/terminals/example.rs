//! A complete, minimal adapter to copy when adding a terminal, as
//! docs/adding-a-terminal.md describes.
//!
//! It is compiled and tested with the rest of the code, so that it always
//! matches the [`TerminalAdapter`] trait. It describes a made-up terminal and
//! is not part of `all()`.

use std::path::Path;

use anyhow::Result;

use super::{Env, TabToOpen, TerminalAdapter};
use crate::engine::rules::TerminalShape;
use crate::procs::ProcInfo;

/// A made-up terminal app called `example-terminal`.
pub struct ExampleTerminal;

impl TerminalAdapter for ExampleTerminal {
    fn id(&self) -> &'static str {
        "example-terminal"
    }

    fn name(&self) -> &'static str {
        "Example Terminal"
    }

    fn shape(&self) -> TerminalShape {
        TerminalShape::Tabs
    }

    fn find(&self, _env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo> {
        lineage
            .iter()
            .skip(1) // the shell itself
            .find(|p| p.name.eq_ignore_ascii_case("example-terminal"))
            .cloned()
    }

    fn tab_id(&self, env: &Env) -> Option<String> {
        env.get("EXAMPLE_TERMINAL_TAB").cloned()
    }

    fn reopen(&self, exe: Option<&Path>, tabs: &[TabToOpen]) -> Result<()> {
        let program = exe.unwrap_or(Path::new("example-terminal"));
        for tab in tabs {
            super::launch::new_command(program)
                .args(new_tab_args(tab))
                .spawn()?;
        }
        Ok(())
    }
}

/// Returns the arguments that open one tab. Building them in a pure function
/// lets tests check them without opening anything.
fn new_tab_args(tab: &TabToOpen) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--new-tab".into(),
        "--title".into(),
        tab.title.clone(),
        "--cwd".into(),
        tab.cwd.clone(),
    ];
    // A tab that runs something starts its shell with the code to run,
    // which records the agent session for the new tab and then resumes it.
    let command = super::launch::command(tab);
    if command.is_empty() {
        if let Some(shell) = &tab.shell {
            args.extend(["--shell".into(), shell.clone()]);
        }
    } else {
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

    fn tab(cwd: &str, run: &[&str]) -> TabToOpen {
        TabToOpen {
            title: "mobile-app".into(),
            cwd: cwd.into(),
            profile: None,
            shell: Some("bash".into()),
            run: run.iter().map(|arg| arg.to_string()).collect(),
            ..TabToOpen::default()
        }
    }

    #[test]
    fn finds_its_process_above_the_shell() {
        let table = FakeTable::new(&[
            (30, Some(20), "bash", Some(300)),
            (20, Some(10), "example-terminal", Some(200)),
            (10, Some(1), "launcher", Some(100)),
        ]);
        let found = ExampleTerminal.find(&Env::new(), &lineage(&table, 30));
        assert_eq!(found.map(|p| p.pid), Some(20));
    }

    #[test]
    fn a_shell_in_another_terminal_is_not_found() {
        let table = FakeTable::new(&[
            (30, Some(10), "bash", Some(300)),
            (10, None, "other-terminal", Some(100)),
        ]);
        assert!(
            ExampleTerminal
                .find(&Env::new(), &lineage(&table, 30))
                .is_none()
        );
    }

    #[test]
    fn the_tab_id_comes_from_the_environment() {
        let env = Env::from([("EXAMPLE_TERMINAL_TAB".to_string(), "tab-7".to_string())]);
        assert_eq!(ExampleTerminal.tab_id(&env).as_deref(), Some("tab-7"));
        assert_eq!(ExampleTerminal.tab_id(&Env::new()), None);
    }

    #[test]
    fn a_folder_with_spaces_and_non_ascii_stays_one_argument() {
        let mut agent = tab("/home/demo/my code/프로젝트", &["claude", "--resume", ID]);
        agent.record = ["kaeru", "shell", "resume", "claude", ID]
            .map(String::from)
            .to_vec();
        let args = new_tab_args(&agent);
        assert_eq!(
            args,
            [
                "--new-tab",
                "--title",
                "mobile-app",
                "--cwd",
                "/home/demo/my code/프로젝트",
                "--",
                "env",
                &format!(
                    "KAERU_RUN=cd -- '/home/demo/my code/프로젝트' && \
                     {{ kaeru shell resume claude {ID}; claude --resume {ID}; }}"
                ),
                "bash"
            ]
        );
    }

    #[test]
    fn a_plain_tab_starts_its_shell_and_runs_nothing() {
        let args = new_tab_args(&tab("/home/demo", &[]));
        assert!(!args.iter().any(|arg| arg == "--"));
        assert!(args.ends_with(&["--shell".into(), "bash".into()]));
    }
}
