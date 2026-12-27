//! Notes on disk: one JSON file per note in kaeru's state folder, the `.cwd`
//! file that a shell keeps its folder in, the lock that lets only one tab ask
//! about waiting tabs, the plan of the tabs being reopened, and the log of the
//! commands that print nothing.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::engine::config::Config;
use crate::engine::note::{Note, ProcessRef};
use crate::engine::remember;
use crate::engine::rules::{self, Facts, Liveness, TabState, TerminalShape};
use crate::engine::tabs::{self, Seen};
use crate::procs::{self, ProcessTable};
use crate::terminals::{self, Restores};

/// The environment variable that moves the state folder, and with it the
/// config file, for tests and for trying kaeru without touching the real
/// notes.
pub const STATE_DIR_VAR: &str = "KAERU_STATE_DIR";

/// How large the log may grow, in bytes, before it starts over.
const LOG_LIMIT: u64 = 256 * 1024;

/// How long a plan of reopened tabs counts, after which a tab that opens
/// isn't one of them.
const PLAN_LIFETIME: std::time::Duration = std::time::Duration::from_secs(120);

/// A tab that the picker reopens: its place in the order they come back,
/// how many come back, and its folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reopening {
    pub number: usize,
    pub total: usize,
    pub cwd: String,
}

/// kaeru's state folder, and its config file.
pub struct Store {
    dir: PathBuf,
    config: PathBuf,
}

/// A note, and the file it was read from.
#[derive(Debug, Clone)]
pub struct StoredNote {
    pub path: PathBuf,
    pub note: Note,
}

/// A note, and what it means now.
#[derive(Debug, Clone)]
pub struct Reviewed {
    pub stored: StoredNote,
    pub state: TabState,
}

impl Store {
    /// Returns the state folder: the one in `KAERU_STATE_DIR` when that is
    /// set, or else the OS's usual place for app state. The config file is
    /// in the OS's usual place for app config, or in the state folder when
    /// `KAERU_STATE_DIR` is set.
    ///
    /// # Errors
    ///
    /// Fails when the OS has no such place, or the folder can't be created.
    pub fn open() -> Result<Store> {
        if let Some(dir) = std::env::var_os(STATE_DIR_VAR) {
            return Store::at(PathBuf::from(dir));
        }
        let mut store =
            Store::at(default_dir().context("this system has no folder for app state")?)?;
        if let Some(config) = dirs::config_dir() {
            store.config = config.join("kaeru").join("config.toml");
        }
        Ok(store)
    }

    /// Returns the store in `dir`, with its config file there too, creating
    /// the folders it needs.
    ///
    /// # Errors
    ///
    /// Fails when the folders can't be created.
    pub fn at(dir: PathBuf) -> Result<Store> {
        let notes = dir.join("notes");
        fs::create_dir_all(&notes).with_context(|| format!("can't create {}", notes.display()))?;
        let config = dir.join("config.toml");
        Ok(Store { dir, config })
    }

    /// Returns the user's options from the config file, or the defaults when
    /// there is no file. A file that can't be read is logged, and the
    /// defaults are used.
    pub fn config(&self) -> Config {
        let Ok(text) = fs::read_to_string(&self.config) else {
            return Config::default();
        };
        toml::from_str(&text).unwrap_or_else(|error| {
            self.log(&format!("can't read {}: {error}", self.config.display()));
            Config::default()
        })
    }

