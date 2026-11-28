//! Codex: how to recognize its process, which runs are interactive, where it
//! keeps its files, and how to resume a session. Its `SessionStart` hook
//! sends the same fields as Claude Code's, which `agents::HookInput` reads.

use std::path::PathBuf;

/// The subcommands that run Codex without its interactive screen, so that
/// their sessions are not tabs (verify).
const ONE_OFF_COMMANDS: [&str; 5] = ["exec", "e", "review", "app-server", "mcp-server"];

/// Returns the command that brings a session back: `codex resume <id>`, or
/// plain `codex` when the conversation can't be resumed because it never got
/// a message or its file is gone.
pub fn resume_command(session_id: &str, conversation_exists: bool) -> Vec<String> {
    if conversation_exists && super::is_uuid(session_id) {
        vec!["codex".into(), "resume".into(), session_id.into()]
    } else {
        vec!["codex".into()]
    }
}

/// Returns whether a process is the Codex CLI: its native executable, named
/// `codex` or, as in its release downloads, `codex-<target>`, or Node running
/// the launcher of the npm package `@openai/codex`. On Windows the launcher
/// starts the native executable as a child, which is nearer to the hook.
pub fn is_codex_process(name: &str, command_line: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    match stem {
        "codex" => true,
        "node" => command_line.contains("@openai/codex") || command_line.contains(r"@openai\codex"),
        _ => stem.starts_with("codex-"),
    }
}

/// Returns whether a command line starts Codex's interactive screen. One-off
/// runs, such as `codex exec`, are not tabs, so kaeru ignores them.
pub fn is_interactive(command_line: &str) -> bool {
    !command_line
        .split_whitespace()
        .skip(1)
        .any(|argument| ONE_OFF_COMMANDS.contains(&argument))
}

/// Returns Codex's home folder: `CODEX_HOME` when that is set, or else
/// `~/.codex`.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".codex")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn resumes_only_conversations_that_exist() {
        assert_eq!(resume_command(ID, true), ["codex", "resume", ID]);
        assert_eq!(resume_command(ID, false), ["codex"]);
        assert_eq!(resume_command("bad", true), ["codex"]);
    }

    #[test]
    fn recognizes_the_codex_process() {
        assert!(is_codex_process("codex.exe", ""));
        assert!(is_codex_process("codex", ""));
        assert!(is_codex_process("codex-x86_64-pc-windows-msvc.exe", ""));
        assert!(is_codex_process(
            "node.exe",
            r"node C:\npm\node_modules\@openai\codex\bin\codex.js"
        ));
        assert!(!is_codex_process("node.exe", "node server.js"));
        assert!(!is_codex_process("codexx.exe", ""));
    }

    #[test]
    fn one_off_runs_are_not_interactive() {
        assert!(is_interactive("codex"));
        assert!(is_interactive(
            "codex resume 00000000-0000-4000-8000-000000000001"
        ));
        assert!(is_interactive(r"C:\tools\codex.exe --model x"));
        assert!(!is_interactive("codex exec fix the tests"));
        assert!(!is_interactive("codex app-server"));
    }
}
