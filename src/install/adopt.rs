//! `kaeru adopt`: notes for the tabs that were already open when kaeru was
//! set up. Their shells never ran kaeru's line, and the agent sessions in
//! them never ran the hook, so kaeru reads what it can about them from
//! outside, and keeps their folders current each time it runs. It also
//! gives open Ghostty tabs the id that Ghostty keeps for them, when their
//! notes have none. docs/architecture.md explains it under Adopting open
//! tabs.

use std::path::Path;

use anyhow::{Result, bail};

use super::{Checklist, Outcome};
use crate::agents::{self, Agent, claude, codex};
use crate::engine::note::{AgentNote, Note, ProcessRef, ShellNote};
use crate::os;
use crate::procs::system::SystemTable;
use crate::procs::{ProcInfo, START_TOLERANCE_MS};
use crate::shells::shell_name;
use crate::store::{self, Store};
use crate::terminals::{self, Env, ghostty, windows_terminal};

/// The shells whose tabs kaeru adopts: the ones it has a line for, so that
/// a tab that comes back is tracked fully.
const SHELLS: [&str; 5] = ["powershell", "pwsh", "bash", "zsh", "fish"];

/// The shells that don't tell the OS when you change folders. PowerShell
/// keeps its location to itself, so the folder that the OS knows of is the
/// one the tab started in.
const KEEPS_ITS_FOLDER: [&str; 2] = ["powershell", "pwsh"];

/// The values of `TERM_PROGRAM` that the terminals kaeru recognizes by it
/// set in their tabs.
const TERM_PROGRAMS: [&str; 5] = [
    "ghostty",
    "Apple_Terminal",
    "iTerm.app",
    "WarpTerminal",
    "WezTerm",
];

/// How long after its process started Claude Code can record a session in
/// its list of running sessions.
const CLAUDE_START_MS: u64 = 60_000;

/// A running shell that may be a tab to adopt.
pub struct Candidate {
    /// The shell and its ancestors, nearest first, with the shell's folder.
    pub lineage: Vec<ProcInfo>,
    /// The shell's environment, as the OS gives it to other programs: on
    /// Windows the one it has now, and on Linux the one it started with,
    /// which holds the terminal's variables all the same. macOS gives none.
    pub env: Env,
}

/// What `kaeru adopt` would write: the notes of the open tabs that kaeru
/// doesn't track, and of the agent sessions in them.
#[derive(Debug, Default)]
pub struct Found {
    pub shells: Vec<ShellNote>,
    pub agents: Vec<AgentNote>,
}

/// Adopts the open tabs, for `kaeru adopt`, and prints a line for each,
/// and gives the open Ghostty tabs whose notes have no id their id.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read, when
/// another tab holds the lock, or when a note can't be written.
pub fn adopt() -> Result<()> {
    let store = Store::open()?;
    let Some(_lock) = store.try_lock()? else {
        bail!("kaeru's list is open in another tab. Try again once you closed it.");
    };
    let found = untracked(&store)?;
    let mut names: Vec<String> = found.shells.iter().map(terminal_name).collect();
    names.push("Ghostty".into());
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut list = Checklist::new(&names);
    save(&store, &found, &mut list)?;
    let filled = fill_ghostty_ids(&store);
    note_all_windows(&store);
    if found.shells.is_empty() && filled.asked == 0 {
        println!("No open tabs to adopt. kaeru already tracks every tab that it can see.");
    }
    filled.report(&mut list);
    Ok(())
}

/// Asks whether to adopt the open tabs that kaeru doesn't track, as the
/// last step of `kaeru install`, and adopts them when you say yes. It says
/// nothing when there are none.
///
/// # Errors
///
/// Fails when it can't ask, or when a note can't be written.
pub(super) fn offer(list: &mut Checklist) -> Result<()> {
    let store = Store::open()?;
    let Some(_lock) = store.try_lock()? else {
        return Ok(());
    };
    let found = untracked(&store)?;
    let count = found.shells.len();
    if count == 0 {
        return Ok(());
    }
    let (tabs, them) = if count == 1 {
        ("1 tab is".to_string(), "it")
    } else {
        (format!("{count} tabs are"), "them")
    };
    println!(
        "\nOpen tabs: {tabs} already open, from before kaeru was set up, so kaeru can't bring \
         {them} back yet.\n  kaeru can track {them} from outside, which doesn't change the tabs."
    );
    if super::ask(&format!("  Track {them} too?"))? {
        save(&store, &found, list)?;
        fill_ghostty_ids(&store).report(list);
        note_all_windows(&store);
    } else {
        list.line(
            Outcome::Skipped,
            "Open tabs",
            "to track them later, run kaeru adopt",
        );
    }
    Ok(())
}