    /// Saves the user's options to the config file.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be written.
    pub fn save_config(&self, config: &Config) -> Result<()> {
        if let Some(folder) = self.config.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&self.config, toml::to_string(config)?)
            .with_context(|| format!("can't write {}", self.config.display()))
    }

    /// Returns the note in one file, as it is on disk now.
    ///
    /// # Errors
    ///
    /// Fails when the file is gone or can't be read.
    pub fn read(&self, path: &Path) -> Result<Note> {
        read_note(path)
    }

    /// Returns every note, oldest process first. A file that can't be read
    /// is skipped and logged.
    pub fn notes(&self) -> Vec<StoredNote> {
        let Ok(entries) = fs::read_dir(self.notes_dir()) else {
            return Vec::new();
        };
        let mut notes: Vec<StoredNote> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .filter_map(|path| match read_note(&path) {
                Ok(note) => Some(StoredNote { path, note }),
                Err(error) => {
                    self.log(&format!("skipped {}: {error:#}", path.display()));
                    None
                }
            })
            .collect();
        notes.sort_by_key(|stored| stored.note.process().started_ms);
        notes
    }

    /// Returns the path that a note is saved at.
    pub fn path_of(&self, note: &Note) -> PathBuf {
        self.notes_dir().join(file_name(note))
    }

    /// Writes a note, replacing an earlier one for the same process. The note
    /// goes to a temporary file that is then renamed, to avoid half-written
    /// notes after a crash.
    ///
    /// # Errors
    ///
    /// Fails when the file can't be written.
    pub fn save(&self, note: &Note) -> Result<PathBuf> {
        let path = self.path_of(note);
        let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec_pretty(note)?)
            .with_context(|| format!("can't write {}", temp.display()))?;
        if let Err(error) = fs::rename(&temp, &path) {
            let _ = fs::remove_file(&temp);
            return Err(error).with_context(|| format!("can't write {}", path.display()));
        }
        Ok(path)
    }

    /// Deletes a note, and the `.cwd` file of a shell note.
    pub fn remove(&self, stored: &StoredNote) {
        let _ = fs::remove_file(&stored.path);
        let _ = fs::remove_file(cwd_file(&stored.path));
    }

    /// Returns the state folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Deletes everything kaeru keeps: the notes, the lock, the log and the
    /// config file, and then the state folder if nothing else is in it. Only
    /// kaeru's own files are deleted, even when `KAERU_STATE_DIR` points to a
    /// folder that holds other files too.
    ///
    /// # Errors
    ///
    /// Fails when the notes folder can't be deleted.
    pub fn delete_all(&self) -> Result<()> {
        let notes = self.notes_dir();
        if notes.exists() {
            fs::remove_dir_all(&notes)
                .with_context(|| format!("can't delete {}", notes.display()))?;
        }
        for file in [self.dir.join("lock"), self.log_path(), self.config.clone()] {
            let _ = fs::remove_file(file);
        }
        let _ = fs::remove_dir(&self.dir);
        if let Some(folder) = self.config.parent() {
            let _ = fs::remove_dir(folder);
        }
        Ok(())
    }

    /// Takes the lock that lets only one tab ask about waiting tabs, or
    /// returns `None` when another process holds it. The lock is released
    /// when the returned file is dropped, or when the process ends.
    ///
    /// # Errors
    ///
    /// Fails when the lock file can't be opened.
    pub fn try_lock(&self) -> Result<Option<File>> {
        let path = self.dir.join("lock");
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .with_context(|| format!("can't open {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("can't lock {}", path.display()))
            }
        }
    }

    /// Writes the plan of the tabs that the picker is about to reopen, so
    /// that each of them can say how far the reopening has come once it
    /// opens. The terminal shows each new tab as it opens, so the picker's
    /// own tab, which says the same, is out of sight.
    ///
    /// # Errors
    ///
    /// Fails when the plan can't be written.
    pub fn plan_reopening(&self, tabs: &[Reopening]) -> Result<()> {
        let path = self.dir.join("reopening");
        fs::write(&path, plan_text(tabs)).with_context(|| format!("can't write {}", path.display()))
    }

    /// Takes the tab in folder `cwd` out of the plan of reopened tabs, and
    /// returns it, or the first tab in the plan when no tab has that folder.
    /// Nothing comes back when there is no plan, or when it is too old.
    pub fn take_reopening(&self, cwd: &str) -> Option<Reopening> {
        let path = self.dir.join("reopening");
        let fresh = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age < PLAN_LIFETIME);
        if !fresh {
            let _ = fs::remove_file(&path);
            return None;
        }
        let mut tabs = parse_plan(&fs::read_to_string(&path).ok()?);
        let index = plan_place(&tabs, cwd)?;
        let tab = tabs.remove(index);
        let _ = if tabs.is_empty() {
            fs::remove_file(&path)
        } else {
            fs::write(&path, plan_text(&tabs))
        };
        Some(tab)
    }

    /// Returns the path of the log.
    pub fn log_path(&self) -> PathBuf {
        self.dir.join("kaeru.log")
    }

    /// Appends a line to the log. The commands that a shell or an agent runs
    /// print nothing, so their problems go here, for `kaeru doctor` to
    /// show. The log starts over when it grows past 256 KB.
    pub fn log(&self, message: &str) {
        let path = self.log_path();
        if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > LOG_LIMIT) {
            let _ = fs::remove_file(&path);
        }
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(file, "{seconds} [{}] {message}", std::process::id());
        }
    }

    /// Returns the folder that the notes are in.
    fn notes_dir(&self) -> PathBuf {
        self.dir.join("notes")
    }
}

