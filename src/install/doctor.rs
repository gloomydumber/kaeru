//! `kaeru doctor`: checks the setup, and says what to fix.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;

use super::{
    CODEX_HOOK, Checklist, HookState, Outcome, PI_HOOK, bash_profile_problem,
    codex_config_with_hooks, hook_files, hooks, loads_kaeru, on_path, pi_extension_problem,
    profile, read_json, read_or_empty,
};
use crate::agents::codex;
use crate::engine::note::{Note, ShellNote};
use crate::procs::system::SystemTable;
use crate::procs::{self, ProcessTable};
use crate::store::Store;
use crate::terminals::{self, Env};

/// The name of kaeru's executable, which the profile line and the hooks run.
const KAERU: &str = if cfg!(windows) { "kaeru.exe" } else { "kaeru" };

/// Checks that kaeru is set up and prints what it found, for `kaeru doctor`.
/// It exits with 1 when something needs fixing.
///
/// # Errors
///
/// Fails when the state folder can't be opened.
pub fn doctor() -> Result<ExitCode> {
    let profiles = profile::profiles();
    let files = hook_files();
    let names: Vec<&str> = ["kaeru", "This tab", "Open tabs", "Windows Terminal"]
        .into_iter()
        .chain(profiles.iter().map(|profile| profile.shell))
        .chain(files.iter().map(|file| file.agent))
        .collect();
    let mut report = Checklist::new(&names);
    match on_path(KAERU) {
        Some(path) => report.line(
            Outcome::Ok,
            "kaeru",
            &format!(
                "on the PATH: {}",
                crate::tui::home_as_tilde(&path.display().to_string())
            ),
        ),
        None => report.line(
            Outcome::Problem,
            "kaeru",
            "isn't on the PATH, so the profile lines and the hooks can't run it",
        ),
    }
    for profile in &profiles {
        let loads =
            read_or_empty(&profile.path).and_then(|bytes| profile::has_line(&bytes, profile.kind));
        match loads {
            Ok(true) => match bash_profile_problem(profile) {
                Some(problem) => report.line(Outcome::Problem, profile.shell, &problem),
                None => report.line(Outcome::Ok, profile.shell, loads_kaeru(profile.kind)),
            },
            Ok(false) => report.line(
                Outcome::Problem,
                profile.shell,
                "doesn't load kaeru. Run kaeru install.",
            ),
            Err(error) => report.line(Outcome::Problem, profile.shell, &format!("{error:#}")),
        }
    }
    let store = Store::open()?;
    check_this_tab(&mut report, &store);
    let adopted = store
        .notes()
        .iter()
        .filter(|stored| matches!(&stored.note, Note::Shell(shell) if shell.adopted() && shell.closed_ms.is_none()))
        .count();
    if adopted > 0 {
        report.line(Outcome::Note, "Open tabs", &adopted_text(adopted));
    }
    check_hooks(&mut report, &files);
    if let Ok(log) = fs::read_to_string(store.log_path()) {
        let recent: Vec<&str> = log.lines().rev().take(3).collect();
        if !recent.is_empty() {
            let path = crate::tui::home_as_tilde(&store.log_path().display().to_string());
            let last: Vec<&str> = recent.into_iter().rev().collect();
            report.line(
                Outcome::Note,
                "kaeru",
                &format!("the last problems in {path}:\n{}", last.join("\n")),
            );
        }
    }
    if report.problems == 0 {
        report.finish(Outcome::Ok, "No problems found.");
        Ok(ExitCode::SUCCESS)
    } else {
        report.finish(Outcome::Problem, &problems_text(report.problems));
        Ok(ExitCode::FAILURE)
    }
}

/// Returns the line that ends `kaeru doctor` when it found `problems`
/// problems.
fn problems_text(problems: usize) -> String {
    if problems == 1 {
        "1 problem found. Its line above says how to fix it.".into()
    } else {
        format!("{problems} problems found. Their lines above say how to fix them.")
    }
}

