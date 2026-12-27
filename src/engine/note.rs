//! A note is what kaeru remembers about one process: a shell tab or an agent
//! session. Each note is a small JSON file; docs/architecture.md says where
//! the files are kept.

use serde::{Deserialize, Serialize};

use crate::engine::rules::TerminalShape;

/// A process, identified by its id and its start time, to avoid mistaking a
/// new process that reused an old id for the one in a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessRef {
    pub pid: u32,
    /// The start time, in milliseconds since the Unix epoch.
    pub started_ms: u64,
}

/// The terminal a tab runs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRef {
    /// The adapter's id, such as `windows-terminal`.
    pub adapter: String,
    /// The terminal app's process.
    pub process: ProcessRef,
    /// The terminal's shape, from its adapter.
    pub shape: TerminalShape,
    /// A tab id that survives the terminal's own session restore, if the
    /// terminal has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    /// The terminal's id for the window that the tab was last seen in, for
    /// terminals that tell it, so that tabs that come back together share a
    /// window again. Only tabs of the same terminal process share one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// The terminal profile to reopen the tab with, if the terminal has
    /// profiles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The terminal app's executable, so that tabs reopen in the same copy
    /// of the terminal, such as a portable one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
}

/// One note: a shell tab or an agent session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Note {
    /// A shell running in a tab.
    Shell(ShellNote),
    /// An agent session running in a tab.
    Agent(AgentNote),
}

impl Note {
    /// Returns the process the note is about.
    pub fn process(&self) -> &ProcessRef {
        match self {
            Note::Shell(note) => &note.process,
            Note::Agent(note) => &note.process,
        }
    }

    /// Returns the terminal the note's tab runs in, if kaeru knows it.
    pub fn terminal(&self) -> Option<&TerminalRef> {
        match self {
            Note::Shell(note) => note.terminal.as_ref(),
            Note::Agent(note) => note.terminal.as_ref(),
        }
    }

    /// Returns the boot and sign-in session the note was written in.
    pub fn session(&self) -> &str {
        match self {
            Note::Shell(note) => &note.session,
            Note::Agent(note) => &note.session,
        }
    }

    /// Returns whether a new tab already asked the user about this note.
    pub fn offered(&self) -> bool {
        match self {
            Note::Shell(note) => note.offered,
            Note::Agent(note) => note.offered,
        }
    }

    /// Records that a new tab asked the user about this note.
    pub fn set_offered(&mut self) {
        match self {
            Note::Shell(note) => note.offered = true,
            Note::Agent(note) => note.offered = true,
        }
    }

    /// Returns when kaeru first found the note's tab closed, if it did.
    pub fn closed_ms(&self) -> Option<u64> {
        match self {
            Note::Shell(note) => note.closed_ms,
            Note::Agent(note) => note.closed_ms,
        }
    }

    /// Records when kaeru found the note's tab closed, or that it is open
    /// after all.
    pub fn set_closed_ms(&mut self, closed_ms: Option<u64>) {
        match self {
            Note::Shell(note) => note.closed_ms = closed_ms,
            Note::Agent(note) => note.closed_ms = closed_ms,
        }
    }
}

/// A shell running in a terminal tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellNote {
    /// The shell's process.
    pub process: ProcessRef,
    /// The shell's name, such as `powershell`, `bash` or `zsh`.
    pub shell: String,
    /// The last known folder. The shell snippet keeps it current.
    pub cwd: String,
    /// The terminal the tab runs in, if kaeru knows it.
    pub terminal: Option<TerminalRef>,
    /// The boot and sign-in session the note was written in.
    pub session: String,
    /// Whether the user was already asked about this tab.
    #[serde(default)]
    pub offered: bool,
    /// When kaeru first found the tab closed, in milliseconds since the Unix
    /// epoch, or `None` for a tab that isn't closed. kaeru doesn't run when a
    /// tab closes, so the tab closed some time before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_ms: Option<u64>,
    /// For a tab that `kaeru adopt` took on, whose shell doesn't load
    /// kaeru's line, when kaeru last read the shell's folder from outside,
    /// in milliseconds since the Unix epoch. `None` for a tab whose shell
    /// loads the line, which writes the folder itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_ms: Option<u64>,
    /// Whether you turned remembering off for this tab in `kaeru list`, so
    /// that once the tab is gone, it isn't offered and its agent session
    /// isn't resumed. Its note stays while the tab is open, so that
    /// `kaeru adopt` doesn't take the tab on again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub not_remembered: bool,
}

/// Returns whether a flag is off, so that a note leaves it out, as notes
/// written before the flag existed do.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(flag: &bool) -> bool {
    !*flag
}

impl ShellNote {
    /// Returns whether `kaeru adopt` took on this tab.
    pub fn adopted(&self) -> bool {
        self.adopted_ms.is_some()
    }
}

