//! kaeru reopens terminal tabs after the terminal closes or the computer
//! restarts. docs/architecture.md describes how the pieces fit together.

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

use anyhow::Result;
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
    /// Show the open, waiting and recently closed tabs
    List,
    /// Set up the shell snippet and the agent hooks, asking before each change
    Install,
    /// Remove everything `kaeru install` added
    Uninstall,
    /// Track the tabs that were open before kaeru was set up
    Adopt,
    /// Check that everything is set up
    Doctor,
    /// Show and change kaeru's options
    Options,
    /// Print the snippet that your shell profile loads
    Init {
        /// The shell to print the snippet for
        #[arg(value_enum)]
        shell: shells::Shell,
    },
    /// Called by the shell snippet and by the tabs that kaeru reopens, not by you
    #[command(hide = true)]
    Shell {
        #[command(subcommand)]
        event: ShellEvent,
    },
    /// Resume this tab's agent session, after the terminal restored the tab
    Resume {
        /// Print the code that resumes it for this shell, which runs it
        #[arg(long, value_enum, hide = true)]
        shell: Option<shells::Shell>,
    },
    /// Called by an agent's hook, not by you
    #[command(hide = true)]
    Hook {
        /// The agent whose hook is calling
        #[arg(value_enum)]
        agent: agents::Agent,
    },
}

/// What the shell snippet, and the tabs that kaeru reopens, report.
#[derive(Subcommand)]
enum ShellEvent {
    /// Record a shell that started in a tab
    Start {
        /// The shell's process id
        #[arg(long)]
        pid: u32,
        /// The shell's parent, when the OS doesn't record it
        #[arg(long)]
        parent: Option<u32>,
        /// Print the messages after the path, for the shell to show later
        #[arg(long)]
        defer_messages: bool,
    },
    /// Record the agent session that this tab resumes, before it does
    Resume {
        /// The agent that resumes the session
        #[arg(value_enum)]
        agent: agents::Agent,
        /// The session's id
        session: String,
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
        None => tui::pick(),
        Some(Command::List) => tui::list().map(|()| ExitCode::SUCCESS),
        Some(Command::Install) => install::install().map(|()| ExitCode::SUCCESS),
        Some(Command::Uninstall) => install::uninstall().map(|()| ExitCode::SUCCESS),
        Some(Command::Adopt) => install::adopt::adopt().map(|()| ExitCode::SUCCESS),
        Some(Command::Doctor) => install::doctor(),
        Some(Command::Options) => tui::options().map(|()| ExitCode::SUCCESS),
        Some(Command::Resume { shell }) => tui::resume(shell),
        Some(Command::Init { shell }) => {
            shells::print_init(shell);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Shell {
            event:
                ShellEvent::Start {
                    pid,
                    parent,
                    defer_messages,
                },
        }) => Ok(shells::start(pid, parent, defer_messages)),
        Some(Command::Shell {
            event: ShellEvent::Resume { agent, session },
        }) => agents::run_resumed(agent, &session).map(|()| ExitCode::SUCCESS),
        Some(Command::Hook { agent }) => agents::run_hook(agent).map(|()| ExitCode::SUCCESS),
    }
}