/// Checks the tab that `kaeru doctor` runs in: whether it is a tab of a known
/// terminal, whether its shell loaded kaeru, and whether the terminal reopens
/// its own tabs.
fn check_this_tab(report: &mut Checklist, store: &Store) {
    let mut table = SystemTable::snapshot();
    let Some(shell) = table.get(std::process::id()).and_then(|me| me.parent) else {
        return;
    };
    let full = table.lineage(shell);
    let lineage = procs::without_forks(&full);
    let env: Env = std::env::vars().collect();
    let shells: Vec<ShellNote> = store
        .notes()
        .into_iter()
        .filter_map(|stored| match stored.note {
            Note::Shell(shell) => Some(shell),
            Note::Agent(_) => None,
        })
        .collect();
    match terminals::tab_or_noted(&terminals::all(), &env, lineage, &shells) {
        Some((0, terminal)) => {
            let name = terminals::name_of(&terminal.adapter);
            let process = lineage.first().and_then(|shell| shell.to_ref());
            // An agent's note can name the shell too, when kaeru wrote it
            // as it resumed the session, so the shell's own note decides.
            let note = process.and_then(|process| {
                store.notes().into_iter().find(|stored| {
                    matches!(stored.note, Note::Shell(_)) && *stored.note.process() == process
                })
            });
            let noted_id = note
                .as_ref()
                .and_then(|stored| stored.note.terminal())
                .is_some_and(|terminal| terminal.tab_id.is_some());
            match note.map(|stored| stored.note) {
                Some(Note::Shell(shell)) if shell.adopted() => report.line(
                    Outcome::Note,
                    "This tab",
                    &format!(
                        "adopted, in {name}. kaeru reads its folder from outside. A new tab \
                         is tracked fully."
                    ),
                ),
                Some(_) => report.line(Outcome::Ok, "This tab", &format!("tracked, in {name}")),
                None => report.line(
                    Outcome::Problem,
                    "This tab",
                    &format!(
                        "isn't tracked, in {name}, because its shell didn't load kaeru. Open \
                         a new tab after kaeru install, or run kaeru adopt."
                    ),
                ),
            }
            if terminal.adapter == "windows-terminal"
                && let Some((settings, value)) =
                    restores_its_own_tabs(terminal.exe.as_deref().map(Path::new))
            {
                report.line(
                    Outcome::Problem,
                    "Windows Terminal",
                    &format!(
                        "reopens its own tabs (\"firstWindowPreference\" is \"{value}\" in \
                         {}), so tabs could come back twice. Turn off \"Open windows from a \
                         previous session\" in its settings.",
                        crate::tui::home_as_tilde(&settings.display().to_string())
                    ),
                );
            }
            // Ghostty brings back its own tabs only on macOS.
            if cfg!(target_os = "macos")
                && terminal.adapter == "ghostty"
                && let Some(value) = terminal.exe.as_deref().and_then(ghostty_save_state)
            {
                // A tab that opened before kaeru read Ghostty's ids has
                // none in its note, so doctor asks Ghostty itself.
                let tab_ids = noted_id || {
                    let mut probed = terminal.clone();
                    terminals::find_tab_id(&mut probed);
                    probed.tab_id.is_some()
                };
                if let Some((outcome, text)) = ghostty_restore(value.as_deref(), tab_ids) {
                    report.line(outcome, "Ghostty", &text);
                    // The open Ghostty tabs that kaeru tracks, and how many
                    // of them it would know when Ghostty brings them back.
                    let open: Vec<&ShellNote> = shells
                        .iter()
                        .filter(|shell| {
                            shell
                                .terminal
                                .as_ref()
                                .is_some_and(|terminal| terminal.adapter == "ghostty")
                                && table
                                    .get(shell.process.pid)
                                    .is_some_and(|process| process.is(&shell.process))
                        })
                        .collect();
                    let with_id = open
                        .iter()
                        .filter(|shell| {
                            shell
                                .terminal
                                .as_ref()
                                .is_some_and(|terminal| terminal.tab_id.is_some())
                        })
                        .count();
                    if tab_ids && let Some((outcome, text)) = ghostty_ids_text(open.len(), with_id)
                    {
                        report.line(outcome, "Ghostty tabs", &text);
                    }
                }
            }
        }
        Some(_) => report.line(
            Outcome::Note,
            "This tab",
            "not checked, because kaeru doctor runs inside another program here, such as an \
             agent. To check this tab, run kaeru doctor at its own prompt.",
        ),
        // Windows doesn't know the parent of a mintty window's bash, so an
        // untracked one looks like a shell outside any terminal.
        None if env
            .get("TERM_PROGRAM")
            .is_some_and(|program| program == "mintty") =>
        {
            report.line(
                Outcome::Problem,
                "This tab",
                "isn't tracked: this mintty window's shell didn't load kaeru. Open a new \
                 window after kaeru install.",
            );
        }
        None => report.line(
            Outcome::Note,
            "This tab",
            "not a tab of a terminal that kaeru knows, so kaeru doesn't track it",
        ),
    }
}

