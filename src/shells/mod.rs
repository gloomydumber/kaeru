//! Shell snippets: `kaeru init <shell>` prints the code that one line in your
//! profile loads, and `kaeru shell start` is what that code runs.
//!
//! A snippet registers its tab once, when the shell starts, and keeps the
//! tab's folder up to date. The shell writes the folder itself, so that no
//! process starts on each prompt.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::agents::{Agent, codex};
use crate::engine::config::Config;
use crate::engine::note::{Note, ShellNote, TerminalRef};
use crate::engine::rules::Liveness;
use crate::engine::rules::TabState;
use crate::engine::tabs::{self, Seen};
use crate::os;
use crate::procs::system::SystemTable;
use crate::procs::{self, ProcInfo, ProcessTable};
use crate::store::{self, Reviewed, Store, StoredNote};
use crate::terminals::{self, Env, Restores, TabToOpen};

/// The PowerShell snippet. It is plain ASCII, because PowerShell reads what
/// `kaeru init` prints in the console's code page.
const POWERSHELL: &str = include_str!("powershell.ps1");

/// The PowerShell function that starts Codex with `--no-daemon`, which the
/// snippet ends with when the `codex-no-daemon` option is on. Plain ASCII,
/// like the snippet.
const POWERSHELL_CODEX: &str = include_str!("powershell-codex.ps1");

/// The bash snippet, for bash 3.2 and later, so that it also runs in the
/// bash that macOS ships.
const BASH: &str = include_str!("bash.sh");

/// The bash function that starts Codex with `--no-daemon`, which the bash
/// and zsh snippets end with when the `codex-no-daemon` option is on. It
/// runs in both shells.
const BASH_CODEX: &str = include_str!("bash-codex.sh");

/// The zsh snippet.
const ZSH: &str = include_str!("zsh.zsh");

/// The fish snippet, for fish 3.1 and later.
const FISH: &str = include_str!("fish.fish");

/// The fish function that starts Codex with `--no-daemon`, which the fish
/// snippet ends with when the `codex-no-daemon` option is on.
const FISH_CODEX: &str = include_str!("fish-codex.fish");

/// The exit code of `kaeru shell start` that tells the snippet to show the
/// picker.
const ASK: u8 = 3;

/// The exit code of `kaeru shell start` that tells the snippet to show the
/// picker through `winpty`, because the terminal gives Windows programs no
/// console, as mintty does.
const ASK_THROUGH_WINPTY: u8 = 5;

/// How long after a terminal that restores its own tabs started kaeru
/// waits for them, before it forgets the notes of tabs that didn't come
/// back. The terminal restores its tabs as it starts.
const RESTORE_WAIT_MS: u64 = 120_000;

/// What `kaeru shell start` tells the snippet.
struct Started {
    /// The tab's `.cwd` file, or `None` when the shell isn't a tab.
    cwd_file: Option<PathBuf>,
    /// Whether this tab shows the picker.
    ask: bool,
    /// Whether the tab's terminal gives Windows programs a console.
    console: bool,
    /// The agent session that ran in this tab before its terminal restored
    /// the tab, and waits to be resumed.
    resume: Option<ToResume>,
    /// What the tab says, one line each.
    messages: Vec<String>,
}

/// An agent session that ran in a tab before its terminal restored the tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToResume {
    /// The agent's name, such as Claude Code.
    pub agent: String,
    /// Whether the session still runs without a window, because its terminal
    /// ended without ending it, as Warp does on Windows when it crashes.
    pub orphan: bool,
}

/// A shell that `kaeru init` can print a snippet for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Shell {
    Powershell,
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// Returns the shell with the name that notes store, such as `zsh` or
    /// `pwsh`, or `None` for a shell that kaeru has no snippet for.
    pub fn from_name(name: &str) -> Option<Shell> {
        match name {
            "powershell" | "pwsh" => Some(Shell::Powershell),
            "bash" => Some(Shell::Bash),
            "zsh" => Some(Shell::Zsh),
            "fish" => Some(Shell::Fish),
            _ => None,
        }
    }
}

/// Prints the snippet for `shell`, as the user's options want it.
pub fn print_init(shell: Shell) {
    let config = || {
        Store::open()
            .map(|store| store.config())
            .unwrap_or_default()
    };
    let snippet = match shell {
        Shell::Powershell => powershell_snippet(&config()),
        Shell::Bash => bash_snippet(&config()),
        Shell::Zsh => zsh_snippet(&config()),
        Shell::Fish => fish_snippet(&config()),
    };
    print!("{snippet}");
}

/// Returns the PowerShell snippet: the part that tracks the tab and, when the
/// `codex-no-daemon` option is on, the function that starts Codex with
/// `--no-daemon`.
fn powershell_snippet(config: &Config) -> String {
    let mut snippet = POWERSHELL.to_string();
    if config.codex_no_daemon {
        let one_off: Vec<String> = codex::ONE_OFF_COMMANDS
            .iter()
            .map(|command| format!("'{command}'"))
            .collect();
        snippet.push_str(&POWERSHELL_CODEX.replace("KAERU_ONE_OFF_COMMANDS", &one_off.join(", ")));
    }
    snippet
}

/// Returns the bash snippet: the part that tracks the tab and, when the
/// `codex-no-daemon` option is on, the function that starts Codex with
/// `--no-daemon`.
fn bash_snippet(config: &Config) -> String {
    with_codex_function(BASH, config)
}

/// Returns the zsh snippet, with the same Codex function as bash's.
fn zsh_snippet(config: &Config) -> String {
    with_codex_function(ZSH, config)
}

/// Returns the fish snippet, followed by fish's function that starts Codex
/// with `--no-daemon` when the `codex-no-daemon` option is on.
fn fish_snippet(config: &Config) -> String {
    let mut snippet = FISH.to_string();
    if config.codex_no_daemon {
        snippet.push_str(
            &FISH_CODEX.replace("KAERU_ONE_OFF_COMMANDS", &codex::ONE_OFF_COMMANDS.join(" ")),
        );
    }
    snippet
}

/// Returns `snippet`, followed by the function that starts Codex with
/// `--no-daemon` when the `codex-no-daemon` option is on.
fn with_codex_function(snippet: &str, config: &Config) -> String {
    let mut snippet = snippet.to_string();
    if config.codex_no_daemon {
        snippet.push_str(&BASH_CODEX.replace(
            "KAERU_ONE_OFF_COMMANDS",
            &codex::ONE_OFF_COMMANDS.join(" | "),
        ));
    }
    snippet
}

/// Records a shell that started in a tab, for `kaeru shell start`. It prints
/// the path of the tab's `.cwd` file for the snippet, or nothing when the
/// shell isn't a tab, and exits with code 3 when the tab should show the
/// picker. `parent` is the shell's parent, for a shell whose parent the OS
/// doesn't record. Its messages go to stderr, or with `defer_messages`, to
/// stdout after the path, which is then always the first line, so that the
/// snippet shows them at the first prompt. It never fails the shell:
/// problems go to the log.
pub fn start(pid: u32, parent: Option<u32>, defer_messages: bool) -> ExitCode {
    let Ok(store) = Store::open() else {
        return ExitCode::SUCCESS;
    };
    match record(&store, pid, parent) {
        Ok(mut started) => {
            // A tab that the picker reopens says how far the reopening has
            // come, since the terminal shows it, and not the picker's tab.
            let cwd = std::env::current_dir()
                .map(|cwd| cwd.display().to_string())
                .unwrap_or_default();
            if let Some(tab) = store.take_reopening(&cwd) {
                started.messages.push(back_message(tab.number, tab.total));
            }
            // The terminal is still setting the tab up and sends it input,
            // so kaeru doesn't ask here, which would read that input as the
            // answer. You resume the session when the tab is ready.
            if let Some(resume) = &started.resume {
                started.messages.push(resume_message(resume));
            }
            let path = started
                .cwd_file
                .as_ref()
                .map(|cwd_file| cwd_file.display().to_string());
            if defer_messages {
                println!("{}", path.unwrap_or_default());
                for message in &started.messages {
                    println!("{message}");
                }
            } else {
                if let Some(path) = path {
                    println!("{path}");
                }
                for message in &started.messages {
                    eprintln!("{message}");
                }
            }
            if started.ask {
                return ExitCode::from(if started.console {
                    ASK
                } else {
                    ASK_THROUGH_WINPTY
                });
            }
        }
        Err(error) => store.log(&format!("shell start: {error:#}")),
    }
    ExitCode::SUCCESS
}

/// Writes the note of the shell with the id `pid`, unless it has one,
/// reviews the notes, and tells the tab about waiting tabs.
fn record(store: &Store, pid: u32, parent: Option<u32>) -> Result<Started> {
    let mut table = SystemTable::snapshot();
    let mut lineage = table.lineage(pid);
    if let Some(parent) = parent {
        lineage = procs::with_parent(lineage, table.lineage(parent));
    }
    let env: Env = std::env::vars().collect();
    let session = os::session_id()?;
    let config = store.config();
    let cwd = std::env::current_dir()?.display().to_string();
    let mut note = shell_note(pid, &lineage, &env, &session, cwd)?;
    // A shell that loads its profile again keeps its note, so only a new
    // tab looks for an id that its terminal doesn't tell it.
    let mut windows_of = None;
    if let Some(Note::Shell(shell)) = &mut note
        && !store.path_of(&Note::Shell(shell.clone())).exists()
        && let Some(terminal) = &mut shell.terminal
    {
        terminals::find_tab_id(terminal);
        if terminal.tab_id.is_some() && terminals::tells_windows(&terminal.adapter) {
            windows_of = Some(terminal.adapter.clone());
        }
    }
    let console = note
        .as_ref()
        .and_then(Note::terminal)
        .is_none_or(|terminal| terminals::gives_a_console(&terminal.adapter));
    let path = match note {
        // A shell that loads its profile again keeps its note, and with it
        // what kaeru already knows about the tab.
        Some(note) if store.path_of(&note).exists() => Some(store.path_of(&note)),
        Some(note) => Some(store.save(&note)?),
        None => None,
    };
    // A new tab may be in a new window, and other tabs may have moved since
    // the last one opened, so every tab of its terminal learns its window.
    if let Some(adapter) = &windows_of {
        crate::install::adopt::note_windows(store, adapter);
    }
    crate::install::adopt::refresh(store, &mut table);
    let reviewed = store::review(store, &table, &session, &config);
    let note = path.as_ref().and_then(|path| store.read(path).ok());
    let claimed = note
        .as_ref()
        .map(|note| claim(store, &reviewed, note, store::now_ms(), &table))
        .unwrap_or_default();
    // Only a tab's own shell says anything, so a shell nested in it doesn't.
    let mut messages = Vec::new();
    let ask = match &note {
        Some(note) => {
            let command_line = lineage
                .first()
                .and_then(|shell| shell.command_line.as_deref())
                .unwrap_or_default();
            let restored = claimed
                .restored
                .then(|| note.terminal().map(|terminal| terminal.adapter.as_str()))
                .flatten();
            let askable = askable(reviewed, restored);
            let runs = runs_a_command(command_line) || std::env::var_os(RUN_VAR).is_some();
            offer(store, &askable, &config, runs, &mut messages)?
        }
        None => false,
    };
    Ok(Started {
        cwd_file: path.map(|path| store::cwd_file(&path)),
        ask,
        console,
        resume: claimed.resume,
        messages,
    })
}

