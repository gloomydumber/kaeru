//! `kaeru install`, `kaeru uninstall` and `kaeru doctor`: the line in the
//! shell profiles and the agents' hooks. These files aren't kaeru's, so
//! kaeru asks before it changes each one, and `kaeru uninstall` takes out
//! exactly what `kaeru install` put in.

pub mod adopt;
mod doctor;
mod hooks;
mod profile;

pub use doctor::doctor;

use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use ratatui::crossterm::style::{
    Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor,
};
use ratatui::crossterm::{queue, terminal};
use serde_json::{Value, json};
use unicode_width::UnicodeWidthStr;

use crate::agents::{antigravity, claude, codex, copilot, gemini, qwen};
use crate::store::Store;
use hooks::Shape;
use profile::Profile;

/// The command that Claude Code's hook runs.
const CLAUDE_HOOK: &str = "kaeru hook claude";

/// The command that Codex's hook runs.
const CODEX_HOOK: &str = "kaeru hook codex";

/// The command that Copilot CLI's hook runs.
const COPILOT_HOOK: &str = "kaeru hook copilot";

/// The command that Gemini CLI's hook runs.
const GEMINI_HOOK: &str = "kaeru hook gemini";

/// The command that Qwen Code's hook runs.
const QWEN_HOOK: &str = "kaeru hook qwen";

/// The command that Antigravity CLI's hook runs.
const ANTIGRAVITY_HOOK: &str = "kaeru hook antigravity";

/// The name of kaeru's set of hooks in Antigravity's `hooks.json`, which
/// keeps each set of hooks under a name.
const ANTIGRAVITY_HOOK_NAME: &str = "kaeru";

/// The name of Codex's hook, which Codex shows when it asks you to trust the
/// hook.
const CODEX_HOOK_NAME: &str = "kaeru: remember this session's tab";

/// An agent's hook file.
struct HookFile {
    /// The agent, as kaeru names it to you.
    agent: &'static str,
    /// The agent's own folder, which exists once the agent ran here.
    agent_dir: PathBuf,
    /// The file.
    path: PathBuf,
    /// The command that kaeru's hook runs.
    command: &'static str,
    /// The name of kaeru's hook, for an agent that shows hooks by name.
    name: Option<&'static str>,
    /// Whether the file is kaeru's own, as Copilot CLI's `hooks/kaeru.json` is.
    /// kaeru then keeps no copy of it, and takes it out when it holds no hook.
    own_file: bool,
    /// The names of the agent's program on the PATH, for an agent whose
    /// folder other programs make too, or else none.
    programs: &'static [&'static str],
    /// How the file holds its hooks.
    shape: Shape,
}

impl HookFile {
    /// Returns whether the agent is set up on this computer: its folder
    /// exists. An agent that never ran here has nothing to hook into. An
    /// agent whose folder other programs make too, as GitHub Copilot in an
    /// editor makes Copilot CLI's, also needs its program on the PATH, or
    /// kaeru's hook from an earlier install.
    fn agent_is_set_up(&self) -> bool {
        self.agent_dir.is_dir()
            && (self.programs.is_empty()
                || self
                    .programs
                    .iter()
                    .any(|program| on_path(program).is_some())
                || self.has_earlier_hook())
    }

    /// Returns whether the file has kaeru's hook from an earlier install.
    /// kaeru's own file has nothing else, so it counts as soon as it exists,
    /// even when it can't be read, so that `kaeru doctor` says so.
    fn has_earlier_hook(&self) -> bool {
        if self.own_file {
            self.path.is_file()
        } else {
            read_json(&self.path).is_ok_and(|root| self.has_hook(&root))
        }
    }

    /// Returns whether the file's JSON has kaeru's hook.
    fn has_hook(&self, root: &Value) -> bool {
        match self.shape {
            Shape::Groups => hooks::has_hook(root, self.command),
            Shape::Named(_) => hooks::has_named_hook(root, self.command),
        }
    }

    /// Adds kaeru's hook to the file's JSON, unless it has it. Returns
    /// whether it changed anything.
    ///
    /// # Errors
    ///
    /// Fails when the JSON has another shape, which kaeru leaves alone.
    fn add_hook(&self, root: &mut Value) -> Result<bool> {
        match self.shape {
            Shape::Groups => hooks::add_hook(root, self.command, self.name),
            Shape::Named(name) => hooks::add_named_hook(root, self.command, name),
        }
    }

    /// Takes kaeru's hook out of the file's JSON. Returns whether it changed
    /// anything.
    fn remove_hook(&self, root: &mut Value) -> bool {
        match self.shape {
            Shape::Groups => hooks::remove_hook(root, self.command),
            Shape::Named(_) => hooks::remove_named_hook(root, self.command),
        }
    }
}

/// The names that Copilot CLI's program has on the PATH: the program itself,
/// and on Windows, the launcher that npm installs.
const COPILOT_PROGRAMS: &[&str] = if cfg!(windows) {
    &["copilot.exe", "copilot.cmd"]
} else {
    &["copilot"]
};

/// The names that Gemini CLI's program has on the PATH: the launcher that npm
/// installs, and the program itself.
const GEMINI_PROGRAMS: &[&str] = if cfg!(windows) {
    &["gemini.cmd", "gemini.exe"]
} else {
    &["gemini"]
};

