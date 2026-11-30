//! What kaeru shows you: the picker, which `kaeru` and the first new tab after
//! the terminal closed show, what `kaeru list` prints, and the frog that
//! `kaeru install` starts with.

mod picker;

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;
use ratatui::crossterm::queue;
use ratatui::crossterm::style::{Color, Print, ResetColor, SetForegroundColor};

use crate::agents::Agent;
use crate::engine::note::Note;
use crate::engine::rules::TabState;
use crate::engine::tabs::{self, Tab};
use crate::os;
use crate::procs::system::SystemTable;
use crate::store::{self, Store, StoredNote};
use crate::terminals::{self, TabToOpen};
use picker::{Choice, Entry, Picker};

/// Shows the tabs that are waiting to come back, and reopens the ones that
/// the user picks, for `kaeru`. Without a terminal to draw in, it only lists
/// them.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read, the picker
/// can't be drawn, or a terminal can't open the tabs.
pub fn pick() -> Result<()> {
    let store = Store::open()?;
    let config = store.config();
    let table = SystemTable::snapshot();
    let session = os::session_id()?;
    let waiting: Vec<StoredNote> =
        store::review(&store, &table, &session, config.single_window_close)
            .into_iter()
            .filter(|reviewed| reviewed.state == TabState::Waiting)
            .map(|reviewed| reviewed.stored)
            .collect();
    let notes: Vec<(Note, String)> = waiting
        .iter()
        .map(|stored| (stored.note.clone(), store::last_cwd(stored)))
        .collect();
    let tabs = tabs::to_offer(&notes, &config);
    if tabs.is_empty() {
        // Notes that the options leave out would never come back.
        for stored in &waiting {
            store.remove(stored);
        }
        println!("No tabs are waiting to come back.");
        return Ok(());
    }
    let entries: Vec<Entry> = tabs.iter().map(entry).collect();
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        for line in picker::columns(&entries) {
            println!("{line}");
        }
        println!("Run kaeru in a terminal to choose which tabs to reopen.");
        return Ok(());
    }
    let mut picker = Picker::new(entries, config);
    picker.color = colors_wanted();
    let choice = picker::run(&mut picker)?;
    if picker.config != config {
        store.save_config(&picker.config)?;
    }
    match choice {
        Choice::Later => Ok(()),
        Choice::Done => reopen(&store, &waiting, &tabs, &picker.checked),
    }
}

/// Reopens the checked tabs, each in the terminal it came from, and forgets
/// the others. Every waiting note is deleted before the tabs start, so that
/// the new tabs don't ask about them again. The notes of tabs that couldn't be
/// opened are written back, so that those tabs keep waiting.
fn reopen(store: &Store, waiting: &[StoredNote], tabs: &[Tab], checked: &[bool]) -> Result<()> {
    for stored in waiting {
        store.remove(stored);
    }
    let mut groups: BTreeMap<(&str, Option<&str>), Vec<&Tab>> = BTreeMap::new();
    for (tab, _) in tabs.iter().zip(checked).filter(|(_, checked)| **checked) {
        if Path::new(&tab.cwd).is_dir() {
            let terminal = (tab.terminal.adapter.as_str(), tab.terminal.exe.as_deref());
            groups.entry(terminal).or_default().push(tab);
        } else {
            println!("Not reopened, because its folder is gone: {}", tab.cwd);
        }
    }
    let adapters = terminals::all();
    let mut opened = 0;
    let mut failure = None;
    for ((adapter_id, exe), group) in groups {
        let result = match adapters.iter().find(|adapter| adapter.id() == adapter_id) {
            Some(adapter) => {
                let to_open: Vec<TabToOpen> = group.iter().map(|tab| tab_to_open(tab)).collect();
                adapter.reopen(exe.map(Path::new), &to_open)
            }
            None => Err(anyhow::anyhow!(
                "this version of kaeru doesn't know the terminal {adapter_id}"
            )),
        };
        match result {
            Ok(()) => opened += group.len(),
            Err(error) => {
                for &index in group.iter().flat_map(|tab| &tab.notes) {
                    let _ = store.save(&waiting[index].note);
                }
                failure.get_or_insert(error);
            }
        }
    }
    if opened > 0 {
        println!("Reopened {}.", count(opened));
    }
    let forgotten = checked.iter().filter(|checked| !**checked).count();
    if forgotten > 0 {
        println!("Forgot {}.", count(forgotten));
    }
    failure.map_or(Ok(()), Err)
}

