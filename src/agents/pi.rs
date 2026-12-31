//! pi: how kaeru finds its process and resumes its sessions. pi runs no hook
//! commands, but it loads every TypeScript file in its `extensions` folder,
//! so `kaeru install` adds one of kaeru's there, [`EXTENSION`]. It runs
//! `kaeru hook pi` with the fields of Claude Code's hook whenever a session
//! starts in pi's terminal interface. Oh My Pi, a fork of pi, keeps its
//! sessions in the same way, so its module uses the functions here too.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// The extension that `kaeru install` writes as `kaeru.ts` in pi's
/// `extensions` folder.
pub const EXTENSION: &str = include_str!("pi-extension.ts");

/// Returns the command that brings a session back: `pi --session` with the
/// session's id when its file is where pi keeps the sessions of `cwd`, the
/// folder it resumes in, in `sessions_dir`, as pi does itself, or else with
/// the file, which pi resumes from any folder. Given an id, pi asks whether
/// to copy a session of another folder, and stops when it finds none in the
/// folder of sessions that it uses. Without a file, it's `pi`, which starts
/// a new session.
pub fn resume_command(
    session_id: &str,
    file: Option<&Path>,
    sessions_dir: Option<&Path>,
    cwd: &str,
) -> Vec<String> {
    let Some(file) = file.filter(|_| super::is_uuid(session_id)) else {
        return vec!["pi".into()];
    };
    let in_folder_of_cwd =
        sessions_dir.is_some_and(|dir| file.parent() == Some(&dir.join(session_folder(cwd))));
    let session = if in_folder_of_cwd {
        session_id.to_string()
    } else {
        file.display().to_string()
    };
    vec!["pi".into(), "--session".into(), session]
}

/// Returns the name of the folder in which pi keeps the sessions of the
/// folder `cwd`: its path without the first slash, with a dash for each
/// slash, backslash and colon, and two dashes at each end.
pub fn session_folder(cwd: &str) -> String {
    let path = cwd.strip_prefix(['/', '\\']).unwrap_or(cwd);
    format!("--{}--", path.replace(['/', '\\', ':'], "-"))
}

/// Returns whether a process is pi's. pi is a Node.js program that names
/// its process `pi`: on Linux, that is the process's name, and on macOS and
/// Linux, its whole command line, without pi's options. On Windows, node
/// runs the `cli.js` of pi's package, `@earendil-works/pi-coding-agent`,
/// which was `@mariozechner/pi-coding-agent` before. The programs on pi's
/// releases page are named `pi`.
pub fn is_pi_process(name: &str, arguments: &[String]) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "pi" | "pi.exe" => true,
        "node" | "node.exe" | "bun" | "bun.exe" => {
            arguments.first().is_some_and(|first| first == "pi")
                || super::node_script(arguments).is_some_and(is_pi_script)
        }
        _ => false,
    }
}

/// Returns whether a script that node runs is in pi's package. Oh My Pi's
/// package, `@oh-my-pi/pi-coding-agent`, ends with the same name.
fn is_pi_script(script: &str) -> bool {
    let script = script.replace('\\', "/");
    [
        "/@earendil-works/pi-coding-agent/",
        "/@mariozechner/pi-coding-agent/",
    ]
    .iter()
    .any(|package| script.contains(package))
}

/// Returns whether pi's arguments start an interactive session, rather than
/// a run that answers one prompt, such as `pi -p`, a run for a program that
/// talks to it in JSON, `pi --mode rpc` or `pi --mode json`, or an export.
/// pi reads its options only with their values in the next argument, and
/// `pi --mode text` without `-p` opens its terminal interface. On macOS and
/// Linux, pi's command line shows none of its options, so there kaeru relies
/// on its extension, which reports only the sessions of that interface.
pub fn is_interactive(arguments: &[String]) -> bool {
    !arguments
        .iter()
        .enumerate()
        .any(|(index, argument)| match argument.as_str() {
            "-p" | "--print" | "--export" | "--list-models" => true,
            "--mode" => arguments
                .get(index + 1)
                .is_some_and(|mode| mode == "rpc" || mode == "json"),
            _ => false,
        })
}

/// Returns pi's folder: the one that `PI_CODING_AGENT_DIR` names, or else
/// `.pi/agent` in the home folder.
pub fn agent_dir() -> Option<PathBuf> {
    super::folder_from(std::env::var_os("PI_CODING_AGENT_DIR"), dirs::home_dir())
        .or_else(|| dirs::home_dir().map(|home| home.join(".pi").join("agent")))
}

