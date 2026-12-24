//! Claude Code: how to recognize its process, which runs are interactive,
//! where it keeps its files, and how to resume a session. Its `SessionStart`
//! hook sends the fields that `agents::HookInput` reads.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The effort levels that Claude Code's `--effort` option takes.
const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The model that a message names when Claude Code wrote it by itself, such
/// as "No response requested." or a notice that a usage limit was reached.
/// Such a message records no effort level.
const SYNTHETIC_MODEL: &str = "<synthetic>";

/// Returns the command that brings a session back: `claude --resume <id>`,
/// with `--effort` and the level when `effort` is one that the option takes,
/// or plain `claude` when the conversation can't be resumed because it never
/// got a message or its file is gone.
pub fn resume_command(
    session_id: &str,
    conversation_exists: bool,
    effort: Option<&str>,
) -> Vec<String> {
    if !conversation_exists || !super::is_uuid(session_id) {
        return vec!["claude".into()];
    }
    let mut command = vec!["claude".into(), "--resume".into(), session_id.into()];
    if let Some(effort) = effort.filter(|effort| EFFORT_LEVELS.contains(effort)) {
        command.extend(["--effort".into(), effort.into()]);
    }
    command
}

/// A record of a conversation file, with the fields that say at which effort
/// level Claude Code answered. They aren't a documented interface.
#[derive(Deserialize)]
struct Record {
    /// What the record is, such as `user` or `assistant`, an answer.
    #[serde(rename = "type")]
    kind: Option<String>,
    /// Whether a subagent wrote the record, which can run at its own level.
    #[serde(default, rename = "isSidechain")]
    is_sidechain: bool,
    /// The session's effort level for the answer, such as `max`.
    effort: Option<serde_json::Value>,
    /// The message itself, with the model that wrote it.
    message: Option<Message>,
}

/// The message of a conversation record, with the one field that kaeru reads.
#[derive(Deserialize)]
struct Message {
    /// The model that wrote the message, or [`SYNTHETIC_MODEL`].
    model: Option<String>,
}

impl Record {
    /// Returns whether the record is an answer of the session itself: not
    /// one of a subagent, and not a message that Claude Code wrote by itself.
    fn is_answer(&self) -> bool {
        let model = self.message.as_ref().and_then(|m| m.model.as_deref());
        self.kind.as_deref() == Some("assistant")
            && !self.is_sidechain
            && model != Some(SYNTHETIC_MODEL)
    }
}

/// Returns the effort level of the session's last answer in its
/// conversation file, such as `max`, or `None` when that answer records no
/// level that `--effort` takes. Claude Code records the level with each
/// answer, but `claude --resume` starts at the default level.
pub fn last_effort(file: &Path) -> Option<String> {
    super::find_from_end(file, |line| {
        if !line.contains("\"assistant\"") {
            return None;
        }
        let record: Record = serde_json::from_str(line).ok()?;
        record.is_answer().then(|| {
            record
                .effort
                .as_ref()
                .and_then(serde_json::Value::as_str)
                .map(String::from)
        })
    })
    .flatten()
    .filter(|effort| EFFORT_LEVELS.contains(&effort.as_str()))
}

/// Returns whether a process is the Claude Code CLI. The native build runs
/// as `claude` or `claude.exe`, and the npm build as `node` running
/// `.../claude-code/cli.js`.
pub fn is_claude_process(name: &str, command_line: &str) -> bool {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "claude" | "claude.exe" => true,
        "node" | "node.exe" => command_line.contains("claude-code"),
        _ => false,
    }
}

/// Returns whether a command line starts an interactive session. Runs such
/// as `claude -p` and SDK runs are not tabs, so kaeru ignores them.
pub fn is_interactive(command_line: &str) -> bool {
    !command_line.split_whitespace().any(|arg| {
        matches!(arg, "-p" | "--print")
            || arg.starts_with("--output-format")
            || arg.starts_with("--input-format")
    })
}