/// Returns a note's file name: its kind, process id and start time, which
/// together are unique.
pub fn file_name(note: &Note) -> String {
    let kind = match note {
        Note::Shell(_) => "shell",
        Note::Agent(_) => "agent",
    };
    let process = note.process();
    format!("{kind}-{}-{}.json", process.pid, process.started_ms)
}

/// Returns the path of the `.cwd` file that belongs to a note file.
pub fn cwd_file(note_path: &Path) -> PathBuf {
    note_path.with_extension("cwd")
}

/// Returns a folder as Windows writes it when it is a Windows path with
/// forward slashes, as Git Bash's `pwd -W` prints it, such as `C:/code`.
/// Other paths come back as they are.
fn windows_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":/";
    if drive {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// Returns what kaeru last saw of a note's tab: the folder its shell wrote to
/// the `.cwd` file, or else the folder the note records, and when the shell
/// last showed its prompt, which is when the `.cwd` file last changed,
/// because the snippet touches it at every prompt.
pub fn last_seen(stored: &StoredNote) -> Seen {
    let recorded = match &stored.note {
        Note::Shell(note) => &note.cwd,
        Note::Agent(note) => &note.cwd,
    };
    let file = cwd_file(&stored.path);
    let cwd = fs::read_to_string(&file)
        .ok()
        .map(|text| windows_path(text.trim()))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| recorded.clone());
    let prompt_ms = fs::metadata(&file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| u64::try_from(since.as_millis()).ok());
    Seen { cwd, prompt_ms }
}