/// Checks the agents' hooks, and kaeru's extensions.
fn check_hooks(report: &mut Checklist, files: &[super::HookFile]) {
    for file in files {
        if !file.agent_is_set_up() {
            report.line(Outcome::Note, file.agent, "isn't set up on this computer");
            continue;
        }
        let inline = (file.command == CODEX_HOOK)
            .then(codex_config_with_hooks)
            .flatten();
        let state = match &inline {
            Some(config) => {
                if fs::read_to_string(config).is_ok_and(|text| text.contains(CODEX_HOOK)) {
                    HookState::Current
                } else {
                    HookState::Missing
                }
            }
            None => match file.state() {
                Ok(state) => state,
                Err(error) => {
                    report.line(Outcome::Problem, file.agent, &format!("{error:#}"));
                    continue;
                }
            },
        };
        let kind = file.kind();
        if state == HookState::Current {
            report.line(Outcome::Ok, file.agent, &format!("runs kaeru's {kind}"));
            if file.command == PI_HOOK
                && let Some(problem) = pi_extension_problem(&file.path)
            {
                report.line(Outcome::Problem, file.agent, &problem);
            }
            if file.command == CODEX_HOOK {
                if inline.is_some() || !codex_trusts_the_hook(&file.path) {
                    report.line(
                        Outcome::Note,
                        file.agent,
                        "runs the hook only after you trust it: Codex asks when it starts, and \
                         /hooks lists it",
                    );
                }
                check_codex_mode(report);
            }
        } else if state == HookState::Older {
            report.line(
                Outcome::Problem,
                file.agent,
                "runs an older version of kaeru's extension. Run kaeru install.",
            );
        } else {
            report.line(
                Outcome::Problem,
                file.agent,
                &format!("doesn't run kaeru's {kind}. Run kaeru install."),
            );
        }
    }
}

/// Says how kaeru knows which tab a Codex session is in: exactly, when tabs
/// start Codex with `--no-daemon`, or else from when and where the session
/// started. A Codex too old for `--no-daemon` starts without it, and has no
/// shared server either.
fn check_codex_mode(report: &mut Checklist) {
    if Store::open().is_ok_and(|store| store.config().codex_no_daemon) {
        if codex_help().is_some_and(|help| !codex::help_has_no_daemon(&help)) {
            report.line(
                Outcome::Note,
                "Codex",
                "this version has no --no-daemon, which came in Codex 0.156, so tracked tabs                  start it as it is. Update Codex to have kaeru add it.",
            );
        } else {
            report.line(
                Outcome::Ok,
                "Codex",
                "tracked tabs start it with --no-daemon, so kaeru knows each session's tab exactly",
            );
        }
    } else {
        report.line(
            Outcome::Note,
            "Codex",
            "runs sessions in a shared background server, so kaeru works out a session's tab \
             from when and where it started. To make it exact, turn on codex-no-daemon in \
             kaeru options.",
        );
    }
}