/// Returns Claude Code's config folder: `CLAUDE_CONFIG_DIR` when that is set,
/// or else `~/.claude`.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude")))
}

/// Returns the file of the conversation `session_id`, for a note that didn't
/// record it. Claude Code keeps conversations as `projects/<folder>/<id>.jsonl`
/// in its config folder.
pub fn find_transcript(config_dir: &Path, session_id: &str) -> Option<PathBuf> {
    if !super::is_uuid(session_id) {
        return None;
    }
    fs::read_dir(config_dir.join("projects"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path().join(format!("{session_id}.jsonl"))))
        .find(|path| path.is_file())
}

/// A session in Claude Code's own list of running sessions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Running {
    /// The process that runs the session.
    pub pid: u32,
    /// The session's id.
    #[serde(rename = "sessionId")]
    pub session_id: String,
    /// The folder the session started in.
    #[serde(default)]
    pub cwd: Option<String>,
    /// When Claude Code started the session, in milliseconds since the Unix
    /// epoch, which is shortly after its process started.
    #[serde(default, rename = "startedAt")]
    pub started_ms: Option<u64>,
    /// What kind of session it is, such as `interactive`, if the file says.
    #[serde(default)]
    pub kind: Option<String>,
}

impl Running {
    /// Returns whether the session runs in a tab, rather than in the
    /// background or for a program. A file without a kind counts as one.
    pub fn is_interactive(&self) -> bool {
        self.kind
            .as_deref()
            .is_none_or(|kind| kind == "interactive")
    }
}

/// Returns Claude Code's own list of running sessions: the files in the
/// `sessions` folder of its config folder. The list is not a documented
/// interface, so files that don't read are left out, and kaeru uses it only
/// where it has nothing better: when the hook's process tree doesn't lead to
/// Claude Code, and for sessions that started before kaeru was set up.
pub fn running_sessions(config_dir: &Path) -> Vec<Running> {
    let Ok(entries) = fs::read_dir(config_dir.join("sessions")) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .filter_map(|path| serde_json::from_str::<Running>(&fs::read_to_string(path).ok()?).ok())
        .collect()
}