/// Returns the agents' hook files: Claude Code's `settings.json`, Codex's
/// `hooks.json`, a `hooks/kaeru.json` of its own for Copilot CLI, which reads
/// every `.json` file in that folder, the `settings.json` of Gemini CLI and
/// of Qwen Code, and the `config/hooks.json` that Antigravity CLI shares with
/// Antigravity's app and editor.
fn hook_files() -> Vec<HookFile> {
    let mut files = Vec::new();
    if let Some(dir) = claude::config_dir() {
        files.push(HookFile {
            agent: "Claude Code",
            path: dir.join("settings.json"),
            agent_dir: dir,
            command: CLAUDE_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        });
    }
    if let Some(home) = codex::home_dir() {
        files.push(HookFile {
            agent: "Codex",
            path: home.join("hooks.json"),
            agent_dir: home,
            command: CODEX_HOOK,
            name: Some(CODEX_HOOK_NAME),
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        });
    }
    if let Some(home) = copilot::home_dir() {
        files.push(HookFile {
            agent: "Copilot CLI",
            path: home.join("hooks").join("kaeru.json"),
            agent_dir: home,
            command: COPILOT_HOOK,
            name: None,
            own_file: true,
            programs: COPILOT_PROGRAMS,
            shape: Shape::Groups,
        });
    }
    if let Some(home) = gemini::home_dir() {
        files.push(HookFile {
            agent: "Gemini CLI",
            path: home.join("settings.json"),
            agent_dir: home,
            command: GEMINI_HOOK,
            name: None,
            own_file: false,
            // Antigravity keeps its files in Gemini CLI's folder too.
            programs: GEMINI_PROGRAMS,
            shape: Shape::Groups,
        });
    }
    if let Some(home) = qwen::home_dir() {
        files.push(HookFile {
            agent: "Qwen Code",
            path: home.join("settings.json"),
            agent_dir: home,
            command: QWEN_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        });
    }
    if let Some(home) = antigravity::home_dir() {
        files.push(HookFile {
            agent: "Antigravity CLI",
            path: home.join("config").join("hooks.json"),
            // Antigravity's app and editor make the rest of the folder.
            agent_dir: antigravity::cli_dir(&home),
            command: ANTIGRAVITY_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Named(ANTIGRAVITY_HOOK_NAME),
        });
    }
    files
}

/// What happened to one part of the setup, which `kaeru install` and
/// `kaeru uninstall` print as a colored label, as `kaeru doctor` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// It was set up already.
    Ok,
    /// kaeru set it up now.
    Added,
    /// kaeru took it out now.
    Removed,
    /// You answered no.
    Skipped,
    /// Something is worth knowing.
    Note,
    /// Something needs fixing.
    Problem,
}

impl Outcome {
    /// Returns the label, as printed before the part's name.
    fn label(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Added => "added",
            Outcome::Removed => "removed",
            Outcome::Skipped => "skipped",
            Outcome::Note => "note",
            Outcome::Problem => "problem",
        }
    }

    /// Returns the label's color.
    fn color(self) -> Color {
        match self {
            Outcome::Ok | Outcome::Added | Outcome::Removed => Color::Green,
            Outcome::Skipped | Outcome::Note => Color::Yellow,
            Outcome::Problem => Color::Red,
        }
    }
}

/// What `kaeru install` set up, or what `kaeru doctor` found, printed one
/// line per part: a label, the part's name in a column, and what that means.
struct Checklist {
    /// Whether the labels are printed in color.
    color: bool,
    /// How wide the column of names is.
    width: usize,
    /// How wide the terminal is, which long lines wrap at, or `None` when
    /// the output isn't a terminal.
    columns: Option<usize>,
    /// How many lines said that something needs fixing.
    problems: usize,
    /// How many parts there are, how many are set up, and how many kaeru set
    /// up now.
    parts: usize,
    set_up: usize,
    added: usize,
}

impl Checklist {
    /// Returns an empty checklist whose column of names fits `names`. It
    /// prints in color when the output is a terminal and `NO_COLOR` doesn't
    /// turn colors off.
    fn new(names: &[&str]) -> Self {
        let terminal = io::stdout().is_terminal();
        Self {
            color: crate::tui::colors_wanted() && terminal,
            width: name_column(names),
            columns: terminal
                .then(|| terminal::size().ok())
                .flatten()
                .map(|(columns, _)| usize::from(columns)),
            problems: 0,
            parts: 0,
            set_up: 0,
            added: 0,
        }
    }

    /// Prints the line of a part, and counts it.
    fn part(&mut self, outcome: Outcome, name: &str, text: &str) {
        self.parts += 1;
        if matches!(outcome, Outcome::Ok | Outcome::Added) {
            self.set_up += 1;
        }
        if outcome == Outcome::Added {
            self.added += 1;
        }
        self.line(outcome, name, text);
    }

    /// Prints a line that isn't counted as a part, such as a note. A text
    /// too long for the terminal wraps, and its further lines, and those
    /// after a line break in it, go on under its start.
    fn line(&mut self, outcome: Outcome, name: &str, text: &str) {
        if outcome == Outcome::Problem {
            self.problems += 1;
        }
        let label = format!("{:<9}", outcome.label());
        let indent = LABEL_WIDTH + self.width;
        let room = self
            .columns
            .map_or(usize::MAX, |columns| columns.saturating_sub(indent + 1));
        let lines: Vec<String> = text.split('\n').flat_map(|part| wrap(part, room)).collect();
        let text = lines.join(&format!("\n{}", " ".repeat(indent)));
        let name = format!("{name:<width$}", width = self.width);
        let mut out = io::stdout().lock();
        // A line that can't be printed is lost, as with println.
        let _ = if self.color {
            queue!(
                out,
                SetForegroundColor(outcome.color()),
                Print(label),
                ResetColor,
                SetAttribute(Attribute::Bold),
                Print(name),
                SetAttribute(Attribute::Reset),
                Print(format!("{text}\n"))
            )
        } else {
            queue!(out, Print(label), Print(name), Print(format!("{text}\n")))
        };
        let _ = out.flush();
    }

