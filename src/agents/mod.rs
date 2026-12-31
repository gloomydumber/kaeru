//! Agents: programs that run in a tab and can resume a conversation, such as
//! Claude Code or Codex. There is one module per agent, and `kaeru hook`
//! runs from each agent's hook when a session starts, or from the extension
//! that kaeru adds to an agent that runs extensions instead of hooks.

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod gemini;
pub mod oh_my_pi;
pub mod pi;
pub mod qwen;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::engine::note::{AgentNote, Note, ShellNote};
use crate::engine::rules::Liveness;
use crate::os;
use crate::procs::system::SystemTable;
use crate::procs::{self, ProcInfo, ProcessTable};
use crate::shells::shell_name;
use crate::store::{self, Store};
use crate::terminals::{self, Env};

/// An agent whose hook kaeru understands, or that runs kaeru's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Agent {
    Claude,
    Codex,
    Copilot,
    Gemini,
    Qwen,
    Antigravity,
    Pi,
    OhMyPi,
}

/// The JSON that an agent's `SessionStart` hook reads on standard input.
/// The agents send the same fields, under the names that Claude Code gives
/// them, as kaeru's extensions for pi and Oh My Pi do, except Antigravity
/// CLI, which uses camelCase names.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct HookInput {
    /// The session's id, a UUID.
    #[serde(alias = "conversationId")]
    session_id: String,
    /// The folder the session runs in.
    cwd: String,
    /// Where the agent keeps the conversation.
    #[serde(default, alias = "transcriptPath")]
    transcript_path: Option<String>,
    /// Why the session started, such as `startup` or `resume`.
    #[serde(default)]
    source: Option<String>,
    /// The id of the conversation that a subagent's session works for,
    /// which Antigravity CLI sends: the session's own id when it isn't a
    /// subagent's.
    #[serde(default, rename = "rootConversationId")]
    root_conversation_id: Option<String>,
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
    /// Why the session started, such as `startup` or `resume`, if the hook
    /// says.
    pub source: Option<String>,
    /// Whether the session is a subagent's, which runs in the process of the
    /// session that it works for, as Antigravity CLI's subagents do.
    pub subagent: bool,
}

impl Agent {
    /// Returns the agent's id, which notes store, such as `claude`. It never
    /// changes after a release.
    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Copilot => "copilot",
            Agent::Gemini => "gemini",
            Agent::Qwen => "qwen",
            Agent::Antigravity => "antigravity",
            Agent::Pi => "pi",
            Agent::OhMyPi => "oh-my-pi",
        }
    }

    /// Returns the agent whose id is `id`, as notes store it.
    pub fn from_id(id: &str) -> Option<Agent> {
        [
            Agent::Claude,
            Agent::Codex,
            Agent::Copilot,
            Agent::Gemini,
            Agent::Qwen,
            Agent::Antigravity,
            Agent::Pi,
            Agent::OhMyPi,
        ]
        .into_iter()
        .find(|agent| agent.id() == id)
    }

    /// Returns the agent's name, as the picker shows it.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Copilot => "Copilot CLI",
            Agent::Gemini => "Gemini CLI",
            Agent::Qwen => "Qwen Code",
            Agent::Antigravity => "Antigravity CLI",
            Agent::Pi => "pi",
            Agent::OhMyPi => "Oh My Pi",
        }
    }

    /// Returns the file that holds a session's conversation, if there is
    /// one. A session that never got a message has none, and then it starts
    /// fresh. Qwen Code makes the file just before it writes the first
    /// message, so an empty one doesn't count, and Gemini CLI writes it as
    /// soon as a session starts, so its file counts only once the model
    /// answered in it. pi and Oh My Pi can write a file before its first
    /// message too, so theirs counts once it has one.
    pub fn conversation_file(self, note: &AgentNote) -> Option<PathBuf> {
        let recorded = note
            .transcript
            .as_ref()
            .map(PathBuf::from)
            .filter(|path| path.is_file());
        match self {
            Agent::Claude => recorded
                .or_else(|| claude::find_transcript(&claude::config_dir()?, &note.conversation)),
            Agent::Codex => {
                recorded.or_else(|| codex::find_transcript(&codex::home_dir()?, &note.conversation))
            }
            Agent::Copilot => recorded
                .or_else(|| copilot::find_transcript(&copilot::home_dir()?, &note.conversation)),
            Agent::Gemini => recorded
                .filter(|path| gemini::is_resumable(path, &note.conversation))
                .or_else(|| gemini::find_transcript(&gemini::home_dir()?, &note.conversation)),
            Agent::Qwen => recorded
                .filter(|path| qwen::is_resumable(path))
                .or_else(|| qwen::find_transcript(&qwen::runtime_dir()?, &note.conversation)),
            Agent::Antigravity => recorded.or_else(|| {
                let cli_dir = antigravity::cli_dir(&antigravity::home_dir()?);
                antigravity::find_conversation(&cli_dir, &note.conversation)
            }),
            Agent::Pi => recorded
                .filter(|path| pi::has_message(path))
                .or_else(|| pi::find_session(&pi::sessions_dir()?, &note.conversation)),
            Agent::OhMyPi => recorded.filter(|path| pi::has_message(path)).or_else(|| {
                oh_my_pi::sessions_dirs()
                    .iter()
                    .find_map(|dir| pi::find_session(dir, &note.conversation))
            }),
        }
    }

    /// Returns the command that brings a session back in its tab. It resumes
    /// the conversation when the conversation's file exists. With
    /// `keep_effort`, it also sets the effort level that the file says the
    /// session used last, because the agents resume a session at their
    /// default level.
    pub fn resume_command(self, note: &AgentNote, keep_effort: bool) -> Vec<String> {
        let file = self.conversation_file(note);
        let effort = file
            .as_deref()
            .filter(|_| keep_effort)
            .and_then(|file| match self {
                Agent::Claude => claude::last_effort(file),
                Agent::Codex => codex::last_effort(file),
                Agent::Copilot
                | Agent::Gemini
                | Agent::Qwen
                | Agent::Antigravity
                | Agent::Pi
                | Agent::OhMyPi => None,
            });
        let exists = file.is_some();
        let effort = effort.as_deref();
        match self {
            Agent::Claude => claude::resume_command(&note.conversation, exists, effort),
            Agent::Codex => codex::resume_command(&note.conversation, exists, effort),
            Agent::Copilot => copilot::resume_command(&note.conversation, exists),
            Agent::Gemini => gemini::resume_command(&note.conversation, exists),
            Agent::Qwen => qwen::resume_command(&note.conversation, exists),
            Agent::Antigravity => antigravity::resume_command(&note.conversation, exists),
            Agent::Pi => pi::resume_command(
                &note.conversation,
                file.as_deref(),
                pi::sessions_dir().as_deref(),
                &note.cwd,
            ),
            Agent::OhMyPi => oh_my_pi::resume_command(&note.conversation, exists),
        }
    }

    /// Returns what the hook's input says about the session.
    ///
    /// # Errors
    ///
    /// Fails when the input isn't JSON of the hook's shape, when its session
    /// id isn't a UUID, which also keeps it safe to put in a command line, or
    /// when it gives no folder.
    fn parse(self, input: &str) -> Result<SessionStart> {
        // Some programs put a byte order mark before what they pipe.
        let input: HookInput = serde_json::from_str(input.trim_start_matches('\u{feff}'))?;
        if !is_uuid(&input.session_id) {
            bail!("not a {} session id: {:?}", self.id(), input.session_id);
        }
        // Antigravity CLI sends no folder for a conversation outside a
        // workspace, which then has no folder to come back in.
        if input.cwd.is_empty() {
            bail!("no folder for {} session {}", self.id(), input.session_id);
        }
        // Copilot CLI sends no transcript path. The hook runs with Copilot
        // CLI's environment, so its folder here is the session's own, even
        // when COPILOT_HOME is set only for that session.
        // Qwen Code sends an empty path when it doesn't record conversations.
        let transcript_path = input
            .transcript_path
            .filter(|path| !path.is_empty())
            .or_else(|| match self {
                Agent::Copilot => copilot::home_dir()
                    .map(|home| copilot::transcript_path(&home, &input.session_id))
                    .map(|path| path.display().to_string()),
                Agent::Claude
                | Agent::Codex
                | Agent::Gemini
                | Agent::Qwen
                | Agent::Antigravity
                | Agent::Pi
                | Agent::OhMyPi => None,
            });
        let subagent = input
            .root_conversation_id
            .is_some_and(|root| !root.is_empty() && root != input.session_id);
        Ok(SessionStart {
            session_id: input.session_id,
            cwd: input.cwd,
            transcript_path,
            source: input.source,
            subagent,
        })
    }

    /// Returns whether a process is this agent's.
    fn is_process(self, process: &ProcInfo) -> bool {
        let command_line = process.command_line.as_deref().unwrap_or_default();
        match self {
            Agent::Claude => claude::is_claude_process(&process.name, command_line),
            Agent::Codex => codex::is_codex_process(&process.name, command_line),
            Agent::Copilot => copilot::is_copilot_process(&process.name, command_line),
            Agent::Gemini => gemini::is_gemini_process(&process.name, &process.arguments),
            Agent::Qwen => qwen::is_qwen_process(&process.name, &process.arguments),
            Agent::Antigravity => antigravity::is_agy_process(&process.name, &process.arguments),
            Agent::Pi => pi::is_pi_process(&process.name, &process.arguments),
            Agent::OhMyPi => oh_my_pi::is_omp_process(&process.name, &process.arguments),
        }
    }

    /// Returns whether the agent's process runs an interactive session,
    /// which runs in a tab, rather than a one-off run.
    fn is_interactive(self, process: &ProcInfo) -> bool {
        match self {
            Agent::Claude => {
                claude::is_interactive(process.command_line.as_deref().unwrap_or_default())
            }
            Agent::Codex => codex::is_interactive(&process.arguments),
            Agent::Copilot => {
                copilot::is_interactive(process.command_line.as_deref().unwrap_or_default())
            }
            Agent::Gemini => gemini::is_interactive(&process.arguments),
            Agent::Qwen => qwen::is_interactive(&process.arguments),
            Agent::Antigravity => antigravity::is_interactive(&process.arguments),
            Agent::Pi => pi::is_interactive(&process.arguments),
            Agent::OhMyPi => oh_my_pi::is_interactive(&process.arguments),
        }
    }

    /// Returns the process id of a session from the agent's own records, for
    /// when the hook's process tree doesn't lead to the agent.
    fn registered_pid(self, session_id: &str) -> Option<u32> {
        match self {
            Agent::Claude => claude::registered_pid(&claude::config_dir()?, session_id),
            Agent::Codex
            | Agent::Copilot
            | Agent::Gemini
            | Agent::Qwen
            | Agent::Antigravity
            | Agent::Pi
            | Agent::OhMyPi => None,
        }
    }
}

