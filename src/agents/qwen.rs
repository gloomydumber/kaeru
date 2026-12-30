//! Qwen Code: how kaeru finds its process and resumes its sessions. Its
//! `SessionStart` hook sends the same fields as Claude Code's.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Returns the command that brings a session back: `qwen --resume <id>`
/// when the session's file has something in it, or `qwen`, which starts a
/// new session. Qwen Code stops with an error when it can't resume a
/// session.
pub fn resume_command(session_id: &str, conversation_exists: bool) -> Vec<String> {
    if conversation_exists && super::is_uuid(session_id) {
        vec!["qwen".into(), "--resume".into(), session_id.into()]
    } else {
        vec!["qwen".into()]
    }
}

/// Returns whether a process is Qwen Code's. Qwen Code is a Node.js
/// program, so its process is `node`, running the `cli-entry.js` or the
/// `cli.js` of Qwen Code. On macOS and Linux, node runs it as the `qwen`
/// command that npm links to it, so only that path shows.
pub fn is_qwen_process(name: &str, arguments: &[String]) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "qwen" | "qwen.exe" => true,
        "node" | "node.exe" => super::node_script(arguments).is_some_and(is_qwen_script),
        _ => false,
    }
}

/// Returns whether a script that node runs is Qwen Code's: the `qwen`
/// command, or a script in the folder of the `@qwen-code/qwen-code` package
/// or of Qwen Code's own installer, which is named `qwen-code` too.
fn is_qwen_script(script: &str) -> bool {
    let file = super::file_name(script);
    file.eq_ignore_ascii_case("qwen")
        || (matches!(file, "cli.js" | "cli-entry.js")
            && script.to_ascii_lowercase().contains("qwen-code"))
}

/// Returns whether Qwen Code's arguments start an interactive session,
/// rather than a run that answers one prompt, such as `qwen -p`, a run for
/// a program that talks to it in JSON, or the protocol server that an
/// editor or `qwen serve` starts.
pub fn is_interactive(arguments: &[String]) -> bool {
    !arguments.iter().any(|argument| {
        let option = argument.split('=').next().unwrap_or(argument);
        matches!(
            option,
            "-p" | "--prompt"
                | "--acp"
                | "--experimental-acp"
                | "-o"
                | "--output-format"
                | "--input-format"
                | "--input-file"
                | "--json-fd"
                | "--json-file"
        )
    })
}

/// Returns Qwen Code's folder: the one that `QWEN_HOME` names, or else
/// `.qwen` in the home folder.
pub fn home_dir() -> Option<PathBuf> {
    folder_from(std::env::var_os("QWEN_HOME"), dirs::home_dir())
        .or_else(|| dirs::home_dir().map(|home| home.join(".qwen")))
}

/// Returns the folder that keeps Qwen Code's sessions: the one that
/// `QWEN_RUNTIME_DIR` names, or else Qwen Code's own folder. A setting of
/// Qwen Code's can name another one, and then only the hook's input tells
/// where a session is.
pub fn runtime_dir() -> Option<PathBuf> {
    folder_from(std::env::var_os("QWEN_RUNTIME_DIR"), dirs::home_dir()).or_else(home_dir)
}

/// Returns the folder that an environment variable names, reading a `~` at
/// its start as the home folder, as Qwen Code does. `None` when the variable
/// isn't set or is empty.
fn folder_from(variable: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    let variable = variable.filter(|value| !value.is_empty())?;
    match variable.to_str().and_then(|value| value.strip_prefix('~')) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            Some(home?.join(rest.trim_start_matches(['/', '\\'])))
        }
        _ => Some(PathBuf::from(variable)),
    }
}

/// Returns the file of a session's conversation, when Qwen Code can resume
/// the session from it. Qwen Code keeps each session in
/// `projects/<project>/chats/<id>.jsonl` in the folder of its sessions.
pub fn find_transcript(runtime_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if !super::is_uuid(session_id) {
        return None;
    }
    let file_name = format!("{session_id}.jsonl");
    std::fs::read_dir(runtime_dir.join("projects"))
        .ok()?
        .flatten()
        .map(|project| project.path().join("chats").join(&file_name))
        .find(|path| is_resumable(path))
}