    /// Prints the line that ends the list, after an empty line, in the color
    /// of `outcome`.
    fn finish(&self, outcome: Outcome, text: &str) {
        let mut out = io::stdout().lock();
        // A line that can't be printed is lost, as with println.
        let _ = if self.color {
            queue!(
                out,
                Print("\n"),
                SetForegroundColor(outcome.color()),
                Print(text),
                ResetColor,
                Print("\n")
            )
        } else {
            queue!(out, Print(format!("\n{text}\n")))
        };
        let _ = out.flush();
    }
}

/// How wide the column of labels is.
const LABEL_WIDTH: usize = 9;

/// Returns the lines of a text wrapped at spaces to `width` columns. A word
/// longer than that, such as a path, gets a line of its own. A width too
/// small to read leaves the text whole.
fn wrap(text: &str, width: usize) -> Vec<String> {
    if width < 20 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && line.width() + 1 + word.width() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    lines.push(line);
    lines
}

/// Returns how wide the column of names is: the longest name and two spaces.
fn name_column(names: &[&str]) -> usize {
    names
        .iter()
        .map(|name| name.chars().count())
        .max()
        .unwrap_or(0)
        + 2
}

/// Returns the line that ends `kaeru install`, after `parts` parts, of which
/// `set_up` are set up, `added` of them now.
fn summary(parts: usize, set_up: usize, added: usize) -> String {
    let check = "Open a new tab and run kaeru doctor to check it.";
    if set_up < parts {
        format!("Set up {set_up} of {parts}. To add the rest, run kaeru install again. {check}")
    } else if added == 0 {
        format!("Everything was set up already. {check}")
    } else {
        format!("Everything is set up. {check}")
    }
}

/// Returns what a profile that loads kaeru means, for its line.
fn loads_kaeru(kind: profile::Kind) -> &'static str {
    match kind {
        profile::Kind::PowerShell => "the profile loads kaeru",
        profile::Kind::Bash => "~/.bashrc loads kaeru",
        profile::Kind::Zsh => "~/.zshrc loads kaeru",
        profile::Kind::Fish => "config.fish loads kaeru",
    }
}

/// Prints the question about one part: its name, what kaeru would change,
/// and in which file, with the home folder written as `~`.
fn explain(name: &str, change: &str, path: &Path) {
    println!(
        "\n{name}: {change}\n  {}",
        crate::tui::home_as_tilde(&path.display().to_string())
    );
}

/// What `kaeru install` does to a shell profile that lacks its lines, as a
/// phrase that the profile's path ends.
const PROFILE_CHANGE: &str = "kaeru adds 2 lines to the end of";

/// What `kaeru uninstall` does to a shell profile that has kaeru's lines, as
/// a phrase that the profile's path ends.
const PROFILE_REMOVAL: &str = "kaeru takes its lines out of";

/// Returns what `kaeru uninstall` does to an agent's file that has the hook
/// that runs `command`, as a phrase that the file's path ends.
fn hook_removal(command: &str) -> String {
    format!("kaeru takes out its SessionStart hook that runs {command:?} from")
}

/// Returns what `kaeru install` does to an agent's file that lacks the hook
/// that runs `command`, as a phrase that the file's path ends.
fn hook_change(command: &str) -> String {
    format!("kaeru adds a SessionStart hook that runs {command:?} to")
}

/// How `kaeru install` and `kaeru uninstall` decide about the changes they
/// would make to files that aren't kaeru's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    /// You said yes to all of them at once.
    All,
    /// You said no to all of them at once.
    None,
    /// kaeru asks about each one.
    Each,
}

/// A change that `kaeru install` or `kaeru uninstall` would make to a file
/// that isn't kaeru's.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    /// The shell or agent that the change is for.
    name: &'static str,
    /// What kaeru would do to the file, as a phrase that the file ends.
    what: String,
    /// The file.
    path: PathBuf,
}

/// Returns the changes that `kaeru install` would make: kaeru's lines in
/// each shell profile that lacks them, and its hook in each agent's file
/// that lacks it. A file that can't be read isn't listed, and installing it
/// fails with the reason later. Codex's hook isn't listed when Codex's
/// `config.toml` declares hooks, since then you add it yourself.
fn planned_changes(profiles: &[Profile], files: &[HookFile]) -> Vec<Change> {
    let mut changes = Vec::new();
    for profile in profiles {
        let lacks_line = read_or_empty(&profile.path)
            .ok()
            .and_then(|bytes| profile::has_line(&bytes, profile.kind).ok())
            == Some(false);
        if lacks_line {
            changes.push(Change {
                name: profile.shell,
                what: PROFILE_CHANGE.into(),
                path: profile.path.clone(),
            });
        }
    }
    for file in files {
        if !file.agent_is_set_up()
            || (file.command == CODEX_HOOK && codex_config_with_hooks().is_some())
        {
            continue;
        }
        if read_json(&file.path).is_ok_and(|root| !file.has_hook(&root)) {
            changes.push(Change {
                name: file.agent,
                what: hook_change(file.command),
                path: file.path.clone(),
            });
        }
    }
    changes
}

/// Returns the changes that `kaeru uninstall` would make: taking kaeru's
/// lines out of each shell profile that has them, and its hook out of each
/// agent's file that has it. A file that can't be read isn't listed, and
/// uninstalling fails with the reason later.
fn planned_removals(profiles: &[Profile], files: &[HookFile]) -> Vec<Change> {
    let mut changes = Vec::new();
    for profile in profiles {
        let has_line = read_or_empty(&profile.path)
            .ok()
            .and_then(|bytes| profile::has_line(&bytes, profile.kind).ok())
            == Some(true);
        if has_line {
            changes.push(Change {
                name: profile.shell,
                what: PROFILE_REMOVAL.into(),
                path: profile.path.clone(),
            });
        }
    }
    for file in files {
        if read_json(&file.path).is_ok_and(|root| file.has_hook(&root)) {
            changes.push(Change {
                name: file.agent,
                what: hook_removal(file.command),
                path: file.path.clone(),
            });
        }
    }
    changes
}

