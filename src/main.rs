//! kaeru reopens terminal tabs after the terminal closes or the computer
//! restarts. docs/architecture.md describes how the pieces fit together.

// `expect` instead of `allow`, so that clippy (run with `-D warnings`) fails
// once nothing is unused, until this attribute is removed.
#![expect(dead_code, reason = "building blocks that no command uses yet")]

mod agents;
mod engine;
mod install;
mod os;
mod procs;
mod shells;
mod store;
mod terminals;
mod tui;

use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

/// The command line. Its help text is the description in `Cargo.toml`.
#[derive(Parser)]
#[command(name = "kaeru", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

/// The commands. Their doc comments are the `--help` text.
#[derive(Subcommand)]
enum Command {
    /// Show the tabs kaeru is tracking and the ones waiting to come back
    List,
    /// Set up the shell snippet and the agent hooks, asking before each change
    Install,
    /// Remove everything `kaeru install` added
    Uninstall,
    /// Check that everything is set up
    Doctor,
    /// Print the snippet that your shell profile loads
    Init {
        /// The shell to print the snippet for
        #[arg(value_enum)]
        shell: shells::Shell,
    },
    /// Called by the shell snippet, not by you
    #[command(hide = true)]
    Shell {
        #[command(subcommand)]
        event: ShellEvent,
    },
    /// Called by an agent's hook, not by you
    #[command(hide = true)]
    Hook {
        /// The agent whose hook is calling
        #[arg(value_enum)]
        agent: agents::Agent,
    },
}

/// What the shell snippet reports.
#[derive(Subcommand)]
enum ShellEvent {
    /// Record a shell that started in a tab
    Start {
        /// The shell's process id
        #[arg(long)]
        pid: u32,
    },
}

/// Runs the command given on the command line, and prints its error if it
/// fails.
fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("kaeru: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Runs one command.
fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        None => tui::pick().map(|()| ExitCode::SUCCESS),
        Some(Command::List) => tui::list().map(|()| ExitCode::SUCCESS),
        Some(Command::Install) => not_yet("`kaeru install`"),
        Some(Command::Uninstall) => not_yet("`kaeru uninstall`"),
        Some(Command::Doctor) => not_yet("`kaeru doctor`"),
        Some(Command::Init { shell }) => shells::print_init(shell).map(|()| ExitCode::SUCCESS),
        Some(Command::Shell {
            event: ShellEvent::Start { pid },
        }) => Ok(shells::start(pid)),
        Some(Command::Hook { agent }) => agents::run_hook(agent).map(|()| ExitCode::SUCCESS),
    }
}

/// Fails with a message that says `what` is not built yet.
fn not_yet(what: &str) -> Result<ExitCode> {
    bail!("{what} is not built yet. See the roadmap in README.md.")
}
