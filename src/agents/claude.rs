//! Claude Code: what its `SessionStart` hook sends, how to recognize its
//! process, and how to resume a session.

use anyhow::{Result, bail};
use serde::Deserialize;

/// The JSON that Claude Code writes to a `SessionStart` hook's standard
/// input.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HookInput {
    /// The session's id, a UUID.
    pub session_id: String,
    /// The folder the session runs in.
    pub cwd: String,
    /// Where Claude Code keeps the conversation.
    #[serde(default)]
    pub transcript_path: Option<String>,
    /// Why the session started: `startup`, `resume`, `clear` or `compact`.
    #[serde(default)]
    pub source: Option<String>,
}

impl HookInput {
    /// Parses the hook's input.
    ///
    /// # Errors
    ///
    /// Fails when the input isn't JSON of this shape, or when its session id
    /// isn't a UUID.
    pub fn parse(json: &str) -> Result<Self> {
        let input: Self = serde_json::from_str(json)?;
        if !is_session_id(&input.session_id) {
            bail!("not a Claude Code session id: {:?}", input.session_id);
        }
        Ok(input)
    }
}

/// Returns whether `s` is a session id: a UUID, which is groups of 8, 4, 4,
/// 4 and 12 hex digits.
pub fn is_session_id(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, len)| group.len() == len && group.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Returns the command that brings a session back: `claude --resume <id>`,
/// or plain `claude` when the conversation can't be resumed because it never
/// got a message or its file is gone.
pub fn resume_command(session_id: &str, conversation_exists: bool) -> Vec<String> {
    if conversation_exists && is_session_id(session_id) {
        vec!["claude".into(), "--resume".into(), session_id.into()]
    } else {
        vec!["claude".into()]
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn parses_session_start_input() {
        let json = format!(
            r#"{{"session_id":"{ID}","transcript_path":"/home/demo/.claude/projects/x/{ID}.jsonl",
                "cwd":"/home/demo/code/mobile-app","hook_event_name":"SessionStart","source":"startup"}}"#
        );
        let input = HookInput::parse(&json).unwrap();
        assert_eq!(input.session_id, ID);
        assert_eq!(input.cwd, "/home/demo/code/mobile-app");
        assert_eq!(input.source.as_deref(), Some("startup"));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(HookInput::parse("not json").is_err());
        assert!(HookInput::parse(r#"{"session_id":"x; rm -rf /","cwd":"/"}"#).is_err());
    }

    #[test]
    fn session_ids_are_uuids() {
        assert!(is_session_id(ID));
        assert!(!is_session_id("00000000-0000-4000-8000-00000000000"));
        assert!(!is_session_id("0000000g-0000-4000-8000-000000000001"));
        assert!(!is_session_id(""));
    }

    #[test]
    fn resumes_only_conversations_that_exist() {
        assert_eq!(resume_command(ID, true), ["claude", "--resume", ID]);
        assert_eq!(resume_command(ID, false), ["claude"]);
        assert_eq!(resume_command("bad", true), ["claude"]);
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
}