/// Shows the changes that `kaeru install` or `kaeru uninstall` would make,
/// when there are two or more, and asks once, with `question`, whether to
/// make all of them, none, or to decide on each. With one change or none,
/// kaeru asks about each one, as there is at most one question.
fn approve(changes: &[Change], names: &[&str], question: &str) -> Result<Approval> {
    if changes.len() < 2 {
        return Ok(Approval::Each);
    }
    let width = name_column(names);
    println!("\nkaeru would make {} changes:", changes.len());
    for change in changes {
        println!(
            "  {:<width$}{} {}",
            change.name,
            change.what,
            crate::tui::home_as_tilde(&change.path.display().to_string())
        );
    }
    loop {
        print!("  {question} [Y/n/e] (e: ask about each one) ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line)? == 0 {
            return Ok(Approval::None);
        }
        if let Some(approval) = approval_of(&line) {
            return Ok(approval);
        }
    }
}

/// Returns what an answer to [`approve`]'s question means, or `None` when
/// it is none of the answers, so that kaeru asks again. An empty answer is
/// the default, yes.
fn approval_of(answer: &str) -> Option<Approval> {
    match answer.trim().to_ascii_lowercase().as_str() {
        "" | "y" | "yes" => Some(Approval::All),
        "n" | "no" => Some(Approval::None),
        "e" | "each" => Some(Approval::Each),
        _ => None,
    }
}

/// Returns whether to make a change: the answer given for all of them, or
/// the answer to `question` when kaeru asks about each, after explaining the
/// change with [`explain`].
fn decide(
    approval: Approval,
    name: &str,
    change: &str,
    path: &Path,
    question: &str,
) -> Result<bool> {
    match approval {
        Approval::All => Ok(true),
        Approval::None => Ok(false),
        Approval::Each => {
            explain(name, change, path);
            ask(question)
        }
    }
}

/// Sets kaeru up, for `kaeru install`: the line in each PowerShell profile
/// and in Git Bash's `~/.bashrc`, and a hook for each agent. It starts with
/// kaeru's frog, shows the changes it would make and asks once whether to
/// make them all (or about each one), and prints a line for each part.
///
/// # Errors
///
/// Fails when it doesn't run in a terminal, so that it can't ask, or when a
/// file can't be read or written.
pub fn install() -> Result<()> {
    require_terminal("kaeru install")?;
    crate::tui::greet()?;
    let profiles = profile::profiles();
    let files = hook_files();
    let names: Vec<&str> = profiles
        .iter()
        .map(|profile| profile.shell)
        .chain(files.iter().map(|file| file.agent))
        .chain(["Open tabs"])
        .collect();
    let approval = approve(
        &planned_changes(&profiles, &files),
        &names,
        "Make all of them?",
    )?;
    let mut list = Checklist::new(&names);
    if profiles.is_empty() {
        list.line(
            Outcome::Note,
            "Shells",
            "none that kaeru sets up: PowerShell, bash, zsh or fish",
        );
    }
    for profile in &profiles {
        install_profile(&mut list, profile, approval)?;
    }
    for file in &files {
        if !file.agent_is_set_up() {
            list.line(Outcome::Note, file.agent, "isn't set up on this computer");
            continue;
        }
        if file.command == CODEX_HOOK
            && let Some(config) = codex_config_with_hooks()
        {
            explain_codex_config(&mut list, &config);
            continue;
        }
        if install_hook(&mut list, file, approval)? && file.command == CODEX_HOOK {
            list.line(
                Outcome::Note,
                file.agent,
                &format!("trust the hook {CODEX_HOOK_NAME:?} when Codex asks about it"),
            );
        }
    }
    if files
        .iter()
        .any(|file| file.command == CODEX_HOOK && file.agent_is_set_up())
    {
        install_codex_no_daemon(&mut list)?;
    }
    adopt::offer(&mut list)?;
    println!("\n{}", summary(list.parts, list.set_up, list.added));
    Ok(())
}

/// Asks whether the tabs that kaeru tracks should start Codex with
/// `--no-daemon`, and keeps the answer in kaeru's options. It is a choice,
/// not a part that has to be set up, so it isn't counted.
fn install_codex_no_daemon(list: &mut Checklist) -> Result<()> {
    let store = Store::open()?;
    let mut config = store.config();
    let started = "tracked tabs start it with --no-daemon";
    if config.codex_no_daemon {
        list.line(Outcome::Ok, "Codex", started);
        return Ok(());
    }
    println!(
        "\nCodex: started with --no-daemon, a session runs in its tab, so kaeru knows exactly \
         where it is.\n  Codex's remote control doesn't work in those sessions."
    );
    if ask("  Start Codex with --no-daemon in the tabs that kaeru tracks?")? {
        config.codex_no_daemon = true;
        store.save_config(&config)?;
        list.line(Outcome::Added, "Codex", started);
    } else {
        list.line(
            Outcome::Skipped,
            "Codex",
            "kaeru works out a session's tab from when and where it started",
        );
    }
    Ok(())
}

