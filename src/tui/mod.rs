//! What kaeru shows you: the picker, which `kaeru` and the first new tab after
//! the terminal closed show, what `kaeru list` prints, and the frog that
//! `kaeru install` starts with, which grows from a tadpole.

mod frog;
mod manage;
mod picker;

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::style::{
    Attribute, Color, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use ratatui::crossterm::{cursor, queue, terminal};

use crate::agents::Agent;
use crate::engine::config::Config;
use crate::engine::note::{AgentNote, Note, ShellNote, TerminalRef};
use crate::engine::remember;
use crate::engine::rules::Liveness;
use crate::engine::rules::TabState;
use crate::engine::tabs::{self, Seen, Tab};
use crate::os;
use crate::procs::{self, system::SystemTable};
use crate::shells::{self, Shell};
use crate::store::{self, Reviewed, Store, StoredNote};
use crate::terminals::{self, Env, TabToOpen};
use manage::{Action, Manager, Remember, Row, Section};
use picker::{Choice, Entry, Picker};

/// The exit code with which `kaeru` tells the shell snippet to close its tab:
/// a new tab that only showed the picker, and whose tabs all came back in its
/// own window, would otherwise be one tab more than there were.
pub const CLOSE_THIS_TAB: u8 = 4;

/// The variable that the snippet sets for `kaeru` when it shows the picker by
/// itself, in a new tab.
const NEW_TAB_VAR: &str = "KAERU_NEW_TAB";

/// The variable in which the bash snippet tells `kaeru` the process id of
/// the shell that shows the picker. Through `winpty`, kaeru's own lineage
/// doesn't lead back to that shell.
const SHELL_PID_VAR: &str = "KAERU_SHELL_PID";

/// How long kaeru waits between two tabs that it reopens. Each tab starts a
/// shell, and maybe an agent, so opening them all at once can load a slow
/// computer heavily.
const PAUSE: Duration = Duration::from_secs(1);

/// Shows the tabs that are waiting to come back, and reopens the ones that
/// the user picks, for `kaeru`. Without a terminal to draw in, it only lists
/// them. It exits with [`CLOSE_THIS_TAB`] when the snippet should close the
/// tab it ran in.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read, the picker
/// can't be drawn, or a terminal can't open the tabs.
pub fn pick() -> Result<ExitCode> {
    let store = Store::open()?;
    let config = store.config();
    let env: Env = std::env::vars().collect();
    let mut table = SystemTable::snapshot();
    // A terminal that brings back its own tabs may still be starting them,
    // and each of them takes over its notes as it starts.
    let lineage = table.lineage(std::process::id());
    if let Some((_, terminal)) = terminals::tab_of(&terminals::all(), &env, &lineage) {
        let wait = shells::restore_settle(&terminal, store::now_ms());
        if !wait.is_zero() {
            std::thread::sleep(wait);
            table = SystemTable::snapshot();
        }
    }
    let session = os::session_id()?;
    crate::install::adopt::refresh(&store, &mut table);
    let reviewed = store::review(&store, &table, &session, &config);
    let waiting: Vec<StoredNote> = reviewed
        .iter()
        .filter(|one| one.state == TabState::Waiting)
        .filter(|one| !shells::left_to_its_terminal(&one.stored.note, &reviewed))
        .map(|one| one.stored.clone())
        .collect();
    let notes: Vec<(Note, Seen)> = waiting
        .iter()
        .map(|stored| (stored.note.clone(), store::last_seen(stored)))
        .collect();
    let mut tabs = tabs::to_offer(&notes, &config);
    if tabs.is_empty() {
        // Notes that the options leave out would never come back.
        for stored in &waiting {
            store.remove(stored);
        }
    }
    let by_itself = env.contains_key(NEW_TAB_VAR);
    let mut stored = waiting;
    let closed_tabs = add_closed(&mut stored, &reviewed, &config, by_itself);
    if tabs.is_empty() && closed_tabs.is_empty() {
        // A new tab that showed the list by itself found the tabs gone
        // meanwhile, as when their terminal brought them back itself, and
        // has nothing to say.
        if !by_itself {
            println!("No tabs are waiting to come back. To change the options, run kaeru options.");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let offered = tabs.len();
    tabs.extend(closed_tabs);
    let entries: Vec<Entry> = tabs.iter().map(entry).collect();
    if !can_draw() {
        for (index, line) in picker::columns(&entries, None).iter().enumerate() {
            if index == offered {
                println!("{}:", manage::section_title(Section::Closed));
            }
            println!("{line}");
        }
        if std::env::var_os("MSYSTEM").is_some() && std::io::stdin().is_terminal() {
            println!("To choose which tabs to reopen, run winpty kaeru in this window.");
        } else {
            println!("Run kaeru in a terminal to choose which tabs to reopen.");
        }
        return Ok(ExitCode::SUCCESS);
    }
    // Held until the tabs are reopened, so that two pickers never reopen the
    // same tabs, and so that a new tab doesn't ask while this one does.
    let Some(_lock) = store.try_lock()? else {
        println!("kaeru's list is already open in another tab. Choose there, or close it first.");
        return Ok(ExitCode::SUCCESS);
    };
    let mut picker = Picker::new(entries, offered, config.clone());
    picker.color = colors_wanted();
    let choice = picker::run(&mut picker)?;
    if picker.config != config {
        store.save_config(&picker.config)?;
    }
    if choice == Choice::Later {
        return Ok(ExitCode::SUCCESS);
    }
    let to_open = in_opening_order(&tabs, &picker.checked);
    let shells: Vec<ShellNote> = store
        .notes()
        .into_iter()
        .filter_map(|stored| match stored.note {
            // A closed tab's process id can belong to this tab's shell now.
            Note::Shell(shell) if shell.closed_ms.is_none() => Some(shell),
            _ => None,
        })
        .collect();
    // The shell that shows the picker, and its tab's terminal.
    let lineage = table.lineage(std::process::id());
    let found = terminals::tab_or_noted(&terminals::all(), &env, &lineage, &shells);
    let asking = env
        .get(SHELL_PID_VAR)
        .and_then(|pid| pid.parse::<u32>().ok())
        .or_else(|| {
            let (index, _) = found.as_ref()?;
            Some(lineage.get(*index)?.pid)
        });
    let here = found.map(|(_, terminal)| terminal).or_else(|| {
        shells
            .iter()
            .find(|shell| Some(shell.process.pid) == asking)?
            .terminal
            .clone()
    });
    // The tab closes only when it was new and every tab came back next to it.
    let close = by_itself
        && !to_open.is_empty()
        && to_open.iter().all(|tab| {
            here.as_ref()
                .is_some_and(|here| same_terminal(here, &tab.terminal))
        });
    let reopened = reopen(&store, &stored, &to_open, &picker.config)?;
    let forgotten = picker.forgotten();
    if forgotten > 0 {
        println!("Forgot {}.", count(forgotten));
    }
    if close && reopened == to_open.len() {
        // The tab goes away on purpose, so its note goes too, so that it
        // isn't offered when kaeru offers closed single windows.
        for stored in store.notes() {
            if let Note::Shell(shell) = &stored.note
                && Some(shell.process.pid) == asking
                && shell.closed_ms.is_none()
            {
                store.remove(&stored);
            }
        }
        Ok(ExitCode::from(CLOSE_THIS_TAB))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

/// Adds the notes of the closed tabs among `reviewed` to the end of `stored`,
/// and returns those tabs, with the places of their notes in `stored`. A
/// list that shows `by_itself` is about the tabs that went away with their
/// terminal, so it gets none.
fn add_closed(
    stored: &mut Vec<StoredNote>,
    reviewed: &[Reviewed],
    config: &Config,
    by_itself: bool,
) -> Vec<Tab> {
    if by_itself {
        return Vec::new();
    }
    let first = stored.len();
    stored.extend(
        reviewed
            .iter()
            .filter(|one| one.state == TabState::Closed)
            .map(|one| one.stored.clone()),
    );
    let notes: Vec<(Note, Seen)> = stored[first..]
        .iter()
        .map(|one| (one.note.clone(), store::last_seen(one)))
        .collect();
    let mut tabs = tabs::recently_closed(&notes, config);
    for index in tabs.iter_mut().flat_map(|tab| &mut tab.notes) {
        *index += first;
    }
    tabs
}

/// Returns the checked tabs in the order they were first opened, which is the
/// order they come back in. Terminals don't tell kaeru where a tab sat, so a
/// tab that was moved comes back where it was first opened.
fn in_opening_order<'a>(tabs: &'a [Tab], checked: &[bool]) -> Vec<&'a Tab> {
    let mut chosen: Vec<&Tab> = tabs
        .iter()
        .zip(checked)
        .filter(|(_, checked)| **checked)
        .map(|(tab, _)| tab)
        .collect();
    chosen.sort_by_key(|tab| tab.started_ms);
    chosen
}

/// Returns whether two tabs are in the same copy of the same terminal.
fn same_terminal(a: &TerminalRef, b: &TerminalRef) -> bool {
    a.adapter == b.adapter
        && a.exe.as_deref().map(str::to_ascii_lowercase)
            == b.exe.as_deref().map(str::to_ascii_lowercase)
}

/// Reopens tabs one at a time, each in the terminal it came from, with a
/// pause between them, and returns how many came back. A terminal that opens
/// tabs together, such as Windows Terminal, gets its tabs that follow each
/// other in one go instead, and each of them that runs something waits a
/// pause longer than the one before it. The waiting notes of tabs that
/// weren't chosen are deleted first, which forgets them, and the notes of
/// closed tabs that weren't chosen stay. A chosen tab's
/// notes are deleted just before the tab opens, so that the new tab
/// doesn't ask about them again, and so that the tabs not opened yet keep
/// waiting if kaeru is stopped partway. The notes of tabs that couldn't be
/// opened are written back, so that those tabs keep waiting. The options
/// say whether agent sessions keep their effort level.
///
/// # Errors
///
/// Fails, after trying every tab, when a terminal couldn't open one.
fn reopen(store: &Store, notes: &[StoredNote], tabs: &[&Tab], config: &Config) -> Result<usize> {
    let (tabs, own_window) = by_window(tabs, |tab| Path::new(&tab.cwd).is_dir());
    let chosen: Vec<usize> = tabs
        .iter()
        .flat_map(|tab| tab.notes.iter().copied())
        .collect();
    for (index, stored) in notes.iter().enumerate() {
        if !chosen.contains(&index) && stored.note.closed_ms().is_none() {
            store.remove(stored);
        }
    }
    let plan: Vec<store::Reopening> = tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| store::Reopening {
            number: index + 1,
            total: tabs.len(),
            cwd: tab.cwd.clone(),
        })
        .collect();
    // Without the plan, the tabs only don't say how far it has come.
    if let Err(error) = store.plan_reopening(&plan) {
        store.log(&format!("{error:#}"));
    }
    let adapters = terminals::all();
    let adapter_of = |tab: &Tab| {
        adapters
            .iter()
            .find(|adapter| adapter.id() == tab.terminal.adapter)
    };
    let together = |tab: &Tab| adapter_of(tab).is_some_and(|adapter| adapter.opens_tabs_together());
    let mut opened = 0;
    let mut failure = None;
    for (batch_number, batch) in batches(&tabs, |a, b| {
        together(a) && same_terminal(&a.terminal, &b.terminal)
    })
    .into_iter()
    .enumerate()
    {
        if batch_number > 0 {
            std::thread::sleep(PAUSE);
        }
        let first = tabs[batch[0]];
        let mut opens = Vec::new();
        let mut taken = Vec::new();
        let mut delay_s = 0;
        for &number in &batch {
            let tab = tabs[number];
            // A shell note keeps the folder its tab was last in, in case the
            // tab can't open and the note is written back.
            taken.extend(tab.notes.iter().map(|&index| {
                let mut note = notes[index].note.clone();
                if let Note::Shell(shell) = &mut note {
                    shell.cwd = store::last_seen(&notes[index]).cwd;
                }
                note
            }));
            for &index in &tab.notes {
                store.remove(&notes[index]);
            }
            if !Path::new(&tab.cwd).is_dir() {
                println!("Not reopened, because its folder is gone: {}", tab.cwd);
                continue;
            }
            println!(
                "Reopening {} of {}: {}",
                number + 1,
                tabs.len(),
                folder_name(&tab.cwd)
            );
            let mut open = tab_to_open(tab, config.keep_effort);
            open.new_window = own_window[number];
            // Tabs that open together start their agents one after another,
            // a pause apart, as tabs that open one at a time do.
            if together(tab) && !open.run.is_empty() {
                open.delay_s = delay_s;
                delay_s += PAUSE.as_secs();
            }
            if runs_in_bash(&open, &tab.terminal) {
                let file = shells::write_bash_run_file(
                    store.dir(),
                    &open.cwd,
                    &open.record,
                    &open.run,
                    open.delay_s,
                )?;
                open.rcfile = Some(file.display().to_string());
            }
            opens.push(open);
        }
        if opens.is_empty() {
            continue;
        }
        let result = match adapter_of(first) {
            Some(adapter) => {
                let exe = first.terminal.exe.as_deref().map(Path::new);
                adapter.reopen(exe, &opens)
            }
            None => Err(anyhow::anyhow!(
                "this version of kaeru doesn't know the terminal {}",
                first.terminal.adapter
            )),
        };
        match result {
            Ok(()) => opened += opens.len(),
            Err(error) => {
                for note in &taken {
                    let _ = store.save(note);
                }
                failure.get_or_insert(error);
            }
        }
    }
    if opened > 0 {
        println!("Reopened {}.", count(opened));
    }
    failure.map_or(Ok(opened), Err)
}

/// Returns the numbers of `tabs` in groups to open together, in order: a tab
/// joins the group before it when `joins` says so for the group's last tab
/// and it, and starts a group of its own otherwise.
fn batches<T>(tabs: &[T], joins: impl Fn(&T, &T) -> bool) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for number in 0..tabs.len() {
        match groups.last_mut() {
            Some(group) if joins(&tabs[group[group.len() - 1]], &tabs[number]) => {
                group.push(number);
            }
            _ => groups.push(vec![number]),
        }
    }
    groups
}

/// Returns the tabs in the order to open them, with the tabs of each window
/// together, in the order of each window's first tab, and says for each one
/// whether it starts a window of its own: the first one that `opens` of
/// each window after the first, for each terminal process. The first
/// window's tabs join the terminal's front window, as tabs without a window
/// do, and each window's other tabs join the window that its first tab
/// started.
fn by_window<'a>(tabs: &[&'a Tab], opens: impl Fn(&Tab) -> bool) -> (Vec<&'a Tab>, Vec<bool>) {
    let key = |tab: &Tab| {
        let terminal = &tab.terminal;
        let window = terminal.window.clone()?;
        Some((terminal.adapter.clone(), terminal.process, window))
    };
    // Each group is one window's tabs, or one tab without a window.
    let mut groups: Vec<Vec<&'a Tab>> = Vec::new();
    for &tab in tabs {
        let found = key(tab).and_then(|wanted| {
            groups
                .iter()
                .position(|group| key(group[0]).as_ref() == Some(&wanted))
        });
        match found {
            Some(index) => groups[index].push(tab),
            None => groups.push(vec![tab]),
        }
    }
    let mut ordered = Vec::new();
    let mut own_window = Vec::new();
    let mut started = Vec::new();
    for group in groups {
        let window = key(group[0]);
        let mut first = true;
        for tab in group {
            let starts = match &window {
                Some((adapter, process, _)) if first && opens(tab) => {
                    first = false;
                    // The terminal's first window is its front one.
                    let earlier = started.contains(&(adapter.clone(), *process));
                    started.push((adapter.clone(), *process));
                    earlier
                }
                _ => false,
            };
            ordered.push(tab);
            own_window.push(starts);
        }
    }
    (ordered, own_window)
}

