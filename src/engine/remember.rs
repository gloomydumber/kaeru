//! Which tabs kaeru doesn't remember: the ones you turned remembering off
//! for in `kaeru list`, and the ones in a folder of the `never-remember`
//! option. Once such a tab is gone, it isn't offered, and its agent session
//! isn't resumed.

use crate::engine::note::Note;

/// Returns, for each note, given with the folder its tab was last in,
/// whether kaeru doesn't remember the tab: a shell note's when you turned
/// remembering off for it or its folder is in `folders`, and an agent
/// note's when its folder is, or when kaeru doesn't remember the tab of the
/// shell it runs in. `home` is the home folder that `~` in `folders` stands
/// for.
pub fn not_remembered(
    notes: &[(&Note, &str)],
    folders: &[String],
    home: Option<&str>,
) -> Vec<bool> {
    let shell_off = |note: &Note, cwd: &str| match note {
        Note::Shell(shell) => shell.not_remembered || in_folders(cwd, folders, home),
        Note::Agent(_) => false,
    };
    notes
        .iter()
        .map(|&(note, cwd)| match note {
            Note::Shell(_) => shell_off(note, cwd),
            Note::Agent(agent) => {
                in_folders(cwd, folders, home)
                    || notes.iter().any(|&(other, other_cwd)| {
                        matches!(other, Note::Shell(shell) if Some(shell.process) == agent.shell)
                            && shell_off(other, other_cwd)
                    })
            }
        })
        .collect()
}

/// Returns whether the folder `cwd` is one of `folders`, or inside one. A
/// folder in `folders` that starts with `~` starts in `home` instead.
/// Folders are compared with either slash and without a separator at the
/// end, and without case on Windows and macOS, whose file systems usually
/// ignore it.
pub fn in_folders(cwd: &str, folders: &[String], home: Option<&str>) -> bool {
    let cwd = plain(cwd);
    folders.iter().any(|folder| {
        let folder = match (folder.strip_prefix('~'), home) {
            (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                format!("{home}{rest}")
            }
            (Some(_), _) => return false,
            (None, _) => folder.clone(),
        };
        let folder = plain(&folder);
        !folder.is_empty()
            && (cwd == folder
                || cwd
                    .strip_prefix(&folder)
                    .is_some_and(|rest| rest.starts_with('/')))
    })
}

/// Returns a folder as [`in_folders`] compares it.
fn plain(folder: &str) -> String {
    let folder = folder.replace('\\', "/");
    let folder = folder.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        folder.to_lowercase()
    } else {
        folder.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::note::{AgentNote, ProcessRef, ShellNote};

    fn shell(pid: u32, not_remembered: bool) -> Note {
        Note::Shell(ShellNote {
            process: ProcessRef { pid, started_ms: 1 },
            shell: "zsh".into(),
            cwd: String::new(),
            terminal: None,
            session: "boot-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered,
        })
    }

    fn agent(pid: u32, shell: u32) -> Note {
        Note::Agent(AgentNote {
            process: ProcessRef { pid, started_ms: 2 },
            agent: "claude".into(),
            conversation: "00000000-0000-4000-8000-000000000001".into(),
            cwd: String::new(),
            shell: Some(ProcessRef {
                pid: shell,
                started_ms: 1,
            }),
            shell_name: None,
            shell_exe: None,
            terminal: None,
            transcript: None,
            session: "boot-1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        })
    }

    #[test]
    fn a_folder_inside_a_listed_one_is_in_it() {
        let folders = vec!["~/.ssh".to_string(), "/srv/secret/".to_string()];
        let home = Some("/home/demo");
        assert!(in_folders("/home/demo/.ssh", &folders, home));
        assert!(in_folders("/home/demo/.ssh/keys", &folders, home));
        assert!(in_folders("/srv/secret", &folders, home));
        assert!(!in_folders("/home/demo/.sshd", &folders, home));
        assert!(!in_folders("/home/demo", &folders, home));
        // Without a home folder, ~ stands for nothing.
        assert!(!in_folders("/home/demo/.ssh", &folders, None));
        // ~ alone is the home folder, and ~demo isn't.
        assert!(in_folders("/home/demo", &["~".into()], home));
        assert!(!in_folders("/home/demo", &["~demo".into()], home));
        assert!(!in_folders("/home/demo", &[String::new()], home));
    }

    #[test]
    fn windows_folders_match_with_either_slash() {
        let folders = vec![r"~\.ssh".to_string()];
        let home = Some(r"C:\Users\demo");
        assert!(in_folders(r"C:\Users\demo\.ssh\", &folders, home));
        assert!(in_folders("C:/Users/demo/.ssh/keys", &folders, home));
        assert_eq!(
            in_folders(r"C:\USERS\DEMO\.SSH", &folders, home),
            cfg!(any(windows, target_os = "macos"))
        );
    }

    #[test]
    fn an_agent_is_forgotten_with_its_tab_or_its_folder() {
        let folders = vec!["~/.ssh".to_string()];
        let home = Some("/home/demo");
        let off = shell(10, true);
        let on = shell(20, false);
        let in_off = agent(11, 10);
        let in_on = agent(21, 20);
        let notes = [
            (&off, "/home/demo/code"),
            (&on, "/home/demo/code"),
            (&in_off, "/home/demo/code"),
            (&in_on, "/home/demo/code"),
        ];
        assert_eq!(
            not_remembered(&notes, &folders, home),
            [true, false, true, false]
        );
        let notes = [(&on, "/home/demo/.ssh"), (&in_on, "/home/demo/code")];
        assert_eq!(not_remembered(&notes, &folders, home), [true, true]);
        let notes = [(&on, "/home/demo/code"), (&in_on, "/home/demo/.ssh")];
        assert_eq!(not_remembered(&notes, &folders, home), [false, true]);
    }
}