/// Returns what every note means now, and deletes the notes that kaeru is
/// done with, as docs/architecture.md describes under Housekeeping: those of
/// closed tabs that can't be brought back any more, and those of gone tabs
/// that kaeru doesn't remember, as [`remember`] decides with the
/// `never-remember` folders of `config`. A note whose tab is found closed
/// for the first time records when.
pub fn review(
    store: &Store,
    table: &dyn ProcessTable,
    session: &str,
    config: &Config,
) -> Vec<Reviewed> {
    let mut kept = Vec::new();
    for mut stored in store.notes() {
        let terminal = stored.note.terminal();
        let same_session = stored.note.session() == session;
        let facts = Facts {
            program: procs::liveness(table, stored.note.process()),
            terminal: terminal.map(|terminal| procs::liveness(table, &terminal.process)),
            shape: terminal.map_or(TerminalShape::SingleWindow, |terminal| terminal.shape),
            same_session,
            found_closed: stored.note.closed_ms().is_some(),
            single_window_close: config.single_window_close,
        };
        let state = rules::decide(&facts);
        if state == TabState::Closed && (!same_session || !can_come_back(&stored.note, table)) {
            store.remove(&stored);
            continue;
        }
        // A tab that opened after this run listed the processes looks closed
        // to it, and the next run corrects that.
        if facts.found_closed != (state == TabState::Closed) {
            let found = (state == TabState::Closed).then(now_ms);
            stored.note.set_closed_ms(found);
            if let Err(error) = store.save(&stored.note) {
                store.log(&format!("closed tab: {error:#}"));
            }
        }
        kept.push(Reviewed { stored, state });
    }
    if kept.iter().all(|one| one.state == TabState::Open) {
        return kept;
    }
    let seen: Vec<Seen> = kept.iter().map(|one| last_seen(&one.stored)).collect();
    let notes: Vec<(&Note, &str)> = kept
        .iter()
        .zip(&seen)
        .map(|(one, seen)| (&one.stored.note, seen.cwd.as_str()))
        .collect();
    let home = dirs::home_dir().map(|home| home.display().to_string());
    let off = remember::not_remembered(&notes, &config.never_remember, home.as_deref());
    // An agent can outlive its shell for a moment. Its note goes with the
    // shell's, which alone says that the tab isn't remembered.
    let forgotten: Vec<ProcessRef> = kept
        .iter()
        .zip(&off)
        .filter(|(one, off)| **off && one.state != TabState::Open)
        .filter(|(one, _)| matches!(one.stored.note, Note::Shell(_)))
        .map(|(one, _)| *one.stored.note.process())
        .collect();
    let closed: Vec<usize> = (0..kept.len())
        .filter(|&index| kept[index].state == TabState::Closed && !off[index])
        .collect();
    let closed_notes: Vec<(Note, Seen)> = closed
        .iter()
        .map(|&index| (kept[index].stored.note.clone(), seen[index].clone()))
        .collect();
    let recent: Vec<usize> = tabs::recently_closed(&closed_notes, config)
        .iter()
        .flat_map(|tab| tab.notes.iter().map(|&place| closed[place]))
        .collect();
    kept.into_iter()
        .enumerate()
        .filter_map(|(index, one)| {
            let keep = match one.state {
                TabState::Open => match &one.stored.note {
                    Note::Agent(agent) => {
                        agent.shell.is_none_or(|shell| !forgotten.contains(&shell))
                    }
                    Note::Shell(_) => true,
                },
                TabState::Waiting => !off[index],
                TabState::Closed => recent.contains(&index),
            };
            if !keep {
                store.remove(&one.stored);
            }
            keep.then_some(one)
        })
        .collect()
}

/// Returns whether kaeru can bring back the tab of a closed note: its
/// terminal is known and doesn't leave its tabs to itself, as Warp does, and
/// for an agent's note, its shell is gone too. An agent that ended in a tab
/// that is still open was quit, and its tab isn't closed.
fn can_come_back(note: &Note, table: &dyn ProcessTable) -> bool {
    let reopens = note.terminal().is_some_and(|terminal| {
        terminals::restores_its_own_tabs(&terminal.adapter) != Restores::Always
    });
    let tab_is_gone = match note {
        Note::Shell(_) => true,
        // In a tab without a shell, the agent is the tab's own process.
        Note::Agent(agent) => agent.shell.is_none_or(|shell| {
            match procs::liveness(table, &shell) {
                Liveness::Gone => true,
                // The shell was gone before, so its id was reused.
                Liveness::Unknown => note.closed_ms().is_some(),
                Liveness::Running => false,
            }
        }),
    };
    reopens && tab_is_gone
}

/// Returns the time now, in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Reads one note file.
fn read_note(path: &Path) -> Result<Note> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

/// Returns the OS's usual folder for kaeru's state.
fn default_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    let base = dirs::state_dir();
    #[cfg(not(target_os = "linux"))]
    let base = dirs::data_local_dir();
    base.map(|dir| dir.join("kaeru"))
}

