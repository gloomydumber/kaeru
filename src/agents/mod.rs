//! Agents: programs that run in a tab and can resume a conversation, such as
//! Claude Code or Codex. There is one module per agent.

pub mod claude;

use std::io::Read;

/// An agent whose hook kaeru understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Agent {
    Claude,
}

/// Runs an agent's hook. It prints nothing and always succeeds, to avoid
/// breaking the agent that runs it.
pub fn run_hook(agent: Agent) -> anyhow::Result<()> {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return Ok(());
    }
    match agent {
        // Recording the session is not built yet, so for now the input is
        // only checked.
        Agent::Claude => {
            let _ = claude::HookInput::parse(&input);
        }
    }
    Ok(())
}