/// Writes the notes that `found` holds, and prints a line for each tab.
fn save(store: &Store, found: &Found, list: &mut Checklist) -> Result<()> {
    for shell in &found.shells {
        store.save(&Note::Shell(shell.clone()))?;
    }
    for agent in &found.agents {
        store.save(&Note::Agent(agent.clone()))?;
    }
    for shell in &found.shells {
        let agent = found
            .agents
            .iter()
            .find(|agent| agent.shell == Some(shell.process))
            .and_then(|agent| Agent::from_id(&agent.agent))
            .map(|agent| format!(", with its {} session", agent.name()))
            .unwrap_or_default();
        list.line(
            Outcome::Added,
            &terminal_name(shell),
            &format!(
                "{} in {}{agent}",
                crate::tui::home_as_tilde(&shell.cwd),
                shell_title(&shell.shell)
            ),
        );
    }
    let stays = found.shells.iter().any(|shell| {
        KEEPS_ITS_FOLDER.contains(&shell.shell.as_str())
            && !found
                .agents
                .iter()
                .any(|agent| agent.shell == Some(shell.process))
    });
    if stays {
        list.line(
            Outcome::Note,
            "PowerShell",
            "PowerShell doesn't tell other programs when you change folders, so its adopted \
             tabs come back in the folder they started in. A tab that you open anew is tracked \
             fully.",
        );
    }
    Ok(())
}

/// How many open Ghostty tabs had no id in their notes, and how many of
/// them got one.
#[derive(Debug, Default, PartialEq, Eq)]
struct Filled {
    asked: usize,
    got: usize,
}

impl Filled {
    /// Prints what the ids mean, or nothing when no tab needed one.
    fn report(&self, list: &mut Checklist) {
        for (outcome, text) in self.lines() {
            list.line(outcome, "Ghostty", &text);
        }
    }

    /// Returns the lines that [`Filled::report`] prints.
    fn lines(&self) -> Vec<(Outcome, String)> {
        let mut lines = Vec::new();
        if self.got == 1 {
            lines.push((
                Outcome::Added,
                "1 tab now has Ghostty's id, so kaeru resumes its agent session when Ghostty \
                 brings it back"
                    .to_string(),
            ));
        } else if self.got > 1 {
            lines.push((
                Outcome::Added,
                format!(
                    "{} tabs now have Ghostty's id, so kaeru resumes their agent sessions when \
                     Ghostty brings them back",
                    self.got
                ),
            ));
        }
        let missed = self.asked.saturating_sub(self.got);
        if missed == 1 {
            lines.push((
                Outcome::Note,
                "1 tab didn't say its id. A program in it may have set its title at the same \
                 moment. Run kaeru adopt again to try once more."
                    .to_string(),
            ));
        } else if missed > 1 {
            lines.push((
                Outcome::Note,
                format!(
                    "{missed} tabs didn't say their id. A program in them may have set their \
                     title at the same moment. Run kaeru adopt again to try once more."
                ),
            ));
        }
        lines
    }
}

/// Gives each open Ghostty tab whose note has no id the id that Ghostty
/// keeps for it, which [`ghostty::probe_tab_ids_of`] reads, so that kaeru
/// knows the tab when Ghostty brings it back. Tabs that opened before kaeru
/// read Ghostty's ids, and adopted tabs, have none. Only macOS has them.
fn fill_ghostty_ids(store: &Store) -> Filled {
    if !cfg!(target_os = "macos") {
        return Filled::default();
    }
    let waiting: Vec<(std::path::PathBuf, ShellNote)> = store
        .notes()
        .into_iter()
        .filter_map(|stored| match stored.note {
            Note::Shell(shell) if needs_ghostty_id(&shell) => Some((stored.path, shell)),
            _ => None,
        })
        .collect();
    if waiting.is_empty() {
        return Filled::default();
    }
    let mut table = SystemTable::snapshot();
    let pids: Vec<u32> = waiting.iter().map(|(_, shell)| shell.process.pid).collect();
    let processes = table.details(&pids);
    let open: Vec<(std::path::PathBuf, ShellNote)> = waiting
        .into_iter()
        .filter(|(_, shell)| processes.iter().any(|process| process.is(&shell.process)))
        .collect();
    let pids: Vec<u32> = open.iter().map(|(_, shell)| shell.process.pid).collect();
    if !pids.is_empty() {
        // Each tab takes a moment, so this says why kaeru waits.
        println!("{}", asking_text(pids.len()));
    }
    let ids = ghostty::probe_tab_ids_of(&pids);
    let mut filled = Filled {
        asked: open.len(),
        got: 0,
    };
    for ((path, _), id) in open.iter().zip(ids) {
        let Some(id) = id else { continue };
        // The note as it is now, which kaeru may have changed meanwhile.
        let Ok(Note::Shell(shell)) = store.read(path) else {
            continue;
        };
        let Some(updated) = with_tab_id(&shell, id) else {
            continue;
        };
        match store.save(&Note::Shell(updated)) {
            Ok(_) => filled.got += 1,
            Err(error) => store.log(&format!("adopt: {error:#}")),
        }
    }
    filled
}