/// Returns the folder that keeps pi's sessions: the one that
/// `PI_CODING_AGENT_SESSION_DIR` names, or else `sessions` in pi's folder.
/// pi's `--session-dir` option and its `sessionDir` setting can name
/// another one, and then only kaeru's extension tells where a session is.
pub fn sessions_dir() -> Option<PathBuf> {
    super::folder_from(
        std::env::var_os("PI_CODING_AGENT_SESSION_DIR"),
        dirs::home_dir(),
    )
    .or_else(|| agent_dir().map(|dir| dir.join("sessions")))
}

/// Returns the file of a session that has a message, from a folder that
/// keeps pi's sessions, or Oh My Pi's. Each session is a file named
/// `<when it started>_<id>.jsonl`, in a folder for the folder that the
/// session ran in, or in the folder of sessions itself.
pub fn find_session(sessions_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if !super::is_uuid(session_id) {
        return None;
    }
    let ending = format!("_{session_id}.jsonl");
    let entries: Vec<PathBuf> = std::fs::read_dir(sessions_dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries
        .iter()
        .filter(|path| path.is_dir())
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .chain(entries.iter().cloned())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(&ending))
        })
        .find(|path| has_message(path))
}

/// Returns whether a session's file holds a message of its conversation. pi
/// writes the file once the session has one, but a copy of a session gets
/// its file at once, and Oh My Pi writes a new session's file before its
/// first message.
pub fn has_message(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(r#""type":"message""#))
}

/// Returns the file that makes pi load only some of the extensions in a
/// folder, when there is one: a `package.json` that lists extensions of its
/// own under `pi`, an `index.ts` or an `index.js`. pi then loads only those
/// from the folder, so not kaeru's.
pub fn hiding_entry(folder: &Path) -> Option<PathBuf> {
    let manifest = folder.join("package.json");
    let lists_extensions = std::fs::read(&manifest)
        .ok()
        .and_then(|bytes| {
            let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(&bytes);
            serde_json::from_slice::<serde_json::Value>(bytes).ok()
        })
        .is_some_and(|json| {
            json["pi"]["extensions"].as_array().is_some_and(|list| {
                list.iter()
                    .filter_map(serde_json::Value::as_str)
                    .any(|entry| folder.join(entry).exists())
            })
        });
    if lists_extensions {
        return Some(manifest);
    }
    ["index.ts", "index.js"]
        .into_iter()
        .map(|name| folder.join(name))
        .find(|path| path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn arguments(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn resumes_by_id_in_the_session_s_folder_and_by_file_elsewhere() {
        let sessions = PathBuf::from("/home/demo/.pi/agent/sessions");
        let cwd = "/home/demo/code/api-server";
        let file = sessions
            .join(session_folder(cwd))
            .join(format!("time_{ID}.jsonl"));
        let resume = |file: Option<&Path>, sessions: Option<&Path>, cwd: &str| {
            resume_command(ID, file, sessions, cwd)
        };
        let by_file = ["pi", "--session", &file.display().to_string()];
        assert_eq!(
            resume(Some(&file), Some(&sessions), cwd),
            ["pi", "--session", ID]
        );
        let other = "/home/demo/code/mobile-app";
        assert_eq!(resume(Some(&file), Some(&sessions), other), by_file);
        // A folder that --session-dir names, which pi doesn't look in later.
        let named = PathBuf::from("/home/demo/pi-sessions");
        assert_eq!(resume(Some(&file), Some(&named), cwd), by_file);
        assert_eq!(resume(Some(&file), None, cwd), by_file);
        assert_eq!(resume(None, Some(&sessions), cwd), ["pi"]);
        let not_an_id = resume_command("not-an-id", Some(&file), Some(&sessions), cwd);
        assert_eq!(not_an_id, ["pi"]);
    }

    #[test]
    fn a_folder_s_sessions_are_in_a_folder_named_after_its_path() {
        assert_eq!(
            session_folder("/home/demo/code/api-server"),
            "--home-demo-code-api-server--"
        );
        assert_eq!(
            session_folder(r"C:\Users\demo\code\mobile-app"),
            "--C--Users-demo-code-mobile-app--"
        );
    }

    #[test]
    fn recognizes_the_pi_process_on_each_system() {
        for (name, line) in [
            // Linux and macOS: node shows only the name that pi gives it.
            ("pi", "pi"),
            ("node", "pi"),
            // Windows: node runs the script of the package that npm or pi's
            // installer put in place, which may be the older one.
            (
                "node.exe",
                r"node.exe C:\Users\demo\AppData\Roaming\npm\node_modules\@earendil-works\pi-coding-agent\dist\bundle\cli.js",
            ),
            (
                "node.exe",
                r"C:\Users\demo\.pi\agent\node\node.exe C:\Users\demo\.pi\agent\install\releases\1.2.0\node_modules\@earendil-works\pi-coding-agent\dist\bundle\cli.js --continue",
            ),
            (
                "node",
                "node /usr/local/lib/node_modules/@mariozechner/pi-coding-agent/dist/cli.js",
            ),
            // The program from pi's releases page.
            ("pi.exe", r"C:\Users\demo\bin\pi.exe"),
        ] {
            assert!(is_pi_process(name, &arguments(line)), "{line}");
        }
        for (name, line) in [
            (
                "bun",
                "bun /home/demo/.bun/install/global/node_modules/@oh-my-pi/pi-coding-agent/src/cli.ts",
            ),
            ("node", "node /home/demo/code/cli.js"),
            ("bash", "bash /home/demo/.pi/agent/bin/pi"),
        ] {
            assert!(!is_pi_process(name, &arguments(line)), "{line}");
        }
    }

    #[test]
    fn prompt_runs_json_runs_and_exports_are_not_interactive() {
        for line in [
            "pi",
            "pi --session 00000000",
            "pi --mode text",
            // pi takes this for an option of an extension.
            "pi --mode=json",
        ] {
            assert!(is_interactive(&arguments(line)), "{line}");
        }
        for line in [
            "pi -p hello",
            "pi --print hello",
            "pi --mode text -p hello",
            "pi --mode rpc",
            "pi --mode json",
            "pi --export session.html",
            "pi --list-models",
        ] {
            assert!(!is_interactive(&arguments(line)), "{line}");
        }
    }

    #[test]
    fn a_session_is_found_once_it_has_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir
            .path()
            .join(session_folder("/home/demo/code/api-server"));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("time_{ID}.jsonl"));
        assert_eq!(find_session(dir.path(), ID), None);
        let header = format!(r#"{{"type":"session","version":3,"id":"{ID}"}}"#);
        std::fs::write(&file, format!("{header}\n")).unwrap();
        assert_eq!(find_session(dir.path(), ID), None);
        let message = r#"{"type":"message","id":"a1","message":{"role":"user"}}"#;
        std::fs::write(&file, format!("{header}\n{message}\n")).unwrap();
        assert_eq!(find_session(dir.path(), ID), Some(file));
        assert_eq!(find_session(dir.path(), "not-an-id"), None);
        // A folder of sessions named by a variable may hold the files itself.
        let flat = dir.path().join("flat");
        std::fs::create_dir_all(&flat).unwrap();
        let file = flat.join(format!("time_{ID}.jsonl"));
        std::fs::write(&file, format!("{header}\n{message}\n")).unwrap();
        assert_eq!(find_session(&flat, ID), Some(file));
    }

    #[test]
    fn an_index_or_a_package_hides_the_other_extensions() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        assert_eq!(hiding_entry(folder), None);
        let manifest = folder.join("package.json");
        std::fs::write(&manifest, r#"{"name":"tools"}"#).unwrap();
        assert_eq!(hiding_entry(folder), None);
        std::fs::write(&manifest, r#"{"pi":{"extensions":["./tools.ts"]}}"#).unwrap();
        assert_eq!(hiding_entry(folder), None, "the listed file is missing");
        std::fs::write(folder.join("tools.ts"), "").unwrap();
        assert_eq!(hiding_entry(folder), Some(manifest.clone()));
        std::fs::remove_file(&manifest).unwrap();
        std::fs::write(folder.join("index.ts"), "").unwrap();
        assert_eq!(hiding_entry(folder), Some(folder.join("index.ts")));
    }

    #[test]
    fn the_extension_runs_kaeru_s_hook_for_pi() {
        assert!(EXTENSION.contains(r#"spawn("kaeru", ["hook", "pi"]"#));
        assert!(EXTENSION.contains(r#""kaeru hook pi""#));
    }
}