/// Returns the folder that an environment variable names, reading a `~` at
/// its start as the home folder, as Qwen Code and pi do. `None` when the
/// variable isn't set or is empty.
fn folder_from(variable: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    let variable = variable.filter(|value| !value.is_empty())?;
    match variable.to_str().and_then(|value| value.strip_prefix('~')) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            Some(home?.join(rest.trim_start_matches(['/', '\\'])))
        }
        _ => Some(PathBuf::from(variable)),
    }
}

/// Returns the script that a Node.js process runs, for an agent that is a
/// Node.js program: the first argument that isn't an option of node's.
fn node_script(arguments: &[String]) -> Option<&str> {
    arguments
        .iter()
        .skip(1) // node itself
        .map(String::as_str)
        .find(|argument| !argument.starts_with('-'))
}

/// Returns the last part of a path, after its last slash or backslash.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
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

/// Runs an agent's hook, for `kaeru hook <agent>`. It always succeeds, to
/// avoid breaking the agent that runs it, and prints nothing, except `{}`
/// for Antigravity CLI, which reads what a hook prints as JSON. Problems go
/// to the log.
pub fn run_hook(agent: Agent) -> Result<()> {
    let mut bytes = Vec::new();
    if std::io::stdin().read_to_end(&mut bytes).is_ok()
        && let Ok(store) = Store::open()
        && let Err(error) = record(&store, agent, &String::from_utf8_lossy(&bytes))
    {
        store.log(&format!("hook {}: {error:#}", agent.id()));
    }
    if agent == Agent::Antigravity {
        let _ = writeln!(std::io::stdout(), "{{}}");
    }
    Ok(())
}

/// Writes the note of the session that the hook reports, replacing earlier
/// notes of the same conversation, and reviews the notes.
fn record(store: &Store, agent: Agent, input: &str) -> Result<()> {
    let start = agent.parse(input)?;
    // A subagent runs in the process of the session that it works for, so
    // its note would take the place of that session's.
    if start.subagent {
        return Ok(());
    }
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
    let session = os::session_id()?;
    let new = if agent == Agent::Codex && codex::is_shared_server(&from_agent[0].arguments) {
        server_session_note(store, start, &mut table, &session)
    } else if agent.is_interactive(&from_agent[0]) {
        let env: Env = std::env::vars().collect();
        let shells = shell_notes(store);
        let named = named_shell(&env, &shells, &table);
        agent_note(
            agent,
            start,
            from_agent,
            &env,
            &session,
            &shells,
            named.as_ref(),
        )?
    } else {
        None
    };
    let Some(new) = new else {
        return Ok(());
    };
    let (path, new) = save_agent_note(store, new)?;
    forget_earlier_notes(store, &new, &path);
    crate::install::adopt::refresh(store, &mut table);
    store::review(store, &table, &session, &store.config());
    Ok(())
}