/// Writes into the notes of the open tabs of the terminal `adapter` the
/// window that each tab is in now, which [`terminals::windows_of_tabs`]
/// reads, so that tabs that kaeru reopens together come back in their
/// windows. A new tab's shell runs it, and so does `kaeru adopt`, so the
/// notes show the windows as they were when the last tab opened. Only
/// Ghostty and iTerm2 on macOS tell their windows.
pub fn note_windows(store: &Store, adapter: &str) {
    if !terminals::tells_windows(adapter) {
        return;
    }
    let notes = store.notes();
    let has_id = |note: &Note| {
        note.terminal()
            .is_some_and(|terminal| terminal.adapter == adapter && terminal.tab_id.is_some())
    };
    if !notes.iter().any(|stored| has_id(&stored.note)) {
        return;
    }
    let windows = terminals::windows_of_tabs(adapter);
    for stored in notes {
        if with_window(&stored.note, adapter, &windows).is_none() {
            continue;
        }
        // The note as it is now, which kaeru may have changed meanwhile.
        let Some(updated) = store
            .read(&stored.path)
            .ok()
            .and_then(|note| with_window(&note, adapter, &windows))
        else {
            continue;
        };
        if let Err(error) = store.save(&updated) {
            store.log(&format!("windows: {error:#}"));
        }
    }
}

/// Returns the note of a tab of the terminal `adapter` with the window that
/// `windows` gives its tab, or `None` when that isn't a change: the note is
/// another terminal's, or its tab isn't listed, or the note already has
/// that window.
fn with_window(note: &Note, adapter: &str, windows: &[(String, String)]) -> Option<Note> {
    let terminal = note.terminal()?;
    if terminal.adapter != adapter {
        return None;
    }
    let id = terminal.tab_id.as_deref()?;
    let (_, window) = windows.iter().find(|(tab, _)| tab == id)?;
    if terminal.window.as_deref() == Some(window) {
        return None;
    }
    let mut updated = note.clone();
    let terminal = match &mut updated {
        Note::Shell(shell) => shell.terminal.as_mut(),
        Note::Agent(agent) => agent.terminal.as_mut(),
    }?;
    terminal.window = Some(window.clone());
    Some(updated)
}

/// Writes into the notes of every open tab the window it is in now, for
/// each terminal that tells its windows (see [`note_windows`]).
fn note_all_windows(store: &Store) {
    for adapter in ["ghostty", "iterm2"] {
        note_windows(store, adapter);
    }
}

/// Returns the line that `kaeru adopt` prints before it asks Ghostty for the
/// ids of `tabs` tabs.
fn asking_text(tabs: usize) -> String {
    if tabs == 1 {
        "Asking Ghostty for the id of 1 tab...".into()
    } else {
        format!("Asking Ghostty for the ids of {tabs} tabs...")
    }
}

/// Returns whether a shell note's tab is a Ghostty tab without an id.
fn needs_ghostty_id(shell: &ShellNote) -> bool {
    shell
        .terminal
        .as_ref()
        .is_some_and(|terminal| terminal.adapter == "ghostty" && terminal.tab_id.is_none())
}

/// Returns a Ghostty tab's note with the id `id`, or `None` when it isn't
/// one that needs it.
fn with_tab_id(shell: &ShellNote, id: String) -> Option<ShellNote> {
    if !needs_ghostty_id(shell) {
        return None;
    }
    let mut updated = shell.clone();
    if let Some(terminal) = &mut updated.terminal {
        terminal.tab_id = Some(id);
    }
    Some(updated)
}

/// Returns the name of the terminal a shell note's tab runs in.
fn terminal_name(shell: &ShellNote) -> String {
    shell
        .terminal
        .as_ref()
        .map_or_else(String::new, |terminal| {
            terminals::name_of(&terminal.adapter)
        })
}

/// Returns a shell's name as `kaeru adopt` prints it.
fn shell_title(shell: &str) -> &str {
    match shell {
        "powershell" => "Windows PowerShell",
        "pwsh" => "PowerShell",
        other => other,
    }
}

