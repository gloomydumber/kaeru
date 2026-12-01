//! AppleScript, which the adapters of macOS terminals use to open tabs,
//! because those terminals have no command-line tool for it. A script is
//! constant, and the values it needs, such as a folder, are passed to it as
//! arguments, so that no value is ever quoted inside a script.

use anyhow::Result;

/// Runs `script`, an AppleScript whose `run` handler takes `arguments` as
/// its `argv`, with `osascript`, and waits for it to finish.
///
/// # Errors
///
/// Fails when `osascript` can't start, or the script fails, with what
/// `osascript` printed.
#[cfg(target_os = "macos")]
pub fn run(script: &str, arguments: &[String]) -> Result<()> {
    use anyhow::{Context, bail};

    // `--` ends osascript's options, so that an argument that starts with
    // a dash is passed on as it is.
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .arg("--")
        .args(arguments)
        .output()
        .context("can't start osascript")?;
    if !output.status.success() {
        bail!(
            "AppleScript failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// Fails, because AppleScript runs only on macOS.
#[cfg(not(target_os = "macos"))]
pub fn run(_script: &str, _arguments: &[String]) -> Result<()> {
    anyhow::bail!("AppleScript runs only on macOS")
}