/// Records the agent session that this tab resumes, for `kaeru shell
/// resume`, which a tab that kaeru reopens runs in the session's folder just
/// before it resumes the session. It prints nothing and always succeeds, so
/// that the tab goes on to resume the session. Problems go to the log.
pub fn run_resumed(agent: Agent, session_id: &str) -> Result<()> {
    if let Ok(store) = Store::open() {
        let cwd = std::env::current_dir()
            .map(|cwd| cwd.display().to_string())
            .unwrap_or_default();
        if let Err(error) = record_resumed(&store, agent, session_id, &cwd, None) {
            store.log(&format!("shell resume {}: {error:#}", agent.id()));
        }
    }
    Ok(())
}

/// Writes the note of a session that kaeru resumes in the tab that it runs
/// in, before the agent starts, and deletes the earlier notes of the same
/// conversation. The agent's hook writes the session's note once it runs,
/// which Codex does only at the session's first message, so without this,
/// the tab would come back as a plain shell if its terminal closed before
/// then. `transcript` is the conversation's file, or `None` to look it up.
///
/// # Errors
///
/// Fails when the session id isn't a UUID, when kaeru doesn't run in a tab
/// of a known terminal, or when the note can't be written.
pub fn record_resumed(
    store: &Store,
    agent: Agent,
    conversation: &str,
    cwd: &str,
    transcript: Option<String>,
) -> Result<()> {
    if !is_uuid(conversation) {
        bail!("not a {} session id: {conversation:?}", agent.id());
    }
    let mut table = SystemTable::snapshot();
    let lineage = table.lineage(std::process::id());
    let env: Env = std::env::vars().collect();
    let session = os::session_id()?;
    let shells = shell_notes(store);
    let named = named_shell(&env, &shells, &table);
    let start = SessionStart {
        session_id: conversation.to_string(),
        cwd: cwd.to_string(),
        transcript_path: transcript,
        source: None,
        subagent: false,
    };
    let mut note = agent_note(
        agent,
        start,
        &lineage,
        &env,
        &session,
        &shells,
        named.as_ref(),
    )?
    .and_then(|note| as_resumed(note, &shells, store::now_ms()))
    .context("kaeru doesn't run in a tab of a known terminal")?;
    if note.transcript.is_none() {
        note.transcript = agent
            .conversation_file(&note)
            .map(|file| file.display().to_string());
    }
    let path = store.save(&Note::Agent(note.clone()))?;
    forget_earlier_notes(store, &note, &path);
    Ok(())
}

/// Returns the note of a session that kaeru resumes, from the note that
/// [`agent_note`] makes from kaeru's own lineage, in which kaeru's process
/// stands in for the agent's: the agent hasn't started yet, so the tab's
/// shell is the note's process, and the note records when kaeru resumed the
/// session. The tab's terminal is the one that the shell's own note knows,
/// with the tab's id, when there is one. `None` when the note has no shell.
fn as_resumed(mut note: AgentNote, shells: &[ShellNote], now_ms: u64) -> Option<AgentNote> {
    let shell = note.shell?;
    note.process = shell;
    note.resumed_ms = Some(now_ms);
    if let Some(terminal) = shells
        .iter()
        .find(|noted| noted.process == shell)
        .and_then(|noted| noted.terminal.clone())
    {
        note.terminal = Some(terminal);
    }
    Some(note)
}

/// Deletes the notes of `note`'s conversation other than the one at `path`.
/// A conversation runs in one place at a time, so an earlier note of it,
/// for example from before it was resumed, is done.
fn forget_earlier_notes(store: &Store, note: &AgentNote, path: &Path) {
    for stored in store.notes() {
        if let Note::Agent(other) = &stored.note
            && other.agent == note.agent
            && other.conversation == note.conversation
            && stored.path != path
        {
            store.remove(&stored);
        }
    }
}

/// Returns the shell notes in the store.
fn shell_notes(store: &Store) -> Vec<ShellNote> {
    store
        .notes()
        .into_iter()
        .filter_map(|stored| match stored.note {
            Note::Shell(shell) => Some(shell),
            Note::Agent(_) => None,
        })
        .collect()
}

/// Returns the tab's shell that the bash snippet names in [`SHELL_PID_VAR`],
/// when it still runs, with its executable.
fn named_shell(env: &Env, shells: &[ShellNote], table: &dyn ProcessTable) -> Option<NamedShell> {
    let pid = env.get(SHELL_PID_VAR)?.parse::<u32>().ok()?;
    // The note of a closed tab can have the same process id.
    let shell = shells.iter().find(|shell| {
        shell.process.pid == pid && procs::liveness(table, &shell.process) == Liveness::Running
    })?;
    Some(NamedShell {
        note: shell.clone(),
        exe: table
            .get(shell.process.pid)
            .and_then(|process| process.exe)
            .map(|exe| exe.display().to_string()),
    })
}

/// The variable in which the bash snippet names the process id of the tab's
/// shell, for the programs that run in the tab.
const SHELL_PID_VAR: &str = "KAERU_SHELL_PID";

/// The tab's shell that the bash snippet names in [`SHELL_PID_VAR`], with
/// its executable. An agent that runs through `winpty` in mintty, as Claude
/// Code often does there, has a lineage that ends at `winpty`, because MSYS
/// starts `winpty` with a fork, so the variable is how the hook finds the
/// tab.
struct NamedShell {
    /// The shell's note.
    note: ShellNote,
    /// The shell's executable, if it can be read.
    exe: Option<String>,
}

/// Saves an agent's note, and returns where it went and the note as saved.
/// A later note of the same agent process keeps the folder of the first one.
/// An agent can change folders while it runs, as Claude Code does when it
/// changes directory, and it reports the new folder at its next
/// `SessionStart`, such as after it compacts the conversation. Its tab still
/// comes back in the folder the session started in.
///
/// # Errors
///
/// Fails when the note can't be written.
fn save_agent_note(store: &Store, mut note: AgentNote) -> Result<(PathBuf, AgentNote)> {
    if let Ok(Note::Agent(earlier)) = store.read(&store.path_of(&Note::Agent(note.clone()))) {
        note.cwd = earlier.cwd;
    }
    let path = store.save(&Note::Agent(note.clone()))?;
    Ok((path, note))
}

/// Returns the note for an agent session, from the lineage that starts at the
/// agent's process, or `None` when the agent doesn't run in a tab of a known
/// terminal. When the lineage doesn't reach the terminal, the tab is the one
/// of the nearest process above the agent that has a note in `shells`, as
/// [`terminals::tab_or_noted`] decides.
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
    shells: &[ShellNote],
    named: Option<&NamedShell>,
) -> Result<Option<AgentNote>> {
    let process = from_agent
        .first()
        .context("there is no agent process")?
        .to_ref()
        .context("the agent's start time can't be read")?;
    let (shell, shell_name, shell_exe, terminal) =
        match terminals::tab_or_noted(&terminals::all(), env, from_agent, shells) {
            Some((index, terminal)) => {
                // The tab's shell is the process that the terminal started,
                // unless that is the agent itself.
                let shell = from_agent.get(index).filter(|_| index > 0);
                (
                    shell.and_then(ProcInfo::to_ref),
                    shell.map(|shell| shell_name(&shell.name)),
                    shell
                        .and_then(|shell| shell.exe.as_ref())
                        .map(|exe| exe.display().to_string()),
                    terminal,
                )
            }
            None => {
                let Some(named) = named else {
                    return Ok(None);
                };
                let Some(terminal) = named.note.terminal.clone() else {
                    return Ok(None);
                };
                (
                    Some(named.note.process),
                    Some(named.note.shell.clone()),
                    named.exe.clone(),
                    terminal,
                )
            }
        };
    Ok(Some(AgentNote {
        process,
        agent: agent.id().into(),
        conversation: start.session_id,
        cwd: start.cwd,
        shell,
        shell_name,
        shell_exe,
        terminal: Some(terminal),
        transcript: start.transcript_path,
        session: session.into(),
        offered: false,
        closed_ms: None,
        resumed_ms: None,
    }))
}

