//! Agents: programs that run in a tab and can resume a conversation, such as
//! Claude Code or Codex. There is one module per agent, and `kaeru hook`
//! runs from each agent's hook when a session starts.

pub mod claude;
pub mod codex;

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::engine::note::{AgentNote, Note};
use crate::engine::rules::SingleWindowClose;
use crate::os;
use crate::procs::ProcInfo;
use crate::procs::system::SystemTable;
use crate::shells::shell_name;
use crate::store::{self, Store};
use crate::terminals::{self, Env};

/// An agent whose hook kaeru understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
}

/// The JSON that an agent's `SessionStart` hook reads on standard input.
/// Claude Code and Codex send the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct HookInput {
    /// The session's id, a UUID.
    session_id: String,
    /// The folder the session runs in.
    cwd: String,
    /// Where the agent keeps the conversation.
    #[serde(default)]
    transcript_path: Option<String>,
    /// Why the session started, such as `startup` or `resume`.
    #[serde(default)]
    source: Option<String>,
}

/// What an agent's hook tells kaeru about a session that starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStart {
    /// The agent's id for the conversation.
    pub session_id: String,
    /// The folder the session runs in.
    pub cwd: String,
    /// Where the agent keeps the conversation, if the hook says.
    pub transcript_path: Option<String>,
}

impl Agent {
    /// Returns the agent's id, which notes store, such as `claude`. It never
    /// changes after a release.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    /// Returns the agent whose id is `id`, as notes store it.
    pub fn from_id(id: &str) -> Option<Agent> {
        [Agent::Claude, Agent::Codex]
            .into_iter()
            .find(|agent| agent.id() == id)
    }

    /// Returns the agent's name, as the picker shows it.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
        }
    }

    /// Returns the file that holds a session's conversation, if there is
    /// one. A session that never got a message has none, and then it starts
    /// fresh.
    pub fn conversation_file(self, note: &AgentNote) -> Option<PathBuf> {
        let recorded = note
            .transcript
            .as_ref()
            .map(PathBuf::from)
            .filter(|path| path.is_file());
        match self {
            Agent::Claude => recorded
                .or_else(|| claude::find_transcript(&claude::config_dir()?, &note.conversation)),
            Agent::Codex => recorded,
        }
    }

    /// Returns the command that brings a session back in its tab. It resumes
    /// the conversation when the conversation's file exists.
    pub fn resume_command(self, note: &AgentNote) -> Vec<String> {
        let exists = self.conversation_file(note).is_some();
        match self {
            Agent::Claude => claude::resume_command(&note.conversation, exists),
            Agent::Codex => codex::resume_command(&note.conversation, exists),
        }
    }

    /// Returns what the hook's input says about the session.
    ///
    /// # Errors
    ///
    /// Fails when the input isn't JSON of the hook's shape, or when its
    /// session id isn't a UUID, which also keeps it safe to put in a command
    /// line.
    fn parse(self, input: &str) -> Result<SessionStart> {
        // Some programs put a byte order mark before what they pipe.
        let input: HookInput = serde_json::from_str(input.trim_start_matches('\u{feff}'))?;
        if !is_uuid(&input.session_id) {
            bail!("not a {} session id: {:?}", self.id(), input.session_id);
        }
        Ok(SessionStart {
            session_id: input.session_id,
            cwd: input.cwd,
            transcript_path: input.transcript_path,
        })
    }

    /// Returns whether a process is this agent's.
    fn is_process(self, process: &ProcInfo) -> bool {
        let command_line = process.command_line.as_deref().unwrap_or_default();
        match self {
            Agent::Claude => claude::is_claude_process(&process.name, command_line),
            Agent::Codex => codex::is_codex_process(&process.name, command_line),
        }
    }

    /// Returns whether a command line starts an interactive session, which
    /// runs in a tab, rather than a one-off run.
    fn is_interactive(self, command_line: &str) -> bool {
        match self {
            Agent::Claude => claude::is_interactive(command_line),
            Agent::Codex => codex::is_interactive(command_line),
        }
    }

    /// Returns the process id of a session from the agent's own records, for
    /// when the hook's process tree doesn't lead to the agent.
    fn registered_pid(self, session_id: &str) -> Option<u32> {
        match self {
            Agent::Claude => claude::registered_pid(&claude::config_dir()?, session_id),
            Agent::Codex => None,
        }
    }
}

