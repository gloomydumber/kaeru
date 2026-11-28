//! What kaeru shows you: the picker, which `kaeru` and the first new tab after
//! the terminal closed show, and what `kaeru list` prints.

mod picker;

use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;

use crate::agents::Agent;
use crate::engine::note::Note;
use crate::engine::rules::TabState;
use crate::engine::tabs::{self, Tab};
use crate::os;
use crate::procs::system::SystemTable;
use crate::store::{self, Reviewed, Store, StoredNote};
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
        for entry in &entries {
            println!("{}   {}   {}", entry.name, entry.what, entry.folder);
        }
        println!("Run kaeru in a terminal to choose which tabs to reopen.");
        return Ok(());
    }
    let mut picker = Picker::new(entries, config);
    let choice = picker::run(&mut picker)?;
    if picker.config != config {
        store.save_config(&picker.config)?;
    }
    match choice {
        Choice::Later => Ok(()),
        Choice::Forget => {
            for stored in &waiting {
                store.remove(stored);
            }
            println!("Forgot {}.", count(tabs.len()));
            Ok(())
        }
        Choice::Reopen => reopen(&store, &waiting, &tabs, &picker.selected),
    }
}

/// Reopens the selected tabs, each in the terminal it came from, and forgets
/// the others. Every waiting note is deleted before the tabs start, so that
/// the new tabs don't ask about them again. The notes of tabs that couldn't be
/// opened are written back, so that those tabs keep waiting.
fn reopen(store: &Store, waiting: &[StoredNote], tabs: &[Tab], selected: &[bool]) -> Result<()> {
    for stored in waiting {
        store.remove(stored);
    }
    let mut groups: BTreeMap<(&str, Option<&str>), Vec<&Tab>> = BTreeMap::new();
    for (tab, _) in tabs.iter().zip(selected).filter(|(_, selected)| **selected) {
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
        terminal: terminal_name(&tab.terminal.adapter),
    }
}

/// Prints the tabs that kaeru tracks and the ones waiting to come back, for
/// `kaeru list`. Like every run, it first deletes the notes of closed tabs.
///
/// # Errors
///
/// Fails when the state folder or the session id can't be read.
pub fn list() -> Result<()> {
    let store = Store::open()?;
    let table = SystemTable::snapshot();
    let session = os::session_id()?;
    let reviewed = store::review(&store, &table, &session, store.config().single_window_close);
    if reviewed.is_empty() {
        println!("No tabs are tracked yet.");
        return Ok(());
    }
    for (title, state) in [
        ("Open", TabState::Open),
        ("Waiting to come back", TabState::Waiting),
    ] {
        let lines: Vec<String> = reviewed
            .iter()
            .filter(|reviewed| reviewed.state == state)
            .map(describe)
            .collect();
        if !lines.is_empty() {
            println!("{title}:");
            for line in lines {
                println!("  {line}");
            }
        }
    }
    Ok(())
}

/// Returns one line about a note: what runs in the tab, its folder and its
/// terminal.
fn describe(reviewed: &Reviewed) -> String {
    let what = match &reviewed.stored.note {
        Note::Shell(note) => &note.shell,
        Note::Agent(note) => &note.agent,
    };
    let terminal = reviewed.stored.note.terminal().map_or_else(
        || "unknown terminal".to_string(),
        |terminal| terminal_name(&terminal.adapter),
    );
    format!(
        "{what:<12} {}   ({terminal})",
        store::last_cwd(&reviewed.stored)
    )
}

/// Returns the name of the terminal whose adapter has the id `adapter`, or
/// the id itself when this version of kaeru has no such adapter.
fn terminal_name(adapter: &str) -> String {
    terminals::all()
        .iter()
        .find(|known| known.id() == adapter)
        .map_or_else(|| adapter.to_string(), |known| known.name().to_string())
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
    fn terminals_are_listed_by_name() {
        assert_eq!(terminal_name("windows-terminal"), "Windows Terminal");
        assert_eq!(
            terminal_name("some-future-terminal"),
            "some-future-terminal"
        );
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
    fn powershell_is_shown_by_its_name() {
        assert_eq!(shell_name(Some("pwsh")), "PowerShell");
        assert_eq!(shell_name(Some("powershell")), "PowerShell");
        assert_eq!(shell_name(Some("bash")), "bash");
    }

    #[test]
    fn folders_outside_home_keep_their_path() {
        assert_eq!(home_as_tilde("Q:\\elsewhere"), "Q:\\elsewhere");
    }
}