/// Returns what a terminal needs to know to open a tab again. With
/// `keep_effort`, its agent session comes back at the effort level that it
/// used last.
fn tab_to_open(tab: &Tab, keep_effort: bool) -> TabToOpen {
    let agent = tab
        .agent
        .as_ref()
        .and_then(|note| Some((Agent::from_id(&note.agent)?, note)));
    let run = agent
        .map(|(agent, note)| agent.resume_command(note, keep_effort))
        .unwrap_or_default();
    let record = agent
        .map(|(agent, note)| record_command(agent, note, &run))
        .unwrap_or_default();
    TabToOpen {
        title: folder_name(&tab.cwd).to_string(),
        cwd: tab.cwd.clone(),
        profile: tab.terminal.profile.clone(),
        shell: tab.shell.clone(),
        run,
        record,
        shell_exe: tab.agent.as_ref().and_then(|note| note.shell_exe.clone()),
        rcfile: None,
        new_window: false,
        delay_s: 0,
    }
}

/// Returns the command that records the agent session of `note` in a
/// reopened tab before `run` resumes it: `kaeru shell resume`, as separate
/// arguments. The agent's hook notes the session only once the agent runs,
/// which Codex does at the session's first message, and a tab that closes
/// before then would lose it. It is empty when `run` doesn't resume the
/// session, because its conversation is gone and the agent starts anew.
/// `run` names the session by its id, or by a file whose name holds the id,
/// as pi's command can.
fn record_command(agent: Agent, note: &AgentNote, run: &[String]) -> Vec<String> {
    let id = note.conversation.as_str();
    if id.is_empty() || !run.iter().any(|word| word.contains(id)) {
        return Vec::new();
    }
    ["kaeru", "shell", "resume", agent.id(), &note.conversation]
        .map(String::from)
        .to_vec()
}