/// Returns whether `text` is a UUID: groups of 8, 4, 4, 4 and 12 hex digits.
/// Agents use UUIDs as session ids.
pub fn is_uuid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.chars().all(|c| c.is_ascii_hexdigit())
        })
}

/// Runs an agent's hook, for `kaeru hook <agent>`. It prints nothing and
/// always succeeds, to avoid breaking the agent that runs it. Problems go to
/// the log.
pub fn run_hook(agent: Agent) -> Result<()> {
    let mut bytes = Vec::new();
    if std::io::stdin().read_to_end(&mut bytes).is_err() {
        return Ok(());
    }
    let input = String::from_utf8_lossy(&bytes);
    if let Ok(store) = Store::open()
        && let Err(error) = record(&store, agent, &input)
    {
        store.log(&format!("hook {}: {error:#}", agent.id()));
    }
    Ok(())
}

/// Writes the note of the session that the hook reports, replacing earlier
/// notes of the same conversation, and deletes the notes of closed tabs.
fn record(store: &Store, agent: Agent, input: &str) -> Result<()> {
    let start = agent.parse(input)?;
    let mut table = SystemTable::snapshot();
    let mut lineage = table.lineage(std::process::id());
    let index = match lineage.iter().position(|process| agent.is_process(process)) {
        Some(index) => index,
        None => {
            let pid = agent
                .registered_pid(&start.session_id)
                .context("the agent's process isn't above the hook")?;
            lineage = table.lineage(pid);
            if !lineage
                .first()
                .is_some_and(|process| agent.is_process(process))
            {
                bail!("process {pid} isn't the agent's");
            }
            0
        }
    };
    let from_agent = &lineage[index..];
    let command_line = from_agent[0].command_line.as_deref().unwrap_or_default();
    if !agent.is_interactive(command_line) {
        return Ok(());
    }
    let env: Env = std::env::vars().collect();
    let session = os::session_id()?;
    let Some(new) = agent_note(agent, start, from_agent, &env, &session)? else {
        return Ok(());
    };
    let path = store.save(&Note::Agent(new.clone()))?;
    // A conversation runs in one place at a time, so an earlier note of it,
    // for example from before it was resumed, is done.
    for stored in store.notes() {
        if let Note::Agent(other) = &stored.note
            && other.agent == new.agent
            && other.conversation == new.conversation
            && stored.path != path
        {
            store.remove(&stored);
        }
    }
    store::review(store, &table, &session, SingleWindowClose::default());
    Ok(())
}