/// Returns the open tabs that kaeru doesn't track, and the agent sessions in
/// them that have no note, from the processes that run now.
///
/// # Errors
///
/// Fails when the session id can't be read.
pub fn untracked(store: &Store) -> Result<Found> {
    let session = os::session_id()?;
    let now = store::now_ms();
    let mut table = SystemTable::snapshot();
    let notes = store.notes();
    let noted: Vec<ProcessRef> = notes.iter().map(|stored| *stored.note.process()).collect();
    let tracked: Vec<ShellNote> = notes
        .iter()
        .filter_map(|stored| match &stored.note {
            Note::Shell(shell) => Some(shell.clone()),
            Note::Agent(_) => None,
        })
        .collect();
    let candidates: Vec<Candidate> = table
        .find(is_shell)
        .into_iter()
        .filter(|shell| !noted.iter().any(|note| shell.is(note)))
        .map(|shell| {
            let mut lineage = table.lineage(shell.pid);
            let env: Env = table.environment(shell.pid).into_iter().collect();
            if let Some(first) = lineage.first_mut() {
                *first = shell;
            }
            Candidate { lineage, env }
        })
        .collect();
    let mut shells = shell_notes(&candidates, &session, now);
    let in_tabs: Vec<ShellNote> = tracked.iter().chain(&shells).cloned().collect();
    let claude_lineages: Vec<Vec<ProcInfo>> = table
        .find(|name| claude::is_claude_process(name, "claude-code") || is_node(name))
        .into_iter()
        .filter(|process| {
            let command_line = process.command_line.as_deref().unwrap_or_default();
            claude::is_claude_process(&process.name, command_line)
                && claude::is_interactive(command_line)
                && !noted.iter().any(|note| process.is(note))
        })
        .map(|process| {
            let mut lineage = table.lineage(process.pid);
            if let Some(first) = lineage.first_mut() {
                *first = process;
            }
            lineage
        })
        .collect();
    let running = claude::config_dir()
        .map(|dir| claude::running_sessions(&dir))
        .unwrap_or_default();
    let mut agents = claude_notes(&claude_lineages, &running, &in_tabs, &session);
    let found = table.find(codex::may_be_codex);
    let windows: Vec<(ProcInfo, Vec<ProcInfo>)> = agents::codex_windows(&table, &found)
        .into_iter()
        .filter(|(window, _)| !noted.iter().any(|note| window.is(note)))
        .collect();
    if let Some(home) = codex::home_dir().filter(|_| !windows.is_empty()) {
        let since = windows
            .iter()
            .filter_map(|(window, _)| window.started_ms)
            .min()
            .unwrap_or(now);
        let mut recorded = codex::sessions_created_since(&home, since);
        for (window, _) in &windows {
            if let Some(id) = codex::started_with(&window.arguments)
                && let Some(file) = codex::session_file(&home, id)
            {
                recorded.push(file);
            }
        }
        agents.extend(codex_notes(&windows, &recorded, &in_tabs, &session));
    }
    // A PowerShell tab's own folder is the one it started in, so the folder
    // of the session in it is a better guess.
    for shell in &mut shells {
        if KEEPS_ITS_FOLDER.contains(&shell.shell.as_str())
            && let Some(agent) = agents
                .iter()
                .find(|agent| agent.shell == Some(shell.process))
        {
            shell.cwd.clone_from(&agent.cwd);
        }
    }
    Ok(Found { shells, agents })
}

/// Returns whether a process name is Node's, which runs the npm builds of
/// the agents.
fn is_node(name: &str) -> bool {
    name.eq_ignore_ascii_case("node") || name.eq_ignore_ascii_case("node.exe")
}

/// Returns whether a process name is one of the [`SHELLS`].
fn is_shell(name: &str) -> bool {
    SHELLS.contains(&plain_shell_name(name).to_ascii_lowercase().as_str())
}

/// Returns a shell's name as notes store it, without the `-` that marks a
/// login shell where the OS reports the name that the shell was started
/// with.
fn plain_shell_name(name: &str) -> String {
    shell_name(name.trim_start_matches('-'))
}

/// Returns the notes of the candidates that are the shells of tabs of a
/// known terminal, by the rule that `kaeru shell start` uses, so that a
/// shell inside another program in a tab, such as a nested shell or an
/// editor, isn't one. Git Bash's launcher in Windows Terminal starts the real
/// bash and only waits for it, so it isn't one either.
fn shell_notes(candidates: &[Candidate], session: &str, now_ms: u64) -> Vec<ShellNote> {
    let adapters = terminals::all();
    candidates
        .iter()
        .filter_map(|candidate| {
            let shell = candidate.lineage.first()?;
            if !is_shell(&shell.name) || windows_terminal::is_git_bash_launcher(shell) {
                return None;
            }
            let Some((0, terminal)) =
                tab_from_outside(&adapters, &candidate.env, &candidate.lineage)
            else {
                return None;
            };
            Some(ShellNote {
                process: shell.to_ref()?,
                shell: plain_shell_name(&shell.name),
                cwd: folder(shell.cwd.as_deref())?,
                terminal: Some(terminal),
                session: session.into(),
                offered: false,
                closed_ms: None,
                adopted_ms: Some(now_ms),
                not_remembered: false,
            })
        })
        .collect()
}

/// Returns where the tab is in a lineage, as [`terminals::tab_of`] does,
/// with the environment that could be read from outside. macOS doesn't give
/// other programs a process's environment, so without `TERM_PROGRAM` it
/// tries each terminal's value in turn. Each of those terminals also checks
/// the processes that start a tab's shell, such as `login` that Ghostty
/// started, so only the terminal that started the shell matches. The
/// terminal's other variables, such as a tab id, stay unknown.
fn tab_from_outside(
    adapters: &[Box<dyn terminals::TerminalAdapter>],
    env: &Env,
    lineage: &[ProcInfo],
) -> Option<(usize, crate::engine::note::TerminalRef)> {
    terminals::tab_of(adapters, env, lineage).or_else(|| {
        if env.contains_key("TERM_PROGRAM") {
            return None;
        }
        TERM_PROGRAMS.iter().find_map(|value| {
            let mut guessed = env.clone();
            guessed.insert("TERM_PROGRAM".into(), (*value).into());
            terminals::tab_of(adapters, &guessed, lineage)
        })
    })
}

