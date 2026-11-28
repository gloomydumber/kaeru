//! Terminal adapters: one small module per terminal app.
//! docs/adding-a-terminal.md explains how to add one.

#[cfg(test)]
mod example;

use std::collections::BTreeMap;

use anyhow::Result;

use crate::engine::rules::TerminalShape;
use crate::procs::ProcInfo;

/// A shell's environment variables. They are passed in rather than read from
/// the current process, so that adapters can be tested.
pub type Env = BTreeMap<String, String>;

/// One tab to bring back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabToOpen {
    /// The tab's title.
    pub title: String,
    /// The folder the tab opens in.
    pub cwd: String,
    /// The terminal profile to open the tab with, if the terminal has
    /// profiles.
    pub profile: Option<String>,
    /// The shell to start, such as `powershell` or `bash`.
    pub shell: String,
    /// What to run in the shell once it is in `cwd`, as separate arguments,
    /// such as `["claude", "--resume", "<id>"]`. Empty means just the shell.
    pub run: Vec<String>,
}

/// What every terminal adapter provides.
pub trait TerminalAdapter {
    /// Returns the adapter's stable id, which notes store. It never changes
    /// after a release.
    fn id(&self) -> &'static str;

    /// Returns the terminal's name, as the picker shows it.
    fn name(&self) -> &'static str;

    /// Returns whether the terminal hosts many tabs in one process, or one
    /// shell per window.
    fn shape(&self) -> TerminalShape;

    /// Returns this terminal's process from a shell's lineage (nearest
    /// first), or `None` when the shell doesn't run in this terminal.
    fn find(&self, env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo>;

    /// Returns the tab's id, if the terminal gives tabs an id that survives
    /// its own session restore.
    fn tab_id(&self, _env: &Env) -> Option<String> {
        None
    }

    /// Returns the terminal profile that the tab uses, if the terminal has
    /// profiles.
    fn profile(&self, _env: &Env) -> Option<String> {
        None
    }

    /// Opens these tabs, in one window when the terminal supports it.
    fn reopen(&self, tabs: &[TabToOpen]) -> Result<()>;
}

/// Returns every adapter kaeru knows. Terminals are added one at a time, and
/// the README roadmap lists them.
pub fn all() -> Vec<Box<dyn TerminalAdapter>> {
    Vec::new()
}

/// Returns the terminal a shell runs in: the adapter whose process is nearest
/// to the shell. For example, a shell inside VS Code that was itself started
/// from Windows Terminal belongs to VS Code.
pub fn detect<'a>(
    adapters: &'a [Box<dyn TerminalAdapter>],
    env: &Env,
    lineage: &[ProcInfo],
) -> Option<(&'a dyn TerminalAdapter, ProcInfo)> {
    adapters
        .iter()
        .filter_map(|adapter| {
            let process = adapter.find(env, lineage)?;
            let depth = lineage.iter().position(|p| p.pid == process.pid)?;
            Some((depth, adapter.as_ref(), process))
        })
        .min_by_key(|(depth, _, _)| *depth)
        .map(|(_, adapter, process)| (adapter, process))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{fake::FakeTable, lineage};

    /// An adapter that recognizes its terminal by process name only.
    struct ByName(&'static str);

    impl TerminalAdapter for ByName {
        fn id(&self) -> &'static str {
            self.0
        }
        fn name(&self) -> &'static str {
            self.0
        }
        fn shape(&self) -> TerminalShape {
            TerminalShape::Tabs
        }
        fn find(&self, _env: &Env, lineage: &[ProcInfo]) -> Option<ProcInfo> {
            lineage.iter().find(|p| p.name == self.0).cloned()
        }
        fn reopen(&self, _tabs: &[TabToOpen]) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_nearest_terminal_wins() {
        let table = FakeTable::new(&[
            (30, Some(20), "bash", Some(300)),
            (20, Some(10), "inner-terminal", Some(200)),
            (10, Some(1), "outer-terminal", Some(100)),
        ]);
        let chain = lineage(&table, 30);
        let adapters: Vec<Box<dyn TerminalAdapter>> = vec![
            Box::new(ByName("outer-terminal")),
            Box::new(ByName("inner-terminal")),
        ];
        let (adapter, process) = detect(&adapters, &Env::new(), &chain).unwrap();
        assert_eq!(adapter.id(), "inner-terminal");
        assert_eq!(process.pid, 20);
    }

    #[test]
    fn no_known_terminal_means_none() {
        let table = FakeTable::new(&[(30, None, "bash", Some(300))]);
        let adapters: Vec<Box<dyn TerminalAdapter>> = vec![Box::new(ByName("some-terminal"))];
        assert!(detect(&adapters, &Env::new(), &lineage(&table, 30)).is_none());
    }
}