/// Returns whether a tab that runs something comes back in bash, which then
/// reads a file that kaeru writes: on Windows, when its shell was bash, and
/// in mintty, whose windows run bash. Elsewhere, terminals start the tab's
/// shell with the code in a variable, or type it in.
fn runs_in_bash(tab: &TabToOpen, terminal: &TerminalRef) -> bool {
    cfg!(windows)
        && !tab.run.is_empty()
        && (tab
            .shell
            .as_deref()
            .is_some_and(|shell| shell.eq_ignore_ascii_case("bash"))
            || terminal.adapter == "mintty")
}

/// Returns a tab as the picker shows it.
fn entry(tab: &Tab) -> Entry {
    let (what, when) = match &tab.agent {
        Some(note) => match Agent::from_id(&note.agent) {
            Some(agent) => {
                let when = agent
                    .conversation_file(note)
                    .map_or_else(|| "no messages yet".to_string(), |file| last_used(&file));
                (agent.name().to_string(), when)
            }
            None => (note.agent.clone(), String::new()),
        },
        None => {
            let when = tab.last_prompt_ms.map(ago_ms).unwrap_or_default();
            (shell_name(tab.shell.as_deref()), when)
        }
    };
    // An adopted tab's folder can be older than the tab's, and the list
    // says so.
    let what = if tab.adopted {
        format!("{what} (adopted)")
    } else {
        what
    };
    Entry {
        agent: tab.agent.is_some(),
        name: folder_name(&tab.cwd).to_string(),
        what,
        when,
        folder: home_as_tilde(&tab.cwd),
        terminal: terminals::name_of(&tab.terminal.adapter),
    }
}

