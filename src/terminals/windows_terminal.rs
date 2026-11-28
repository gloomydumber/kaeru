//! Windows Terminal. It runs all of its windows and tabs in one
//! `WindowsTerminal.exe` process, starts each tab's shell as a direct child
//! of that process, and sets `WT_SESSION` and `WT_PROFILE_ID` in the tab's
//! environment.

use anyhow::{Result, bail};

use super::{Env, TabToOpen, TerminalAdapter};
use crate::engine::rules::TerminalShape;
use crate::procs::ProcInfo;

/// The adapter for Windows Terminal.
pub struct WindowsTerminal;

impl TerminalAdapter for WindowsTerminal {
    fn id(&self) -> &'static str {
        "windows-terminal"
    }

    fn name(&self) -> &'static str {
        "Windows Terminal"
    }

    fn shape(&self) -> TerminalShape {
        TerminalShape::Tabs
    }

    fn find(&self, env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo> {
        // Programs started from a tab inherit WT_SESSION, so the variable
        // alone doesn't make a shell a tab. A tab's shell is a direct child
        // of the terminal; a shell inside another program in the tab, such
        // as a nested shell or an editor, isn't a tab of its own.
        env.get("WT_SESSION")?;
        lineage
            .get(1)
            .filter(|parent| parent.name.eq_ignore_ascii_case("WindowsTerminal.exe"))
            .cloned()
    }

    fn profile(&self, env: &Env) -> Option<String> {
        env.get("WT_PROFILE_ID").cloned()
    }

    fn reopen(&self, _tabs: &[TabToOpen]) -> Result<()> {
        bail!("Reopening tabs in Windows Terminal is not built yet. See the roadmap in README.md.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{fake::FakeTable, lineage};

    const SESSION: &str = "00000000-0000-4000-8000-000000000002";

    fn tab_env() -> Env {
        Env::from([("WT_SESSION".to_string(), SESSION.to_string())])
    }

    #[test]
    fn a_shell_started_by_the_terminal_is_a_tab() {
        let table = FakeTable::new(&[
            (20, Some(10), "powershell.exe", Some(200)),
            (10, Some(1), "WindowsTerminal.exe", Some(100)),
        ]);
        let found = WindowsTerminal.find(&tab_env(), &lineage(&table, 20));
        assert_eq!(found.map(|process| process.pid), Some(10));
    }

    #[test]
    fn the_terminal_name_is_matched_without_case() {
        let table = FakeTable::new(&[
            (20, Some(10), "pwsh.exe", Some(200)),
            (10, None, "windowsterminal.exe", Some(100)),
        ]);
        assert!(
            WindowsTerminal
                .find(&tab_env(), &lineage(&table, 20))
                .is_some()
        );
    }

    #[test]
    fn a_shell_inside_another_program_is_not_a_tab() {
        let table = FakeTable::new(&[
            (30, Some(20), "pwsh.exe", Some(300)),
            (20, Some(10), "powershell.exe", Some(200)),
            (10, None, "WindowsTerminal.exe", Some(100)),
        ]);
        assert!(
            WindowsTerminal
                .find(&tab_env(), &lineage(&table, 30))
                .is_none()
        );
    }

    #[test]
    fn a_shell_without_the_variable_is_not_a_tab() {
        let table = FakeTable::new(&[
            (20, Some(10), "powershell.exe", Some(200)),
            (10, None, "WindowsTerminal.exe", Some(100)),
        ]);
        assert!(
            WindowsTerminal
                .find(&Env::new(), &lineage(&table, 20))
                .is_none()
        );
    }

    #[test]
    fn the_profile_comes_from_the_environment() {
        let mut env = tab_env();
        env.insert(
            "WT_PROFILE_ID".into(),
            "{00000000-0000-4000-8000-000000000003}".into(),
        );
        assert_eq!(
            WindowsTerminal.profile(&env).as_deref(),
            Some("{00000000-0000-4000-8000-000000000003}")
        );
        assert_eq!(WindowsTerminal.profile(&tab_env()), None);
    }
}