/// Returns what `codex --help` prints, or `None` when Codex can't be run.
fn codex_help() -> Option<String> {
    let output = crate::tui::command_for(&["codex".into(), "--help".into()])
        .ok()?
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Returns whether Codex trusts kaeru's hook in `hooks.json`, as its
/// `config.toml` records it.
fn codex_trusts_the_hook(hooks_json: &Path) -> bool {
    let Some(place) = read_json(hooks_json)
        .ok()
        .and_then(|root| hooks::place_of(&root, CODEX_HOOK))
    else {
        return false;
    };
    let Some(config) = codex::home_dir().map(|home| home.join("config.toml")) else {
        return false;
    };
    fs::read_to_string(config)
        .is_ok_and(|text| trusted_in(&text, &hooks_json.display().to_string(), place))
}

/// Returns whether the text of Codex's `config.toml` trusts the hook at
/// `place` in the hooks file at `path`. Codex keeps each trusted hook under
/// `[hooks.state]`, named by the file, the event and the hook's place, such
/// as `'~/.codex/hooks.json:session_start:0:0'`, with the hash it trusted
/// (verify: the format is Codex's own and isn't documented).
fn trusted_in(config: &str, path: &str, (group, index): (usize, usize)) -> bool {
    let Ok(config) = config.parse::<toml::Table>() else {
        return false;
    };
    let key = format!("{path}:session_start:{group}:{index}");
    config
        .get("hooks")
        .and_then(|hooks| hooks.get("state"))
        .and_then(|state| state.get(&key))
        .is_some_and(|hook| {
            hook.get("trusted_hash").is_some()
                && hook.get("enabled").and_then(toml::Value::as_bool) != Some(false)
        })
}

/// Returns Windows Terminal's settings file, and the value it found, when the
/// terminal is set to reopen its own tabs ("Open windows from a previous
/// session"). For the Microsoft Store copy, the settings are in its package's
/// folder; for a portable copy, in the `settings` folder next to it; and
/// otherwise in the user's local app data.
fn restores_its_own_tabs(exe: Option<&Path>) -> Option<(PathBuf, String)> {
    let local = dirs::data_local_dir()?;
    let exe_text = exe.map(|exe| exe.to_string_lossy().to_ascii_lowercase());
    let folder = exe.and_then(Path::parent);
    let settings = match (&exe_text, folder) {
        (Some(text), _) if text.contains(r"\windowsapps\") => {
            let package = if text.contains("windowsterminalpreview") {
                "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"
            } else {
                "Microsoft.WindowsTerminal_8wekyb3d8bbwe"
            };
            local
                .join("Packages")
                .join(package)
                .join("LocalState")
                .join("settings.json")
        }
        (_, Some(folder)) if folder.join(".portable").exists() => {
            folder.join("settings").join("settings.json")
        }
        _ => local
            .join("Microsoft")
            .join("Windows Terminal")
            .join("settings.json"),
    };
    let value = persisted_layout(&fs::read_to_string(&settings).ok()?)?;
    Some((settings, value))
}

/// Returns the value of `firstWindowPreference` in Windows Terminal's settings
/// when it makes the terminal reopen its own tabs. Every such value starts with
/// `persisted`: newer versions turn `persistedWindowLayout` into
/// `persistedLayoutAndContent`.
fn persisted_layout(settings: &str) -> Option<String> {
    settings.lines().find_map(|line| {
        let (_, rest) = line.split_once("\"firstWindowPreference\"")?;
        let value = rest.split('"').nth(1)?;
        value.starts_with("persisted").then(|| value.to_string())
    })
}

/// Returns Ghostty's `window-save-state`, which says when Ghostty brings back
/// its own windows and tabs, from what `ghostty +show-config` prints, run
/// with the Ghostty executable `exe`, or `None` when that can't run. The
/// inner `None` means that the config doesn't set it.
fn ghostty_save_state(exe: &str) -> Option<Option<String>> {
    let output = std::process::Command::new(exe)
        .arg("+show-config")
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    Some(save_state(&String::from_utf8_lossy(&output.stdout)).map(String::from))
}

/// Returns the value of `window-save-state` in what `ghostty +show-config`
/// prints, or `None` when it isn't there. Ghostty leaves out the settings
/// that have their default value, so then it is `default`.
fn save_state(show_config: &str) -> Option<&str> {
    show_config.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "window-save-state").then(|| value.trim())
    })
}

/// Returns what `kaeru doctor` says about Ghostty bringing back its own tabs,
/// with its `window-save-state` as `value`, or `None` when the config
/// doesn't set it, and `tab_ids` saying whether kaeru can read the ids of
/// Ghostty's tabs. With them, kaeru knows which tabs Ghostty brought back
/// and resumes their sessions, so all is well. Without them, it can't tell,
/// and would offer those tabs too. Nothing is said when Ghostty doesn't
/// bring back its tabs.
fn ghostty_restore(value: Option<&str>, tab_ids: bool) -> Option<(Outcome, String)> {
    let when = match value.unwrap_or("default") {
        "never" => return None,
        "always" => "whenever it starts",
        _ => "after a crash, or a restart that reopens windows",
    };
    if tab_ids {
        return Some((
            Outcome::Ok,
            format!(
                "brings back its own tabs {when}, and kaeru resumes their agent sessions there"
            ),
        ));
    }
    let setting = match value {
        Some(value) => format!("\"window-save-state\" is \"{value}\" in its config"),
        None => "its config doesn't set \"window-save-state\", so it is \"default\"".into(),
    };
    Some((
        Outcome::Problem,
        format!(
            "Ghostty brings back its own tabs {when}, because {setting}, and kaeru can't read \
             which tabs those are, so tabs could come back twice. kaeru reads them with \
             Ghostty's AppleScript, which needs Ghostty 1.3 or later, with macos-applescript \
             on. Otherwise, add window-save-state = never to Ghostty's config, so that kaeru \
             brings them back."
        ),
    ))
}