/// Removes what `kaeru install` added, for `kaeru uninstall`. Like
/// `kaeru install`, it shows the changes it would make and asks once whether
/// to make them all (or about each one), and prints a line for each part.
/// It also offers to delete kaeru's notes and options, which you answer on
/// its own, and which is no by default.
///
/// # Errors
///
/// Fails when it doesn't run in a terminal, so that it can't ask, or when a
/// file can't be read or written.
pub fn uninstall() -> Result<()> {
    require_terminal("kaeru uninstall")?;
    let profiles = profile::profiles();
    let files = hook_files();
    let names: Vec<&str> = profiles
        .iter()
        .map(|profile| profile.shell)
        .chain(files.iter().map(|file| file.agent))
        .chain([NOTES])
        .collect();
    let approval = approve(
        &planned_removals(&profiles, &files),
        &names,
        "Remove all of them?",
    )?;
    let mut list = Checklist::new(&names);
    let mut removed = 0;
    for profile in &profiles {
        let bytes = read_or_empty(&profile.path)?;
        if !profile::has_line(&bytes, profile.kind)? {
            continue;
        }
        if decide(
            approval,
            profile.shell,
            PROFILE_REMOVAL,
            &profile.path,
            "  Remove them?",
        )? {
            write_file(&profile.path, &profile::remove_line(&bytes, profile.kind)?)?;
            list.part(Outcome::Removed, profile.shell, "no longer loads kaeru");
            removed += 1;
        } else {
            list.part(Outcome::Skipped, profile.shell, "still loads kaeru");
        }
    }
    for file in &files {
        let mut root = read_json(&file.path)?;
        if !file.has_hook(&root) {
            continue;
        }
        let change = hook_removal(file.command);
        if decide(approval, file.agent, &change, &file.path, "  Remove it?")? {
            file.remove_hook(&mut root);
            put_back(file, &root)?;
            let _ = fs::remove_file(backup_of(&file.path));
            list.part(Outcome::Removed, file.agent, "no longer runs kaeru's hook");
            removed += 1;
        } else {
            list.part(Outcome::Skipped, file.agent, "still runs kaeru's hook");
        }
    }
    if let Some(config) = codex_config_with_hooks()
        && fs::read_to_string(&config).is_ok_and(|text| text.contains(CODEX_HOOK))
    {
        list.line(
            Outcome::Note,
            "Codex",
            &format!(
                "{} runs kaeru's hook: take out its [[hooks.SessionStart]] entry with \
                 {CODEX_HOOK:?} yourself",
                crate::tui::home_as_tilde(&config.display().to_string())
            ),
        );
    }
    let store = Store::open()?;
    let dir = crate::tui::home_as_tilde(&store.dir().display().to_string());
    if store.dir().exists() {
        if ask_default_no(&format!(
            "\nAlso delete kaeru's notes, log and options, in {dir}?"
        ))? {
            store.delete_all()?;
            list.part(
                Outcome::Removed,
                NOTES,
                "kaeru's notes, log and options are deleted",
            );
            removed += 1;
        } else {
            list.part(Outcome::Skipped, NOTES, &format!("kept in {dir}"));
        }
    }
    match removed {
        0 => list.finish(Outcome::Note, "Nothing was removed."),
        _ => list.finish(Outcome::Ok, &removed_text(removed)),
    }
    Ok(())
}

/// The name of the line about kaeru's own files, in `kaeru uninstall`.
const NOTES: &str = "Notes";

/// Returns the line that ends `kaeru uninstall` when it removed `parts`
/// parts, one or more.
fn removed_text(parts: usize) -> String {
    if parts == 1 {
        "Removed 1 part. To remove kaeru itself, delete the kaeru program.".into()
    } else {
        format!("Removed {parts} parts. To remove kaeru itself, delete the kaeru program.")
    }
}

/// Adds kaeru's lines to a shell profile, after asking, and prints its line.
fn install_profile(list: &mut Checklist, profile: &Profile, approval: Approval) -> Result<()> {
    let bytes = read_or_empty(&profile.path)?;
    let loads = loads_kaeru(profile.kind);
    if profile::has_line(&bytes, profile.kind)? {
        list.part(Outcome::Ok, profile.shell, loads);
    } else if decide(
        approval,
        profile.shell,
        PROFILE_CHANGE,
        &profile.path,
        "  Add them?",
    )? {
        write_file(&profile.path, &profile::add_line(&bytes, profile.kind)?)?;
        list.part(Outcome::Added, profile.shell, loads);
    } else {
        list.part(
            Outcome::Skipped,
            profile.shell,
            "kaeru won't know about its tabs",
        );
    }
    if let Some(problem) = bash_profile_problem(profile) {
        list.line(Outcome::Problem, profile.shell, &problem);
    }
    Ok(())
}

/// Returns what is wrong when bash wouldn't run kaeru's line in
/// `~/.bashrc`: its `~/.bash_profile`, which login shells read instead,
/// doesn't read `~/.bashrc`. Git Bash and some terminals start login shells.
/// When there is no `~/.bash_profile`, Git Bash writes one that does.
fn bash_profile_problem(profile: &Profile) -> Option<String> {
    if profile.kind != profile::Kind::Bash {
        return None;
    }
    let bash_profile = profile.path.parent()?.join(".bash_profile");
    let text = fs::read_to_string(&bash_profile).ok()?;
    (!profile::reads_bashrc(&text)).then(|| {
        format!(
            "{} doesn't read ~/.bashrc, and login shells, such as Git Bash's, read only that file, so add this line to \
             it:\n    test -f ~/.bashrc && . ~/.bashrc",
            bash_profile.display()
        )
    })
}

/// Adds kaeru's hook to an agent's hook file, after asking, prints its line,
/// and returns whether it added the hook. It keeps a copy of the file as it
/// was, next to it.
fn install_hook(list: &mut Checklist, file: &HookFile, approval: Approval) -> Result<bool> {
    let mut root = read_json(&file.path)?;
    let runs = "runs kaeru's hook";
    if file.has_hook(&root) {
        list.part(Outcome::Ok, file.agent, runs);
        return Ok(false);
    }
    let change = hook_change(file.command);
    if !decide(approval, file.agent, &change, &file.path, "  Add it?")? {
        list.part(
            Outcome::Skipped,
            file.agent,
            "no hook, so its sessions won't come back",
        );
        return Ok(false);
    }
    file.add_hook(&mut root)
        .with_context(|| format!("can't add the hook to {}", file.path.display()))?;
    if file.path.exists() && !file.own_file {
        fs::copy(&file.path, backup_of(&file.path))?;
        println!(
            "  The file as it was is kept as {}.",
            crate::tui::home_as_tilde(&backup_of(&file.path).display().to_string())
        );
    }
    write_json(&file.path, &root)?;
    list.part(Outcome::Added, file.agent, runs);
    Ok(true)
}