/// Returns the text of a plan of reopened tabs: one tab per line, with its
/// number, the total and its folder, separated by tabs.
fn plan_text(tabs: &[Reopening]) -> String {
    tabs.iter()
        .map(|tab| format!("{}\t{}\t{}\n", tab.number, tab.total, tab.cwd))
        .collect()
}

/// Returns the tabs of a plan's text. Lines that don't read are left out.
fn parse_plan(text: &str) -> Vec<Reopening> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(Reopening {
                number: parts.next()?.parse().ok()?,
                total: parts.next()?.parse().ok()?,
                cwd: parts.next()?.to_string(),
            })
        })
        .collect()
}

/// Returns the place in the plan of the tab in folder `cwd`, or of the first
/// tab when none has that folder. Folders are compared without case and with
/// either slash, as Windows paths are.
fn plan_place(tabs: &[Reopening], cwd: &str) -> Option<usize> {
    let same = |a: &str, b: &str| {
        let plain = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_lowercase();
        plain(a) == plain(b)
    };
    tabs.iter()
        .position(|tab| same(&tab.cwd, cwd))
        .or_else(|| (!tabs.is_empty()).then_some(0))
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_plan_of_reopened_tabs_reads_back() {
        let tabs = vec![
            Reopening {
                number: 1,
                total: 2,
                cwd: r"C:\Users\demo\code\api-server".into(),
            },
            Reopening {
                number: 2,
                total: 2,
                cwd: "/home/demo/code/web ui".into(),
            },
        ];
        assert_eq!(parse_plan(&plan_text(&tabs)), tabs);
        assert_eq!(plan_place(&tabs, "c:/users/demo/code/api-server/"), Some(0));
        assert_eq!(plan_place(&tabs, "/home/demo/code/web ui"), Some(1));
        assert_eq!(plan_place(&tabs, "/somewhere/else"), Some(0));
        assert_eq!(plan_place(&[], "/home/demo"), None);
    }

    #[test]
    fn a_reopened_tab_takes_its_place_in_the_plan_once() {
        let (_dir, store) = temp_store();
        let tab = |number: usize, cwd: &str| Reopening {
            number,
            total: 2,
            cwd: cwd.into(),
        };
        store
            .plan_reopening(&[tab(1, "/home/demo/a"), tab(2, "/home/demo/b")])
            .unwrap();
        assert_eq!(
            store.take_reopening("/home/demo/b"),
            Some(tab(2, "/home/demo/b"))
        );
        assert_eq!(
            store.take_reopening("/home/demo/b"),
            Some(tab(1, "/home/demo/a"))
        );
        assert_eq!(store.take_reopening("/home/demo/b"), None);
    }
    use super::*;
    use crate::engine::note::{AgentNote, ShellNote, TerminalRef};

    #[test]
    fn a_folder_from_git_bash_becomes_a_windows_path() {
        assert_eq!(windows_path("C:/Users/demo/code"), r"C:\Users\demo\code");
        assert_eq!(windows_path("d:/"), r"d:\");
        assert_eq!(windows_path(r"C:\Users\demo"), r"C:\Users\demo");
        assert_eq!(windows_path("/home/demo/code"), "/home/demo/code");
    }
    use crate::procs::fake::FakeTable;

    fn temp_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().to_path_buf()).unwrap();
        (dir, store)
    }

    fn shell(pid: u32, started_ms: u64, terminal: Option<(u32, u64)>) -> Note {
        Note::Shell(ShellNote {
            process: ProcessRef { pid, started_ms },
            shell: "powershell".into(),
            cwd: r"C:\Users\demo\code\api-server".into(),
            terminal: terminal.map(|(pid, started_ms)| TerminalRef {
                adapter: "windows-terminal".into(),
                process: ProcessRef { pid, started_ms },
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
        })
    }

    /// Returns the note of an agent session that runs in the tab of a shell.
    fn agent_in(tab: &Note) -> Note {
        Note::Agent(AgentNote {
            process: ProcessRef {
                pid: 21,
                started_ms: 3_000,
            },
            agent: "claude".into(),
            conversation: "00000000-0000-4000-8000-000000000001".into(),
            cwd: r"C:\Users\demo\code\api-server".into(),
            shell: Some(*tab.process()),
            shell_name: None,
            shell_exe: None,
            terminal: tab.terminal().cloned(),
            transcript: None,
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        })
    }

    /// The terminal that the notes of the tests name, as it runs.
    const TERMINAL: (u32, Option<u32>, &str, Option<u64>) =
        (1, None, "WindowsTerminal.exe", Some(500));

    /// Returns what the notes mean while only these processes run.
    fn states(store: &Store, running: &[(u32, Option<u32>, &str, Option<u64>)]) -> Vec<TabState> {
        review(store, &FakeTable::new(running), "win-1", &Config::default())
            .iter()
            .map(|one| one.state)
            .collect()
    }

    #[test]
    fn a_closed_tab_stays_closed_when_a_hidden_process_reuses_its_id() {
        let (_dir, store) = temp_store();
        let tab = shell(20, 2_000, Some((1, 500)));
        store.save(&tab).unwrap();
        store.save(&agent_in(&tab)).unwrap();
        let closed = [TabState::Closed, TabState::Closed];
        assert_eq!(states(&store, &[TERMINAL]), closed);
        let hidden = (20, None, "svchost.exe", None);
        assert_eq!(states(&store, &[TERMINAL, hidden]), closed);
    }

    #[test]
    fn a_tab_that_only_looked_closed_waits_once_its_terminal_is_gone() {
        let (_dir, store) = temp_store();
        store.save(&shell(20, 2_000, Some((1, 500)))).unwrap();
        // This run listed the processes before the tab opened.
        assert_eq!(states(&store, &[TERMINAL]), [TabState::Closed]);
        let open = (20, Some(1), "powershell.exe", Some(2_000));
        assert_eq!(states(&store, &[TERMINAL, open]), [TabState::Open]);
        assert_eq!(states(&store, &[]), [TabState::Waiting]);
    }

    #[test]
    fn an_agent_that_outlives_the_shell_of_a_forgotten_tab_is_forgotten_too() {
        let (_dir, store) = temp_store();
        let mut tab = shell(20, 2_000, Some((1, 500)));
        if let Note::Shell(shell) = &mut tab {
            shell.not_remembered = true;
        }
        store.save(&tab).unwrap();
        store.save(&agent_in(&tab)).unwrap();
        let agent = (21, None, "claude", Some(3_000));
        assert!(states(&store, &[TERMINAL, agent]).is_empty());
        assert!(store.notes().is_empty());
    }

    #[test]
    fn a_closed_tab_whose_own_process_is_the_agent_is_kept() {
        let (_dir, store) = temp_store();
        let mut note = agent_in(&shell(20, 2_000, Some((1, 500))));
        if let Note::Agent(agent) = &mut note {
            agent.shell = None;
        }
        store.save(&note).unwrap();
        assert_eq!(states(&store, &[TERMINAL]), [TabState::Closed]);
    }

    #[test]
    fn a_saved_note_reads_back() {
        let (_dir, store) = temp_store();
        let note = shell(10, 1_000, None);
        let path = store.save(&note).unwrap();
        assert!(path.ends_with("shell-10-1000.json"));
        let notes = store.notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].note, note);
    }

    #[test]
    fn saving_the_same_process_again_replaces_its_note() {
        let (_dir, store) = temp_store();
        store.save(&shell(10, 1_000, None)).unwrap();
        store.save(&shell(10, 1_000, Some((1, 500)))).unwrap();
        let notes = store.notes();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].note.terminal().is_some());
    }

    #[test]
    fn removing_a_note_also_removes_its_cwd_file() {
        let (_dir, store) = temp_store();
        let path = store.save(&shell(10, 1_000, None)).unwrap();
        fs::write(cwd_file(&path), "D:\\work").unwrap();
        store.remove(&store.notes()[0]);
        assert!(!path.exists());
        assert!(!cwd_file(&path).exists());
    }

    #[test]
    fn an_unreadable_note_is_skipped_and_logged() {
        let (dir, store) = temp_store();
        fs::write(dir.path().join("notes").join("shell-1-1.json"), "not json").unwrap();
        assert!(store.notes().is_empty());
        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(log.contains("skipped"));
    }

    #[test]
    fn the_last_folder_comes_from_the_cwd_file() {
        let (_dir, store) = temp_store();
        let path = store.save(&shell(10, 1_000, None)).unwrap();
        let stored = store.notes().remove(0);
        assert_eq!(last_seen(&stored).cwd, r"C:\Users\demo\code\api-server");
        fs::write(cwd_file(&path), "D:\\work\\프로젝트\r\n").unwrap();
        assert_eq!(last_seen(&stored).cwd, "D:\\work\\프로젝트");
    }

    #[test]
    fn only_one_holder_gets_the_lock() {
        let (_dir, store) = temp_store();
        let first = store.try_lock().unwrap();
        assert!(first.is_some());
        assert!(store.try_lock().unwrap().is_none());
        drop(first);
        // A test that starts a program at this moment gives it a copy of the
        // lock file until the program runs, so the lock can take a moment
        // to be free.
        let taken = (0..100).any(|_| {
            let taken = store.try_lock().unwrap().is_some();
            if !taken {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            taken
        });
        assert!(taken);
    }

    #[test]
    fn review_says_what_each_note_means() {
        let (_dir, store) = temp_store();
        let open = store.save(&shell(10, 1_000, Some((1, 500)))).unwrap();
        let closed = store.save(&shell(20, 2_000, Some((1, 500)))).unwrap();
        let waiting = store.save(&shell(30, 3_000, Some((2, 600)))).unwrap();
        let table = FakeTable::new(&[
            (10, Some(1), "powershell.exe", Some(1_000)),
            (1, None, "WindowsTerminal.exe", Some(500)),
        ]);
        let reviewed = review(&store, &table, "win-1", &Config::default());
        let states: Vec<(&Path, TabState)> = reviewed
            .iter()
            .map(|reviewed| (reviewed.stored.path.as_path(), reviewed.state))
            .collect();
        assert_eq!(
            states,
            [
                (open.as_path(), TabState::Open),
                (closed.as_path(), TabState::Closed),
                (waiting.as_path(), TabState::Waiting)
            ]
        );
    }

    #[test]
    fn a_closed_tab_stays_closed_until_the_next_session() {
        let (_dir, store) = temp_store();
        let path = store.save(&shell(20, 2_000, Some((1, 500)))).unwrap();
        let running = FakeTable::new(&[(1, None, "WindowsTerminal.exe", Some(500))]);
        let config = Config::default();
        let reviewed = review(&store, &running, "win-1", &config);
        assert_eq!(reviewed[0].state, TabState::Closed);
        let found = store.read(&path).unwrap().closed_ms();
        assert!(found.is_some());
        // Its terminal ends too, which alone would make the tab wait.
        let nothing = FakeTable::new(&[]);
        let reviewed = review(&store, &nothing, "win-1", &config);
        assert_eq!(reviewed[0].state, TabState::Closed);
        assert_eq!(store.read(&path).unwrap().closed_ms(), found);
        assert!(review(&store, &nothing, "win-2", &config).is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn an_agent_is_closed_only_together_with_its_shell() {
        let (_dir, store) = temp_store();
        let tab = shell(20, 2_000, Some((1, 500)));
        store.save(&tab).unwrap();
        let agent = agent_in(&tab);
        let terminal = (1, None, "WindowsTerminal.exe", Some(500));
        let config = Config::default();
        store.save(&agent).unwrap();
        let reviewed = review(&store, &FakeTable::new(&[terminal]), "win-1", &config);
        let states: Vec<TabState> = reviewed.iter().map(|one| one.state).collect();
        assert_eq!(states, [TabState::Closed, TabState::Closed]);
        // You quit this one, and its tab is still open.
        store.save(&tab).unwrap();
        let path = store.save(&agent).unwrap();
        let open = FakeTable::new(&[terminal, (20, Some(1), "powershell.exe", Some(2_000))]);
        let reviewed = review(&store, &open, "win-1", &config);
        assert_eq!(reviewed.len(), 1);
        assert_eq!(reviewed[0].state, TabState::Open);
        assert!(!path.exists());
    }

    #[test]
    fn a_closed_tab_that_cant_come_back_is_deleted_at_once() {
        let (_dir, store) = temp_store();
        let running = FakeTable::new(&[(1, None, "terminal", Some(500))]);
        let closed_in = |adapter: &str, config: &Config| {
            let mut note = shell(20, 2_000, Some((1, 500)));
            if let Note::Shell(shell) = &mut note
                && let Some(terminal) = &mut shell.terminal
            {
                terminal.adapter = adapter.into();
            }
            store.save(&note).unwrap();
            review(&store, &running, "win-1", config).len()
        };
        assert_eq!(closed_in("iterm2", &Config::default()), 1);
        // Warp brings back its own tabs, and kaeru can't reopen them.
        assert_eq!(closed_in("warp", &Config::default()), 0);
        let never = Config {
            never_remember: vec![r"C:\Users\demo\code".into()],
            ..Config::default()
        };
        assert_eq!(closed_in("iterm2", &never), 0);
        let no_shells = Config {
            offer_shells: false,
            ..Config::default()
        };
        assert_eq!(closed_in("iterm2", &no_shells), 0);
        assert!(store.notes().is_empty());
    }

    #[test]
    fn review_forgets_gone_tabs_that_kaeru_doesnt_remember() {
        let (_dir, store) = temp_store();
        let not_remembered = |note: Note| match note {
            Note::Shell(shell) => Note::Shell(ShellNote {
                not_remembered: true,
                ..shell
            }),
            Note::Agent(_) => note,
        };
        // An open tab keeps its note, and a gone one loses it.
        let open = store
            .save(&not_remembered(shell(10, 1_000, Some((1, 500)))))
            .unwrap();
        let gone = store
            .save(&not_remembered(shell(20, 2_000, Some((2, 600)))))
            .unwrap();
        let remembered = store.save(&shell(30, 3_000, Some((2, 600)))).unwrap();
        let table = FakeTable::new(&[
            (10, Some(1), "powershell.exe", Some(1_000)),
            (1, None, "WindowsTerminal.exe", Some(500)),
        ]);
        let reviewed = review(&store, &table, "win-1", &Config::default());
        let kept: Vec<&Path> = reviewed
            .iter()
            .map(|reviewed| reviewed.stored.path.as_path())
            .collect();
        assert_eq!(kept, [open.as_path(), remembered.as_path()]);
        assert!(!gone.exists());
        // A gone tab in a folder of never-remember is forgotten too.
        let config = Config {
            never_remember: vec![r"C:\Users\demo\code".into()],
            ..Config::default()
        };
        let reviewed = review(&store, &table, "win-1", &config);
        assert_eq!(reviewed.len(), 1);
        assert!(!remembered.exists());
    }

    #[test]
    fn options_are_saved_and_read_back() {
        let (_dir, store) = temp_store();
        assert_eq!(store.config(), Config::default(), "no file yet");
        let config = Config {
            offer_shells: false,
            ..Config::default()
        };
        store.save_config(&config).unwrap();
        assert_eq!(store.config(), config);
    }

    #[test]
    fn a_broken_config_file_gives_the_defaults_and_is_logged() {
        let (dir, store) = temp_store();
        fs::write(dir.path().join("config.toml"), "offer-shells = maybe").unwrap();
        assert_eq!(store.config(), Config::default());
        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(log.contains("config.toml"));
    }
}