/// Returns the note for an agent session, from the lineage that starts at the
/// agent's process, or `None` when the agent doesn't run in a tab of a known
/// terminal.
///
/// # Errors
///
/// Fails when the lineage is empty or the agent's start time can't be read.
fn agent_note(
    agent: Agent,
    start: SessionStart,
    from_agent: &[ProcInfo],
    env: &Env,
    session: &str,
) -> Result<Option<AgentNote>> {
    let process = from_agent
        .first()
        .context("there is no agent process")?
        .to_ref()
        .context("the agent's start time can't be read")?;
    let Some((index, terminal)) = terminals::tab_of(&terminals::all(), env, from_agent) else {
        return Ok(None);
    };
    // The tab's shell is the process that the terminal started, unless that
    // is the agent itself.
    let shell = from_agent.get(index).filter(|_| index > 0);
    Ok(Some(AgentNote {
        process,
        agent: agent.id().into(),
        conversation: start.session_id,
        cwd: start.cwd,
        shell: shell.and_then(ProcInfo::to_ref),
        shell_name: shell.map(|shell| shell_name(&shell.name)),
        terminal: Some(terminal),
        transcript: start.transcript_path,
        session: session.into(),
        offered: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{fake::FakeTable, lineage};

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn start() -> SessionStart {
        SessionStart {
            session_id: ID.into(),
            cwd: r"C:\Users\demo\code\mobile-app".into(),
            transcript_path: None,
        }
    }

    fn tab_env() -> Env {
        Env::from([("WT_SESSION".to_string(), "x".to_string())])
    }

    #[test]
    fn an_agent_in_a_tab_is_linked_to_its_shell() {
        let table = FakeTable::new(&[
            (50, Some(40), "kaeru.exe", Some(5_000)),
            (40, Some(30), "bash.exe", Some(4_000)),
            (30, Some(20), "claude.exe", Some(3_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ]);
        let chain = lineage(&table, 50);
        let index = chain
            .iter()
            .position(|p| Agent::Claude.is_process(p))
            .unwrap();
        let note = agent_note(Agent::Claude, start(), &chain[index..], &tab_env(), "win-1");
        let note = note.unwrap().unwrap();
        assert_eq!(note.process.pid, 30);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(note.shell_name.as_deref(), Some("powershell"));
        assert_eq!(note.terminal.unwrap().process.pid, 10);
        assert_eq!(note.conversation, ID);
    }

    #[test]
    fn an_agent_that_the_terminal_started_has_no_shell() {
        let table = FakeTable::new(&[
            (30, Some(10), "claude.exe", Some(3_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ]);
        let note = agent_note(
            Agent::Claude,
            start(),
            &lineage(&table, 30),
            &tab_env(),
            "win-1",
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.shell, None);
        assert!(note.terminal.is_some());
    }

    #[test]
    fn an_agent_outside_known_terminals_gets_no_note() {
        let table = FakeTable::new(&[
            (30, Some(20), "claude.exe", Some(3_000)),
            (20, None, "powershell.exe", Some(2_000)),
        ]);
        let note = agent_note(
            Agent::Claude,
            start(),
            &lineage(&table, 30),
            &tab_env(),
            "win-1",
        );
        assert!(note.unwrap().is_none());
    }

    #[test]
    fn the_npm_build_of_claude_code_is_recognized() {
        let table = FakeTable::new(&[(30, None, "node.exe", Some(3_000))]).with_command_line(
            30,
            r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js",
        );
        assert!(Agent::Claude.is_process(&lineage(&table, 30)[0]));
    }

    #[test]
    fn hook_input_may_start_with_a_byte_order_mark() {
        let json = format!("\u{feff}{{\"session_id\":\"{ID}\",\"cwd\":\"C:\\\\demo\"}}");
        assert_eq!(Agent::Claude.parse(&json).unwrap().session_id, ID);
    }

    #[test]
    fn parses_session_start_input() {
        let json = format!(
            r#"{{"session_id":"{ID}","transcript_path":"/home/demo/.claude/projects/x/{ID}.jsonl",
                "cwd":"/home/demo/code/mobile-app","hook_event_name":"SessionStart","source":"startup",
                "model":"some-model","permission_mode":"default"}}"#
        );
        for agent in [Agent::Claude, Agent::Codex] {
            let start = agent.parse(&json).unwrap();
            assert_eq!(start.session_id, ID);
            assert_eq!(start.cwd, "/home/demo/code/mobile-app");
            assert!(start.transcript_path.unwrap().ends_with(".jsonl"));
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Agent::Claude.parse("not json").is_err());
        assert!(
            Agent::Codex
                .parse(r#"{"session_id":"x; rm -rf /","cwd":"/"}"#)
                .is_err()
        );
    }

    #[test]
    fn session_ids_are_uuids() {
        assert!(is_uuid(ID));
        assert!(!is_uuid("00000000-0000-4000-8000-00000000000"));
        assert!(!is_uuid("0000000g-0000-4000-8000-000000000001"));
        assert!(!is_uuid(""));
    }

    #[test]
    fn codex_on_windows_is_found_below_its_launcher() {
        // The npm launcher runs in node and starts the native codex.exe, which
        // runs the hook.
        let table = FakeTable::new(&[
            (60, Some(50), "kaeru.exe", Some(6_000)),
            (50, Some(40), "cmd.exe", Some(5_000)),
            (40, Some(30), "codex.exe", Some(4_000)),
            (30, Some(20), "node.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
        .with_command_line(30, r"node C:\npm\node_modules\@openai\codex\bin\codex.js");
        let chain = lineage(&table, 60);
        let index = chain
            .iter()
            .position(|p| Agent::Codex.is_process(p))
            .unwrap();
        let note = agent_note(Agent::Codex, start(), &chain[index..], &tab_env(), "win-1");
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "codex");
        assert_eq!(note.process.pid, 40);
        assert_eq!(note.shell_name.as_deref(), Some("pwsh"));
    }
}
