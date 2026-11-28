//! The OS's process table, read with sysinfo, which uses each OS's native
//! process APIs.

use std::path::Path;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::{ProcInfo, ProcessTable, lineage};

/// A snapshot of the processes that run on this computer.
///
/// The snapshot reads every process's id, parent, name and start time at
/// once, which is fast. The slower details, the executable path and the
/// command line, are read only for the processes that
/// [`SystemTable::lineage`] walks.
pub struct SystemTable {
    system: System,
}

impl SystemTable {
    /// Returns a snapshot of the processes that run now.
    pub fn snapshot() -> Self {
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        SystemTable { system }
    }

    /// Returns the process and its ancestors, nearest first, with their
    /// executable paths and command lines.
    pub fn lineage(&mut self, pid: u32) -> Vec<ProcInfo> {
        let pids: Vec<Pid> = lineage(self, pid)
            .iter()
            .map(|process| Pid::from_u32(process.pid))
            .collect();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            false,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::Always)
                .with_cmd(UpdateKind::Always),
        );
        lineage(self, pid)
    }
}

impl ProcessTable for SystemTable {
    fn get(&self, pid: u32) -> Option<ProcInfo> {
        let process = self.system.process(Pid::from_u32(pid))?;
        let arguments: Vec<String> = process
            .cmd()
            .iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        Some(ProcInfo {
            pid,
            parent: process.parent().map(Pid::as_u32),
            name: process.name().to_string_lossy().into_owned(),
            exe: process.exe().map(Path::to_path_buf),
            // sysinfo reports start times in whole seconds, and 0 when it
            // can't read them.
            started_ms: Some(process.start_time())
                .filter(|&seconds| seconds > 0)
                .map(|seconds| seconds * 1000),
            command_line: (!arguments.is_empty()).then(|| arguments.join(" ")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_test_process() {
        let me = SystemTable::snapshot().get(std::process::id()).unwrap();
        assert!(me.started_ms.is_some());
        assert!(me.parent.is_some());
    }

    #[test]
    fn the_lineage_has_details() {
        let chain = SystemTable::snapshot().lineage(std::process::id());
        let me = chain.first().unwrap();
        assert_eq!(me.pid, std::process::id());
        assert!(me.exe.is_some());
        assert!(me.command_line.is_some());
    }
}