/// Shows the tabs that kaeru tracks, for `kaeru list`: the open ones, the
/// ones waiting to come back, which are the tabs that `kaeru` offers, the
/// ones whose terminal brought them back by itself, where `kaeru resume`
/// continues their sessions, and the ones you closed recently. In a
/// terminal, it shows them on a screen where you turn remembering on or off
/// for an open tab and forget a gone one, and prints the list as it is when
/// you leave. Otherwise, or while another tab holds kaeru's list, it only
/// prints the list. The lines fit the terminal's width.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read, or the
/// screen can't be drawn.
pub fn list() -> Result<()> {
    let store = Store::open()?;
    let mut rows = listed(&store)?;
    if rows.is_empty() {
        println!("No tabs are tracked yet.");
        return Ok(());
    }
    if can_draw() {
        // Held while the screen shows, so that the picker doesn't reopen or
        // forget tabs that this screen changes at the same moment.
        match store.try_lock()? {
            Some(_lock) => {
                let mut manager = Manager::new(rows, colors_wanted());
                manage::run(&mut manager, |action, row| apply(&store, action, row))?;
                rows = listed(&store)?;
            }
            None => {
                println!("kaeru's list is open in another tab, so this one only shows the tabs.")
            }
        }
    }
    print_rows(&rows);
    Ok(())
}

/// Returns the tabs that kaeru tracks, as the rows of `kaeru list`, open
/// ones first.
fn listed(store: &Store) -> Result<Vec<Row>> {
    let config = store.config();
    let mut table = SystemTable::snapshot();
    let session = os::session_id()?;
    crate::install::adopt::refresh(store, &mut table);
    let reviewed = store::review(store, &table, &session, &config);
    let home = dirs::home_dir().map(|home| home.display().to_string());
    let mut rows = Vec::new();
    // A waiting tab is either offered, or left to its terminal, which brings
    // it back by itself, as the picker decides.
    for (section, state, left) in [
        (Section::Open, TabState::Open, false),
        (Section::Waiting, TabState::Waiting, false),
        (Section::Left, TabState::Waiting, true),
        (Section::Closed, TabState::Closed, false),
    ] {
        let stored: Vec<&StoredNote> = reviewed
            .iter()
            .filter(|one| one.state == state)
            .filter(|one| {
                state != TabState::Waiting
                    || shells::left_to_its_terminal(&one.stored.note, &reviewed) == left
            })
            .map(|one| &one.stored)
            .collect();
        let notes: Vec<(Note, Seen)> = stored
            .iter()
            .map(|one| (one.note.clone(), store::last_seen(one)))
            .collect();
        let tabs = match section {
            Section::Waiting => tabs::to_offer(&notes, &config),
            Section::Closed => tabs::recently_closed(&notes, &config),
            Section::Open | Section::Left => tabs::group(&notes),
        };
        for tab in &tabs {
            let shell = tab
                .notes
                .iter()
                .find(|&&index| matches!(stored[index].note, Note::Shell(_)))
                .map(|&index| stored[index]);
            let remember = match shell.map(|one| &one.note) {
                Some(Note::Shell(note)) if note.not_remembered => Remember::Off,
                _ if remember::in_folders(&tab.cwd, &config.never_remember, home.as_deref()) => {
                    Remember::Folder
                }
                _ => Remember::On,
            };
            rows.push(Row {
                entry: entry(tab),
                section,
                paths: tab
                    .notes
                    .iter()
                    .map(|&index| stored[index].path.clone())
                    .collect(),
                shell: shell.map(|one| one.path.clone()),
                remember,
            });
        }
    }
    Ok(rows)
}