/// Returns the process id of the session `session_id` from Claude Code's own
/// list of running sessions, as [`running_sessions`] reads it.
pub fn registered_pid(config_dir: &Path, session_id: &str) -> Option<u32> {
    running_sessions(config_dir)
        .into_iter()
        .find(|running| running.session_id == session_id)
        .map(|running| running.pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn resumes_only_conversations_that_exist() {
        assert_eq!(resume_command(ID, true, None), ["claude", "--resume", ID]);
        assert_eq!(resume_command(ID, false, None), ["claude"]);
        assert_eq!(resume_command("bad", true, None), ["claude"]);
        assert_eq!(resume_command(ID, false, Some("max")), ["claude"]);
    }

    #[test]
    fn a_session_resumes_at_an_effort_level_that_the_option_takes() {
        assert_eq!(
            resume_command(ID, true, Some("max")),
            ["claude", "--resume", ID, "--effort", "max"]
        );
        assert_eq!(
            resume_command(ID, true, Some("$(reboot)")),
            ["claude", "--resume", ID]
        );
    }

    #[test]
    fn the_effort_is_the_one_of_the_last_answer_of_the_session_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(format!("{ID}.jsonl"));
        let effort_of = |lines: &[&str]| {
            fs::write(&file, lines.join("\n") + "\n").unwrap();
            last_effort(&file)
        };
        let answer = |effort: &str| {
            format!(r#"{{"type":"assistant","isSidechain":false,"effort":"{effort}"}}"#)
        };
        let (medium, max) = (answer("medium"), answer("max"));
        // A question that names an answer, a subagent's answer, and a line
        // that isn't JSON come after the answer, and don't count.
        let user = r#"{"type":"user","message":{"content":"assistant"},"effort":"low"}"#;
        let subagent = r#"{"type":"assistant","isSidechain":true,"effort":"low"}"#;
        assert_eq!(
            effort_of(&[&medium, &max, user, subagent, "not json"]).as_deref(),
            Some("max")
        );
        // Neither do messages that Claude Code writes by itself, which record
        // no level, such as "No response requested." or a notice that a
        // usage limit was reached.
        let synthetic = r#"{"type":"assistant","message":{"model":"<synthetic>"}}"#;
        assert_eq!(
            effort_of(&[&max, synthetic, synthetic]).as_deref(),
            Some("max")
        );
        // The last answer decides, even without a level, as from an older
        // Claude Code, or with one that `--effort` doesn't take.
        let older = r#"{"type":"assistant","isSidechain":false}"#;
        assert_eq!(effort_of(&[&max, older]), None);
        assert_eq!(effort_of(&[&max, &answer("auto")]), None);
        assert_eq!(effort_of(&[user]), None);
        assert_eq!(last_effort(&dir.path().join("missing.jsonl")), None);
    }

    #[test]
    fn recognizes_the_claude_process() {
        assert!(is_claude_process("claude.exe", ""));
        assert!(is_claude_process("claude", ""));
        assert!(is_claude_process(
            "node",
            "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"
        ));
        assert!(!is_claude_process("node", "node server.js"));
        assert!(!is_claude_process("bash", ""));
    }

    #[test]
    fn print_mode_is_not_interactive() {
        assert!(is_interactive(r#""C:\tools\claude.exe""#));
        assert!(is_interactive("claude --model sonnet"));
        assert!(!is_interactive("claude -p hello"));
        assert!(!is_interactive("claude --print hello"));
        assert!(!is_interactive("claude --output-format=json"));
    }

    #[test]
    fn a_registered_session_gives_its_process_id() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        fs::create_dir(&sessions).unwrap();
        let other = "00000000-0000-4000-8000-000000000009";
        fs::write(
            sessions.join("111.json"),
            format!(r#"{{"pid":111,"sessionId":"{other}","kind":"interactive"}}"#),
        )
        .unwrap();
        fs::write(
            sessions.join("222.json"),
            format!(r#"{{"pid":222,"sessionId":"{ID}","kind":"interactive"}}"#),
        )
        .unwrap();
        fs::write(sessions.join("333.json"), "not json").unwrap();
        assert_eq!(registered_pid(dir.path(), ID), Some(222));
        assert_eq!(
            registered_pid(dir.path(), "00000000-0000-4000-8000-00000000000f"),
            None
        );
        assert_eq!(registered_pid(&dir.path().join("missing"), ID), None);
        let running = running_sessions(dir.path());
        assert_eq!(running.len(), 2);
        assert!(running.iter().all(Running::is_interactive));
    }

    #[test]
    fn a_background_session_is_not_interactive() {
        let running: Running = serde_json::from_str(&format!(
            r#"{{"pid":1,"sessionId":"{ID}","kind":"bg","startedAt":5,"cwd":"/home/demo"}}"#
        ))
        .unwrap();
        assert!(!running.is_interactive());
        assert_eq!(running.started_ms, Some(5));
        assert_eq!(running.cwd.as_deref(), Some("/home/demo"));
    }

    #[test]
    fn a_conversation_is_found_in_its_project_folder() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir
            .path()
            .join("projects")
            .join("C--Users-demo-code-mobile-app");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(format!("{ID}.jsonl")), "{}").unwrap();
        assert_eq!(
            find_transcript(dir.path(), ID),
            Some(project.join(format!("{ID}.jsonl")))
        );
        assert_eq!(
            find_transcript(dir.path(), "00000000-0000-4000-8000-00000000000f"),
            None
        );
        assert_eq!(find_transcript(dir.path(), "../../etc"), None);
    }
}