/// Returns what `kaeru doctor` says about the `open` Ghostty tabs that kaeru
/// tracks, of which `with_id` have Ghostty's id in their notes, or `None`
/// when there are none. A tab without the id would come back twice after
/// a crash, and `kaeru adopt` gives it the id.
fn ghostty_ids_text(open: usize, with_id: usize) -> Option<(Outcome, String)> {
    match (open, with_id) {
        (0, _) => None,
        (1, 1) => Some((Outcome::Ok, "1 open tab, with Ghostty's id".into())),
        (open, with_id) if with_id >= open => Some((
            Outcome::Ok,
            format!("{open} open tabs, all with Ghostty's id"),
        )),
        (open, with_id) => {
            let missing = open - with_id;
            let (them, theirs) = if missing == 1 {
                ("1 of them", "its")
            } else {
                ("the others", "theirs")
            };
            Some((
                Outcome::Note,
                format!(
                    "{with_id} of {open} open tabs have Ghostty's id. Run kaeru adopt to give \
                     {them} {theirs}, so that kaeru knows them when Ghostty brings them back."
                ),
            ))
        }
    }
}

/// Returns what `kaeru doctor` says about the adopted tabs, of which there
/// are `count`.
fn adopted_text(count: usize) -> String {
    let (tabs, they) = if count == 1 {
        ("1 tab is".to_string(), "it is")
    } else {
        (format!("{count} tabs are"), "they are")
    };
    format!(
        "{tabs} adopted: kaeru reads their folders from outside, so a folder can be out of \
         date. Once {they} replaced by new tabs, kaeru tracks those fully."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ghostty_tabs_are_counted_with_their_ids() {
        assert_eq!(ghostty_ids_text(0, 0), None);
        let (outcome, all) = ghostty_ids_text(12, 12).unwrap();
        assert_eq!(outcome, Outcome::Ok);
        assert_eq!(all, "12 open tabs, all with Ghostty's id");
        assert_eq!(
            ghostty_ids_text(1, 1).unwrap().1,
            "1 open tab, with Ghostty's id"
        );
        let (outcome, some) = ghostty_ids_text(12, 4).unwrap();
        assert_eq!(outcome, Outcome::Note);
        assert!(some.starts_with("4 of 12 open tabs have Ghostty's id"));
        assert!(some.contains("give the others theirs"));
        assert!(
            ghostty_ids_text(2, 1)
                .unwrap()
                .1
                .contains("give 1 of them its")
        );
    }

    #[test]
    fn adopted_tabs_are_counted() {
        assert!(adopted_text(1).starts_with("1 tab is adopted"));
        assert!(adopted_text(3).starts_with("3 tabs are adopted"));
        assert!(adopted_text(3).contains("Once they are replaced"));
    }

    #[test]
    fn ghostty_s_own_restore_is_noticed() {
        assert_eq!(save_state("font-size = 13\n"), None);
        assert_eq!(
            save_state("font-size = 13\nwindow-save-state = never\n"),
            Some("never")
        );
        assert!(ghostty_restore(Some("never"), false).is_none());
        assert!(ghostty_restore(Some("never"), true).is_none());
        let (outcome, unset) = ghostty_restore(None, false).unwrap();
        assert_eq!(outcome, Outcome::Problem);
        assert!(unset.contains("after a crash"));
        assert!(unset.contains("doesn't set \"window-save-state\", so it is \"default\""));
        let (_, set) = ghostty_restore(Some("default"), false).unwrap();
        assert!(set.contains("is \"default\" in its config"));
        let (_, always) = ghostty_restore(Some("always"), false).unwrap();
        assert!(always.contains("whenever it starts"));
        // With the tabs' ids, Ghostty's own restore is fine.
        let (outcome, fine) = ghostty_restore(None, true).unwrap();
        assert_eq!(outcome, Outcome::Ok);
        assert!(fine.contains("kaeru resumes their agent sessions"));
    }

    #[test]
    fn codex_s_trust_in_the_hook_is_read_from_its_config() {
        let config = "[hooks.state]\n\n[hooks.state.'/home/demo/.codex/hooks.json:session_start:0:1']\n\
                      trusted_hash = \"sha256:00\"\nenabled = true\n";
        let path = "/home/demo/.codex/hooks.json";
        assert!(trusted_in(config, path, (0, 1)));
        assert!(!trusted_in(config, path, (0, 0)));
        let off = config.replace("enabled = true", "enabled = false");
        assert!(!trusted_in(&off, path, (0, 1)));
        assert!(!trusted_in("", path, (0, 1)));
    }

    #[test]
    fn windows_terminal_s_own_restore_is_noticed() {
        for value in ["persistedWindowLayout", "persistedLayoutAndContent"] {
            let settings = format!("{{\n    \"firstWindowPreference\": \"{value}\",\n}}");
            assert_eq!(persisted_layout(&settings).as_deref(), Some(value));
        }
        let off = "{\n    \"firstWindowPreference\": \"defaultProfile\",\n}";
        assert_eq!(persisted_layout(off), None);
        assert_eq!(persisted_layout("{}"), None);
    }
}