/// Returns the note for a Codex session that Codex's shared server runs, or
/// `None` when kaeru can't tell which tab shows it. The server runs the hook,
/// so the hook's process tree doesn't lead to the tab. kaeru looks for the
/// Codex window that shows the session instead, as [`codex::window_of`]
/// decides, and then for the tab that the window runs in. When it can't be
/// sure, it says why in the log, unless it placed the session before.
fn server_session_note(
    store: &Store,
    start: SessionStart,
    table: &mut SystemTable,
    session: &str,
) -> Option<AgentNote> {
    let found = table.find(codex::may_be_codex);
    let windows = codex_windows(table, &found);
    let from_window = start
        .transcript_path
        .as_deref()
        .and_then(first_line)
        .is_none_or(|line| codex::created_by_a_window(&line));
    let server_session = codex::ServerSession {
        id: &start.session_id,
        cwd: &start.cwd,
        source: start.source.as_deref(),
        from_window,
    };
    let listed: Vec<codex::Window> = windows
        .iter()
        .map(|(window, _)| as_window(window))
        .collect();
    let (index, exact) = match codex::window_of(&server_session, &listed) {
        codex::Shown::In { window, exact } => (window, exact),
        codex::Shown::Unsure(reason) => {
            if !is_placed(store, table, &start.session_id) {
                store.log(&format!(
                    "hook codex: kaeru can't tell which tab shows session {}, because \
                     {reason}. Starting Codex with --no-daemon makes this exact.",
                    start.session_id
                ));
            }
            return None;
        }
        codex::Shown::Nowhere => return None,
    };
    // A guess never moves a session that kaeru placed before.
    if !exact && is_placed(store, table, &start.session_id) {
        return None;
    }
    let (window, lineage) = &windows[index];
    let shells = shell_notes(store);
    let shell = tab_shell(lineage, &shells)?;
    Some(AgentNote {
        process: window.to_ref()?,
        agent: Agent::Codex.id().into(),
        conversation: start.session_id,
        cwd: start.cwd,
        shell_exe: lineage
            .iter()
            .find(|process| process.pid == shell.process.pid)
            .and_then(|process| process.exe.as_ref())
            .map(|exe| exe.display().to_string()),
        shell: Some(shell.process),
        shell_name: Some(shell.shell.clone()),
        terminal: shell.terminal.clone(),
        transcript: start.transcript_path,
        session: session.into(),
        offered: false,
        closed_ms: None,
        resumed_ms: None,
    })
}

/// Returns the Codex windows that run on this computer, each with its
/// lineage, from the processes that may be Codex. Codex's npm launcher and
/// the native executable that it starts are one window, so a window that is
/// an ancestor of another one is left out.
pub fn codex_windows(
    table: &dyn ProcessTable,
    found: &[ProcInfo],
) -> Vec<(ProcInfo, Vec<ProcInfo>)> {
    let windows: Vec<(ProcInfo, Vec<ProcInfo>)> = found
        .iter()
        .filter(|process| {
            codex::is_codex_process(
                &process.name,
                process.command_line.as_deref().unwrap_or_default(),
            ) && codex::is_interactive(&process.arguments)
                && !codex::is_shared_server(&process.arguments)
        })
        .map(|process| (process.clone(), procs::lineage(table, process.pid)))
        .collect();
    windows
        .iter()
        .filter(|(window, _)| {
            !windows.iter().any(|(other, lineage)| {
                other.pid != window.pid && lineage.iter().any(|process| process.pid == window.pid)
            })
        })
        .cloned()
        .collect()
}

/// Returns what [`codex::window_of`] needs to know about a Codex window.
pub fn as_window(window: &ProcInfo) -> codex::Window {
    codex::Window {
        started_ms: window.started_ms.unwrap_or(0),
        arguments: window.arguments.clone(),
        folder: codex::window_folder(&window.arguments, window.cwd.as_deref())
            .map(|folder| folder.display().to_string()),
    }
}

/// Returns the note of the tab that a lineage runs in: the first process in
/// it that a shell note names.
fn tab_shell<'a>(lineage: &[ProcInfo], shells: &'a [ShellNote]) -> Option<&'a ShellNote> {
    lineage
        .iter()
        .find_map(|process| shells.iter().find(|shell| process.is(&shell.process)))
}

/// Returns whether a note places this Codex session in a window that still
/// runs.
fn is_placed(store: &Store, table: &dyn ProcessTable, conversation: &str) -> bool {
    store.notes().iter().any(|stored| match &stored.note {
        Note::Agent(note) => {
            note.agent == Agent::Codex.id()
                && note.conversation == conversation
                && procs::liveness(table, &note.process) == Liveness::Running
        }
        Note::Shell(_) => false,
    })
}

/// Returns the first line of a file, or `None` when it can't be read.
fn first_line(path: &str) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    BufReader::new(file).lines().next()?.ok()
}

/// How far from its end kaeru reads a conversation file, at most, to find
/// what the session did last, so that a long file can't hold up the tabs
/// that come back.
const READ_FROM_END: u64 = 16 * 1024 * 1024;

/// How much of a file [`find_from_end`] reads first. Each later read is
/// twice as long, so that a long line is read in few steps.
const FIRST_READ: u64 = 64 * 1024;

/// Returns what `find` gives for the last line of a file that it gives
/// something for, trying the lines from the file's end. Agents add each
/// record of a conversation at the end of its file, so this finds the latest
/// record without reading a long file whole. It reads at most
/// [`READ_FROM_END`] bytes, and gives `None` when the file can't be read.
pub fn find_from_end<T>(path: &Path, find: impl FnMut(&str) -> Option<T>) -> Option<T> {
    find_in_last_bytes(path, FIRST_READ, READ_FROM_END, find)
}