/// Returns the notes that a new tab may ask about: the ones that are still
/// there after [`claim`], except, in a tab that its terminal brought back by
/// itself, the notes of that terminal's other tabs. The terminal may be
/// bringing them back at the same moment, so asking about them could bring
/// them back twice.
fn askable(reviewed: Vec<Reviewed>, restored: Option<&str>) -> Vec<Reviewed> {
    reviewed
        .into_iter()
        .filter(|reviewed| reviewed.stored.path.exists())
        .filter(|reviewed| {
            restored.is_none_or(|adapter| {
                reviewed
                    .stored
                    .note
                    .terminal()
                    .is_none_or(|terminal| terminal.adapter != adapter)
            })
        })
        .collect()
}

/// What [`claim`] found out about a tab.
#[derive(Debug, Default, PartialEq, Eq)]
struct Claimed {
    /// Whether the tab's terminal brought it back by itself: a note from
    /// the terminal's run before has the tab's id.
    restored: bool,
    /// The agent session that ran in the tab, and waits to be resumed.
    resume: Option<ToResume>,
}

/// Takes over the notes of a tab that its terminal restored by itself, for
/// the shell note `note` of the new tab, and says whether the terminal did,
/// and which agent session ran in the tab and waits to be resumed. A
/// restored tab has the same tab id as before, and a note from the
/// terminal's run before with that id is the tab's: its old shell note is
/// done, and its agent note stays for `kaeru resume`. That agent note may
/// belong to a session that still runs, without a window, because its
/// terminal ended without ending it. Of a terminal that always restores its
/// tabs, waiting notes whose tabs didn't come back, once the terminal has
/// had time to restore them, are forgotten. Of a terminal that only
/// sometimes does, they wait to be offered.
fn claim(
    store: &Store,
    reviewed: &[Reviewed],
    note: &Note,
    now_ms: u64,
    table: &dyn ProcessTable,
) -> Claimed {
    let mut claimed = Claimed::default();
    let Some(terminal) = note.terminal() else {
        return claimed;
    };
    let Some(tab_id) = terminal.tab_id.as_deref() else {
        return claimed;
    };
    let restores = terminals::restores_its_own_tabs(&terminal.adapter);
    if restores == Restores::Never {
        return claimed;
    }
    let waited = now_ms.saturating_sub(terminal.process.started_ms) > RESTORE_WAIT_MS;
    for reviewed in reviewed {
        let Some(old) = reviewed.stored.note.terminal() else {
            continue;
        };
        let from_before = old.adapter == terminal.adapter
            && old.process != terminal.process
            && procs::liveness(table, &old.process) != Liveness::Running;
        if !from_before {
            continue;
        }
        if old.tab_id.as_deref() == Some(tab_id) {
            claimed.restored = true;
            match &reviewed.stored.note {
                Note::Shell(_) => store.remove(&reviewed.stored),
                Note::Agent(agent) => {
                    // A note that kaeru wrote as it resumed the session
                    // names the tab's shell, which runs while the session
                    // can.
                    let orphan = procs::liveness(table, &agent.process) == Liveness::Running;
                    if reviewed.state == TabState::Waiting || orphan {
                        claimed.resume = Some(ToResume {
                            agent: Agent::from_id(&agent.agent).map_or_else(
                                || agent.agent.clone(),
                                |known| known.name().to_string(),
                            ),
                            orphan,
                        });
                    }
                }
            }
        } else if restores == Restores::Always && waited && reviewed.state == TabState::Waiting {
            store.remove(&reviewed.stored);
        }
    }
    claimed
}

/// How long after a terminal that brings back its own tabs started the
/// picker waits before it looks at the waiting tabs. The terminal starts the
/// tabs it brings back all at once, and each takes over its notes when its
/// shell has read its startup files, which can take a few seconds.
const RESTORE_SETTLE_MS: u64 = 5_000;

/// Returns how long the picker waits, in a tab of `terminal`, before it
/// looks at the waiting tabs, so that the tabs that the terminal is bringing
/// back by itself have taken over their notes, and the picker doesn't offer
/// them again. It doesn't wait in a terminal that never brings back its own
/// tabs, or that started long enough ago.
pub fn restore_settle(terminal: &TerminalRef, now_ms: u64) -> Duration {
    if terminals::restores_its_own_tabs(&terminal.adapter) == Restores::Never {
        return Duration::ZERO;
    }
    let age = now_ms.saturating_sub(terminal.process.started_ms);
    Duration::from_millis(RESTORE_SETTLE_MS.saturating_sub(age))
}

/// Tells a new tab about the tabs that are waiting, and returns whether it
/// shows the picker. It does when the user wants that, the shell wasn't
/// started to run a command, as a reopened agent tab is, and no other tab has
/// asked about these tabs yet. Otherwise it adds a one-line reminder to
/// `messages`.
/// Waiting notes are deleted when the options leave all of them out, because
/// they would never come back.
fn offer(
    store: &Store,
    reviewed: &[Reviewed],
    config: &Config,
    runs_a_command: bool,
    messages: &mut Vec<String>,
) -> Result<bool> {
    // Tabs that their terminal brings back by itself aren't offered.
    let waiting: Vec<&StoredNote> = reviewed
        .iter()
        .filter(|reviewed| reviewed.state == TabState::Waiting)
        .map(|reviewed| &reviewed.stored)
        .filter(|stored| !left_to_its_terminal(&stored.note, reviewed))
        .collect();
    let notes: Vec<(Note, Seen)> = waiting
        .iter()
        .map(|stored| (stored.note.clone(), store::last_seen(stored)))
        .collect();
    let count = tabs::to_offer(&notes, config).len();
    if count == 0 {
        for stored in &waiting {
            store.remove(stored);
        }
        return Ok(false);
    }
    // Another tab holds the lock while it asks or reopens these tabs, and a
    // tab that it reopens would only repeat what that tab is showing.
    let Some(_lock) = store.try_lock()? else {
        return Ok(false);
    };
    if config.ask_on_start && !runs_a_command {
        let mut new = false;
        for stored in &waiting {
            // Another tab may have asked since the review, so the file on
            // disk decides.
            if let Ok(mut note) = store.read(&stored.path)
                && !note.offered()
            {
                note.set_offered();
                store.save(&note)?;
                new = true;
            }
        }
        if new {
            return Ok(true);
        }
    }
    let (tabs, them) = if count == 1 {
        ("1 tab is".to_string(), "it")
    } else {
        (format!("{count} tabs are"), "them")
    };
    messages.push(format!(
        "kaeru: {tabs} waiting to come back. Run kaeru to see {them}."
    ));
    Ok(false)
}

/// Returns what a tab that its terminal brought back says about the agent
/// session that ran in it.
fn resume_message(resume: &ToResume) -> String {
    let agent = &resume.agent;
    if resume.orphan {
        format!(
            "kaeru: this tab had a {agent} session, which still runs without a window since \
             the terminal closed. To end it and resume it here, run kaeru resume."
        )
    } else {
        format!("kaeru: this tab had a {agent} session. To resume it here, run kaeru resume.")
    }
}

/// Returns what a reopened tab says: how many tabs are back with it, and
/// whether more follow, so that you know when to start typing.
fn back_message(number: usize, total: usize) -> String {
    if total <= 1 {
        "kaeru: this tab is back.".to_string()
    } else if number < total {
        format!("kaeru: {number} of {total} tabs are back. The others follow, about one a second.")
    } else {
        format!("kaeru: {total} of {total} tabs are back. That's all of them.")
    }
}

/// The start of the name of each file that kaeru writes for bash to bring
/// back a tab with its agent session.
const RUN_FILE_PREFIX: &str = "kaeru-run-";

/// The variable that gives the shell of a reopened tab the code that goes
/// to the tab's folder and resumes its agent session. The snippet takes it
/// out of the environment and runs the code at the first prompt.
pub const RUN_VAR: &str = "KAERU_RUN";

/// Returns the command that a terminal starts in a reopened tab that runs
/// something: the tab's shell, through `env`, with [`RUN_VAR`] set to the
/// code that runs it, so that the tab is the shell you use, with your
/// startup files, which then runs the code as if you typed it. Returns
/// `None` when the tab runs nothing, or when its shell isn't bash, zsh or
/// fish, whose snippets run the code.
pub fn shell_with_run(tab: &TabToOpen) -> Option<Vec<String>> {
    if tab.run.is_empty() {
        return None;
    }
    let name = tab.shell.as_deref()?;
    let shell = Shell::from_name(name).filter(|shell| *shell != Shell::Powershell)?;
    let program = tab.shell_exe.clone().unwrap_or_else(|| name.to_string());
    let code = run_code(shell, &tab.cwd, &tab.record, &tab.run);
    Some(vec!["env".into(), format!("{RUN_VAR}={code}"), program])
}

/// Returns what a terminal types into a reopened tab's shell, as if you
/// typed it: the line that goes to the tab's folder and runs what the tab
/// runs, in the language of the tab's shell. A shell that kaeru has no
/// snippet for gets bash's, which zsh reads the same way.
pub fn typed_code(tab: &TabToOpen) -> String {
    let shell = tab
        .shell
        .as_deref()
        .and_then(Shell::from_name)
        .unwrap_or(Shell::Bash);
    match shell {
        // One line, because a terminal types each line break as Enter.
        Shell::Powershell => powershell_statements(
            &tab.cwd,
            &[
                powershell_command(&tab.record),
                powershell_command(&tab.run),
            ],
        )
        .join("; "),
        Shell::Bash | Shell::Zsh | Shell::Fish => run_code(shell, &tab.cwd, &tab.record, &tab.run),
    }
}

