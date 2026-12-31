//! Oh My Pi: how kaeru finds its process and resumes its sessions. Oh My Pi
//! is a fork of pi, so like pi, it runs no hook commands but loads the
//! TypeScript files in its `extensions` folder, and `kaeru install` adds one
//! of kaeru's there, [`EXTENSION`]. It runs `kaeru hook oh-my-pi` with the
//! fields of Claude Code's hook whenever the session in Oh My Pi's terminal
//! interface starts or changes. Oh My Pi keeps its sessions as pi does.

use std::path::PathBuf;

/// The extension that `kaeru install` writes as `kaeru.ts` in Oh My Pi's
/// `extensions` folder.
pub const EXTENSION: &str = include_str!("oh-my-pi-extension.ts");

/// Returns the command that brings a session back: `omp --resume <id>` when
/// the session's file has a message, or `omp`, which starts a new session.
/// Oh My Pi finds the session from any folder and goes to the session's own.
pub fn resume_command(session_id: &str, conversation_exists: bool) -> Vec<String> {
    if conversation_exists && super::is_uuid(session_id) {
        vec!["omp".into(), "--resume".into(), session_id.into()]
    } else {
        vec!["omp".into()]
    }
}

/// Returns whether a process is Oh My Pi's: its program, `omp`, or Bun
/// running Oh My Pi's script, from the `@oh-my-pi/pi-coding-agent` package,
/// which Bun's installer links as `omp`. On Windows, `omp` runs the session
/// in a copy of itself, so that it can restart the session, and the copy
/// runs kaeru's extension.
pub fn is_omp_process(name: &str, arguments: &[String]) -> bool {
    match name.to_ascii_lowercase().as_str() {
        "omp" | "omp.exe" => true,
        "bun" | "bun.exe" => super::node_script(arguments).is_some_and(is_omp_script),
        _ => false,
    }
}

/// Returns whether a script that Bun runs is Oh My Pi's.
fn is_omp_script(script: &str) -> bool {
    super::file_name(script).eq_ignore_ascii_case("omp")
        || script
            .replace('\\', "/")
            .contains("/@oh-my-pi/pi-coding-agent/")
}

/// Returns whether Oh My Pi's arguments start an interactive session,
/// rather than a run that answers one prompt, such as `omp -p`, a run for a
/// program that talks to it in JSON, an export, or the protocol server that
/// an editor starts, `omp acp`.
pub fn is_interactive(arguments: &[String]) -> bool {
    !arguments.iter().any(|argument| {
        let option = argument.split('=').next().unwrap_or(argument);
        matches!(option, "-p" | "--print" | "--mode" | "--export" | "acp")
    })
}

/// Returns Oh My Pi's folder, `.omp/agent` in the home folder. Oh My Pi
/// also takes the folder that `PI_CODING_AGENT_DIR` names, as pi does, but
/// kaeru keeps that variable for pi, so that its extensions for the two
/// agents never share one file.
pub fn agent_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".omp").join("agent"))
}

/// Returns the folders that may keep Oh My Pi's sessions: `sessions` in its
/// folder, and on macOS and Linux, `omp/sessions` in the folder that
/// `XDG_DATA_HOME` names, which Oh My Pi uses once `omp` exists there.
pub fn sessions_dirs() -> Vec<PathBuf> {
    let xdg = std::env::var_os("XDG_DATA_HOME")
        .filter(|data| !cfg!(windows) && !data.is_empty())
        .map(|data| PathBuf::from(data).join("omp").join("sessions"));
    xdg.into_iter()
        .chain(agent_dir().map(|dir| dir.join("sessions")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn arguments(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn resumes_only_sessions_that_exist() {
        assert_eq!(resume_command(ID, true), ["omp", "--resume", ID]);
        assert_eq!(resume_command(ID, false), ["omp"]);
        assert_eq!(resume_command("not-an-id", true), ["omp"]);
    }

    #[test]
    fn recognizes_the_omp_process_as_a_program_or_in_bun() {
        for (name, line) in [
            ("omp", "omp"),
            // Windows: the copy of omp.exe that runs the session.
            (
                "omp.exe",
                r"C:\Users\demo\AppData\Local\omp\omp.exe __omp_supervised C:\Users\demo\AppData\Local\omp\omp.exe",
            ),
            ("bun", "bun /home/demo/.bun/bin/omp --continue"),
            (
                "bun.exe",
                r"C:\Users\demo\.bun\bin\bun.exe C:\Users\demo\.bun\install\global\node_modules\@oh-my-pi\pi-coding-agent\src\cli.ts",
            ),
        ] {
            assert!(is_omp_process(name, &arguments(line)), "{line}");
        }
        for (name, line) in [
            ("bun", "bun /home/demo/code/server.ts"),
            (
                "node",
                "node /usr/local/lib/node_modules/@earendil-works/pi-coding-agent/dist/cli.js",
            ),
        ] {
            assert!(!is_omp_process(name, &arguments(line)), "{line}");
        }
    }

    #[test]
    fn prompt_runs_json_runs_and_the_protocol_server_are_not_interactive() {
        assert!(is_interactive(&arguments("omp")));
        assert!(is_interactive(&arguments(
            r"omp.exe --resume 00000000 __omp_supervised C:\Users\demo\AppData\Local\omp\omp.exe"
        )));
        for line in [
            "omp -p hello",
            "omp --print hello",
            "omp --mode rpc",
            "omp --mode=json",
            "omp --export session.html",
            "omp acp",
        ] {
            assert!(!is_interactive(&arguments(line)), "{line}");
        }
    }

    #[test]
    fn the_extension_runs_kaeru_s_hook_for_oh_my_pi() {
        assert!(EXTENSION.contains(r#"spawn("kaeru", ["hook", "oh-my-pi"]"#));
        assert!(EXTENSION.contains(r#""kaeru hook oh-my-pi""#));
    }
}
