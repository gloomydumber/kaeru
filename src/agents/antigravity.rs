//! Antigravity CLI (`agy`): how kaeru finds its process and resumes its
//! conversations. It is a native program, the terminal agent of Google
//! Antigravity, and it keeps its files in `.gemini` in the home folder, as
//! Gemini CLI and Antigravity's app and editor do. Its `SessionStart` hook
//! sends the fields of Claude Code's under camelCase names, such as
//! `conversationId`.

use std::path::{Path, PathBuf};

/// Returns the command that brings a conversation back: `agy --conversation
/// <id>` when Antigravity CLI keeps the conversation, or `agy`, which starts
/// a new one.
pub fn resume_command(conversation: &str, conversation_exists: bool) -> Vec<String> {
    if conversation_exists && super::is_uuid(conversation) {
        vec!["agy".into(), "--conversation".into(), conversation.into()]
    } else {
        vec!["agy".into()]
    }
}

/// Returns whether a process is Antigravity CLI's: its program, or the
/// command that started it, is `agy`.
pub fn is_agy_process(name: &str, arguments: &[String]) -> bool {
    let is_agy = |program: &str| matches!(program.to_ascii_lowercase().as_str(), "agy" | "agy.exe");
    is_agy(name)
        || arguments
            .first()
            .is_some_and(|command| is_agy(super::file_name(command)))
}

/// Returns whether Antigravity CLI's arguments start an interactive session
/// in the tab, rather than a run that answers one prompt (`-p`, `--print` or
/// `--prompt`), a run that reads or writes JSON (`--input-format` or
/// `--output-format`), a run that another program drives (`--hub`), a
/// session in the cloud (`--remote-agent`), or a command that serves
/// sessions to other programs (`agy acp`, `agy server` or
/// `agy remote-control`). Its options take one dash or two, and a value
/// after `=` or in the next argument.
pub fn is_interactive(arguments: &[String]) -> bool {
    let options = arguments.get(1..).unwrap_or_default();
    let command = options.iter().find(|argument| !argument.starts_with('-'));
    if command.is_some_and(|command| SERVING_COMMANDS.contains(&command.as_str())) {
        return false;
    }
    !options.iter().any(|argument| {
        argument
            .strip_prefix("--")
            .or_else(|| argument.strip_prefix('-'))
            .and_then(|option| option.split('=').next())
            .is_some_and(|option| NOT_INTERACTIVE.contains(&option))
    })
}

/// The commands of `agy` that serve sessions to other programs, such as an
/// editor, rather than run one in the tab.
const SERVING_COMMANDS: &[&str] = &["acp", "server", "remote-control"];

/// The options of `agy`, without their dashes, that make a run that isn't an
/// interactive session in the tab.
const NOT_INTERACTIVE: &[&str] = &[
    "p",
    "print",
    "prompt",
    "input-format",
    "output-format",
    "hub",
    "remote-agent",
];

/// Returns the folder that Antigravity's programs keep their files in:
/// `.gemini` in the home folder.
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".gemini"))
}

/// Returns Antigravity CLI's own folder in `home`, the folder that
/// [`home_dir`] returns.
pub fn cli_dir(home: &Path) -> PathBuf {
    home.join("antigravity-cli")
}

/// Returns the file of a conversation that Antigravity CLI keeps, in its
/// folder `cli_dir`: the transcript that it writes as the conversation goes
/// on, `brain/<id>/.system_generated/logs/transcript.jsonl`, or else the
/// conversation itself, `conversations/<id>.db`, or `<id>.pb` there.
pub fn find_conversation(cli_dir: &Path, conversation: &str) -> Option<PathBuf> {
    if !super::is_uuid(conversation) {
        return None;
    }
    let stored = cli_dir.join("conversations");
    [
        cli_dir
            .join("brain")
            .join(conversation)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
        stored.join(format!("{conversation}.db")),
        stored.join(format!("{conversation}.pb")),
    ]
    .into_iter()
    .find(|file| file.is_file())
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
        assert_eq!(resume_command(ID, true), ["agy", "--conversation", ID]);
        assert_eq!(resume_command(ID, false), ["agy"]);
        assert_eq!(resume_command("not-an-id", true), ["agy"]);
    }

    #[test]
    fn recognizes_the_agy_process_by_its_name_or_its_command() {
        assert!(is_agy_process("agy", &arguments("agy")));
        assert!(is_agy_process(
            "agy.exe",
            &arguments(r"C:\Users\demo\AppData\Local\agy\bin\agy.exe")
        ));
        // A program that the `agy` command links to, under another name.
        assert!(is_agy_process(
            "agy-cli",
            &arguments("/home/demo/.local/bin/agy -c")
        ));
        assert!(!is_agy_process(
            "node",
            &arguments("node /home/demo/code/agy.js")
        ));
        assert!(!is_agy_process("bash", &arguments("bash -c agy")));
    }

    #[test]
    fn prompt_runs_json_runs_and_the_servers_are_not_interactive() {
        for line in ["agy", "agy -c", &format!("agy --conversation {ID}")] {
            assert!(is_interactive(&arguments(line)), "{line}");
        }
        let prompt = ["agy".into(), "-i".into(), "explain -p".into()];
        assert!(is_interactive(&prompt));
        for line in [
            "agy -p hello",
            "agy --print hello",
            "agy -print hello",
            "agy --prompt=hello",
            "agy --input-format stream-json --output-format stream-json",
            "agy --hub",
            "agy --remote-agent",
            "agy acp",
            "agy server",
            "agy remote-control",
        ] {
            assert!(!is_interactive(&arguments(line)), "{line}");
        }
    }

    #[test]
    fn a_conversation_is_found_by_its_transcript_or_its_database() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_conversation(dir.path(), ID), None);
        let stored = dir.path().join("conversations");
        std::fs::create_dir_all(&stored).unwrap();
        let protobuf = stored.join(format!("{ID}.pb"));
        std::fs::write(&protobuf, "").unwrap();
        assert_eq!(find_conversation(dir.path(), ID), Some(protobuf));
        let database = stored.join(format!("{ID}.db"));
        std::fs::write(&database, "").unwrap();
        assert_eq!(find_conversation(dir.path(), ID), Some(database));
        let logs = dir
            .path()
            .join("brain")
            .join(ID)
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let transcript = logs.join("transcript.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        assert_eq!(find_conversation(dir.path(), ID), Some(transcript));
        assert_eq!(find_conversation(dir.path(), "not-an-id"), None);
    }
}
