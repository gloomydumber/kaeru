//! What kaeru shows you: the picker and its options screen, which are not
//! built yet, and what `kaeru list` prints.

use anyhow::Result;

use crate::engine::note::Note;
use crate::engine::rules::{SingleWindowClose, TabState};
use crate::os;
use crate::procs::system::SystemTable;
use crate::store::{self, Reviewed, Store};
use crate::terminals;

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
    let reviewed = store::review(&store, &table, &session, SingleWindowClose::default());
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
}