/// Returns a folder as kaeru writes it: without a separator at the end,
/// except for the root of a drive or of the file system.
fn folder(cwd: Option<&Path>) -> Option<String> {
    let text = cwd?.display().to_string();
    let trimmed = text.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        Some(text)
    } else {
        Some(trimmed.to_string())
    }
}

/// Returns the notes of the Claude Code sessions in tabs: for each Claude
/// Code process, given with its lineage, the session that Claude Code's
/// list of running sessions gives for it, when that runs in a tab, its id
/// is the process's and it started together with the process. A process
/// whose id another process had before doesn't get that one's session.
fn claude_notes(
    lineages: &[Vec<ProcInfo>],
    running: &[claude::Running],
    shells: &[ShellNote],
    session: &str,
) -> Vec<AgentNote> {
    lineages
        .iter()
        .filter_map(|lineage| {
            let process = lineage.first()?;
            let started = process.started_ms?;
            let found = running.iter().find(|running| {
                running.pid == process.pid
                    && running.is_interactive()
                    && running.started_ms.is_some_and(|at| {
                        at + START_TOLERANCE_MS >= started && at <= started + CLAUDE_START_MS
                    })
            })?;
            let cwd = found
                .cwd
                .clone()
                .or_else(|| folder(process.cwd.as_deref()))?;
            agent_note(
                Agent::Claude,
                lineage,
                found.session_id.clone(),
                cwd,
                None,
                shells,
                session,
            )
        })
        .collect()
}

/// Returns the notes of the Codex sessions in tabs: for each Codex window,
/// given with its lineage, the session that it shows, as
/// [`codex::window_of`] decides from the sessions that `recorded` holds.
/// When a window could show more than one of them, as after `/new`, it is
/// the one whose file changed last.
fn codex_notes(
    windows: &[(ProcInfo, Vec<ProcInfo>)],
    recorded: &[codex::Recorded],
    shells: &[ShellNote],
    session: &str,
) -> Vec<AgentNote> {
    let listed: Vec<codex::Window> = windows
        .iter()
        .map(|(window, _)| agents::as_window(window))
        .collect();
    let mut shown: Vec<Option<&codex::Recorded>> = vec![None; windows.len()];
    for one in recorded {
        let server_session = codex::ServerSession {
            id: &one.id,
            cwd: one.cwd.as_deref().unwrap_or_default(),
            source: Some("startup"),
            from_window: one.from_window,
        };
        if let codex::Shown::In { window, .. } = codex::window_of(&server_session, &listed)
            && shown[window].is_none_or(|known| known.modified_ms < one.modified_ms)
        {
            shown[window] = Some(one);
        }
    }
    windows
        .iter()
        .zip(shown)
        .filter_map(|((window, lineage), one)| {
            let one = one?;
            let cwd = one.cwd.clone().or_else(|| folder(window.cwd.as_deref()))?;
            agent_note(
                Agent::Codex,
                lineage,
                one.id.clone(),
                cwd,
                Some(one.path.display().to_string()),
                shells,
                session,
            )
        })
        .collect()
}

/// Returns the note of an agent session whose process starts `lineage`,
/// linked to the tab whose shell note is the nearest process above it, or
/// `None` when it doesn't run in a tab that kaeru tracks or adopts.
fn agent_note(
    agent: Agent,
    lineage: &[ProcInfo],
    conversation: String,
    cwd: String,
    transcript: Option<String>,
    shells: &[ShellNote],
    session: &str,
) -> Option<AgentNote> {
    let process = lineage.first()?.to_ref()?;
    let (shell_process, shell) = lineage.iter().skip(1).find_map(|above| {
        let shell = shells.iter().find(|shell| above.is(&shell.process))?;
        Some((above, shell))
    })?;
    Some(AgentNote {
        process,
        agent: agent.id().into(),
        conversation,
        cwd,
        shell: Some(shell.process),
        shell_name: Some(shell.shell.clone()),
        shell_exe: shell_process
            .exe
            .as_ref()
            .map(|exe| exe.display().to_string()),
        terminal: shell.terminal.clone(),
        transcript,
        session: session.into(),
        offered: false,
        closed_ms: None,
        resumed_ms: None,
    })
}

/// Keeps the folders of adopted tabs current: for each adopted tab whose
/// shell still runs, it writes the folder that the shell is in now into the
/// note. It runs whenever kaeru does, and reads only the shells of adopted
/// tabs, so that it stays fast. A tab whose shell keeps its folder to
/// itself, as PowerShell does, keeps the folder it was adopted with.
pub fn refresh(store: &Store, table: &mut SystemTable) {
    let adopted: Vec<ShellNote> = store
        .notes()
        .into_iter()
        .filter_map(|stored| match stored.note {
            Note::Shell(shell)
                if shell.adopted() && !KEEPS_ITS_FOLDER.contains(&shell.shell.as_str()) =>
            {
                Some(shell)
            }
            _ => None,
        })
        .collect();
    if adopted.is_empty() {
        return;
    }
    let pids: Vec<u32> = adopted.iter().map(|shell| shell.process.pid).collect();
    let processes = table.details(&pids);
    for shell in &adopted {
        let Some(process) = processes
            .iter()
            .find(|process| process.pid == shell.process.pid)
        else {
            continue;
        };
        if let Some(updated) = refreshed(shell, process)
            && let Err(error) = store.save(&Note::Shell(updated))
        {
            store.log(&format!("refresh: {error:#}"));
        }
    }
}