/// Does the work of [`find_from_end`], reading `first_read` bytes first and
/// at most `limit` bytes in all.
fn find_in_last_bytes<T>(
    path: &Path,
    first_read: u64,
    limit: u64,
    mut find: impl FnMut(&str) -> Option<T>,
) -> Option<T> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let stop = length.saturating_sub(limit);
    let mut end = length;
    let mut read = first_read.max(1);
    // The start of the line that the bytes read last began inside, with its
    // newline.
    let mut rest = Vec::new();
    while end > stop {
        let start = end.saturating_sub(read).max(stop);
        let mut bytes = vec![0; usize::try_from(end - start).ok()?];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        bytes.extend_from_slice(&rest);
        // The bytes before the first newline may be the end of a line that
        // starts before them, unless they start the file.
        let whole = if start == 0 {
            0
        } else {
            bytes
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(bytes.len(), |newline| newline + 1)
        };
        for line in bytes[whole..].split(|&byte| byte == b'\n').rev() {
            if let Ok(line) = std::str::from_utf8(line)
                && let Some(found) = find(line.trim_end_matches('\r'))
            {
                return Some(found);
            }
        }
        bytes.truncate(whole);
        rest = bytes;
        end = start;
        read = read.saturating_mul(2);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::note::{ProcessRef, TerminalRef};
    use crate::engine::rules::TerminalShape;
    use crate::procs::{fake::FakeTable, lineage};

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn start() -> SessionStart {
        SessionStart {
            session_id: ID.into(),
            cwd: r"C:\Users\demo\code\mobile-app".into(),
            transcript_path: None,
            source: Some("startup".into()),
            subagent: false,
        }
    }

    /// Codex in a tab of Windows Terminal (10): the tab's shell (20), Codex's
    /// npm launcher (30) and the window it starts (40). Codex's shared server
    /// (50) has no parent, and a one-off run (60) runs in the same tab.
    fn codex_table() -> FakeTable {
        FakeTable::new(&[
            (10, None, "WindowsTerminal.exe", Some(1_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (30, Some(20), "node.exe", Some(3_000)),
            (40, Some(30), "codex.exe", Some(3_000)),
            (50, None, "codex.exe", Some(500)),
            (60, Some(20), "codex.exe", Some(4_000)),
        ])
        .with_command_line(30, r"node C:\npm\node_modules\@openai\codex\bin\codex.js")
        .with_arguments(40, &["codex.exe"])
        .with_arguments(
            50,
            &[
                "codex.exe",
                "app-server",
                "--listen",
                "unix://",
                "--managed-daemon",
            ],
        )
        .with_arguments(60, &["codex.exe", "exec", "fix the tests"])
        .with_cwd(40, r"C:\Users\demo\code\mobile-app")
    }

    #[test]
    fn a_codex_window_is_found_once_and_the_server_is_not_one() {
        let table = codex_table();
        let windows = codex_windows(&table, &table.processes());
        let pids: Vec<u32> = windows.iter().map(|(window, _)| window.pid).collect();
        assert_eq!(pids, [40]);
        let window = as_window(&windows[0].0);
        assert_eq!(
            window.folder.as_deref(),
            Some(r"C:\Users\demo\code\mobile-app")
        );
    }

    #[test]
    fn a_window_is_in_the_tab_whose_shell_it_runs_under() {
        let table = codex_table();
        let windows = codex_windows(&table, &table.processes());
        let shell = |pid, started_ms| ShellNote {
            process: crate::engine::note::ProcessRef { pid, started_ms },
            shell: "powershell".into(),
            cwd: r"C:\Users\demo".into(),
            terminal: None,
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        };
        let shells = [shell(70, 7_000), shell(20, 2_000)];
        let found = tab_shell(&windows[0].1, &shells).unwrap();
        assert_eq!(found.process.pid, 20);
        assert!(tab_shell(&windows[0].1, &shells[..1]).is_none());
    }

    fn tab_env() -> Env {
        Env::from([("WT_SESSION".to_string(), "x".to_string())])
    }

    #[test]
    fn a_later_note_of_an_agent_keeps_the_folder_it_started_in() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        let note = |pid, cwd: &str| AgentNote {
            process: crate::engine::note::ProcessRef {
                pid,
                started_ms: 3_000,
            },
            agent: Agent::Claude.id().into(),
            conversation: ID.into(),
            cwd: cwd.into(),
            shell: None,
            shell_name: None,
            shell_exe: None,
            terminal: None,
            transcript: None,
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        };
        let started_in = r"C:\Users\demo\code";
        save_agent_note(&store, note(30, started_in)).unwrap();
        // Claude Code moved to a subfolder, then compacted the conversation.
        let (path, saved) =
            save_agent_note(&store, note(30, r"C:\Users\demo\code\web-ui")).unwrap();
        assert_eq!(saved.cwd, started_in);
        let Ok(Note::Agent(on_disk)) = store.read(&path) else {
            panic!("the agent's note is on disk");
        };
        assert_eq!(on_disk.cwd, started_in);
        // Another process, such as the conversation resumed in another tab,
        // starts in its own folder.
        let elsewhere = r"C:\Users\demo\code\api-server";
        let (_, resumed) = save_agent_note(&store, note(31, elsewhere)).unwrap();
        assert_eq!(resumed.cwd, elsewhere);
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
        let note = agent_note(
            Agent::Claude,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.process.pid, 30);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(note.shell_name.as_deref(), Some("powershell"));
        assert_eq!(note.terminal.unwrap().process.pid, 10);
        assert_eq!(note.conversation, ID);
    }

    #[test]
    fn a_session_that_kaeru_resumes_is_noted_for_its_tab_before_the_agent_starts() {
        // A reopened tab's PowerShell runs kaeru shell resume, then Codex.
        let table = FakeTable::new(&[
            (50, Some(20), "kaeru.exe", Some(5_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ]);
        let chain = lineage(&table, 50);
        let shell = ProcessRef {
            pid: 20,
            started_ms: 2_000,
        };
        let mut terminal = agent_note(
            Agent::Codex,
            start(),
            &chain,
            &tab_env(),
            "win-1",
            &[],
            None,
        )
        .unwrap()
        .unwrap()
        .terminal
        .unwrap();
        terminal.tab_id = Some("00000000-0000-4000-8000-00000000000a".into());
        let shell_note = ShellNote {
            process: shell,
            shell: "powershell".into(),
            cwd: r"C:\Users\demo\code".into(),
            terminal: Some(terminal),
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        };
        let shells = [shell_note];
        let note = agent_note(
            Agent::Codex,
            start(),
            &chain,
            &tab_env(),
            "win-1",
            &shells,
            None,
        )
        .unwrap()
        .and_then(|note| as_resumed(note, &shells, 6_000))
        .unwrap();
        assert_eq!(note.process, shell, "the tab's shell stands for the agent");
        assert_eq!(note.shell, Some(shell));
        assert_eq!(note.resumed_ms, Some(6_000));
        assert_eq!(note.started_ms(), 6_000);
        assert_eq!(note.agent, "codex");
        assert_eq!(note.conversation, ID);
        let terminal = note.terminal.unwrap();
        assert_eq!(terminal.process.pid, 10);
        assert_eq!(
            terminal.tab_id.as_deref(),
            Some("00000000-0000-4000-8000-00000000000a"),
            "the shell's note knows the tab best"
        );
    }

    #[test]
    fn an_agent_in_a_mintty_window_is_linked_through_its_shell_s_note() {
        // Windows doesn't know the parent of mintty's bash, so the lineage
        // ends there, after the bash that bash forked to start the agent.
        let table = FakeTable::new(&[
            (30, Some(25), "claude.exe", Some(3_000)),
            (25, Some(20), "bash.exe", Some(2_500)),
            (20, None, "bash.exe", Some(2_000)),
        ]);
        let shell = ShellNote {
            process: ProcessRef {
                pid: 20,
                started_ms: 2_000,
            },
            shell: "bash".into(),
            cwd: r"C:\Users\demo\code\api-server".into(),
            terminal: Some(TerminalRef {
                adapter: "mintty".into(),
                process: ProcessRef {
                    pid: 10,
                    started_ms: 1_000,
                },
                shape: TerminalShape::SingleWindow,
                tab_id: None,
                window: None,
                profile: None,
                exe: None,
            }),
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        };
        let chain = lineage(&table, 30);
        let note = agent_note(
            Agent::Claude,
            start(),
            &chain,
            &Env::new(),
            "win-1",
            &[],
            None,
        );
        assert!(note.unwrap().is_none(), "no terminal without the note");
        let note = agent_note(
            Agent::Claude,
            start(),
            &chain,
            &Env::new(),
            "win-1",
            std::slice::from_ref(&shell),
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(note.shell_name.as_deref(), Some("bash"));
        assert_eq!(note.terminal.unwrap().adapter, "mintty");
        // Through winpty, the lineage ends before the shell, and the shell
        // that the snippet names is the tab.
        let table = FakeTable::new(&[
            (30, Some(25), "claude.exe", Some(3_000)),
            (25, Some(24), "winpty-agent.exe", Some(2_600)),
            (24, None, "winpty.exe", Some(2_500)),
        ]);
        let named = NamedShell {
            note: shell.clone(),
            exe: Some(r"C:\Program Files\Git\usr\bin\bash.exe".into()),
        };
        let chain = lineage(&table, 30);
        let note = agent_note(
            Agent::Claude,
            start(),
            &chain,
            &Env::new(),
            "win-1",
            std::slice::from_ref(&shell),
            Some(&named),
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(note.shell_exe, named.exe);
        assert_eq!(note.terminal.unwrap().adapter, "mintty");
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
            &[],
            None,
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
            &[],
            None,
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

    /// Returns the note of a session of `agent` whose conversation is in
    /// `transcript`.
    fn session_note(agent: Agent, transcript: &Path) -> AgentNote {
        AgentNote {
            process: ProcessRef {
                pid: 30,
                started_ms: 3_000,
            },
            agent: agent.id().into(),
            conversation: ID.into(),
            cwd: r"C:\Users\demo\code\mobile-app".into(),
            shell: None,
            shell_name: None,
            shell_exe: None,
            terminal: None,
            transcript: Some(transcript.display().to_string()),
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        }
    }

    #[test]
    fn a_session_comes_back_at_its_last_effort_unless_the_option_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("claude.jsonl");
        std::fs::write(
            &claude,
            r#"{"type":"assistant","isSidechain":false,"effort":"max"}"#,
        )
        .unwrap();
        let note = session_note(Agent::Claude, &claude);
        assert_eq!(
            Agent::Claude.resume_command(&note, true),
            ["claude", "--resume", ID, "--effort", "max"]
        );
        assert_eq!(
            Agent::Claude.resume_command(&note, false),
            ["claude", "--resume", ID]
        );
        let codex = dir.path().join("codex.jsonl");
        std::fs::write(
            &codex,
            r#"{"type":"turn_context","payload":{"model":"some-model","effort":"high"}}"#,
        )
        .unwrap();
        let note = session_note(Agent::Codex, &codex);
        assert_eq!(
            Agent::Codex.resume_command(&note, true),
            ["codex", "resume", "-c", "model_reasoning_effort=high", ID]
        );
        assert_eq!(
            Agent::Codex.resume_command(&note, false),
            ["codex", "resume", ID]
        );
        // Copilot CLI's sessions come back at its default level.
        let note = session_note(Agent::Copilot, &codex);
        assert_eq!(
            Agent::Copilot.resume_command(&note, true),
            ["copilot", "--resume", ID]
        );
    }

    #[test]
    fn a_gemini_session_is_resumed_once_the_model_answered_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session-1970-01-01T00-00-00000000.jsonl");
        let first = format!(r#"{{"sessionId":"{ID}","projectHash":"x","kind":"main"}}"#);
        std::fs::write(&file, format!("{first}\n")).unwrap();
        let note = session_note(Agent::Gemini, &file);
        assert_eq!(Agent::Gemini.resume_command(&note, true), ["gemini"]);
        let answer = r#"{"id":"2","type":"gemini","content":"Hello."}"#;
        std::fs::write(&file, format!("{first}\n{answer}\n")).unwrap();
        assert_eq!(
            Agent::Gemini.resume_command(&note, true),
            ["gemini", "--resume", ID]
        );
    }

    #[test]
    fn a_qwen_session_is_resumed_once_its_file_has_something_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("{ID}.jsonl"));
        std::fs::write(&file, "").unwrap();
        let note = session_note(Agent::Qwen, &file);
        assert_eq!(Agent::Qwen.resume_command(&note, true), ["qwen"]);
        std::fs::write(&file, "{}\n").unwrap();
        assert_eq!(
            Agent::Qwen.resume_command(&note, true),
            ["qwen", "--resume", ID]
        );
    }

    #[test]
    fn a_pi_session_is_resumed_once_it_has_a_message() {
        // The file isn't in pi's own folder of sessions, so pi resumes it
        // from the file.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("time_{ID}.jsonl"));
        let header = format!(r#"{{"type":"session","id":"{ID}"}}"#);
        std::fs::write(&file, format!("{header}\n")).unwrap();
        let note = session_note(Agent::Pi, &file);
        assert_eq!(Agent::Pi.resume_command(&note, true), ["pi"]);
        let message = r#"{"type":"message","message":{"role":"user"}}"#;
        std::fs::write(&file, format!("{header}\n{message}\n")).unwrap();
        assert_eq!(
            Agent::Pi.resume_command(&note, true),
            ["pi", "--session", &file.display().to_string()]
        );
    }

    #[test]
    fn an_oh_my_pi_session_is_resumed_once_it_has_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("time_{ID}.jsonl"));
        let start = format!(
            r#"{{"type":"title"}}
{{"type":"session","id":"{ID}"}}"#
        );
        std::fs::write(&file, format!("{start}\n")).unwrap();
        let note = session_note(Agent::OhMyPi, &file);
        assert_eq!(Agent::OhMyPi.resume_command(&note, true), ["omp"]);
        let message = r#"{"type":"message","message":{"role":"assistant"}}"#;
        std::fs::write(&file, format!("{start}\n{message}\n")).unwrap();
        assert_eq!(
            Agent::OhMyPi.resume_command(&note, true),
            ["omp", "--resume", ID]
        );
    }

    #[test]
    fn an_antigravity_conversation_is_resumed_once_its_transcript_exists() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("transcript.jsonl");
        let note = session_note(Agent::Antigravity, &file);
        assert_eq!(Agent::Antigravity.resume_command(&note, true), ["agy"]);
        std::fs::write(&file, "{}\n").unwrap();
        assert_eq!(
            Agent::Antigravity.resume_command(&note, true),
            ["agy", "--conversation", ID]
        );
    }

    #[test]
    fn the_last_line_that_fits_is_found_from_the_end_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lines.jsonl");
        // Lines longer and shorter than the first read, a Windows line end,
        // and a last line without a newline, as while an agent writes it.
        let text = "a1\nb-long-line-0123456789\na2\nc\nb2\r\na3";
        std::fs::write(&path, text).unwrap();
        let starting = |prefix: &'static str| {
            move |line: &str| line.starts_with(prefix).then(|| line.to_string())
        };
        for first_read in [1, 3, 7, 64, 1024] {
            let find = |prefix| find_in_last_bytes(&path, first_read, 1024, starting(prefix));
            assert_eq!(find("a").as_deref(), Some("a3"));
            assert_eq!(find("b").as_deref(), Some("b2"));
            assert_eq!(find("b-").as_deref(), Some("b-long-line-0123456789"));
            assert_eq!(find("a1").as_deref(), Some("a1"));
            assert_eq!(find("z"), None);
        }
        // Only the lines that start within the limit count.
        let limit = "2\nc\nb2\r\na3".len() as u64;
        for first_read in [1, 3, 64] {
            let find = |prefix| find_in_last_bytes(&path, first_read, limit, starting(prefix));
            assert_eq!(find("c").as_deref(), Some("c"));
            assert_eq!(find("a2"), None);
            assert_eq!(find("2"), None);
        }
        assert_eq!(
            find_from_end(&dir.path().join("missing.jsonl"), starting("a")),
            None
        );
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
        for agent in [Agent::Claude, Agent::Codex, Agent::Gemini, Agent::Qwen] {
            let start = agent.parse(&json).unwrap();
            assert_eq!(start.session_id, ID);
            assert_eq!(start.cwd, "/home/demo/code/mobile-app");
            assert_eq!(start.source.as_deref(), Some("startup"));
            assert!(start.transcript_path.unwrap().ends_with(".jsonl"));
        }
    }

    #[test]
    fn copilot_input_gets_the_transcript_path_that_copilot_does_not_send() {
        let json = format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"{ID}",
                "timestamp":"1970-01-01T00:00:00.000Z","cwd":"/home/demo/code/mobile-app",
                "source":"resume","initial_prompt":"hello"}}"#
        );
        let start = Agent::Copilot.parse(&json).unwrap();
        assert_eq!(start.session_id, ID);
        assert_eq!(start.cwd, "/home/demo/code/mobile-app");
        assert_eq!(start.source.as_deref(), Some("resume"));
        let transcript = start.transcript_path.unwrap();
        let expected = Path::new("session-state").join(ID).join("events.jsonl");
        assert!(Path::new(&transcript).ends_with(expected), "{transcript}");
        let claude = Agent::Claude.parse(&json).unwrap();
        assert_eq!(claude.transcript_path, None);
    }

    #[test]
    fn antigravity_input_has_camel_case_names_and_marks_subagents() {
        let input = |root: &str| {
            format!(
                r#"{{"hookEventName":"SessionStart","conversationId":"{ID}",
                    "cwd":"/home/demo/code/mobile-app","workspacePaths":["/home/demo/code/mobile-app"],
                    "transcriptPath":"/home/demo/.gemini/antigravity-cli/brain/{ID}/transcript.jsonl",
                    "modelName":"some-model"{root}}}"#
            )
        };
        let start = Agent::Antigravity.parse(&input("")).unwrap();
        assert_eq!(start.session_id, ID);
        assert_eq!(start.cwd, "/home/demo/code/mobile-app");
        assert!(start.transcript_path.unwrap().ends_with("transcript.jsonl"));
        assert_eq!(start.source, None);
        assert!(!start.subagent);
        let own = format!(r#","rootConversationId":"{ID}""#);
        assert!(!Agent::Antigravity.parse(&input(&own)).unwrap().subagent);
        let empty = r#","rootConversationId":"""#;
        assert!(!Agent::Antigravity.parse(&input(empty)).unwrap().subagent);
        let other = r#","rootConversationId":"00000000-0000-4000-8000-000000000002""#;
        assert!(Agent::Antigravity.parse(&input(other)).unwrap().subagent);
    }

    #[test]
    fn the_input_of_kaeru_s_extensions_is_read() {
        let json = format!(
            r#"{{"session_id":"{ID}","cwd":"/home/demo/code/api-server",
                "transcript_path":"/home/demo/.pi/agent/sessions/--home-demo-code-api-server--/time_{ID}.jsonl"}}"#
        );
        for agent in [Agent::Pi, Agent::OhMyPi] {
            let start = agent.parse(&json).unwrap();
            assert_eq!(start.session_id, ID);
            assert_eq!(start.cwd, "/home/demo/code/api-server");
            assert!(start.transcript_path.unwrap().ends_with(".jsonl"));
            assert_eq!(start.source, None);
            assert!(!start.subagent);
        }
    }

    #[test]
    fn a_folder_variable_may_start_with_the_home_folder() {
        let home = Some(PathBuf::from("/home/demo"));
        let folder = |value: &str| folder_from(Some(value.into()), home.clone());
        assert_eq!(folder("~/qwen"), Some(PathBuf::from("/home/demo/qwen")));
        assert_eq!(folder("~"), Some(PathBuf::from("/home/demo")));
        assert_eq!(folder("/srv/qwen"), Some(PathBuf::from("/srv/qwen")));
        assert_eq!(folder("~demo/qwen"), Some(PathBuf::from("~demo/qwen")));
        assert_eq!(folder(""), None);
        assert_eq!(folder_from(None, home.clone()), None);
    }

    #[test]
    fn an_empty_transcript_path_is_no_path() {
        // Qwen Code sends one when it doesn't record conversations.
        let json = format!(r#"{{"session_id":"{ID}","transcript_path":"","cwd":"/"}}"#);
        assert_eq!(Agent::Qwen.parse(&json).unwrap().transcript_path, None);
    }

    #[test]
    fn the_copilot_process_is_recognized_and_prompt_runs_are_not_tabs() {
        let table = FakeTable::new(&[
            (30, None, "copilot", Some(3_000)),
            (31, None, "copilot", Some(3_100)),
        ])
        .with_command_line(30, "copilot --resume")
        .with_command_line(31, "copilot -p hello");
        let tab = &lineage(&table, 30)[0];
        let prompt = &lineage(&table, 31)[0];
        assert!(Agent::Copilot.is_process(tab) && Agent::Copilot.is_interactive(tab));
        assert!(Agent::Copilot.is_process(prompt) && !Agent::Copilot.is_interactive(prompt));
        assert_eq!(Agent::from_id("copilot"), Some(Agent::Copilot));
    }

    #[test]
    fn gemini_is_found_between_the_hook_s_shell_and_its_launcher() {
        // Gemini CLI's launcher (30) starts a copy of itself (40), which runs
        // the session and starts the hook in a PowerShell of its own (50).
        let script = r"C:\npm\node_modules\@google\gemini-cli\bundle\gemini.js";
        let table = FakeTable::new(&[
            (60, Some(50), "kaeru.exe", Some(6_000)),
            (50, Some(40), "pwsh.exe", Some(5_000)),
            (40, Some(30), "node.exe", Some(4_000)),
            (30, Some(20), "node.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
        .with_command_line(50, "pwsh.exe -NoProfile -Command kaeru hook gemini")
        .with_command_line(40, &format!("node.exe --max-old-space-size=8192 {script}"))
        .with_command_line(30, &format!("node.exe {script}"));
        let chain = lineage(&table, 60);
        let index = chain
            .iter()
            .position(|p| Agent::Gemini.is_process(p))
            .unwrap();
        assert!(Agent::Gemini.is_interactive(&chain[index]));
        let note = agent_note(
            Agent::Gemini,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "gemini");
        assert_eq!(note.process.pid, 40);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(Agent::from_id("gemini"), Some(Agent::Gemini));
    }

    #[test]
    fn qwen_on_windows_is_its_last_copy_which_runs_the_hook() {
        // On Windows, npm's launcher runs cli-entry.js (30), which starts
        // cli.js (40), which starts a copy of itself (50) to run the session.
        // That copy starts the hook through cmd.exe (60).
        let package = r"C:\npm\node_modules\@qwen-code\qwen-code";
        let table = FakeTable::new(&[
            (70, Some(60), "kaeru.exe", Some(7_000)),
            (60, Some(50), "cmd.exe", Some(6_000)),
            (50, Some(40), "node.exe", Some(5_000)),
            (40, Some(30), "node.exe", Some(4_000)),
            (30, Some(20), "node.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
        .with_command_line(60, "cmd.exe /d /s /c kaeru hook qwen")
        .with_command_line(50, &format!(r"node.exe --expose-gc {package}\cli.js"))
        .with_command_line(40, &format!(r"node.exe --expose-gc {package}\cli.js"))
        .with_command_line(30, &format!(r"node.exe {package}\cli-entry.js"));
        let chain = lineage(&table, 70);
        let index = chain
            .iter()
            .position(|p| Agent::Qwen.is_process(p))
            .unwrap();
        assert!(Agent::Qwen.is_interactive(&chain[index]));
        let note = agent_note(
            Agent::Qwen,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "qwen");
        assert_eq!(note.process.pid, 50);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(Agent::from_id("qwen"), Some(Agent::Qwen));
    }

    #[test]
    fn antigravity_runs_the_hook_in_its_tab_and_its_server_has_none() {
        // Antigravity CLI (30) runs in a tab of Windows Terminal and starts
        // the hook through cmd.exe (40). Its shared server (60), which runs
        // the sessions of other programs, starts hooks too.
        let program = r"C:\Users\demo\AppData\Local\agy\bin\agy.exe";
        let table = FakeTable::new(&[
            (50, Some(40), "kaeru.exe", Some(5_000)),
            (40, Some(30), "cmd.exe", Some(4_000)),
            (30, Some(20), "agy.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
            (70, Some(60), "kaeru.exe", Some(7_000)),
            (60, None, "agy.exe", Some(6_000)),
        ])
        .with_command_line(30, program)
        .with_command_line(60, &format!("{program} server"));
        let chain = lineage(&table, 50);
        let index = chain
            .iter()
            .position(|p| Agent::Antigravity.is_process(p))
            .unwrap();
        assert!(Agent::Antigravity.is_interactive(&chain[index]));
        let note = agent_note(
            Agent::Antigravity,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "antigravity");
        assert_eq!(note.process.pid, 30);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        let server = &lineage(&table, 70)[1];
        assert!(Agent::Antigravity.is_process(server));
        assert!(!Agent::Antigravity.is_interactive(server));
        assert_eq!(Agent::from_id("antigravity"), Some(Agent::Antigravity));
    }

    #[test]
    fn pi_runs_kaeru_s_extension_in_node_in_its_tab() {
        // On Windows, node (30) runs pi's script, and kaeru's extension
        // starts kaeru (40) from it.
        let table = FakeTable::new(&[
            (40, Some(30), "kaeru.exe", Some(4_000)),
            (30, Some(20), "node.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
        .with_command_line(
            30,
            r"node.exe C:\Users\demo\AppData\Roaming\npm\node_modules\@earendil-works\pi-coding-agent\dist\bundle\cli.js",
        );
        let chain = lineage(&table, 40);
        let index = chain.iter().position(|p| Agent::Pi.is_process(p)).unwrap();
        assert!(Agent::Pi.is_interactive(&chain[index]));
        let note = agent_note(
            Agent::Pi,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "pi");
        assert_eq!(note.process.pid, 30);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(Agent::from_id("pi"), Some(Agent::Pi));
    }

    #[test]
    fn oh_my_pi_runs_kaeru_s_extension_in_the_copy_that_runs_its_session() {
        // On Windows, omp (30) runs the session in a copy of itself (35),
        // which starts kaeru (40) from kaeru's extension.
        let program = r"C:\Users\demo\AppData\Local\omp\omp.exe";
        let table = FakeTable::new(&[
            (40, Some(35), "kaeru.exe", Some(4_000)),
            (35, Some(30), "omp.exe", Some(3_500)),
            (30, Some(20), "omp.exe", Some(3_000)),
            (20, Some(10), "pwsh.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
        .with_command_line(35, &format!("{program} __omp_supervised {program}"))
        .with_command_line(30, program);
        let chain = lineage(&table, 40);
        let index = chain
            .iter()
            .position(|p| Agent::OhMyPi.is_process(p))
            .unwrap();
        assert!(Agent::OhMyPi.is_interactive(&chain[index]));
        let note = agent_note(
            Agent::OhMyPi,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "oh-my-pi");
        assert_eq!(note.process.pid, 35);
        assert_eq!(note.shell.map(|shell| shell.pid), Some(20));
        assert_eq!(Agent::from_id("oh-my-pi"), Some(Agent::OhMyPi));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Agent::Claude.parse("not json").is_err());
        assert!(
            Agent::Codex
                .parse(r#"{"session_id":"x; rm -rf /","cwd":"/"}"#)
                .is_err()
        );
        let no_folder = format!(r#"{{"conversationId":"{ID}","cwd":""}}"#);
        assert!(Agent::Antigravity.parse(&no_folder).is_err());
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
        let note = agent_note(
            Agent::Codex,
            start(),
            &chain[index..],
            &tab_env(),
            "win-1",
            &[],
            None,
        );
        let note = note.unwrap().unwrap();
        assert_eq!(note.agent, "codex");
        assert_eq!(note.process.pid, 40);
        assert_eq!(note.shell_name.as_deref(), Some("pwsh"));
    }
}