/// Makes a change that you asked for on the screen of `kaeru list`: turns
/// remembering on or off in a tab's shell note, or deletes a gone tab's
/// notes.
///
/// # Errors
///
/// Fails when a note can't be read or written.
fn apply(store: &Store, action: Action, row: &Row) -> Result<()> {
    match action {
        Action::Toggle(_) => {
            let path = row
                .shell
                .as_ref()
                .context("kaeru doesn't track this tab's shell")?;
            let Note::Shell(mut shell) = store.read(path).context("can't read the tab's note")?
            else {
                anyhow::bail!("the tab's note isn't a shell's");
            };
            shell.not_remembered = !shell.not_remembered;
            store.save(&Note::Shell(shell))?;
        }
        Action::Forget(_) => {
            for path in &row.paths {
                if let Ok(note) = store.read(path) {
                    store.remove(&StoredNote {
                        path: path.clone(),
                        note,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Prints the rows of `kaeru list`, one line each, under the title of their
/// part of the list. An open tab that kaeru doesn't remember says so.
fn print_rows(rows: &[Row]) {
    // One set of columns for all the parts, so that they line up.
    let entries: Vec<Entry> = rows.iter().map(|row| row.entry.clone()).collect();
    let fit = io::stdout()
        .is_terminal()
        .then(|| terminal::size().ok())
        .flatten()
        .map(|(columns, _)| usize::from(columns).saturating_sub(2));
    let lines = picker::columns(&entries, fit);
    for section in manage::SECTIONS {
        let mut in_it = rows
            .iter()
            .zip(&lines)
            .filter(|(row, _)| row.section == section)
            .peekable();
        if in_it.peek().is_none() {
            continue;
        }
        println!("{}:", manage::section_title(section));
        for (row, line) in in_it {
            let off = match row.remember {
                Remember::On => "",
                Remember::Off => "   (not remembered)",
                Remember::Folder => "   (not remembered: never-remember folder)",
            };
            println!("  {line}{off}");
        }
    }
}

/// kaeru's frog, line by line, with the text to its right: kaeru's name and
/// what it does. The frog's lines have one width, so that the text lines up.
/// It shows where the animated frog can't.
const GREETING: [(&str, &str); 4] = [
    ("   (o)____(o)  ", " kaeru"),
    (
        "  /          \\ ",
        " Your tabs come back after the terminal closes.",
    ),
    (" |  \\______/  |", ""),
    ("  \\__________/ ", ""),
];

/// What kaeru does, in one line, which shows next to the animated frog.
const TAGLINE: &str = "Your tabs come back after the terminal closes.";

/// Shows kaeru's frog, with kaeru's name and what it does, which `kaeru
/// install` starts with. In a terminal that can show it, a tadpole turns
/// into the frog, and any key skips to the end. Otherwise, the frog is drawn in
/// characters, in the terminal's green unless colors are off.
///
/// # Errors
///
/// Fails when standard output can't be written to.
pub fn greet() -> io::Result<()> {
    let color = colors_wanted() && io::stdout().is_terminal();
    let size = terminal::size().unwrap_or((0, 0));
    let term_program = std::env::var("TERM_PROGRAM").ok();
    // A terminal that can't do what the animation needs gets the frog drawn
    // in characters.
    if color && can_draw() && fits_the_animation(size) {
        let full_color = full_color(term_program.as_deref());
        if animate_frog(size.0, full_color, true).is_ok() {
            return Ok(());
        }
    } else if color && term_program.as_deref() == Some("mintty") && !can_draw() {
        // mintty, such as Git Bash's own window, shows the animation, but a
        // Windows program there has no console to learn the window's size
        // or read single keys from. So kaeru takes mintty's own default
        // width, and the animation plays to its end.
        let columns = mintty_columns(std::env::var("COLUMNS").ok().as_deref());
        if animate_frog(columns, true, false).is_ok() {
            return Ok(());
        }
    }
    let mut out = io::stdout().lock();
    for (frog, text) in GREETING {
        let frog = if text.is_empty() {
            frog.trim_end()
        } else {
            frog
        };
        if color {
            queue!(
                out,
                SetForegroundColor(Color::DarkGreen),
                Print(frog),
                ResetColor
            )?;
        } else {
            queue!(out, Print(frog))?;
        }
        queue!(out, Print(text), Print("\n"))?;
    }
    queue!(out, Print("\n"))?;
    out.flush()
}

/// Returns whether a terminal of `(columns, rows)` has room for the animated
/// frog, with a line below it.
fn fits_the_animation((columns, rows): (u16, u16)) -> bool {
    columns >= frog::COLUMNS + 2 && rows > frog::ROWS + 1
}

/// Returns how wide a mintty window is taken to be: `COLUMNS` when the shell
/// exports it, and otherwise mintty's default of 80 columns.
fn mintty_columns(columns: Option<&str>) -> u16 {
    columns
        .and_then(|columns| columns.trim().parse().ok())
        .unwrap_or(80)
}

/// Returns whether the terminal, named by `TERM_PROGRAM`, shows any color of
/// red, green and blue. macOS Terminal shows only 256 colors.
fn full_color(term_program: Option<&str>) -> bool {
    term_program != Some("Apple_Terminal")
}

/// Adds a command's escape code to a text. The animation writes escape codes
/// itself, so that it also works where there is no Windows console for
/// crossterm to call instead, as in mintty.
fn put(text: &mut String, command: impl ratatui::crossterm::Command) {
    // Writing to a String can't fail.
    let _ = command.write_ansi(text);
}

/// Plays the frog's animation where the cursor is, and leaves the last frame,
/// with kaeru's name and what it does next to the frog, or below it when the
/// terminal, `columns` wide, is too narrow. With `keys`, keys are read raw
/// while it plays, so that any key, Ctrl+C too, skips to the end.
fn animate_frog(columns: u16, full_color: bool, keys: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    let rows = frog::ROWS;
    if keys {
        // Through crossterm first, which turns on escape codes in a Windows
        // console.
        queue!(out, cursor::Hide)?;
    }
    // Room for the frog first, so that drawing it never scrolls the screen.
    let mut text = "\n".repeat(usize::from(rows));
    put(&mut text, cursor::MoveUp(rows));
    put(&mut text, cursor::Hide);
    out.write_all(text.as_bytes())?;
    out.flush()?;
    if keys {
        terminal::enable_raw_mode()?;
    }
    let played = play(&mut out, full_color, keys);
    if keys {
        let _ = terminal::disable_raw_mode();
    }
    let side = frog::COLUMNS + 2;
    let beside = usize::from(columns) >= usize::from(side) + TAGLINE.len();
    let mut text = String::new();
    if beside {
        // The name and the tagline go in the middle rows.
        put(&mut text, cursor::MoveDown(rows / 2 - 1));
        put(&mut text, cursor::MoveToColumn(side));
        put(&mut text, SetForegroundColor(Color::DarkGreen));
        put(&mut text, SetAttribute(Attribute::Bold));
        text.push_str("kaeru");
        put(&mut text, SetAttribute(Attribute::Reset));
        put(&mut text, ResetColor);
        put(&mut text, cursor::MoveDown(1));
        put(&mut text, cursor::MoveToColumn(side));
        text.push_str(TAGLINE);
        put(&mut text, cursor::MoveDown(rows - rows / 2));
    } else {
        put(&mut text, cursor::MoveDown(rows));
    }
    put(&mut text, cursor::MoveToColumn(0));
    put(&mut text, cursor::Show);
    if !beside {
        text.push_str(&format!("kaeru: {TAGLINE}\n"));
    }
    text.push('\n');
    let finished = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    played.and(finished)
}

/// Draws the frames of the frog's animation at 20 a second until the last
/// one. With `keys`, a key shows the last one at once. The cursor starts and
/// ends at the frog's top left.
fn play(out: &mut impl Write, full_color: bool, keys: bool) -> io::Result<()> {
    let started = Instant::now();
    loop {
        let t = started.elapsed().as_secs_f64();
        let frame = frame_text(&frog::frame(t.min(frog::LENGTH)), full_color);
        out.write_all(frame.as_bytes())?;
        out.flush()?;
        if t >= frog::LENGTH {
            return Ok(());
        }
        if !keys {
            std::thread::sleep(frog::FRAME);
        } else if event::poll(frog::FRAME)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            let last = frame_text(&frog::frame(frog::LENGTH), full_color);
            out.write_all(last.as_bytes())?;
            return out.flush();
        }
    }
}

/// Returns one frame of the frog's animation as text with escape codes: it
/// draws the rows from the cursor down, and moves the cursor back to where
/// it started.
fn frame_text(cells: &[frog::Cell], full_color: bool) -> String {
    let paint = |rgb: [u8; 3]| {
        if full_color {
            Color::Rgb {
                r: rgb[0],
                g: rgb[1],
                b: rgb[2],
            }
        } else {
            Color::AnsiValue(frog::to_256(rgb))
        }
    };
    let rows: Vec<&[frog::Cell]> = cells.chunks(usize::from(frog::COLUMNS)).collect();
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        put(&mut text, cursor::MoveToColumn(0));
        for cell in *row {
            if cell.dots == 0 {
                put(&mut text, ResetColor);
                text.push(' ');
                continue;
            }
            put(
                &mut text,
                SetBackgroundColor(cell.bg.map_or(Color::Reset, paint)),
            );
            put(&mut text, SetForegroundColor(paint(cell.fg)));
            text.push(cell.symbol());
        }
        put(&mut text, ResetColor);
        if index + 1 < rows.len() {
            put(&mut text, cursor::MoveDown(1));
        }
    }
    let up = u16::try_from(rows.len().saturating_sub(1)).unwrap_or(0);
    if up > 0 {
        put(&mut text, cursor::MoveUp(up));
    }
    text
}

/// Resumes, in this tab, the agent session that ran in it before its
/// terminal restored the tab by itself, for `kaeru resume`. kaeru doesn't do
/// this by itself, because a terminal sends a tab input while it sets the tab
/// up, which a question would read as its answer, so a restored tab only says
/// that you can run `kaeru resume`.
///
/// With `shell`, kaeru prints the code that resumes the session for that
/// shell to run, and its messages go to stderr. The snippet's `kaeru`
/// function runs `kaeru resume` that way, so that the session runs in the
/// tab's shell, as if you typed its command, and no kaeru process waits
/// while it runs. A kaeru that waits would keep its own file in use, and on
/// Windows, an update can't replace a file that is in use.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read, or the
/// agent can't be started.
pub fn resume(shell: Option<Shell>) -> Result<ExitCode> {
    // What the shell runs goes to stdout, so with a shell, the messages for
    // you go to stderr, which the shell shows.
    let say = |message: String| {
        if shell.is_some() {
            eprintln!("{message}");
        } else {
            println!("{message}");
        }
    };
    let store = Store::open()?;
    let config = store.config();
    let mut table = SystemTable::snapshot();
    let session = os::session_id()?;
    let env: Env = std::env::vars().collect();
    let lineage = table.lineage(std::process::id());
    let Some(here) = terminals::tab_of(&terminals::all(), &env, &lineage)
        .map(|(_, mut terminal)| {
            terminals::find_tab_id(&mut terminal);
            terminal
        })
        .filter(|terminal| terminal.tab_id.is_some())
    else {
        say("This isn't a tab that its terminal restored, so no session waits in it.".into());
        return Ok(ExitCode::SUCCESS);
    };
    let reviewed = store::review(&store, &table, &session, &config);
    // The session ran in this tab in the terminal's run before: the same tab
    // id, from a terminal process that is gone. It waits, or it still runs
    // without a window, because that terminal ended without ending it.
    let found = reviewed.into_iter().find_map(|reviewed| {
        let Note::Agent(note) = &reviewed.stored.note else {
            return None;
        };
        let old = note.terminal.as_ref()?;
        let from_before = old.adapter == here.adapter
            && old.tab_id == here.tab_id
            && old.process != here.process
            && procs::liveness(&table, &old.process) != Liveness::Running;
        let orphan = procs::liveness(&table, &note.process) == Liveness::Running;
        (from_before && (reviewed.state == TabState::Waiting || orphan))
            .then(|| (reviewed.stored.clone(), note.clone(), orphan))
    });
    let Some((stored, note, orphan)) = found else {
        say("No agent session waits to be resumed in this tab.".into());
        return Ok(ExitCode::SUCCESS);
    };
    let Some(agent) = Agent::from_id(&note.agent) else {
        return Ok(ExitCode::SUCCESS);
    };
    if orphan {
        // Two processes on one conversation would get in each other's way,
        // so the one without a window ends first, and its shell with it. A
        // note that kaeru wrote as it resumed the session names only the
        // shell, so what runs in that shell ends.
        if note.resumed_ms.is_some() {
            for process in table.below(&note.process) {
                table.end(&process);
            }
        } else {
            table.end(&note.process);
        }
        if let Some(shell) = &note.shell {
            table.end(shell);
        }
        std::thread::sleep(PAUSE);
        say(format!(
            "Ended the {} session that ran without a window.",
            agent.name()
        ));
    }
    store.remove(&stored);
    let words = agent.resume_command(&note, config.keep_effort);
    // The agent's hook notes the session once it runs, which Codex does only
    // at the session's first message, so kaeru notes it for this tab first.
    if !record_command(agent, &note, &words).is_empty()
        && let Err(error) = crate::agents::record_resumed(
            &store,
            agent,
            &note.conversation,
            &note.cwd,
            note.transcript.clone(),
        )
    {
        store.log(&format!("resume: {error:#}"));
    }
    let note = &note;
    say(format!(
        "Resuming the {} session: {}",
        agent.name(),
        words.join(" ")
    ));
    if let Some(shell) = shell {
        println!("{}", shells::run_code(shell, &note.cwd, &[], &words));
        return Ok(ExitCode::SUCCESS);
    }
    let status = command_for(&words)?
        .current_dir(&note.cwd)
        .status()
        .with_context(|| format!("can't start {}", words.join(" ")))?;
    Ok(ExitCode::from(
        status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1),
    ))
}

/// Returns the command that runs these words, the program first. On
/// Windows, the program is looked up on the PATH with the extensions in
/// `PATHEXT`, because agents that npm installs are `.cmd` files, which run
/// through `cmd.exe`.
pub(crate) fn command_for(words: &[String]) -> Result<std::process::Command> {
    let (program, arguments) = words.split_first().context("there is nothing to run")?;
    if cfg!(windows)
        && let Some(found) = find_program(program)
    {
        let extension = found
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        if matches!(extension.as_deref(), Some("cmd" | "bat")) {
            let mut command = std::process::Command::new("cmd.exe");
            command.arg("/c").arg(found).args(arguments);
            return Ok(command);
        }
        let mut command = std::process::Command::new(found);
        command.args(arguments);
        return Ok(command);
    }
    let mut command = std::process::Command::new(program);
    command.args(arguments);
    Ok(command)
}

/// Returns where a program is on the PATH, with the first extension in
/// `PATHEXT` that exists, as Windows looks programs up.
fn find_program(program: &str) -> Option<std::path::PathBuf> {
    let extensions = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|folder| {
        extensions
            .split(';')
            .filter(|extension| !extension.is_empty())
            .map(|extension| folder.join(format!("{program}{extension}")))
            .find(|candidate| candidate.is_file())
    })
}

/// Shows the options and saves them when the user leaves, for
/// `kaeru options`. Without a terminal to draw in, it prints them.
///
/// # Errors
///
/// Fails when the state folder can't be opened, the options can't be drawn,
/// or they can't be saved.
pub fn options() -> Result<()> {
    let store = Store::open()?;
    let config = store.config();
    if !can_draw() {
        print!("{}", toml::to_string(&config)?);
        if std::env::var_os("MSYSTEM").is_some() && io::stdin().is_terminal() {
            println!(
                "These are kaeru's options. To change them in this window, run winpty kaeru options."
            );
        } else {
            println!("These are kaeru's options. Run kaeru options in a terminal to change them.");
        }
        return Ok(());
    }
    let mut picker = Picker::options(config.clone());
    picker.color = colors_wanted();
    picker::run(&mut picker)?;
    if picker.config == config {
        println!("The options stay as they were.");
    } else {
        store.save_config(&picker.config)?;
        println!("Saved the options.");
    }
    Ok(())
}

/// Returns whether kaeru can draw the picker: its input and output are a
/// terminal, and on Windows, its input is a console. In mintty, a Windows
/// program reads from a pipe that Rust counts as a terminal, but the picker
/// can't draw there without `winpty`.
fn can_draw() -> bool {
    let console = cfg!(not(windows)) || console_input();
    io::stdin().is_terminal() && io::stdout().is_terminal() && console
}

/// Returns whether kaeru's input is a Windows console.
#[cfg(windows)]
fn console_input() -> bool {
    os::has_console_input()
}

/// Returns true: only Windows has consoles.
#[cfg(not(windows))]
fn console_input() -> bool {
    true
}

/// Returns whether kaeru may use colors, which it may unless `NO_COLOR` is
/// set to something.
pub fn colors_wanted() -> bool {
    picker::colors_allowed(std::env::var_os("NO_COLOR").as_deref())
}

/// Returns a shell's name as the picker shows it, such as `PowerShell`.
fn shell_name(shell: Option<&str>) -> String {
    match shell {
        Some(shell)
            if shell.eq_ignore_ascii_case("powershell") || shell.eq_ignore_ascii_case("pwsh") =>
        {
            "PowerShell".into()
        }
        Some(shell) if shell.eq_ignore_ascii_case("bash") => "Bash".into(),
        Some(shell) => shell.into(),
        None => "shell".into(),
    }
}

/// Returns the last part of a folder's path, which names the tab. It works
/// for `\` and `/`, whichever OS wrote the path.
fn folder_name(cwd: &str) -> &str {
    let trimmed = cwd.trim_end_matches(['\\', '/']);
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(cwd)
}

/// Returns a folder's path with the home folder written as `~`, which makes
/// it shorter.
pub fn home_as_tilde(cwd: &str) -> String {
    let Some(home) = dirs::home_dir() else {
        return cwd.into();
    };
    let home = home.display().to_string();
    let rest = cwd.get(home.len()..).filter(|_| {
        cwd.get(..home.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(&home))
    });
    match rest {
        Some(rest) if rest.is_empty() || rest.starts_with(['\\', '/']) => format!("~{rest}"),
        _ => cwd.into(),
    }
}

/// Returns how long ago a time, in milliseconds since the Unix epoch, was,
/// in words.
fn ago_ms(ms: u64) -> String {
    let now = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let then = u128::from(ms);
    ago(u64::try_from(now.saturating_sub(then) / 1_000).unwrap_or(u64::MAX))
}

/// Returns how long ago a file was last changed, in words.
fn last_used(file: &Path) -> String {
    let seconds = std::fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .map_or(0, |elapsed| elapsed.as_secs());
    ago(seconds)
}

/// Returns a time span in words, such as `40 minutes ago`.
fn ago(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3_600 => (seconds / 60, "minute"),
        3_600..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural} ago")
}

/// Returns a number of tabs in words, such as `1 tab` or `3 tabs`.
fn count(tabs: usize) -> String {
    if tabs == 1 {
        "1 tab".into()
    } else {
        format!("{tabs} tabs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_that_follow_each_other_in_a_terminal_that_opens_them_together_are_one_batch() {
        // Each letter stands for a tab's terminal; capitals open together.
        let tabs = ['W', 'W', 'm', 'm', 'W', 'X', 'X'];
        let joins = |a: &char, b: &char| a.is_uppercase() && a == b;
        assert_eq!(
            batches(&tabs, joins),
            [vec![0, 1], vec![2], vec![3], vec![4], vec![5, 6]]
        );
        assert!(batches(&[] as &[char], joins).is_empty());
    }

    #[test]
    fn a_reopened_tab_records_the_session_that_its_command_resumes() {
        const ID: &str = "00000000-0000-4000-8000-000000000001";
        let note = AgentNote {
            process: crate::engine::note::ProcessRef {
                pid: 30,
                started_ms: 3_000,
            },
            agent: "pi".into(),
            conversation: ID.into(),
            cwd: "/home/demo/code/api-server".into(),
            shell: None,
            shell_name: None,
            shell_exe: None,
            terminal: None,
            transcript: None,
            session: "1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        };
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let record = ["kaeru", "shell", "resume", "pi", ID];
        let by_id = words(&format!("pi --session {ID}"));
        assert_eq!(record_command(Agent::Pi, &note, &by_id), record);
        // pi resumes a session of another folder from its file.
        let file = format!("/home/demo/sessions/time_{ID}.jsonl");
        let by_file = words(&format!("pi --session {file}"));
        assert_eq!(record_command(Agent::Pi, &note, &by_file), record);
        // A session whose conversation is gone starts anew.
        assert!(record_command(Agent::Pi, &note, &words("pi")).is_empty());
    }

    #[test]
    fn a_tab_is_named_after_its_folder() {
        assert_eq!(folder_name(r"C:\Users\demo\code\mobile-app"), "mobile-app");
        assert_eq!(folder_name("/home/demo/code/api-server/"), "api-server");
        assert_eq!(folder_name(r"D:\"), "D:");
    }

    #[test]
    fn time_spans_read_as_words() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(40 * 60), "40 minutes ago");
        assert_eq!(ago(2 * 3_600), "2 hours ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }

    #[test]

    fn shells_are_shown_by_their_names() {
        assert_eq!(shell_name(Some("pwsh")), "PowerShell");
        assert_eq!(shell_name(Some("powershell")), "PowerShell");
        assert_eq!(shell_name(Some("bash")), "Bash");
        assert_eq!(shell_name(Some("fish")), "fish");
    }

    #[test]
    fn closed_tabs_that_arent_chosen_stay_and_waiting_ones_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        let save = |pid, closed_ms| {
            let note = Note::Shell(ShellNote {
                process: crate::engine::note::ProcessRef { pid, started_ms: 1 },
                shell: "zsh".into(),
                cwd: "/home/demo/code/web-ui".into(),
                terminal: Some(terminal("terminal")),
                session: "win-1".into(),
                offered: false,
                closed_ms,
                adopted_ms: None,
                not_remembered: false,
            });
            let path = store.save(&note).unwrap();
            StoredNote { path, note }
        };
        let mut stored = vec![save(10, None)];
        let reviewed = [Reviewed {
            stored: save(20, Some(5)),
            state: TabState::Closed,
        }];
        let config = Config::default();
        assert!(add_closed(&mut stored, &reviewed, &config, true).is_empty());
        let closed = add_closed(&mut stored, &reviewed, &config, false);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].notes, [1], "its place after the waiting note");
        reopen(&store, &stored, &[], &Config::default()).unwrap();
        assert!(!stored[0].path.exists());
        assert!(stored[1].path.exists());
    }

    fn terminal(exe: &str) -> TerminalRef {
        TerminalRef {
            adapter: "windows-terminal".into(),
            process: crate::engine::note::ProcessRef {
                pid: 1,
                started_ms: 100,
            },
            shape: crate::engine::rules::TerminalShape::Tabs,
            tab_id: None,
            window: None,
            profile: None,
            exe: Some(exe.into()),
        }
    }

    fn tab(cwd: &str, started_ms: u64) -> Tab {
        Tab {
            notes: Vec::new(),
            cwd: cwd.into(),
            shell: None,
            agent: None,
            terminal: terminal(r"C:\Apps\WindowsTerminal.exe"),
            started_ms,
            last_prompt_ms: None,
            adopted: false,
        }
    }

    fn in_window(cwd: &str, window: Option<&str>) -> Tab {
        let mut tab = tab(cwd, 1_000);
        tab.terminal.adapter = "ghostty".into();
        tab.terminal.window = window.map(Into::into);
        tab
    }

    fn cwds_and_windows<'a>(ordered: &'a (Vec<&Tab>, Vec<bool>)) -> Vec<(&'a str, bool)> {
        ordered
            .0
            .iter()
            .map(|tab| tab.cwd.as_str())
            .zip(ordered.1.iter().copied())
            .collect()
    }

    #[test]
    fn tabs_of_each_window_come_back_together_in_a_window_of_their_own() {
        let tabs = [
            in_window("a1", Some("window-a")),
            in_window("b1", Some("window-b")),
            in_window("a2", Some("window-a")),
            in_window("loose", None),
            in_window("b2", Some("window-b")),
        ];
        let tabs: Vec<&Tab> = tabs.iter().collect();
        assert_eq!(
            cwds_and_windows(&by_window(&tabs, |_| true)),
            [
                ("a1", false),
                ("a2", false),
                ("b1", true),
                ("b2", false),
                ("loose", false)
            ]
        );
    }

    #[test]
    fn a_window_whose_first_tab_cant_open_starts_with_its_next_tab() {
        let tabs = [
            in_window("a1", Some("window-a")),
            in_window("b1", Some("window-b")),
            in_window("b2", Some("window-b")),
        ];
        let tabs: Vec<&Tab> = tabs.iter().collect();
        assert_eq!(
            cwds_and_windows(&by_window(&tabs, |tab| tab.cwd != "b1")),
            [("a1", false), ("b1", false), ("b2", true)]
        );
    }

    #[test]
    fn windows_of_another_terminal_process_dont_count() {
        let tabs = [in_window("a1", Some("window-a")), {
            let mut other = in_window("c1", Some("window-c"));
            other.terminal.process.started_ms = 999;
            other
        }];
        let tabs: Vec<&Tab> = tabs.iter().collect();
        assert_eq!(
            cwds_and_windows(&by_window(&tabs, |_| true)),
            [("a1", false), ("c1", false)]
        );
    }

    #[test]
    fn checked_tabs_come_back_in_the_order_they_were_opened() {
        // As the picker lists them: agent sessions first.
        let tabs = [
            tab("agent-opened-third", 3_000),
            tab("agent-opened-first", 1_000),
            tab("shell-opened-second", 2_000),
            tab("shell-unchecked", 500),
        ];
        let order: Vec<&str> = in_opening_order(&tabs, &[true, true, true, false])
            .iter()
            .map(|tab| tab.cwd.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "agent-opened-first",
                "shell-opened-second",
                "agent-opened-third"
            ]
        );
    }

    #[test]
    fn tabs_of_another_copy_of_the_terminal_are_elsewhere() {
        let here = terminal(r"C:\Apps\WindowsTerminal.exe");
        assert!(same_terminal(
            &here,
            &terminal(r"c:\apps\windowsterminal.exe")
        ));
        assert!(!same_terminal(
            &here,
            &terminal(r"D:\Portable\WindowsTerminal.exe")
        ));
    }

    #[test]
    fn the_frog_lines_have_one_width_so_that_the_text_lines_up() {
        let width = GREETING[0].0.len();
        assert!(GREETING.iter().all(|(frog, _)| frog.len() == width));
    }

    #[test]
    fn the_frog_is_animated_only_where_it_fits() {
        assert!(fits_the_animation((80, 24)));
        assert!(!fits_the_animation((frog::COLUMNS, 24)));
        assert!(!fits_the_animation((80, frog::ROWS)));
    }

    #[test]
    fn mintty_is_taken_to_be_as_wide_as_its_default() {
        assert_eq!(mintty_columns(None), 80);
        assert_eq!(mintty_columns(Some("120")), 120);
        assert_eq!(mintty_columns(Some("wide")), 80);
    }

    #[test]
    fn a_frame_is_drawn_with_escape_codes_and_returns_the_cursor() {
        // With NO_COLOR set, crossterm leaves colors out, as no-color.org
        // asks. This turns them on for the whole test run, so that the test
        // passes in any shell.
        ratatui::crossterm::style::force_color_output(true);
        let text = frame_text(&frog::frame(frog::LENGTH), true);
        // It starts at the left, draws in true color, and moves back up.
        assert!(text.starts_with("\x1b[1G"));
        assert!(text.contains("\x1b[38;2;"));
        assert!(text.ends_with(&format!("\x1b[{}A", frog::ROWS - 1)));
        assert!(text.chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c)));
        let few = frame_text(&frog::frame(frog::LENGTH), false);
        assert!(few.contains("\x1b[38;5;") && !few.contains("\x1b[38;2;"));
    }

    #[test]
    fn macos_terminal_gets_256_colors() {
        assert!(!full_color(Some("Apple_Terminal")));
        assert!(full_color(Some("iTerm.app")));
        assert!(full_color(None));
    }

    #[test]
    fn folders_outside_home_keep_their_path() {
        assert_eq!(home_as_tilde("Q:\\elsewhere"), "Q:\\elsewhere");
    }
}