/// Returns an adopted tab's note with the folder that its shell is in now,
/// or `None` when nothing changed, the process isn't the tab's shell any
/// more, or the shell keeps its folder to itself.
fn refreshed(note: &ShellNote, process: &ProcInfo) -> Option<ShellNote> {
    if !note.adopted()
        || KEEPS_ITS_FOLDER.contains(&note.shell.as_str())
        || !process.is(&note.process)
    {
        return None;
    }
    let cwd = folder(process.cwd.as_deref())?;
    (cwd != note.cwd).then(|| ShellNote {
        cwd,
        ..note.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::fake::FakeTable;
    use crate::procs::{ProcessTable, lineage};

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    /// Windows Terminal (10) with three tabs: PowerShell (20) with Claude
    /// Code (40) in it, Git Bash through its launcher (21, 22), and a
    /// PowerShell (30) inside the first tab's shell, which isn't a tab.
    fn table() -> FakeTable {
        FakeTable::new(&[
            (10, None, "WindowsTerminal.exe", Some(1_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (21, Some(10), "bash.exe", Some(2_100)),
            (22, Some(21), "bash.exe", Some(2_200)),
            (30, Some(20), "pwsh.exe", Some(3_000)),
            (40, Some(20), "claude.exe", Some(4_000)),
            (50, None, "bash.exe", Some(5_000)),
        ])
        .with_exe(21, r"C:\Program Files\Git\bin\bash.exe")
        .with_exe(22, r"C:\Program Files\Git\usr\bin\bash.exe")
        .with_cwd(20, r"C:\Users\demo\")
        .with_cwd(21, r"C:\Users\demo\code\web-ui")
        .with_cwd(22, r"C:\Users\demo\code\web-ui\")
        .with_cwd(30, r"C:\Users\demo")
        .with_cwd(40, r"C:\Users\demo\code\api-server")
        .with_cwd(50, "/home/demo")
    }

    fn candidates(table: &FakeTable, pids: &[u32]) -> Vec<Candidate> {
        pids.iter()
            .map(|&pid| Candidate {
                lineage: lineage(table, pid),
                env: Env::from([("WT_SESSION".to_string(), format!("tab-{pid}"))]),
            })
            .collect()
    }

    #[test]
    fn the_shells_of_open_tabs_are_adopted() {
        let table = table();
        let shells = shell_notes(&candidates(&table, &[20, 21, 22, 30, 50]), "win-1", 9_000);
        let pids: Vec<u32> = shells.iter().map(|shell| shell.process.pid).collect();
        assert_eq!(pids, [20, 22], "not the launcher, a nested shell or no tab");
        assert_eq!(shells[0].cwd, r"C:\Users\demo");
        assert_eq!(shells[1].cwd, r"C:\Users\demo\code\web-ui");
        assert_eq!(shells[1].shell, "bash");
        assert!(shells.iter().all(ShellNote::adopted));
        assert_eq!(
            shells[0]
                .terminal
                .as_ref()
                .map(|terminal| terminal.process.pid),
            Some(10)
        );
    }

    #[test]
    fn the_shell_that_login_started_in_terminal_is_adopted() {
        // macOS's Terminal starts login, which runs as root and starts the
        // tab's shell. A zsh started in that shell isn't a tab.
        let table = FakeTable::new(&[
            (10, None, "Terminal", Some(1_000)),
            (15, Some(10), "login", Some(1_500)),
            (20, Some(15), "zsh", Some(2_000)),
            (30, Some(20), "zsh", Some(3_000)),
        ])
        .with_cwd(20, "/Users/demo/code/api-server")
        .with_cwd(30, "/Users/demo");
        let env = Env::from([
            ("TERM_PROGRAM".to_string(), "Apple_Terminal".to_string()),
            ("TERM_SESSION_ID".to_string(), "tab-1".to_string()),
        ]);
        let candidates: Vec<Candidate> = [20, 30]
            .iter()
            .map(|&pid| Candidate {
                lineage: lineage(&table, pid),
                env: env.clone(),
            })
            .collect();
        let shells = shell_notes(&candidates, "boot-1", 9_000);
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].shell, "zsh");
        assert_eq!(shells[0].cwd, "/Users/demo/code/api-server");
        let terminal = shells[0].terminal.as_ref().unwrap();
        assert_eq!(terminal.adapter, "apple-terminal");
        assert_eq!(terminal.tab_id.as_deref(), Some("tab-1"));
    }

    /// Returns the candidates of `pids` in a table where `terminal` started
    /// login, which started the tab's shell (20), in which a zsh (30) runs,
    /// with no environment, as macOS gives other programs.
    fn login_candidates(terminal: &str, pids: &[u32]) -> Vec<Candidate> {
        let table = FakeTable::new(&[
            (10, None, terminal, Some(1_000)),
            (15, Some(10), "login", Some(1_500)),
            (20, Some(15), "zsh", Some(2_000)),
            (30, Some(20), "zsh", Some(3_000)),
        ])
        .with_cwd(20, "/Users/demo/code/api-server")
        .with_cwd(30, "/Users/demo");
        pids.iter()
            .map(|&pid| Candidate {
                lineage: lineage(&table, pid),
                env: Env::new(),
            })
            .collect()
    }

    #[test]
    fn a_tab_is_adopted_without_its_environment() {
        // Only the processes say that Terminal started login, which started
        // the tab's shell. A zsh started in that shell isn't a tab.
        let shells = shell_notes(&login_candidates("Terminal", &[20, 30]), "boot-1", 9_000);
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].process.pid, 20);
        let terminal = shells[0].terminal.as_ref().unwrap();
        assert_eq!(terminal.adapter, "apple-terminal");
        assert_eq!(terminal.tab_id, None);
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let shells = shell_notes(&login_candidates("ghostty", &[20]), "boot-1", 9_000);
            assert_eq!(shells[0].terminal.as_ref().unwrap().adapter, "ghostty");
        }
        // A shell that a program outside any terminal started isn't a tab.
        assert!(shell_notes(&login_candidates("launchd", &[20]), "boot-1", 9_000).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_shell_of_gnome_terminal_s_server_is_adopted() {
        let table = FakeTable::new(&[
            (10, None, "gnome-terminal-", Some(1_000)),
            (20, Some(10), "bash", Some(2_000)),
        ])
        .with_exe(10, "/usr/libexec/gnome-terminal-server")
        .with_cwd(20, "/home/demo/code/web-ui");
        let candidates = [Candidate {
            lineage: lineage(&table, 20),
            env: Env::from([("GNOME_TERMINAL_SERVICE".to_string(), ":1.2".to_string())]),
        }];
        let shells = shell_notes(&candidates, "boot-1", 9_000);
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].cwd, "/home/demo/code/web-ui");
        assert_eq!(
            shells[0]
                .terminal
                .as_ref()
                .map(|terminal| terminal.adapter.as_str()),
            Some("gnome-terminal")
        );
    }

    #[test]
    fn a_claude_code_session_joins_its_tab_when_its_process_matches() {
        let table = table();
        let shells = shell_notes(&candidates(&table, &[20]), "win-1", 9_000);
        let running = |pid: u32, started_ms: u64| claude::Running {
            pid,
            session_id: ID.into(),
            cwd: Some(r"C:\Users\demo\code\api-server".into()),
            started_ms: Some(started_ms),
            kind: Some("interactive".into()),
        };
        let claude = vec![lineage(&table, 40)];
        let notes = claude_notes(&claude, &[running(40, 5_500)], &shells, "win-1");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].conversation, ID);
        assert_eq!(notes[0].shell, Some(shells[0].process));
        assert_eq!(notes[0].shell_name.as_deref(), Some("powershell"));
        // A session that started long after the process belongs to an
        // earlier process with the same id.
        assert!(claude_notes(&claude, &[running(40, 900_000)], &shells, "win-1").is_empty());
        assert!(claude_notes(&claude, &[running(41, 5_500)], &shells, "win-1").is_empty());
        // Without a tab, there is nothing to bring it back in.
        assert!(claude_notes(&claude, &[running(40, 5_500)], &[], "win-1").is_empty());
    }

    #[test]
    fn a_codex_window_shows_the_session_whose_file_changed_last() {
        let table = FakeTable::new(&[
            (10, None, "WindowsTerminal.exe", Some(1_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (40, Some(20), "codex.exe", Some(100_000)),
        ])
        .with_cwd(20, r"C:\Users\demo")
        .with_cwd(40, r"C:\Users\demo\code\api-server");
        let shells = shell_notes(&candidates(&table, &[20]), "win-1", 9_000);
        let window = table.get(40).unwrap();
        let windows = vec![(window, lineage(&table, 40))];
        let one = |created_ms: u64, modified_ms: u64| codex::Recorded {
            id: format!(
                "{:08x}-{:04x}-7000-8000-000000000001",
                created_ms >> 16,
                created_ms & 0xffff
            ),
            cwd: Some(r"C:\Users\demo\code\api-server".into()),
            from_window: true,
            path: format!("{created_ms}.jsonl").into(),
            modified_ms: Some(modified_ms),
        };
        let first = one(101_000, 5);
        let after_new = one(200_000, 9);
        let notes = codex_notes(&windows, &[first, after_new.clone()], &shells, "win-1");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].conversation, after_new.id);
        assert_eq!(notes[0].transcript.as_deref(), Some("200000.jsonl"));
        // A session that started before the window isn't its own.
        assert!(codex_notes(&windows, &[one(50_000, 9)], &shells, "win-1").is_empty());
    }

    #[test]
    fn an_adopted_tab_follows_its_shell_s_folder() {
        let table = table();
        let shells = shell_notes(&candidates(&table, &[20, 22]), "win-1", 9_000);
        let moved = FakeTable::new(&[(22, Some(21), "bash.exe", Some(2_200))])
            .with_cwd(22, r"C:\Users\demo\code\docs");
        let bash = &shells[1];
        let updated = refreshed(bash, &moved.get(22).unwrap()).unwrap();
        assert_eq!(updated.cwd, r"C:\Users\demo\code\docs");
        assert!(refreshed(&updated, &moved.get(22).unwrap()).is_none());
        // PowerShell's folder for the OS is the one it started in.
        let powershell = &shells[0];
        let moved = FakeTable::new(&[(20, Some(10), "powershell.exe", Some(2_000))])
            .with_cwd(20, r"C:\Windows");
        assert!(refreshed(powershell, &moved.get(20).unwrap()).is_none());
        // Another process with the shell's id isn't the shell.
        let other =
            FakeTable::new(&[(22, None, "bash.exe", Some(90_000))]).with_cwd(22, r"C:\Windows");
        assert!(refreshed(bash, &other.get(22).unwrap()).is_none());
    }

    #[test]
    fn a_ghostty_tab_without_an_id_gets_one() {
        let table = table();
        let mut shell = shell_notes(&candidates(&table, &[20]), "win-1", 9_000).remove(0);
        // A Windows Terminal tab isn't Ghostty's.
        assert!(with_tab_id(&shell, ID.into()).is_none());
        let terminal = shell.terminal.as_mut().unwrap();
        terminal.adapter = "ghostty".into();
        terminal.tab_id = None;
        let updated = with_tab_id(&shell, ID.into()).unwrap();
        assert_eq!(
            updated.terminal.as_ref().unwrap().tab_id.as_deref(),
            Some(ID)
        );
        assert_eq!(updated.cwd, shell.cwd);
        // A tab that has its id keeps it.
        assert!(with_tab_id(&updated, "other".into()).is_none());
    }

    #[test]
    fn a_tab_learns_the_window_it_is_in() {
        let table = table();
        let mut shell = shell_notes(&candidates(&table, &[20]), "win-1", 9_000).remove(0);
        let windows = [
            (ID.to_string(), "window-b".to_string()),
            ("other".to_string(), "window-a".to_string()),
        ];
        // A Windows Terminal tab isn't Ghostty's.
        assert!(with_window(&Note::Shell(shell.clone()), "ghostty", &windows).is_none());
        let terminal = shell.terminal.as_mut().unwrap();
        terminal.adapter = "ghostty".into();
        terminal.tab_id = Some(ID.into());
        terminal.window = Some("window-a".into());
        let Some(Note::Shell(updated)) =
            with_window(&Note::Shell(shell.clone()), "ghostty", &windows)
        else {
            panic!("the tab moved to another window");
        };
        assert_eq!(
            updated.terminal.as_ref().unwrap().window.as_deref(),
            Some("window-b")
        );
        assert_eq!(updated.cwd, shell.cwd);
        // A tab that is still in its window, or isn't listed, has no change.
        assert!(with_window(&Note::Shell(updated.clone()), "ghostty", &windows).is_none());
        assert!(with_window(&Note::Shell(updated), "ghostty", &windows[1..]).is_none());
    }

    #[test]
    fn the_ghostty_line_counts_tabs_in_plain_words() {
        let one = Filled { asked: 2, got: 1 }.lines();
        assert_eq!(one[0].0, Outcome::Added);
        assert!(one[0].1.starts_with("1 tab now has Ghostty's id"));
        assert!(one[1].1.starts_with("1 tab didn't say its id"));
        let more = Filled { asked: 3, got: 3 }.lines();
        assert_eq!(more.len(), 1);
        assert!(more[0].1.starts_with("3 tabs now have"));
        assert!(Filled::default().lines().is_empty());
        for (_, text) in one
            .iter()
            .chain(&more)
            .chain(&Filled { asked: 4, got: 1 }.lines())
        {
            assert!(!text.contains("  "), "{text:?} has a gap of spaces");
        }
        assert_eq!(asking_text(1), "Asking Ghostty for the id of 1 tab...");
        assert_eq!(asking_text(10), "Asking Ghostty for the ids of 10 tabs...");
    }

    #[test]
    fn folders_lose_the_separator_at_their_end() {
        assert_eq!(
            folder(Some(Path::new(r"C:\Users\demo\"))).as_deref(),
            Some(r"C:\Users\demo")
        );
        assert_eq!(folder(Some(Path::new(r"C:\"))).as_deref(), Some(r"C:\"));
        assert_eq!(folder(Some(Path::new("/"))).as_deref(), Some("/"));
        assert_eq!(folder(None), None);
    }
}