/// Returns whether a session's file has something in it. Qwen Code makes
/// the file at the session's first message, just before it writes the
/// message, and doesn't resume a session from an empty file.
pub fn is_resumable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn arguments(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn resumes_only_conversations_that_exist() {
        assert_eq!(resume_command(ID, true), ["qwen", "--resume", ID]);
        assert_eq!(resume_command(ID, false), ["qwen"]);
        assert_eq!(resume_command("not-an-id", true), ["qwen"]);
    }

    #[test]
    fn recognizes_the_qwen_process_as_npm_and_its_installer_start_it() {
        for line in [
            // Windows: npm's launcher runs cli-entry.js, which starts cli.js,
            // which starts a copy of itself to run the session.
            r"node.exe C:\Users\demo\AppData\Roaming\npm\node_modules\@qwen-code\qwen-code\cli-entry.js",
            r"node.exe --expose-gc C:\Users\demo\AppData\Roaming\npm\node_modules\@qwen-code\qwen-code\cli.js",
            // macOS and Linux, through the link that npm makes.
            "node /usr/local/bin/qwen",
            // Qwen Code's own installer, with a node of its own.
            "/home/demo/.local/lib/qwen-code/node/bin/node /home/demo/.local/lib/qwen-code/lib/cli-entry.js",
        ] {
            let arguments = arguments(line);
            let name = super::super::file_name(&arguments[0]);
            assert!(is_qwen_process(name, &arguments), "{line}");
        }
        assert!(!is_qwen_process(
            "node",
            &arguments("node /home/demo/code/cli.js")
        ));
        assert!(!is_qwen_process("node", &arguments("node build.js qwen")));
        assert!(!is_qwen_process(
            "bash",
            &arguments("bash /usr/local/bin/qwen")
        ));
    }

    #[test]
    fn prompt_runs_json_runs_and_the_protocol_server_are_not_interactive() {
        assert!(is_interactive(&arguments("node /usr/local/bin/qwen")));
        assert!(is_interactive(&arguments("qwen --resume")));
        let prompt = ["qwen".into(), "-i".into(), "explain -p".into()];
        assert!(is_interactive(&prompt));
        for line in [
            "qwen -p hello",
            "qwen --prompt=hello",
            "qwen --acp",
            "qwen --input-format stream-json --output-format stream-json",
            "qwen -o json",
            "qwen --output-format=json",
        ] {
            assert!(!is_interactive(&arguments(line)), "{line}");
        }
    }

    #[test]
    fn a_folder_variable_may_start_with_the_home_folder() {
        let home = Some(PathBuf::from("/home/demo"));
        let folder = |value: &str| folder_from(Some(value.into()), home.clone());
        assert_eq!(folder("~/qwen"), Some(PathBuf::from("/home/demo/qwen")));
        assert_eq!(folder("~"), Some(PathBuf::from("/home/demo")));
        assert_eq!(folder("/srv/qwen"), Some(PathBuf::from("/srv/qwen")));
        assert_eq!(folder("~demo/qwen"), Some(PathBuf::from("~demo/qwen")));
        assert_eq!(folder(""), None);
        assert_eq!(folder_from(None, home.clone()), None);
    }

    #[test]
    fn a_conversation_is_found_once_it_has_something_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let chats = dir
            .path()
            .join("projects")
            .join("-home-demo-code-api-server")
            .join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let file = chats.join(format!("{ID}.jsonl"));
        assert_eq!(find_transcript(dir.path(), ID), None);
        std::fs::write(&file, "").unwrap();
        assert_eq!(find_transcript(dir.path(), ID), None);
        std::fs::write(&file, "{}\n").unwrap();
        assert_eq!(find_transcript(dir.path(), ID), Some(file));
        assert_eq!(find_transcript(dir.path(), "not-an-id"), None);
    }
}