/// Returns what a terminal needs to know to open a tab again.
fn tab_to_open(tab: &Tab) -> TabToOpen {
    let run = tab
        .agent
        .as_ref()
        .and_then(|note| Some(Agent::from_id(&note.agent)?.resume_command(note)))
        .unwrap_or_default();
    TabToOpen {
        title: folder_name(&tab.cwd).to_string(),
        cwd: tab.cwd.clone(),
        profile: tab.terminal.profile.clone(),
        shell: tab.shell.clone(),
        run,
    }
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
        None => (shell_name(tab.shell.as_deref()), String::new()),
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

/// Prints the tabs that kaeru tracks, one line each, for `kaeru list`: the
/// open ones, and the ones waiting to come back, which are the tabs that
/// `kaeru` offers. Like every run, it first deletes the notes of closed tabs.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read.
pub fn list() -> Result<()> {
    let store = Store::open()?;
    let config = store.config();
    let table = SystemTable::snapshot();
    let session = os::session_id()?;
    let reviewed = store::review(&store, &table, &session, config.single_window_close);
    let notes_in = |state: TabState| -> Vec<(Note, String)> {
        reviewed
            .iter()
            .filter(|reviewed| reviewed.state == state)
            .map(|reviewed| {
                (
                    reviewed.stored.note.clone(),
                    store::last_cwd(&reviewed.stored),
                )
            })
            .collect()
    };
    let open = tabs::group(&notes_in(TabState::Open));
    let waiting = tabs::to_offer(&notes_in(TabState::Waiting), &config);
    if open.is_empty() && waiting.is_empty() {
        println!("No tabs are tracked yet.");
        return Ok(());
    }
    // One set of columns for both lists, so that they line up.
    let entries: Vec<Entry> = open.iter().chain(&waiting).map(entry).collect();
    let lines = picker::columns(&entries);
    let (open_lines, waiting_lines) = lines.split_at(open.len());
    for (title, lines) in [
        ("Open", open_lines),
        ("Waiting to come back", waiting_lines),
    ] {
        if !lines.is_empty() {
            println!("{title}:");
            for line in lines {
                println!("  {line}");
            }
        }
    }
    Ok(())
}

/// kaeru's frog, line by line, with the text to its right: kaeru's name and
/// what it does. The frog's lines have one width, so that the text lines up.
const GREETING: [(&str, &str); 4] = [
    ("   (o)____(o)  ", " kaeru"),
    (
        "  /          \\ ",
        " Your tabs come back after the terminal closes.",
    ),
    (" |  \\______/  |", ""),
    ("  \\__________/ ", ""),
];

/// Prints kaeru's frog, with kaeru's name and what it does to its right,
/// which `kaeru install` shows first. The frog is in the terminal's green,
/// unless colors are off or the output isn't a terminal.
///
/// # Errors
///
/// Fails when standard output can't be written to.
pub fn greet() -> io::Result<()> {
    let color = colors_wanted() && io::stdout().is_terminal();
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

/// Returns whether kaeru may use colors, which it may unless `NO_COLOR` is
/// set to something.
fn colors_wanted() -> bool {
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
fn home_as_tilde(cwd: &str) -> String {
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
    fn powershell_is_shown_by_its_name() {
        assert_eq!(shell_name(Some("pwsh")), "PowerShell");
        assert_eq!(shell_name(Some("powershell")), "PowerShell");
        assert_eq!(shell_name(Some("bash")), "bash");
    }

    #[test]
    fn the_frog_lines_have_one_width_so_that_the_text_lines_up() {
        let width = GREETING[0].0.len();
        assert!(GREETING.iter().all(|(frog, _)| frog.len() == width));
    }

    #[test]
    fn folders_outside_home_keep_their_path() {
        assert_eq!(home_as_tilde("Q:\\elsewhere"), "Q:\\elsewhere");
    }
}