/// Returns Codex's `config.toml` when it declares hooks itself. Codex warns
/// when one folder has hooks in both `config.toml` and `hooks.json`, so then
/// kaeru leaves the hook for you to add there.
fn codex_config_with_hooks() -> Option<PathBuf> {
    let config = codex::home_dir()?.join("config.toml");
    let text = fs::read_to_string(&config).ok()?;
    declares_hooks(&text).then_some(config)
}

/// Returns whether the text of a Codex `config.toml` declares hooks: whether
/// its `hooks` table lists hooks for an event, as `[[hooks.SessionStart]]`
/// does. Codex also keeps which hooks you trust in that table, under
/// `[hooks.state]`, which declares none. A file that isn't valid TOML declares
/// none either, since Codex can't read it.
fn declares_hooks(config: &str) -> bool {
    let Ok(config) = config.parse::<toml::Table>() else {
        return false;
    };
    config
        .get("hooks")
        .and_then(toml::Value::as_table)
        .is_some_and(|hooks| {
            hooks.iter().any(|(key, value)| {
                key != "state" && value.as_array().is_some_and(|groups| !groups.is_empty())
            })
        })
}

/// Tells you how to add kaeru's hook to a Codex `config.toml` that declares
/// hooks itself, and prints its line.
fn explain_codex_config(list: &mut Checklist, config: &Path) {
    if fs::read_to_string(config).is_ok_and(|text| text.contains(CODEX_HOOK)) {
        list.part(Outcome::Ok, "Codex", "runs kaeru's hook, from config.toml");
        return;
    }
    println!(
        "\nCodex: declares hooks in {} already, and warns when hooks.json has hooks too. \
         Add this to it yourself, and trust the hook when Codex asks about it:\n\n\
         [[hooks.SessionStart]]\n\n[[hooks.SessionStart.hooks]]\ntype = \"command\"\n\
         command = {CODEX_HOOK:?}\nstatusMessage = {CODEX_HOOK_NAME:?}\n",
        crate::tui::home_as_tilde(&config.display().to_string())
    );
    list.part(
        Outcome::Skipped,
        "Codex",
        "add the hook to config.toml yourself, as shown above",
    );
}

/// Fails unless standard input is a terminal, since `command` asks questions.
fn require_terminal(command: &str) -> Result<()> {
    if !io::stdin().is_terminal() {
        bail!("{command} asks before each change, so run it in a terminal.");
    }
    Ok(())
}

/// Asks a yes or no question, where yes is the default.
fn ask(question: &str) -> Result<bool> {
    Ok(answer(question, "[Y/n]")?.is_none_or(|yes| yes))
}

/// Asks a yes or no question, where no is the default.
fn ask_default_no(question: &str) -> Result<bool> {
    Ok(answer(question, "[y/N]")?.is_some_and(|yes| yes))
}

/// Asks a question until the answer is yes, no or empty, and returns it:
/// `None` for an empty answer, which means the default.
fn answer(question: &str, choices: &str) -> Result<Option<bool>> {
    loop {
        print!("{question} {choices} ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line)? == 0 {
            return Ok(Some(false));
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "" => return Ok(None),
            "y" | "yes" => return Ok(Some(true)),
            "n" | "no" => return Ok(Some(false)),
            _ => {}
        }
    }
}

/// Returns a file's bytes, or nothing when the file doesn't exist yet.
fn read_or_empty(path: &Path) -> Result<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("can't read {}", path.display())),
    }
}

/// Returns a JSON file's contents, or an empty object when the file doesn't
/// exist yet.
fn read_json(path: &Path) -> Result<Value> {
    let bytes = read_or_empty(path)?;
    // Windows PowerShell writes UTF-8 with a byte order mark, which
    // serde_json doesn't read.
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(&bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes).with_context(|| {
        format!(
            "can't read {} as JSON, so kaeru leaves it alone",
            path.display()
        )
    })
}

/// Writes an agent's hook file back after kaeru's hook was taken out of it.
/// A file of kaeru's own that holds nothing else is taken out too, so that
/// `kaeru uninstall` leaves nothing of kaeru's behind.
fn put_back(file: &HookFile, root: &Value) -> Result<()> {
    if file.own_file && root.as_object().is_some_and(serde_json::Map::is_empty) {
        return fs::remove_file(&file.path)
            .with_context(|| format!("can't remove {}", file.path.display()));
    }
    write_json(&file.path, root)
}

/// Writes a JSON file, indented as these files usually are.
fn write_json(path: &Path, value: &Value) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    write_file(path, text.as_bytes())
}

/// Writes a file, creating its folder when needed. The bytes go to a
/// temporary file that is then renamed, to avoid a half-written file. When
/// the path is a symbolic link, as in many dotfiles setups, the file it
/// points to is written, so that the link stays a link.
fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let linked;
    let path = if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        linked = fs::canonicalize(path)
            .with_context(|| format!("can't follow the link {}", path.display()))?;
        linked.as_path()
    } else {
        path
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).with_context(|| format!("can't create {}", folder.display()))?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".kaeru-tmp");
    let temp = PathBuf::from(temp);
    fs::write(&temp, bytes).with_context(|| format!("can't write {}", temp.display()))?;
    fs::rename(&temp, path).with_context(|| format!("can't write {}", path.display()))
}

/// Returns the path of the copy that `kaeru install` keeps of a file it
/// changes.
fn backup_of(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(".kaeru-backup");
    PathBuf::from(name)
}

