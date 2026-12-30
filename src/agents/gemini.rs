//! Gemini CLI: how kaeru finds its process and resumes its sessions. Its
//! `SessionStart` hook sends the same fields as Claude Code's.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

/// Returns the command that brings a session back: `gemini --resume <id>`
/// when the session can be resumed, or `gemini`, which starts a new one.
/// Gemini CLI stops with an error when it can't resume a session, so kaeru
/// asks for it only when [`find_transcript`] or [`is_resumable`] found it.
pub fn resume_command(session_id: &str, resumable: bool) -> Vec<String> {
    if resumable && super::is_uuid(session_id) {
        vec!["gemini".into(), "--resume".into(), session_id.into()]
    } else {
        vec!["gemini".into()]
    }
}

/// Returns whether a process is Gemini CLI's. Gemini CLI is a Node.js
/// program, so its process is `node`, running the `gemini.js` of the
/// `@google/gemini-cli` package. On macOS and Linux, node runs it as the
/// `gemini` command that npm links to it, so only that path shows.
pub fn is_gemini_process(name: &str, arguments: &[String]) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "gemini" | "gemini.exe" => true,
        "node" | "node.exe" => super::node_script(arguments).is_some_and(is_gemini_script),
        _ => false,
    }
}

/// Returns whether a script that node runs is Gemini CLI's.
fn is_gemini_script(script: &str) -> bool {
    let file = super::file_name(script);
    file.eq_ignore_ascii_case("gemini")
        || file.eq_ignore_ascii_case("gemini.js")
        || script.contains("@google/gemini-cli")
        || script.contains(r"@google\gemini-cli")
}

/// Returns whether Gemini CLI's arguments start an interactive session,
/// rather than a run that answers one prompt, such as `gemini -p`, or the
/// protocol server that an editor starts.
pub fn is_interactive(arguments: &[String]) -> bool {
    !arguments.iter().any(|argument| {
        matches!(
            argument.as_str(),
            "-p" | "--prompt" | "--acp" | "--experimental-acp"
        ) || argument.starts_with("--prompt=")
    })
}

/// Returns Gemini CLI's folder: `.gemini` in the folder that
/// `GEMINI_CLI_HOME` names, or else in the home folder.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("GEMINI_CLI_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .map(|home| home.join(".gemini"))
}

/// Returns the file of a session's conversation, when Gemini CLI can resume
/// the session from it. Gemini CLI keeps each session in a file of its
/// project's `chats` folder in `tmp`, named after when the session started
/// and the first 8 characters of its id.
pub fn find_transcript(home: &Path, session_id: &str) -> Option<PathBuf> {
    if !super::is_uuid(session_id) {
        return None;
    }
    let ending = format!("-{}.jsonl", &session_id[..8]);
    std::fs::read_dir(home.join("tmp"))
        .ok()?
        .flatten()
        .filter_map(|project| std::fs::read_dir(project.path().join("chats")).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("session-") && name.ends_with(&ending))
        })
        .find(|path| is_resumable(path, session_id))
}

/// Returns whether a file holds a session that Gemini CLI can resume: its
/// first line names the session, and the model answered in it. Gemini CLI
/// writes the file as soon as a session starts, but resumes only a session
/// with messages, so a file with no answer yet starts a new session.
pub fn is_resumable(path: &Path, session_id: &str) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut lines = BufReader::new(file).lines().map_while(Result::ok);
    let names_session = lines
        .next()
        .and_then(|first| serde_json::from_str::<serde_json::Value>(&first).ok())
        .is_some_and(|first| first["sessionId"].as_str() == Some(session_id));
    names_session && lines.any(|line| line.contains(r#""type":"gemini""#))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn arguments(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn resumes_only_sessions_that_can_be_resumed() {
        assert_eq!(resume_command(ID, true), ["gemini", "--resume", ID]);
        assert_eq!(resume_command(ID, false), ["gemini"]);
        assert_eq!(resume_command("not-an-id", true), ["gemini"]);
    }

    #[test]
    fn recognizes_the_gemini_process_as_npm_starts_it() {
        for line in [
            // Windows, from npm's launchers for cmd.exe and for PowerShell.
            r"node.exe C:\Users\demo\AppData\Roaming\npm\node_modules\@google\gemini-cli\bundle\gemini.js",
            "node.exe C:\\Users\\demo\\AppData\\Roaming\\npm/node_modules/@google/gemini-cli/bundle/gemini.js",
            // macOS and Linux, through the link that npm makes.
            "node /usr/local/bin/gemini",
            // The copy that Gemini CLI starts of itself, with more memory.
            "/usr/local/bin/node --max-old-space-size=8192 /usr/local/bin/gemini --resume",
        ] {
            let arguments = arguments(line);
            let name = super::super::file_name(&arguments[0]);
            assert!(is_gemini_process(name, &arguments), "{line}");
        }
        assert!(is_gemini_process("gemini", &arguments("gemini")));
        assert!(!is_gemini_process(
            "node",
            &arguments("node /usr/local/bin/other")
        ));
        // An argument of another program isn't its script.
        assert!(!is_gemini_process(
            "node",
            &arguments("node build.js gemini")
        ));
        assert!(!is_gemini_process(
            "bash",
            &arguments("bash /usr/local/bin/gemini")
        ));
    }

    #[test]
    fn prompt_runs_and_the_protocol_server_are_not_interactive() {
        assert!(is_interactive(&arguments("node /usr/local/bin/gemini")));
        assert!(is_interactive(&arguments("gemini --resume")));
        // A prompt that mentions an option stays one argument.
        let prompt = ["gemini".into(), "-i".into(), "explain -p".into()];
        assert!(is_interactive(&prompt));
        for line in [
            "gemini -p hello",
            "gemini --prompt hello",
            "gemini --prompt=hello",
            "gemini --acp",
            "gemini --experimental-acp",
        ] {
            assert!(!is_interactive(&arguments(line)), "{line}");
        }
    }

    #[test]
    fn a_session_is_found_once_the_model_answered_in_it() {
        let home = tempfile::tempdir().unwrap();
        let chats = home.path().join("tmp").join("mobile-app").join("chats");
        std::fs::create_dir_all(&chats).unwrap();
        let file = chats.join("session-1970-01-01T00-00-00000000.jsonl");
        let first = format!(r#"{{"sessionId":"{ID}","projectHash":"x","kind":"main"}}"#);
        std::fs::write(&file, format!("{first}\n")).unwrap();
        // A session with no answer yet can't be resumed.
        assert_eq!(find_transcript(home.path(), ID), None);
        let messages = r#"{"id":"1","type":"user","content":[{"text":"hello"}]}
{"id":"2","type":"gemini","content":"Hello."}
"#;
        std::fs::write(&file, format!("{first}\n{messages}")).unwrap();
        assert_eq!(find_transcript(home.path(), ID), Some(file.clone()));
        // Another session whose id starts the same way isn't this one.
        let other = "00000000-0000-4000-8000-000000000002";
        assert_eq!(find_transcript(home.path(), other), None);
        assert!(!is_resumable(&file, other));
        assert_eq!(find_transcript(home.path(), "not-an-id"), None);
    }
}