/// How long kaeru keeps the files it wrote for bash. bash reads a file once,
/// when its tab starts, so an old one is done.
const RUN_FILE_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Returns the file for bash to read with `--rcfile` instead of `~/.bashrc`,
/// so that a reopened tab runs an agent's resume command and then stays a
/// bash to type in. It reads the files that a login shell reads, as Git Bash
/// and terminals on macOS start bash, or `~/.bashrc` when there are none,
/// then goes to the folder, runs `record`, waits `delay_s` seconds when that
/// isn't 0, and runs the command.
pub fn bash_run_script(cwd: &str, record: &[String], run: &[String], delay_s: u64) -> String {
    format!(
        "# kaeru wrote this file, for bash to read instead of ~/.bashrc when it\n\
         # brings back a tab with its agent session. kaeru deletes it later.\n\
         [ -f /etc/profile ] && . /etc/profile\n\
         __kaeru_login=\n\
         for __kaeru_file in ~/.bash_profile ~/.bash_login ~/.profile; do\n\
         \x20   if [ -f \"$__kaeru_file\" ]; then\n\
         \x20       . \"$__kaeru_file\"\n\
         \x20       __kaeru_login=1\n\
         \x20       break\n\
         \x20   fi\n\
         done\n\
         [ -z \"$__kaeru_login\" ] && [ -f ~/.bashrc ] && . ~/.bashrc\n\
         unset __kaeru_login __kaeru_file\n\
         {}\n",
        bash_steps(
            cwd,
            &[bash_command(record), bash_wait(delay_s), bash_command(run)]
        )
    )
}

/// Returns the bash code that says how long the tab waits and then waits,
/// or `None` when it doesn't wait.
fn bash_wait(delay_s: u64) -> Option<String> {
    (delay_s != 0).then(|| format!("echo 'kaeru: {}'; sleep {delay_s}", wait_message(delay_s)))
}

/// Returns the PowerShell lines that say how long the tab waits and then
/// wait, or `None` when it doesn't wait.
pub fn powershell_wait(delay_s: u64) -> Option<String> {
    (delay_s != 0).then(|| {
        format!(
            "Write-Host 'kaeru: {}'\nStart-Sleep -Seconds {delay_s}",
            wait_message(delay_s)
        )
    })
}

/// Returns what a tab that waits before it runs its command says.
fn wait_message(delay_s: u64) -> String {
    let unit = if delay_s == 1 { "second" } else { "seconds" };
    format!("this tab resumes its session in {delay_s} {unit}, after the tabs before it.")
}

/// Returns the bash line that goes to the folder, then runs `record` and
/// the command, those of them that there are. zsh reads it the same way.
pub fn bash_run_line(cwd: &str, record: &[String], run: &[String]) -> String {
    bash_steps(cwd, &[bash_command(record), bash_command(run)])
}

/// Returns the bash code that goes to the folder, and only once it is
/// there, runs each of `steps` that there is, one after another, so that
/// what follows a step that fails still runs.
fn bash_steps(cwd: &str, steps: &[Option<String>]) -> String {
    let cd = format!("cd -- {}", bash_word(cwd));
    let steps: Vec<&str> = steps.iter().flatten().map(String::as_str).collect();
    match steps.as_slice() {
        [] => cd,
        [step] => format!("{cd} && {step}"),
        _ => format!("{cd} && {{ {}; }}", steps.join("; ")),
    }
}

/// Returns a command as bash code, or `None` when there is no command.
fn bash_command(words: &[String]) -> Option<String> {
    (!words.is_empty()).then(|| {
        let words: Vec<String> = words.iter().map(|word| bash_word(word)).collect();
        words.join(" ")
    })
}

/// Returns the PowerShell lines that go to the folder, then run `record`
/// and the command, those of them that there are.
pub fn powershell_run_lines(cwd: &str, record: &[String], run: &[String]) -> String {
    powershell_steps(cwd, &[powershell_command(record), powershell_command(run)])
}

/// Returns the PowerShell lines that go to the folder, then run each of
/// `steps` that there is, PowerShell code each, one after another.
pub fn powershell_steps(cwd: &str, steps: &[Option<String>]) -> String {
    powershell_statements(cwd, steps).join("\n")
}

/// Returns the PowerShell statements of [`powershell_steps`], one for each
/// step.
fn powershell_statements(cwd: &str, steps: &[Option<String>]) -> Vec<String> {
    let mut statements = vec![format!(
        "Set-Location -LiteralPath '{}'",
        cwd.replace('\'', "''")
    )];
    statements.extend(steps.iter().flatten().cloned());
    statements
}

/// Returns a command as a PowerShell line, or `None` when there is no
/// command. Words that aren't plain are quoted.
pub fn powershell_command(words: &[String]) -> Option<String> {
    (!words.is_empty()).then(|| {
        let words: Vec<String> = words.iter().map(|word| powershell_word(word)).collect();
        format!("& {}", words.join(" "))
    })
}

/// Returns one word of a PowerShell command line: as it is when it holds only
/// letters, digits, `-`, `_` and `.`, and in single quotes otherwise.
fn powershell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "''"))
    }
}

/// Returns the code that `shell` runs to go to the folder, then run
/// `record` and the command, those of them that there are. The snippet's
/// `kaeru` function runs it for `kaeru resume`.
pub fn run_code(shell: Shell, cwd: &str, record: &[String], run: &[String]) -> String {
    match shell {
        Shell::Powershell => powershell_run_lines(cwd, record, run),
        // zsh reads bash's quoting the same way.
        Shell::Bash | Shell::Zsh => bash_run_line(cwd, record, run),
        Shell::Fish => fish_run_line(cwd, record, run),
    }
}

/// Returns the fish line that goes to the folder, and only once it is
/// there, runs `record` and the command, those of them that there are, one
/// after another.
pub fn fish_run_line(cwd: &str, record: &[String], run: &[String]) -> String {
    let cd = format!("cd -- {}", fish_word(cwd));
    let steps: Vec<String> = [record, run]
        .into_iter()
        .filter(|words| !words.is_empty())
        .map(|words| {
            let words: Vec<String> = words.iter().map(|word| fish_word(word)).collect();
            words.join(" ")
        })
        .collect();
    match steps.as_slice() {
        [] => cd,
        [step] => format!("{cd} && {step}"),
        _ => format!("{cd} && begin; {}; end", steps.join("; ")),
    }
}

/// Returns one word of a fish command line: as it is when it holds only
/// letters, digits and `-_./:=@%+,`, and in single quotes otherwise, where
/// fish reads a backslash before a quote or a backslash as an escape.
fn fish_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\\', r"\\").replace('\'', r"\'"))
    }
}

/// Returns one word of a bash command line: as it is when it holds only
/// letters, digits and `-_./:=@%+,`, and in single quotes otherwise.
fn bash_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// Writes the file that [`bash_run_script`] returns, in the `run` folder of
/// the state folder, and returns its path. Files from earlier days are
/// deleted first.
///
/// # Errors
///
/// Fails when the folder or the file can't be written.
pub fn write_bash_run_file(
    state: &Path,
    cwd: &str,
    record: &[String],
    run: &[String],
    delay_s: u64,
) -> Result<PathBuf> {
    let folder = state.join("run");
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("can't create {}", folder.display()))?;
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > RUN_FILE_AGE);
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let file = folder.join(format!("{RUN_FILE_PREFIX}{now}.sh"));
    std::fs::write(&file, bash_run_script(cwd, record, run, delay_s))
        .with_context(|| format!("can't write {}", file.display()))?;
    Ok(file)
}

/// Returns whether kaeru leaves a waiting note's tab to its terminal, which
/// brings it back by itself, so that the picker doesn't offer it: every tab
/// of a terminal that always does, and a tab that a terminal that only
/// sometimes does brought back, whose agent session waits there for
/// `kaeru resume`. `reviewed` holds every note, which tells whether such a
/// tab is back: an open tab of the same terminal has its id.
pub fn left_to_its_terminal(note: &Note, reviewed: &[Reviewed]) -> bool {
    let Some(terminal) = note.terminal() else {
        return false;
    };
    match terminals::restores_its_own_tabs(&terminal.adapter) {
        Restores::Never => false,
        Restores::Always => true,
        Restores::Sometimes => {
            terminal.tab_id.is_some()
                && reviewed.iter().any(|other| {
                    other.state == TabState::Open
                        && matches!(other.stored.note, Note::Shell(_))
                        && other.stored.note.terminal().is_some_and(|back| {
                            back.adapter == terminal.adapter
                                && back.tab_id == terminal.tab_id
                                && back.process != terminal.process
                        })
                })
        }
    }
}

/// Returns whether a shell's command line runs a command or a script, as
/// kaeru's reopened agent tabs do, rather than starting a shell to type in:
/// PowerShell with a command, a bash with `-c`, or a bash that reads a file
/// that kaeru wrote. PowerShell takes any prefix of a parameter's name, such
/// as `-c` for `-Command`, and `-ec` for `-EncodedCommand`.
pub fn runs_a_command(command_line: &str) -> bool {
    if command_line.contains(RUN_FILE_PREFIX) {
        return true;
    }
    command_line.split_whitespace().skip(1).any(|argument| {
        let Some(name) = argument.strip_prefix(['-', '/']) else {
            return false;
        };
        let name = name.to_ascii_lowercase();
        !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphabetic())
            && (name == "ec"
                || ["command", "file", "encodedcommand"]
                    .iter()
                    .any(|parameter| parameter.starts_with(&name)))
    })
}