/// An agent session, such as Claude Code or Codex, running in a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentNote {
    /// The agent's process.
    pub process: ProcessRef,
    /// The agent's id, such as `claude`.
    pub agent: String,
    /// The agent's own id for the conversation, used to resume it.
    pub conversation: String,
    /// The folder the session started in, which its tab comes back in.
    pub cwd: String,
    /// The tab's shell, which the agent runs in. It links this note to that
    /// tab's [`ShellNote`].
    pub shell: Option<ProcessRef>,
    /// The name of that shell, such as `powershell`, so that the tab can come
    /// back in the same shell even when the shell has no note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_name: Option<String>,
    /// The executable of that shell, if known, so that the tab can come back
    /// with the same shell, such as Git Bash's bash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_exe: Option<String>,
    /// The terminal the tab runs in, if kaeru knows it.
    pub terminal: Option<TerminalRef>,
    /// Where the agent keeps the conversation, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    /// The boot and sign-in session the note was written in.
    pub session: String,
    /// Whether the user was already asked about this session.
    #[serde(default)]
    pub offered: bool,
    /// When kaeru first found the tab closed, in milliseconds since the Unix
    /// epoch, or `None` for a tab that isn't closed. kaeru doesn't run when a
    /// tab closes, so the tab closed some time before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_ms: Option<u64>,
    /// For a note that kaeru wrote itself as it resumed the session in the
    /// tab, when it did, in milliseconds since the Unix epoch. kaeru writes
    /// it before the agent starts, so its `process` is the tab's shell. The
    /// agent's hook replaces it once it runs, which Codex does only at the
    /// session's first message. `None` for a note from the agent's hook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_ms: Option<u64>,
}

impl AgentNote {
    /// Returns when the session started in its tab, as far as kaeru knows:
    /// when kaeru resumed it, for a note that kaeru wrote itself, or else
    /// when the agent's process started.
    pub fn started_ms(&self) -> u64 {
        self.resumed_ms.unwrap_or(self.process.started_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal() -> TerminalRef {
        TerminalRef {
            adapter: "windows-terminal".into(),
            process: ProcessRef {
                pid: 1000,
                started_ms: 1_700_000_000_000,
            },
            shape: TerminalShape::Tabs,
            tab_id: Some("00000000-0000-4000-8000-00000000000a".into()),
            window: None,
            profile: None,
            exe: Some(r"C:\tools\terminal\WindowsTerminal.exe".into()),
        }
    }

    #[test]
    fn notes_survive_a_round_trip_through_json() {
        let notes = [
            Note::Shell(ShellNote {
                process: ProcessRef {
                    pid: 2000,
                    started_ms: 1_700_000_100_000,
                },
                shell: "powershell".into(),
                cwd: r"C:\Users\demo\code\api-server".into(),
                terminal: Some(terminal()),
                session: "boot-1".into(),
                offered: false,
                closed_ms: None,
                adopted_ms: None,
                not_remembered: false,
            }),
            Note::Agent(AgentNote {
                process: ProcessRef {
                    pid: 3000,
                    started_ms: 1_700_000_200_000,
                },
                agent: "claude".into(),
                conversation: "00000000-0000-4000-8000-000000000001".into(),
                cwd: "/home/demo/code/mobile-app".into(),
                shell: Some(ProcessRef {
                    pid: 2000,
                    started_ms: 1_700_000_100_000,
                }),
                shell_name: Some("powershell".into()),
                shell_exe: None,
                terminal: Some(terminal()),
                transcript: None,
                session: "boot-1".into(),
                offered: true,
                closed_ms: None,
                resumed_ms: Some(1_700_000_300_000),
            }),
        ];
        for note in notes {
            let json = serde_json::to_string(&note).unwrap();
            assert_eq!(serde_json::from_str::<Note>(&json).unwrap(), note);
        }
    }

    #[test]
    fn the_kind_is_written_as_a_tag() {
        let json = serde_json::to_value(Note::Shell(ShellNote {
            process: ProcessRef {
                pid: 1,
                started_ms: 1,
            },
            shell: "bash".into(),
            cwd: "/tmp".into(),
            terminal: None,
            session: "s".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        }))
        .unwrap();
        assert_eq!(json["kind"], "shell");
    }

    #[test]
    fn a_note_from_an_older_version_has_no_resume_time() {
        let json = r#"{"kind":"agent","process":{"pid":3,"started_ms":3000},"agent":"codex",
            "conversation":"00000000-0000-4000-8000-000000000001","cwd":"/tmp","shell":null,
            "terminal":null,"session":"s"}"#;
        let Note::Agent(note) = serde_json::from_str(json).unwrap() else {
            panic!("not an agent note");
        };
        assert_eq!(note.resumed_ms, None);
        assert_eq!(note.started_ms(), 3000);
    }

    #[test]
    fn fields_from_newer_versions_are_ignored() {
        let json = r#"{"kind":"shell","process":{"pid":1,"started_ms":1},"shell":"zsh",
            "cwd":"/tmp","terminal":null,"session":"s","added_later":42}"#;
        let note: Note = serde_json::from_str(json).unwrap();
        assert!(matches!(
            note,
            Note::Shell(ShellNote { offered: false, .. })
        ));
    }
}