/// Returns where a program is on the PATH, if it is.
fn on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(program))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_answer_makes_all_changes_none_or_asks_about_each() {
        assert_eq!(approval_of("\n"), Some(Approval::All));
        assert_eq!(approval_of(" Y\n"), Some(Approval::All));
        assert_eq!(approval_of("no\n"), Some(Approval::None));
        assert_eq!(approval_of("e\n"), Some(Approval::Each));
        assert_eq!(approval_of("maybe\n"), None);
    }

    #[test]
    fn the_planned_changes_are_the_files_that_lack_kaeru() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = [Profile {
            shell: "zsh",
            path: dir.path().join(".zshrc"),
            kind: profile::Kind::Zsh,
        }];
        let files = [HookFile {
            agent: "Claude Code",
            path: dir.path().join("settings.json"),
            agent_dir: dir.path().to_path_buf(),
            command: CLAUDE_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        }];
        let changes = planned_changes(&profiles, &files);
        let names: Vec<&str> = changes.iter().map(|change| change.name).collect();
        assert_eq!(names, ["zsh", "Claude Code"]);
        fs::write(
            &profiles[0].path,
            profile::add_line(b"", profile::Kind::Zsh).unwrap(),
        )
        .unwrap();
        let mut root = json!({});
        hooks::add_hook(&mut root, CLAUDE_HOOK, None).unwrap();
        write_json(&files[0].path, &root).unwrap();
        assert!(planned_changes(&profiles, &files).is_empty());
        // An agent that never ran here has no folder, so nothing to change.
        let missing = [HookFile {
            agent: "Claude Code",
            path: dir.path().join("absent").join("settings.json"),
            agent_dir: dir.path().join("absent"),
            command: CLAUDE_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        }];
        assert!(planned_changes(&[], &missing).is_empty());
    }

    #[test]
    fn copilot_gets_its_hook_file_before_its_hooks_folder_exists() {
        let dir = tempfile::tempdir().unwrap();
        let file = HookFile {
            agent: "Copilot CLI",
            path: dir.path().join("hooks").join("kaeru.json"),
            agent_dir: dir.path().to_path_buf(),
            command: COPILOT_HOOK,
            name: None,
            own_file: true,
            programs: &[],
            shape: Shape::Groups,
        };
        assert!(file.agent_is_set_up());
        let changes = planned_changes(&[], std::slice::from_ref(&file));
        let names: Vec<&str> = changes.iter().map(|change| change.name).collect();
        assert_eq!(names, ["Copilot CLI"]);
        let mut root = json!({});
        hooks::add_hook(&mut root, COPILOT_HOOK, None).unwrap();
        write_json(&file.path, &root).unwrap();
        assert!(planned_changes(&[], std::slice::from_ref(&file)).is_empty());
        hooks::remove_hook(&mut root, COPILOT_HOOK);
        put_back(&file, &root).unwrap();
        assert!(!file.path.exists());
    }

    #[test]
    fn an_agent_folder_that_others_make_needs_the_agent_s_program() {
        let dir = tempfile::tempdir().unwrap();
        let file = HookFile {
            agent: "Copilot CLI",
            path: dir.path().join("hooks").join("kaeru.json"),
            agent_dir: dir.path().to_path_buf(),
            command: COPILOT_HOOK,
            name: None,
            own_file: true,
            programs: &["kaeru-test-no-such-program"],
            shape: Shape::Groups,
        };
        assert!(!file.agent_is_set_up());
        assert!(planned_changes(&[], std::slice::from_ref(&file)).is_empty());
        // kaeru's own file from an earlier install keeps it set up, so that
        // kaeru doctor still checks the hook.
        let mut root = json!({});
        hooks::add_hook(&mut root, COPILOT_HOOK, None).unwrap();
        write_json(&file.path, &root).unwrap();
        assert!(file.agent_is_set_up());
        // In a file that the agent shares, kaeru's hook does the same, and
        // the agent's own settings don't.
        let shared = HookFile {
            agent: "Gemini CLI",
            path: dir.path().join("settings.json"),
            agent_dir: dir.path().to_path_buf(),
            command: GEMINI_HOOK,
            name: None,
            own_file: false,
            programs: &["kaeru-test-no-such-program"],
            shape: Shape::Groups,
        };
        write_json(&shared.path, &json!({ "theme": "Default" })).unwrap();
        assert!(!shared.agent_is_set_up());
        let mut root = json!({ "theme": "Default" });
        hooks::add_hook(&mut root, GEMINI_HOOK, None).unwrap();
        write_json(&shared.path, &root).unwrap();
        assert!(shared.agent_is_set_up());
    }

    #[test]
    fn a_shared_hook_file_stays_when_kaeru_s_hook_is_taken_out() {
        let dir = tempfile::tempdir().unwrap();
        let file = HookFile {
            agent: "Claude Code",
            path: dir.path().join("settings.json"),
            agent_dir: dir.path().to_path_buf(),
            command: CLAUDE_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        };
        let mut root = json!({});
        hooks::add_hook(&mut root, CLAUDE_HOOK, None).unwrap();
        hooks::remove_hook(&mut root, CLAUDE_HOOK);
        put_back(&file, &root).unwrap();
        assert_eq!(fs::read_to_string(&file.path).unwrap(), "{}\n");
    }

    #[test]
    fn the_planned_removals_are_the_files_that_have_kaeru() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = [Profile {
            shell: "zsh",
            path: dir.path().join(".zshrc"),
            kind: profile::Kind::Zsh,
        }];
        let files = [HookFile {
            agent: "Claude Code",
            path: dir.path().join("settings.json"),
            agent_dir: dir.path().to_path_buf(),
            command: CLAUDE_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Groups,
        }];
        assert!(planned_removals(&profiles, &files).is_empty());
        fs::write(
            &profiles[0].path,
            profile::add_line(b"", profile::Kind::Zsh).unwrap(),
        )
        .unwrap();
        let mut root = json!({});
        hooks::add_hook(&mut root, CLAUDE_HOOK, None).unwrap();
        write_json(&files[0].path, &root).unwrap();
        let removals = planned_removals(&profiles, &files);
        let names: Vec<&str> = removals.iter().map(|change| change.name).collect();
        assert_eq!(names, ["zsh", "Claude Code"]);
        assert_eq!(removals[0].what, PROFILE_REMOVAL);
    }

    #[test]
    fn the_last_line_of_uninstall_counts_in_plain_words() {
        assert!(removed_text(1).starts_with("Removed 1 part."));
        assert!(removed_text(3).starts_with("Removed 3 parts."));
    }

    #[test]
    fn the_summary_says_how_much_is_set_up() {
        assert!(summary(4, 4, 0).starts_with("Everything was set up already."));
        assert!(summary(4, 4, 2).starts_with("Everything is set up."));
        assert!(summary(4, 3, 1).starts_with("Set up 3 of 4."));
        assert!(summary(4, 3, 1).ends_with("run kaeru doctor to check it."));
    }

    #[test]
    fn long_lines_wrap_at_spaces() {
        assert_eq!(
            wrap("one two three four five six seven eight", 20),
            ["one two three four", "five six seven eight"]
        );
        assert_eq!(wrap("short", 40), ["short"]);
        assert_eq!(wrap("a b", 5), ["a b"], "too narrow to wrap");
    }

    #[test]
    fn names_line_up_in_a_column() {
        assert_eq!(
            name_column(&["Git Bash", "Windows PowerShell", "Codex"]),
            20
        );
        assert_eq!(name_column(&[]), 2);
    }

    #[test]
    fn labels_have_the_doctor_s_colors() {
        assert_eq!(Outcome::Ok.color(), Color::Green);
        assert_eq!(Outcome::Added.color(), Color::Green);
        assert_eq!(Outcome::Skipped.color(), Color::Yellow);
        assert_eq!(Outcome::Problem.color(), Color::Red);
        assert!(Outcome::Skipped.label().len() < 9);
    }

    #[test]
    fn codex_s_trust_records_declare_no_hooks() {
        let trust = r#"
[hooks.state]

[hooks.state.'C:\Users\demo\.codex\hooks.json:session_start:0:0']
trusted_hash = "sha256:0000"
enabled = true
"#;
        let inline = r#"
[[hooks.SessionStart]]

[[hooks.SessionStart.hooks]]
type = "command"
command = "kaeru hook codex"
"#;
        assert!(!declares_hooks(trust));
        assert!(declares_hooks(inline));
        assert!(declares_hooks(&format!("{trust}{inline}")));
        assert!(!declares_hooks("model = \"some-model\"\n"));
        assert!(!declares_hooks("[hooks\n"));
    }

    #[test]
    fn a_file_that_doesn_t_exist_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert!(read_or_empty(&missing).unwrap().is_empty());
        assert_eq!(read_json(&missing).unwrap(), json!({}));
    }

    #[test]
    fn json_is_written_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new folder").join("settings.json");
        write_json(&path, &json!({ "a": 1 })).unwrap();
        assert_eq!(read_json(&path).unwrap(), json!({ "a": 1 }));
        assert!(fs::read_to_string(&path).unwrap().ends_with("}\n"));
    }

    #[test]
    fn broken_json_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "{ not json").unwrap();
        assert!(read_json(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn a_json_file_may_start_with_a_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hooks.json");
        fs::write(&path, "\u{feff}{ \"a\": 1 }").unwrap();
        assert_eq!(read_json(&path).unwrap(), json!({ "a": 1 }));
        fs::write(&path, "\u{feff}").unwrap();
        assert_eq!(read_json(&path).unwrap(), json!({}));
    }

    #[test]
    fn antigravity_cli_needs_its_own_folder_and_shares_its_hook_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = HookFile {
            agent: "Antigravity CLI",
            path: dir.path().join("config").join("hooks.json"),
            agent_dir: dir.path().join("antigravity-cli"),
            command: ANTIGRAVITY_HOOK,
            name: None,
            own_file: false,
            programs: &[],
            shape: Shape::Named(ANTIGRAVITY_HOOK_NAME),
        };
        // Antigravity's app and editor can make the hook file without
        // Antigravity CLI.
        let other = r#"{"notify":{"Stop":[{"type":"command","command":"notify"}]}}"#;
        write_file(&file.path, other.as_bytes()).unwrap();
        assert!(!file.agent_is_set_up());
        assert!(planned_changes(&[], std::slice::from_ref(&file)).is_empty());
        fs::create_dir(&file.agent_dir).unwrap();
        assert_eq!(planned_changes(&[], std::slice::from_ref(&file)).len(), 1);
        let mut root = read_json(&file.path).unwrap();
        assert!(file.add_hook(&mut root).unwrap());
        assert!(root["kaeru"]["SessionStart"].is_array());
        write_json(&file.path, &root).unwrap();
        assert!(planned_changes(&[], std::slice::from_ref(&file)).is_empty());
        assert_eq!(planned_removals(&[], std::slice::from_ref(&file)).len(), 1);
        assert!(file.remove_hook(&mut root));
        put_back(&file, &root).unwrap();
        let back: Value = serde_json::from_str(other).unwrap();
        assert_eq!(read_json(&file.path).unwrap(), back);
    }

    #[test]
    fn writing_through_a_link_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("dotfiles-profile.ps1");
        let link = dir.path().join("profile.ps1");
        fs::write(&target, "old").unwrap();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link);
        if made.is_err() {
            // Windows lets only some users make links, such as in developer
            // mode, so the check can't run everywhere.
            return;
        }
        write_file(&link, b"new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    }

    #[test]
    fn the_backup_sits_next_to_the_file() {
        assert_eq!(
            backup_of(Path::new("settings.json")),
            Path::new("settings.json.kaeru-backup")
        );
    }
}