/// Returns the note for the shell with the id `pid`, from its lineage, or
/// `None` when the shell isn't a tab of a known terminal. A shell inside
/// another program in a tab, such as a nested shell, belongs to that tab,
/// and kaeru can only reopen tabs of terminals that it has an adapter for.
///
/// # Errors
///
/// Fails when the shell's process is gone or its start time can't be read.
fn shell_note(
    pid: u32,
    lineage: &[ProcInfo],
    env: &Env,
    session: &str,
    cwd: String,
) -> Result<Option<Note>> {
    let shell = lineage
        .first()
        .filter(|process| process.pid == pid)
        .context("the shell's process is gone")?;
    let Some((0, terminal)) = terminals::tab_of(&terminals::all(), env, lineage) else {
        return Ok(None);
    };
    Ok(Some(Note::Shell(ShellNote {
        process: shell
            .to_ref()
            .context("the shell's start time can't be read")?,
        shell: shell_name(&shell.name),
        cwd,
        terminal: Some(terminal),
        session: session.into(),
        offered: false,
        closed_ms: None,
        adopted_ms: None,
        not_remembered: false,
    })))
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

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn a_reopened_tab_says_how_many_are_back() {
        assert_eq!(
            back_message(3, 10),
            "kaeru: 3 of 10 tabs are back. The others follow, about one a second."
        );
        assert_eq!(
            back_message(10, 10),
            "kaeru: 10 of 10 tabs are back. That's all of them."
        );
        assert_eq!(back_message(1, 1), "kaeru: this tab is back.");
    }
    use crate::procs::{fake::FakeTable, lineage};

    /// A tab's shell (20) in Windows Terminal (10), with a shell inside it
    /// (30).
    fn tab_table() -> FakeTable {
        FakeTable::new(&[
            (30, Some(20), "pwsh.exe", Some(3_000)),
            (20, Some(10), "powershell.exe", Some(2_000)),
            (10, None, "WindowsTerminal.exe", Some(1_000)),
        ])
    }

    fn tab_env() -> Env {
        Env::from([("WT_SESSION".to_string(), "x".to_string())])
    }

    #[test]
    fn the_shell_of_a_tab_gets_a_note() {
        let table = tab_table();
        let note = shell_note(20, &lineage(&table, 20), &tab_env(), "win-1", "C:\\".into());
        let Some(Note::Shell(note)) = note.unwrap() else {
            panic!("no shell note");
        };
        assert_eq!(note.shell, "powershell");
        assert_eq!(note.terminal.unwrap().process.pid, 10);
    }

    #[test]
    fn a_shell_inside_a_tab_gets_no_note() {
        let table = tab_table();
        let note = shell_note(30, &lineage(&table, 30), &tab_env(), "win-1", "C:\\".into());
        assert!(note.unwrap().is_none());
    }

    #[test]
    fn a_shell_outside_known_terminals_gets_no_note() {
        let table = tab_table();
        let note = shell_note(
            20,
            &lineage(&table, 20),
            &Env::new(),
            "win-1",
            "C:\\".into(),
        );
        assert!(note.unwrap().is_none());
    }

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
    fn the_zsh_snippet_is_ascii_and_starts_the_tab() {
        assert!(ZSH.is_ascii());
        assert!(ZSH.contains("kaeru shell start --pid $$"));
        let with_codex = zsh_snippet(&Config {
            codex_no_daemon: true,
            ..Config::default()
        });
        assert!(with_codex.starts_with(ZSH));
        assert!(with_codex.contains("codex() {"));
        assert!(!zsh_snippet(&Config::default()).contains("codex() {"));
    }

    #[test]
    fn the_bash_snippet_is_ascii_and_starts_the_tab() {
        assert!(BASH.is_ascii());
        assert!(BASH.contains("kaeru shell start --pid \"$__kaeru_pid\""));
        let with_codex = bash_snippet(&Config {
            codex_no_daemon: true,
            ..Config::default()
        });
        assert!(with_codex.starts_with(BASH));
        assert!(with_codex.contains("codex() {"));
        assert!(with_codex.contains(" | exec | "));
        assert!(!with_codex.contains("KAERU_ONE_OFF_COMMANDS"));
        assert!(!bash_snippet(&Config::default()).contains("codex() {"));
    }

    /// Returns a bash to test the snippet with: Git for Windows' on Windows,
    /// and the system's elsewhere. `None` when there is none, so that the
    /// tests that need it can't fail on a machine without it.
    fn test_bash() -> Option<std::path::PathBuf> {
        let bash = if cfg!(windows) {
            std::path::Path::new(&std::env::var_os("ProgramFiles")?).join(r"Git\bin\bash.exe")
        } else {
            std::path::PathBuf::from("/bin/bash")
        };
        bash.is_file().then_some(bash)
    }

    /// Runs `script`, which loads the snippet, in an interactive bash, with a
    /// stand-in for `kaeru` that tracks the tab in `dir`, and returns what it
    /// prints. bash runs no prompt in `-c` mode, so the script calls the
    /// prompt command itself.
    fn run_bash_snippet(bash: &Path, dir: &Path, script: &str) -> String {
        run_bash_snippet_with(bash, dir, "", script)
    }

    /// Runs `script` as [`run_bash_snippet`] does, with `first` at the start
    /// of the stand-in for `kaeru`, so that it can answer some commands
    /// itself.
    fn run_bash_snippet_with(bash: &Path, dir: &Path, first: &str, script: &str) -> String {
        let cwd_file = dir.join("tab.cwd");
        let stand_in = dir.join("kaeru");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\n{first}\nprintf '%s\n' '{}'\n",
                cwd_file.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let snippet_file = dir.join("snippet.sh");
        std::fs::write(&snippet_file, BASH).unwrap();
        let output = std::process::Command::new(bash)
            .args(["--norc", "--noprofile", "-i", "-c"])
            .arg(format!("cd \"$1\" && PATH=\"$PWD:$PATH\" && {script}"))
            .arg("bash")
            .arg(dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// The command that records a session as a reopened tab resumes it.
    fn record() -> Vec<String> {
        ["kaeru", "shell", "resume", "claude", ID]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn a_bash_run_file_goes_to_the_folder_and_runs_the_command() {
        let script = bash_run_script(
            r"C:\Users\demo\code\it's here",
            &[],
            &["claude".into(), "--resume".into(), "a b".into()],
            0,
        );
        assert!(
            script.ends_with(
                "cd -- 'C:\\Users\\demo\\code\\it'\\''s here' && claude --resume 'a b'\n"
            )
        );
        // The session is recorded before the tab waits, so that a terminal
        // that closes again meanwhile doesn't lose it.
        let waits = bash_run_script(
            "/home/demo/code/api-server",
            &record(),
            &["claude".into()],
            2,
        );
        assert!(waits.ends_with(&format!(
            "cd -- /home/demo/code/api-server && {{ kaeru shell resume claude {ID}; \
             echo 'kaeru: this tab resumes its session in 2 seconds, after the tabs before it.'; \
             sleep 2; claude; }}\n"
        )));
        assert!(script.contains(". /etc/profile"));
        assert!(script.is_ascii());
    }

    #[test]
    fn a_bash_tab_that_reads_kaeru_s_file_runs_a_command() {
        assert!(runs_a_command(
            r#""C:\Program Files\Git\usr\bin\bash.exe" --rcfile C:/state/run/kaeru-run-1.sh -i"#
        ));
        assert!(runs_a_command("bash -c ls"));
        assert!(!runs_a_command("bash -i -l"));
        assert!(!runs_a_command("bash --login -i"));
    }

    #[test]
    fn the_bash_run_file_runs_in_bash() {
        let Some(bash) = test_bash() else { return };
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("it's a folder");
        std::fs::create_dir(&folder).unwrap();
        // A step that fails, as kaeru shell resume of an older kaeru would,
        // doesn't keep the session from resuming.
        let file = write_bash_run_file(
            dir.path(),
            &folder.display().to_string(),
            &["false".into()],
            &["echo".into(), "resumed".into()],
            0,
        )
        .unwrap();
        // A HOME without login files, so that only kaeru's file runs.
        let output = std::process::Command::new(bash)
            .env("HOME", dir.path())
            .args(["-c", ". \"$1\"; pwd", "bash"])
            .arg(file.display().to_string().replace('\\', "/"))
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        let mut lines = printed.lines();
        assert_eq!(lines.next(), Some("resumed"), "{output:?}");
        assert!(
            lines
                .next()
                .is_some_and(|pwd| pwd.ends_with("it's a folder"))
        );
    }

    #[test]
    fn the_bash_prompt_theme_still_sees_whether_the_last_command_failed() {
        let Some(bash) = test_bash() else { return };
        let dir = tempfile::tempdir().unwrap();
        let theme = "PROMPT_COMMAND='echo \"theme sees $?\"'";
        // The theme comes first, as in a ~/.bashrc that loads kaeru last.
        let shown = |command: &str| {
            let script = format!("{theme}; . ./snippet.sh; {command}; eval \"$PROMPT_COMMAND\"");
            run_bash_snippet(&bash, dir.path(), &script)
        };
        assert_eq!(shown("false"), "theme sees 1");
        assert_eq!(shown("true"), "theme sees 0");
    }

    #[test]
    fn the_bash_prompt_writes_the_folder_and_loads_once() {
        let Some(bash) = test_bash() else { return };
        let dir = tempfile::tempdir().unwrap();
        let shown = run_bash_snippet(
            &bash,
            dir.path(),
            ". ./snippet.sh; . ./snippet.sh; eval \"$PROMPT_COMMAND\"; echo \"$PROMPT_COMMAND\"",
        );
        assert_eq!(shown, "__kaeru_prompt", "one prompt function, once");
        let written = std::fs::read_to_string(dir.path().join("tab.cwd")).unwrap();
        let written = PathBuf::from(written.trim().replace('/', std::path::MAIN_SEPARATOR_STR));
        assert_eq!(
            written.canonicalize().unwrap(),
            dir.path().canonicalize().unwrap()
        );
    }

    #[test]
    fn the_bash_function_runs_the_code_that_kaeru_resume_prints() {
        let Some(bash) = test_bash() else { return };
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("it's here")).unwrap();
        let answer = format!(
            "if [ \"$*\" = 'resume --shell bash' ]; then\n\
             echo 'Resuming the session' >&2\n\
             printf '%s\\n' {}\n\
             exit 0\nfi",
            bash_word(&bash_run_line("it's here", &[], &["pwd".into()]))
        );
        let shown = run_bash_snippet_with(
            &bash,
            dir.path(),
            &answer,
            ". ./snippet.sh; kaeru resume; kaeru list",
        );
        let mut lines = shown.lines();
        assert!(
            lines.next().is_some_and(|pwd| pwd.ends_with("/it's here")),
            "{shown}"
        );
        // Other commands run kaeru as they are.
        assert!(lines.next().is_some_and(|line| line.ends_with("tab.cwd")));
    }

    /// Writes the `KAERU_RUN` code for `shell` that goes to the folder
    /// `it's here` in `dir`, which it makes, prints `recorded`, as a stand-in
    /// for `kaeru shell resume`, and then the folder, to the file
    /// `dir/code`, where the test shell reads it from.
    fn write_run_code(dir: &Path, shell: Shell) {
        std::fs::create_dir(dir.join("it's here")).unwrap();
        let code = run_code(
            shell,
            "it's here",
            &["echo".into(), "recorded".into()],
            &["pwd".into()],
        );
        std::fs::write(dir.join("code"), code).unwrap();
    }

    #[test]
    fn the_bash_prompt_runs_the_code_of_a_reopened_tab_once() {
        let Some(bash) = test_bash() else { return };
        let dir = tempfile::tempdir().unwrap();
        write_run_code(dir.path(), Shell::Bash);
        let script = format!(
            "export {RUN_VAR}=\"$(cat code)\"; . ./snippet.sh; eval \"$PROMPT_COMMAND\"; \
             eval \"$PROMPT_COMMAND\"; echo \"left: ${{{RUN_VAR}-none}}\""
        );
        let shown = run_bash_snippet_with(&bash, dir.path(), "", &script);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines.len(), 3, "{shown}");
        assert_eq!(lines[0], "recorded");
        assert!(lines[1].ends_with("/it's here"), "{shown}");
        assert_eq!(lines[2], "left: none");
    }

    #[test]
    fn the_zsh_prompt_runs_the_code_of_a_reopened_tab_once() {
        let Some(zsh) = test_zsh() else { return };
        let dir = tempfile::tempdir().unwrap();
        write_run_code(dir.path(), Shell::Zsh);
        let script = format!(
            "export {RUN_VAR}=\"$(cat code)\"; . ./snippet.zsh; __kaeru_precmd; \
             __kaeru_precmd; echo \"left: ${{{RUN_VAR}-none}}\""
        );
        let shown = run_zsh_snippet_with(&zsh, dir.path(), "", &script);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines.len(), 3, "{shown}");
        assert_eq!(lines[0], "recorded");
        assert!(lines[1].ends_with("/it's here"), "{shown}");
        assert_eq!(lines[2], "left: none");
    }

    #[test]
    fn a_reopened_tab_starts_its_shell_with_the_code_to_run() {
        let tab = |shell: &str, run: &[&str]| TabToOpen {
            title: "api-server".into(),
            cwd: "/home/demo/code/api-server".into(),
            profile: None,
            shell: Some(shell.into()),
            run: run.iter().map(|word| word.to_string()).collect(),
            record: Vec::new(),
            shell_exe: None,
            rcfile: None,
            new_window: false,
            delay_s: 0,
        };
        let resume = ["claude", "--resume", "00000000-0000-4000-8000-000000000001"];
        assert_eq!(
            shell_with_run(&tab("zsh", &resume)).unwrap(),
            [
                "env",
                "KAERU_RUN=cd -- /home/demo/code/api-server && claude --resume \
                 00000000-0000-4000-8000-000000000001",
                "zsh"
            ]
        );
        let mut in_fish = tab("fish", &resume);
        in_fish.shell_exe = Some("/usr/bin/fish".into());
        let started = shell_with_run(&in_fish).unwrap();
        assert_eq!(started.last().map(String::as_str), Some("/usr/bin/fish"));
        // A tab that runs nothing starts the terminal's own shell, and kaeru
        // doesn't know how to hand the code to other shells.
        assert!(shell_with_run(&tab("bash", &[])).is_none());
        assert!(shell_with_run(&tab("powershell", &resume)).is_none());
    }

    #[test]
    fn a_reopened_tab_gets_its_code_typed_in_the_language_of_its_shell() {
        let tab = |shell: Option<&str>| TabToOpen {
            cwd: "/Users/demo/code/it's here".into(),
            shell: shell.map(String::from),
            run: ["codex", "resume", ID].map(String::from).to_vec(),
            record: ["kaeru", "shell", "resume", "codex", ID]
                .map(String::from)
                .to_vec(),
            ..TabToOpen::default()
        };
        let in_bash = format!(
            "cd -- '/Users/demo/code/it'\\''s here' && \
             {{ kaeru shell resume codex {ID}; codex resume {ID}; }}"
        );
        assert_eq!(typed_code(&tab(Some("zsh"))), in_bash);
        assert_eq!(typed_code(&tab(None)), in_bash);
        assert_eq!(
            typed_code(&tab(Some("fish"))),
            format!(
                "cd -- '/Users/demo/code/it\\'s here' && \
                 begin; kaeru shell resume codex {ID}; codex resume {ID}; end"
            )
        );
        assert_eq!(
            typed_code(&tab(Some("pwsh"))),
            format!(
                "Set-Location -LiteralPath '/Users/demo/code/it''s here'; \
                 & kaeru shell resume codex {ID}; & codex resume {ID}"
            )
        );
    }

    #[test]
    fn shells_are_known_by_the_names_that_notes_store() {
        assert_eq!(Shell::from_name("pwsh"), Some(Shell::Powershell));
        assert_eq!(Shell::from_name("powershell"), Some(Shell::Powershell));
        assert_eq!(Shell::from_name("zsh"), Some(Shell::Zsh));
        assert_eq!(Shell::from_name("cmd"), None);
    }

    /// Returns a zsh to test the snippet with, the one that macOS ships, or
    /// `None` when there is none, as on most Linux and Windows machines.
    fn test_zsh() -> Option<std::path::PathBuf> {
        ["/bin/zsh", "/usr/bin/zsh"]
            .iter()
            .map(std::path::PathBuf::from)
            .find(|zsh| zsh.is_file())
    }

    /// Runs `script`, which loads the snippet, in an interactive zsh that
    /// reads no startup files, as [`run_bash_snippet_with`] does in bash.
    /// zsh runs no prompt in `-c` mode, so the script calls the precmd
    /// function itself.
    fn run_zsh_snippet_with(zsh: &Path, dir: &Path, first: &str, script: &str) -> String {
        write_zsh_snippet(dir, first);
        let output = std::process::Command::new(zsh)
            .args(["-f", "-i", "-c"])
            .arg(format!("cd \"$1\" && PATH=\"$PWD:$PATH\" && {script}"))
            .arg("zsh")
            .arg(dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Writes the zsh snippet to `dir`, and a stand-in for `kaeru` that
    /// tracks the tab in `dir/tab.cwd`, with `first` at its start, so that
    /// it can answer some commands itself.
    fn write_zsh_snippet(dir: &Path, first: &str) {
        write_stand_in(dir, first);
        std::fs::write(dir.join("snippet.zsh"), ZSH).unwrap();
    }

    /// Writes a stand-in for `kaeru` to `dir`, which tracks the tab in
    /// `dir/tab.cwd`, with `first` at its start, so that it can answer some
    /// commands itself.
    fn write_stand_in(dir: &Path, first: &str) {
        let cwd_file = dir.join("tab.cwd");
        let stand_in = dir.join("kaeru");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\n{first}\nprintf '%s\n' '{}'\n",
                cwd_file.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// Returns a fish to test the snippet with, or `None` when there is
    /// none, as on Windows.
    fn test_fish() -> Option<std::path::PathBuf> {
        [
            "/usr/bin/fish",
            "/bin/fish",
            "/usr/local/bin/fish",
            "/opt/homebrew/bin/fish",
        ]
        .iter()
        .map(std::path::PathBuf::from)
        .find(|fish| fish.is_file())
    }

    /// Runs `script`, which loads the snippet, in an interactive fish that
    /// reads no config files, with the stand-in `kaeru` of
    /// [`write_stand_in`] first on the PATH. fish draws no prompt in `-c`
    /// mode, so the script sends the prompt's event itself.
    fn run_fish_snippet_with(fish: &Path, dir: &Path, first: &str, script: &str) -> String {
        write_stand_in(dir, first);
        std::fs::write(dir.join("snippet.fish"), FISH).unwrap();
        let output = std::process::Command::new(fish)
            .args(["--no-config", "-i", "-c"])
            .arg(format!(
                "cd $argv[1]; and set -gx PATH $PWD $PATH; and {script}"
            ))
            .arg(dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    #[test]
    fn the_fish_snippet_is_ascii_and_starts_the_tab() {
        assert!(FISH.is_ascii() && FISH_CODEX.is_ascii());
        assert!(FISH.contains("kaeru shell start --pid $fish_pid"));
        let with_codex = fish_snippet(&Config {
            codex_no_daemon: true,
            ..Config::default()
        });
        assert!(with_codex.starts_with(FISH));
        assert!(with_codex.contains("function codex"));
        assert!(!with_codex.contains("KAERU_ONE_OFF_COMMANDS"));
        assert!(!fish_snippet(&Config::default()).contains("function codex"));
    }

    #[test]
    fn the_fish_prompt_writes_the_folder_and_loads_once() {
        let Some(fish) = test_fish() else { return };
        let dir = tempfile::tempdir().unwrap();
        let calls = dir.path().join("calls");
        let shown = run_fish_snippet_with(
            &fish,
            dir.path(),
            &format!("echo \"$*\" >>'{}'", calls.display()),
            "source snippet.fish; source snippet.fish; emit fish_prompt; echo $KAERU_SHELL_PID",
        );
        assert!(shown.parse::<u32>().is_ok(), "{shown}");
        let calls = std::fs::read_to_string(calls).unwrap();
        assert_eq!(calls.lines().count(), 1, "loaded once: {calls}");
        let written = std::fs::read_to_string(dir.path().join("tab.cwd")).unwrap();
        assert_eq!(
            PathBuf::from(written.trim()).canonicalize().unwrap(),
            dir.path().canonicalize().unwrap()
        );
    }

    #[test]
    fn the_fish_function_runs_the_code_that_kaeru_resume_prints() {
        let Some(fish) = test_fish() else { return };
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("it's \\here")).unwrap();
        let answer = format!(
            "if [ \"$*\" = 'resume --shell fish' ]; then\n\
             echo 'Resuming the session' >&2\n\
             printf '%s\\n' {}\n\
             exit 0\nfi",
            bash_word(&fish_run_line("it's \\here", &[], &["pwd".into()]))
        );
        let shown = run_fish_snippet_with(
            &fish,
            dir.path(),
            &answer,
            "source snippet.fish; kaeru resume; kaeru list",
        );
        let mut lines = shown.lines();
        assert!(
            lines
                .next()
                .is_some_and(|pwd| pwd.ends_with("/it's \\here")),
            "{shown}"
        );
        // Other commands run kaeru as they are.
        assert!(lines.next().is_some_and(|line| line.ends_with("tab.cwd")));
    }

    #[test]
    fn the_fish_prompt_runs_the_code_of_a_reopened_tab_once() {
        let Some(fish) = test_fish() else { return };
        let dir = tempfile::tempdir().unwrap();
        write_run_code(dir.path(), Shell::Fish);
        let script = format!(
            "set -gx {RUN_VAR} (string collect <code); source snippet.fish; \
             emit fish_prompt; emit fish_prompt; set -q {RUN_VAR}; or echo 'left: none'"
        );
        let shown = run_fish_snippet_with(&fish, dir.path(), "", &script);
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines.len(), 3, "{shown}");
        assert_eq!(lines[0], "recorded");
        assert!(lines[1].ends_with("/it's here"), "{shown}");
        assert_eq!(lines[2], "left: none");
    }

    // fish keeps the last command's status for the prompt around the
    // snippet's prompt function. Only a real prompt shows that, so this runs
    // fish with a terminal from util-linux's script, as on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_fish_prompt_sees_the_last_command_s_status() {
        use std::io::Write;

        let Some(fish) = test_fish() else { return };
        let dir = tempfile::tempdir().unwrap();
        write_stand_in(dir.path(), "");
        std::fs::write(dir.path().join("snippet.fish"), FISH).unwrap();
        let prompts = dir.path().join("prompts");
        let config = format!(
            "set -gx PATH {dir} $PATH\nsource {dir}/snippet.fish\n\
             function fish_prompt\n echo $status >>{prompts}\n echo '> '\nend\n",
            dir = dir.path().display(),
            prompts = prompts.display()
        );
        let config_file = dir.path().join("config.fish");
        std::fs::write(&config_file, config).unwrap();
        let Ok(mut script) = std::process::Command::new("script")
            .args(["-q", "-c"])
            .arg(format!(
                "{} --no-config -i -C 'source {}'",
                fish.display(),
                config_file.display()
            ))
            .arg("/dev/null")
            .current_dir(dir.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return;
        };
        let mut input = script.stdin.take().unwrap();
        writeln!(input, "false").unwrap();
        writeln!(input, "true").unwrap();
        writeln!(input, "exit").unwrap();
        drop(input);
        script.wait().unwrap();
        let seen = std::fs::read_to_string(prompts).unwrap_or_default();
        let seen: Vec<&str> = seen.lines().collect();
        assert_eq!(seen, ["0", "1", "0"], "the prompt sees $status");
    }

    /// Waits up to ten seconds for a file to exist, and returns whether it
    /// does.
    #[cfg(target_os = "macos")]
    fn appears(file: &Path) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            file.exists()
        })
    }

    // A terminal that goes away hangs up the program in the tab, and zsh can
    // run its precmd functions once more after that program ended. macOS's
    // `script` gives zsh a terminal, as a tab has, and ending `script` hangs
    // it up. In a tab, zsh runs under login, which leads the terminal's
    // session and gets the hangup in zsh's place, so here sh does that.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_prompt_after_the_terminal_hung_up_doesn_t_count() {
        use std::io::Write;

        let Some(zsh) = test_zsh() else { return };
        let dir = tempfile::tempdir().unwrap();
        write_zsh_snippet(dir.path(), "");
        let path = format!(
            "{}:{}",
            dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut script = std::process::Command::new("script")
            .args(["-q", "/dev/null", "/bin/sh", "-c", "\"$0\" -f -i; :"])
            .arg(&zsh)
            .current_dir(dir.path())
            .env("PATH", path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut input = script.stdin.take().unwrap();
        writeln!(input, ". ./snippet.zsh").unwrap();
        let cwd_file = dir.path().join("tab.cwd");
        let started = dir.path().join("started");
        assert!(appears(&cwd_file), "the first prompt wrote the folder");
        writeln!(input, ": >started; sleep 60").unwrap();
        assert!(appears(&started), "the command runs");
        let written = std::fs::metadata(&cwd_file).unwrap().modified().unwrap();
        script.kill().unwrap();
        script.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let after = std::fs::metadata(&cwd_file).unwrap().modified().unwrap();
        assert_eq!(after, written, "the prompt after the hangup counted");
    }

    #[test]
    fn the_zsh_prompt_writes_the_folder_and_loads_once() {
        let Some(zsh) = test_zsh() else { return };
        let dir = tempfile::tempdir().unwrap();
        let shown = run_zsh_snippet_with(
            &zsh,
            dir.path(),
            "",
            ". ./snippet.zsh; . ./snippet.zsh; __kaeru_precmd; print -r -- $precmd_functions",
        );
        assert_eq!(shown, "__kaeru_precmd", "one precmd function, once");
        let written = std::fs::read_to_string(dir.path().join("tab.cwd")).unwrap();
        assert_eq!(
            PathBuf::from(written.trim()).canonicalize().unwrap(),
            dir.path().canonicalize().unwrap()
        );
    }

    #[test]
    fn the_zsh_precmd_keeps_the_last_command_s_status() {
        let Some(zsh) = test_zsh() else { return };
        let dir = tempfile::tempdir().unwrap();
        let shown = |command: &str| {
            let script = format!(". ./snippet.zsh; {command}; __kaeru_precmd; echo \"sees $?\"");
            run_zsh_snippet_with(&zsh, dir.path(), "", &script)
        };
        assert_eq!(shown("false"), "sees 1");
        assert_eq!(shown("true"), "sees 0");
    }

    #[test]
    fn the_zsh_function_runs_the_code_that_kaeru_resume_prints() {
        let Some(zsh) = test_zsh() else { return };
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("it's here")).unwrap();
        let answer = format!(
            "if [ \"$*\" = 'resume --shell zsh' ]; then\n\
             echo 'Resuming the session' >&2\n\
             printf '%s\\n' {}\n\
             exit 0\nfi",
            bash_word(&bash_run_line("it's here", &[], &["pwd".into()]))
        );
        let shown = run_zsh_snippet_with(
            &zsh,
            dir.path(),
            &answer,
            ". ./snippet.zsh; kaeru resume; kaeru list",
        );
        let mut lines = shown.lines();
        assert!(
            lines.next().is_some_and(|pwd| pwd.ends_with("/it's here")),
            "{shown}"
        );
        // Other commands run kaeru as they are.
        assert!(lines.next().is_some_and(|line| line.ends_with("tab.cwd")));
    }

    #[test]
    fn the_codex_function_comes_only_with_its_option() {
        let plain = powershell_snippet(&Config::default());
        assert!(!plain.contains("function global:codex"));
        let with_codex = powershell_snippet(&Config {
            codex_no_daemon: true,
            ..Config::default()
        });
        assert!(with_codex.starts_with(POWERSHELL));
        assert!(with_codex.contains("function global:codex"));
        assert!(with_codex.contains("'exec', "));
        assert!(!with_codex.contains("KAERU_ONE_OFF_COMMANDS"));
        assert!(with_codex.is_ascii());
    }

    /// Runs the snippet's Codex function in Windows PowerShell, with a
    /// stand-in for Codex that prints what it reads and its arguments, and
    /// returns what it printed. The stand-in's help lists `--no-daemon` when
    /// `has_flag` is true, as Codex 0.156 and later do. The PATH holds only
    /// the stand-in and Windows, so that a real Codex can't run. The stand-in
    /// is both a script and a batch file, because PowerShell may pick either
    /// one, as it does for the npm package's `codex.ps1` and `codex.cmd`.
    #[cfg(windows)]
    fn run_codex_function(has_flag: bool, calls: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let option = if has_flag {
            "--no-daemon"
        } else {
            "--no-alt-screen"
        };
        std::fs::write(
            dir.path().join("codex.ps1"),
            format!(
                "if ($args[0] -eq '--help') {{ 'Options:'; '      {option}'; return }}\r\n\
                 foreach ($line in $input) {{ \"in:$line\" }}\r\n\
                 foreach ($argument in $args) {{ \"arg:$argument\" }}\r\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("codex.cmd"),
            format!(
                "@echo off\r\n\
                 if \"%~1\"==\"--help\" (echo Options:& echo       {option}& goto :eof)\r\n\
                 for /f \"delims=\" %%l in ('findstr \"^\"') do echo in:%%l\r\n\
                 :next\r\nif \"%~1\"==\"\" goto :eof\r\necho arg:%~1\r\nshift\r\ngoto next\r\n"
            ),
        )
        .unwrap();
        let function = powershell_snippet(&Config {
            codex_no_daemon: true,
            ..Config::default()
        });
        let function = &function[POWERSHELL.len()..];
        let script = format!(
            "$env:PATH = '{};' + $env:SystemRoot + '\\System32'\n\
             $global:__kaeru_cwd_file = 'tracked'\n{function}\n{calls}",
            dir.path().display()
        );
        let powershell = std::path::Path::new(&std::env::var("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
            ])
            .args(["-Command", &script])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
    }

    /// Runs the PowerShell snippet in Windows PowerShell under a prompt theme
    /// that shows `$?`, with a stand-in for `kaeru` that tracks the tab, then
    /// runs `commands` and returns what the prompt shows. The snippet only
    /// starts in an interactive console, so the test lifts that check.
    #[cfg(windows)]
    fn prompt_after(commands: &str) -> String {
        run_powershell_snippet("", &format!("{commands}\nprompt"))
    }

    /// Runs the PowerShell snippet as [`prompt_after`] does, then `commands`,
    /// with `first` at the start of the stand-in for `kaeru`, so that it can
    /// answer some commands itself, and returns what it all printed.
    #[cfg(windows)]
    fn run_powershell_snippet(first: &str, commands: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let cwd_file = dir.path().join("tab.cwd");
        std::fs::write(
            dir.path().join("kaeru.cmd"),
            format!("@echo off\r\n{first}\r\necho {}\r\n", cwd_file.display()),
        )
        .unwrap();
        let snippet = POWERSHELL.replace(
            "$Host.Name -eq 'ConsoleHost' -and -not [Console]::IsInputRedirected -and",
            "$true -and",
        );
        let script = format!(
            "$env:PATH = '{};' + $env:SystemRoot + '\\System32'\n\
             function global:prompt {{ \"theme sees $?\" }}\n{snippet}\n{commands}",
            dir.path().display()
        );
        let powershell = std::path::Path::new(&std::env::var("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
            ])
            .args(["-Command", &script])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    #[cfg(windows)]
    #[test]
    fn the_powershell_function_runs_the_code_that_kaeru_resume_prints() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("it's here");
        std::fs::create_dir(&folder).unwrap();
        // The stand-in echoes each line of the code, with ^ before &, which
        // cmd.exe would read as a second command.
        let code = powershell_run_lines(
            &folder.display().to_string(),
            &[],
            &["Convert-Path".into(), ".".into()],
        );
        let echoes: Vec<String> = code
            .lines()
            .map(|line| format!("echo {}", line.replace('&', "^&")))
            .collect();
        let answer = format!(
            "if not \"%~1 %~2 %~3\"==\"resume --shell powershell\" goto other\r\n\
             echo Resuming the session 1>&2\r\n{}\r\nexit /b 0\r\n:other",
            echoes.join("\r\n")
        );
        let shown = run_powershell_snippet(&answer, "kaeru resume\nkaeru list");
        let mut lines = shown.lines();
        // Only the end of the path, because the temporary folder can be
        // written in its short form, with names such as DEMO~1.
        let end = format!(
            r"{}\it's here",
            dir.path().file_name().unwrap().to_string_lossy()
        );
        assert!(
            lines.next().is_some_and(|line| line.trim().ends_with(&end)),
            "{shown}"
        );
        // Other commands run kaeru as they are.
        assert!(
            lines
                .next()
                .is_some_and(|line| line.trim().ends_with("tab.cwd"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_prompt_theme_still_sees_whether_the_last_command_failed() {
        assert_eq!(
            prompt_after("Get-Item 'C:\\no-such-folder' -ErrorAction SilentlyContinue"),
            "theme sees False"
        );
        assert_eq!(
            prompt_after("Get-Item 'C:\\' | Out-Null"),
            "theme sees True"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_prompt_theme_set_up_after_kaeru_doesn_t_turn_kaeru_s_prompt_off() {
        // The theme replaces the prompt function after the snippet ran, as
        // starship and Oh My Posh do from a later line of the profile.
        let shown = run_powershell_snippet(
            "",
            "function global:prompt { \"later theme sees $?\" }\n\
             Get-Item 'C:\\no-such-folder' -ErrorAction SilentlyContinue\n\
             prompt\n\
             [System.IO.File]::ReadAllText($global:__kaeru_cwd_file) -eq (Get-Location).ProviderPath",
        );
        let lines: Vec<&str> = shown.lines().collect();
        // The theme still sees that the last command failed, and kaeru's
        // part of the prompt wrote the folder.
        assert_eq!(lines, ["later theme sees False", "True"], "{shown}");
    }

    #[cfg(windows)]
    #[test]
    fn the_codex_function_adds_no_daemon_only_for_the_interactive_screen() {
        let printed = run_codex_function(
            true,
            "'1'; codex\n\
             '2'; codex resume --last\n\
             '3'; codex exec 'fix the tests'\n\
             '4'; codex --no-daemon\n\
             '5'; codex --remote ws://localhost:1\n\
             '6'; 'fix the tests' | codex exec -",
        );
        assert_eq!(
            printed.trim_end(),
            "1\narg:--no-daemon\n\
             2\narg:--no-daemon\narg:resume\narg:--last\n\
             3\narg:exec\narg:fix the tests\n\
             4\narg:--no-daemon\n\
             5\narg:--remote\narg:ws://localhost:1\n\
             6\nin:fix the tests\narg:exec\narg:-"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_codex_function_leaves_out_no_daemon_for_a_codex_without_it() {
        let printed = run_codex_function(false, "'1'; codex\n'2'; codex resume --last");
        assert_eq!(printed.trim_end(), "1\n2\narg:resume\narg:--last");
    }

    /// Runs `script` in `shell`, which `args` start in the `-c` mode, with a
    /// temporary folder as the script's last argument. The folder holds
    /// `function` as `codex.sh`, and a stand-in for Codex whose help lists
    /// `--no-daemon` when `has_flag` is true. The script goes to the folder,
    /// loads the function in a tracked tab, runs `codex resume --last` and
    /// `codex exec x`, and prints the function's answer. Returns that answer
    /// and the stand-in's calls, one per line.
    fn run_unix_codex_function(
        shell: &Path,
        args: &[&str],
        function: &str,
        script: &str,
        has_flag: bool,
    ) -> (String, String) {
        let dir = tempfile::tempdir().unwrap();
        let option = if has_flag {
            "--no-daemon"
        } else {
            "--no-alt-screen"
        };
        let stand_in = dir.path().join("codex");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = --help ]; then printf 'Options:\n      {option}  Run it\n'; exit; fi\n\
                 echo \"$*\" >>calls\n"
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("codex.sh"), function).unwrap();
        let output = std::process::Command::new(shell)
            .args(args)
            .arg(script)
            .arg(dir.path())
            .output()
            .unwrap();
        let answer = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();
        (answer, calls)
    }

    #[test]
    fn the_unix_codex_functions_add_no_daemon_only_when_codex_has_it() {
        let config = Config {
            codex_no_daemon: true,
            ..Config::default()
        };
        let posix = with_codex_function("", &config);
        // bash and zsh name the first argument after the script `$0`.
        let posix_script = "cd \"$0\" && PATH=\"$PWD:$PATH\" && __kaeru_cwd_file=tracked \
             && . ./codex.sh && codex resume --last && codex exec x \
             && echo \"$__kaeru_codex_no_daemon\"";
        let fish = fish_snippet(&config)[FISH.len()..].to_string();
        let fish_script = "cd $argv[1]; and set -gx PATH $PWD $PATH; \
             and set -g __kaeru_cwd_file tracked; and source codex.sh; \
             and codex resume --last; and codex exec x; and echo $__kaeru_codex_no_daemon";
        let mut shells = Vec::new();
        if let Some(bash) = test_bash() {
            shells.push((
                bash,
                vec!["--norc", "--noprofile", "-c"],
                &posix,
                posix_script,
            ));
        }
        if let Some(zsh) = test_zsh() {
            shells.push((zsh, vec!["-f", "-c"], &posix, posix_script));
        }
        if let Some(fish_shell) = test_fish() {
            shells.push((fish_shell, vec!["--no-config", "-c"], &fish, fish_script));
        }
        for (shell, args, function, script) in shells {
            for (has_flag, answer, calls) in [
                (true, "yes", "--no-daemon resume --last\nexec x\n"),
                (false, "no", "resume --last\nexec x\n"),
            ] {
                let (shown, called) =
                    run_unix_codex_function(&shell, &args, function, script, has_flag);
                assert_eq!(shown, answer, "{}", shell.display());
                assert_eq!(called, calls, "{}", shell.display());
            }
        }
    }

    #[test]
    fn a_shell_started_to_run_something_is_recognized() {
        assert!(runs_a_command(
            "powershell.exe -NoExit -EncodedCommand AAAA"
        ));
        assert!(runs_a_command("powershell -ec AAAA"));
        assert!(runs_a_command("pwsh -c Get-Date"));
        assert!(runs_a_command("powershell -File script.ps1"));
        assert!(!runs_a_command("powershell.exe"));
        assert!(!runs_a_command("powershell.exe -NoLogo -NoExit"));
        assert!(!runs_a_command("pwsh -ExecutionPolicy Bypass"));
    }

    /// Returns a store in a temporary folder that holds one waiting tab: a
    /// shell whose terminal is gone.
    fn store_with_a_waiting_tab() -> (tempfile::TempDir, Store) {
        use crate::engine::note::{ProcessRef, TerminalRef};
        use crate::engine::rules::TerminalShape;

        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        let note = Note::Shell(ShellNote {
            process: ProcessRef {
                pid: 20,
                started_ms: 2_000,
            },
            shell: "powershell".into(),
            cwd: r"C:\Users\demo\code\web-ui".into(),
            terminal: Some(TerminalRef {
                adapter: "windows-terminal".into(),
                process: ProcessRef {
                    pid: 10,
                    started_ms: 1_000,
                },
                shape: TerminalShape::Tabs,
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
        });
        store.save(&note).unwrap();
        (dir, store)
    }

    /// Returns what the store's notes mean when none of their processes run.
    fn review_with_nothing_running(store: &Store) -> Vec<Reviewed> {
        let table = FakeTable::new(&[]);
        store::review(store, &table, "win-1", &Config::default())
    }

    /// Returns the terminal of a tab of the terminal whose adapter is
    /// `adapter`, with the tab's id.
    fn tab_in(
        adapter: &str,
        tab_id: &str,
        terminal_started_ms: u64,
    ) -> crate::engine::note::TerminalRef {
        use crate::engine::note::{ProcessRef, TerminalRef};
        use crate::engine::rules::TerminalShape;
        TerminalRef {
            adapter: adapter.into(),
            process: ProcessRef {
                pid: 10,
                started_ms: terminal_started_ms,
            },
            shape: TerminalShape::Tabs,
            tab_id: Some(tab_id.into()),
            window: None,
            profile: None,
            exe: None,
        }
    }

    /// Saves the shell note of a tab of the terminal whose adapter is
    /// `adapter`, and its agent note when `agent` says so.
    fn save_tab(store: &Store, adapter: &str, pid: u32, tab_id: &str, agent: bool) {
        use crate::engine::note::{AgentNote, ProcessRef};
        let shell = ProcessRef {
            pid,
            started_ms: 2_000,
        };
        store
            .save(&Note::Shell(ShellNote {
                process: shell,
                shell: "powershell".into(),
                cwd: r"C:\Users\demo\code\api-server".into(),
                terminal: Some(tab_in(adapter, tab_id, 1_000)),
                session: "win-1".into(),
                offered: false,
                closed_ms: None,
                adopted_ms: None,
                not_remembered: false,
            }))
            .unwrap();
        if agent {
            store
                .save(&Note::Agent(AgentNote {
                    process: ProcessRef {
                        pid: pid + 1,
                        started_ms: 3_000,
                    },
                    agent: "claude".into(),
                    conversation: "00000000-0000-4000-8000-000000000001".into(),
                    cwd: r"C:\Users\demo\code\api-server".into(),
                    shell: Some(shell),
                    shell_name: Some("powershell".into()),
                    shell_exe: None,
                    terminal: Some(tab_in(adapter, tab_id, 1_000)),
                    transcript: None,
                    session: "win-1".into(),
                    offered: false,
                    closed_ms: None,
                    resumed_ms: None,
                }))
                .unwrap();
        }
    }

    /// Returns the shell note of a tab that its terminal restored.
    fn restored_tab(adapter: &str, tab_id: &str, terminal_started_ms: u64) -> Note {
        use crate::engine::note::ProcessRef;
        Note::Shell(ShellNote {
            process: ProcessRef {
                pid: 90,
                started_ms: terminal_started_ms + 500,
            },
            shell: "powershell".into(),
            cwd: r"C:\Users\demo\code\api-server".into(),
            terminal: Some(tab_in(adapter, tab_id, terminal_started_ms)),
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        })
    }

    /// Returns the names of the files of the notes in a store.
    fn note_files(store: &Store) -> Vec<String> {
        store
            .notes()
            .iter()
            .map(|stored| {
                stored
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    /// What [`claim`] finds for a restored tab whose agent session waits.
    fn waiting_session(orphan: bool) -> Claimed {
        Claimed {
            restored: true,
            resume: Some(ToResume {
                agent: "Claude Code".into(),
                orphan,
            }),
        }
    }

    #[test]
    fn a_tab_that_warp_restored_takes_over_its_notes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "warp", 20, "tab-a", true);
        save_tab(&store, "warp", 30, "tab-b", false);
        let reviewed = review_with_nothing_running(&store);
        // Tab a comes back, as Warp restores its tabs: its agent can resume.
        let now = 50_000;
        assert_eq!(
            claim(
                &store,
                &reviewed,
                &restored_tab("warp", "tab-a", 40_000),
                now,
                &FakeTable::new(&[])
            ),
            waiting_session(false)
        );
        let left = note_files(&store);
        assert!(left.iter().any(|name| name.starts_with("agent-21-")));
        assert!(!left.iter().any(|name| name.starts_with("shell-20-")));
        // Tab b hasn't come back yet, and Warp started just now: it waits.
        assert!(left.iter().any(|name| name.starts_with("shell-30-")));
        // Long after Warp started, it never will.
        let reviewed = review_with_nothing_running(&store);
        assert_eq!(
            claim(
                &store,
                &reviewed,
                &restored_tab("warp", "tab-c", 40_000),
                40_000 + RESTORE_WAIT_MS + 1,
                &FakeTable::new(&[])
            ),
            Claimed::default()
        );
        assert!(store.notes().is_empty());
    }

    #[test]
    fn a_session_that_outlived_its_crashed_warp_can_be_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "warp", 20, "tab-a", true);
        // Warp is gone, but its tab's shell and agent still run.
        let table = FakeTable::new(&[
            (21, Some(20), "claude.exe", Some(3_000)),
            (20, None, "powershell.exe", Some(2_000)),
        ]);
        let reviewed = store::review(&store, &table, "win-1", &Config::default());
        assert_eq!(
            claim(
                &store,
                &reviewed,
                &restored_tab("warp", "tab-a", 40_000),
                50_000,
                &table
            ),
            waiting_session(true)
        );
        // The restored tab is the tab now, so the old shell note is done.
        assert_eq!(store.notes().len(), 1);
    }

    #[test]
    fn warp_s_waiting_tabs_are_left_out_of_the_picker() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "warp", 20, "tab-a", true);
        let reviewed = review_with_nothing_running(&store);
        assert!(
            !offer(
                &store,
                &reviewed,
                &Config::default(),
                false,
                &mut Vec::new()
            )
            .unwrap()
        );
        assert_eq!(store.notes().len(), 2, "the notes wait for Warp's tab");
    }

    #[test]
    fn a_tab_that_iterm2_restored_takes_over_its_notes_and_the_rest_wait() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "iterm2", 20, "tab-a", true);
        save_tab(&store, "iterm2", 30, "tab-b", false);
        let reviewed = review_with_nothing_running(&store);
        assert_eq!(
            claim(
                &store,
                &reviewed,
                &restored_tab("iterm2", "tab-a", 40_000),
                40_000 + RESTORE_WAIT_MS + 1,
                &FakeTable::new(&[])
            ),
            waiting_session(false)
        );
        // iTerm2 doesn't always bring its tabs back, so tab b keeps waiting
        // for the picker, even long after iTerm2 started.
        let left = note_files(&store);
        assert!(!left.iter().any(|name| name.starts_with("shell-20-")));
        assert!(left.iter().any(|name| name.starts_with("agent-21-")));
        assert!(left.iter().any(|name| name.starts_with("shell-30-")));
        // A new tab that iTerm2 didn't restore claims nothing.
        let reviewed = review_with_nothing_running(&store);
        assert_eq!(
            claim(
                &store,
                &reviewed,
                &restored_tab("iterm2", "tab-new", 40_000),
                50_000,
                &FakeTable::new(&[])
            ),
            Claimed::default()
        );
        assert_eq!(store.notes().len(), 2);
    }

    #[test]
    fn iterm2_s_tabs_are_offered_unless_iterm2_brought_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "iterm2", 20, "tab-a", true);
        save_tab(&store, "iterm2", 30, "tab-b", false);
        // iTerm2 brought tab a back: its new shell runs, with the tab's id.
        let back = restored_tab("iterm2", "tab-a", 40_000);
        store.save(&back).unwrap();
        claim(
            &store,
            &review_with_nothing_running(&store),
            &back,
            50_000,
            &FakeTable::new(&[]),
        );
        let table = FakeTable::new(&[
            (90, Some(10), "zsh", Some(40_500)),
            (10, None, "iTermServer-3.6.10", Some(40_000)),
        ]);
        let reviewed = store::review(&store, &table, "win-1", &Config::default());
        let left: Vec<(bool, bool)> = reviewed
            .iter()
            .filter(|one| one.state == TabState::Waiting)
            .map(|one| {
                let agent = matches!(one.stored.note, Note::Agent(_));
                (agent, left_to_its_terminal(&one.stored.note, &reviewed))
            })
            .collect();
        // Tab a's agent waits for kaeru resume in its tab, and tab b, which
        // iTerm2 didn't bring back, is offered.
        assert!(left.contains(&(true, true)), "{left:?}");
        assert!(left.contains(&(false, false)), "{left:?}");
        assert_eq!(left.len(), 2);
        assert!(
            offer(
                &store,
                &reviewed,
                &Config::default(),
                false,
                &mut Vec::new()
            )
            .unwrap()
        );
    }

    #[test]
    fn a_restored_tab_doesn_t_ask_about_its_terminal_s_other_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        save_tab(&store, "iterm2", 30, "tab-b", false);
        save_tab(&store, "windows-terminal", 50, "tab-c", false);
        let reviewed = review_with_nothing_running(&store);
        // The notes started at the same time, so the order they are read in
        // depends on the file system.
        let adapters = |notes: &[Reviewed]| -> Vec<String> {
            let mut adapters: Vec<String> = notes
                .iter()
                .filter_map(|reviewed| Some(reviewed.stored.note.terminal()?.adapter.clone()))
                .collect();
            adapters.sort();
            adapters
        };
        assert_eq!(
            adapters(&askable(reviewed.clone(), None)),
            ["iterm2", "windows-terminal"]
        );
        // iTerm2 may be bringing tab b back at this moment.
        assert_eq!(
            adapters(&askable(reviewed, Some("iterm2"))),
            ["windows-terminal"]
        );
    }

    #[test]
    fn the_picker_waits_for_a_terminal_that_is_bringing_back_its_tabs() {
        let restoring = tab_in("iterm2", "tab-a", 40_000);
        assert_eq!(
            restore_settle(&restoring, 41_000),
            Duration::from_millis(4_000)
        );
        assert_eq!(restore_settle(&restoring, 60_000), Duration::ZERO);
        let never = tab_in("windows-terminal", "tab-a", 40_000);
        assert_eq!(restore_settle(&never, 41_000), Duration::ZERO);
    }

    #[test]
    fn only_the_first_new_tab_asks() {
        let (_dir, store) = store_with_a_waiting_tab();
        let config = Config::default();
        let reviewed = review_with_nothing_running(&store);
        let mut messages = Vec::new();
        assert!(offer(&store, &reviewed, &config, false, &mut messages).unwrap());
        assert!(messages.is_empty(), "the list says it all");
        // A test that starts a program at this moment gives it a copy of the
        // lock file until the program runs, and a tab that finds the lock
        // held waits quietly, so the reminder can take a moment.
        let reminded = (0..100).any(|_| {
            let reviewed = review_with_nothing_running(&store);
            assert!(!offer(&store, &reviewed, &config, false, &mut messages).unwrap());
            if messages.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            !messages.is_empty()
        });
        assert!(reminded);
        assert_eq!(store.notes().len(), 1, "the tab still waits");
        assert_eq!(
            messages,
            ["kaeru: 1 tab is waiting to come back. Run kaeru to see it."]
        );
    }

    #[test]
    fn a_restored_tab_says_how_to_resume_its_session() {
        let resume = ToResume {
            agent: "Claude Code".into(),
            orphan: false,
        };
        assert_eq!(
            resume_message(&resume),
            "kaeru: this tab had a Claude Code session. To resume it here, run kaeru resume."
        );
        let orphan = ToResume {
            orphan: true,
            ..resume
        };
        assert!(resume_message(&orphan).contains("still runs without a window"));
    }

    #[test]
    fn a_new_tab_waits_quietly_while_another_tab_holds_the_list() {
        let (_dir, store) = store_with_a_waiting_tab();
        // Another tab's picker holds the lock while it asks or reopens.
        let held = store.try_lock().unwrap().unwrap();
        let reviewed = review_with_nothing_running(&store);
        assert!(
            !offer(
                &store,
                &reviewed,
                &Config::default(),
                false,
                &mut Vec::new()
            )
            .unwrap()
        );
        assert!(!store.notes()[0].note.offered(), "it asks later, not now");
        drop(held);
        // A test that starts a program at this moment gives it a copy of the
        // lock file until the program runs, so the lock can take a moment
        // to be free.
        let asked = (0..100).any(|_| {
            let reviewed = review_with_nothing_running(&store);
            let asked = offer(
                &store,
                &reviewed,
                &Config::default(),
                false,
                &mut Vec::new(),
            )
            .unwrap();
            if !asked {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            asked
        });
        assert!(asked);
    }

    #[test]
    fn a_reopened_agent_tab_never_asks() {
        let (_dir, store) = store_with_a_waiting_tab();
        let reviewed = review_with_nothing_running(&store);
        assert!(!offer(&store, &reviewed, &Config::default(), true, &mut Vec::new()).unwrap());
        assert!(!store.notes()[0].note.offered());
    }

    #[test]
    fn tabs_that_the_options_leave_out_are_forgotten() {
        let (_dir, store) = store_with_a_waiting_tab();
        let config = Config {
            offer_shells: false,
            ..Config::default()
        };
        let reviewed = review_with_nothing_running(&store);
        assert!(!offer(&store, &reviewed, &config, false, &mut Vec::new()).unwrap());
        assert!(store.notes().is_empty());
    }
}
