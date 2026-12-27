//! Tabs: notes grouped into the tabs they belong to. An agent session joins
//! the note of the shell it ran in, so that the tab is listed once and comes
//! back once, with the session resumed.

use std::cmp::Reverse;

use crate::engine::config::Config;
use crate::engine::note::{AgentNote, Note, ProcessRef, TerminalRef};

/// A tab: the note of its shell, and the notes of the agent sessions that
/// ran in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// The indexes of the tab's notes in the list that [`group`] got.
    pub notes: Vec<usize>,
    /// The folder the tab is in, which is also the one it comes back in.
    pub cwd: String,
    /// The tab's shell, such as `powershell`, or `None` when no note says.
    pub shell: Option<String>,
    /// The agent session that ran in the tab, if one did.
    pub agent: Option<AgentNote>,
    /// The terminal the tab ran in.
    pub terminal: TerminalRef,
    /// When the tab's shell, or its agent when it has no shell note,
    /// started.
    pub started_ms: u64,
    /// When the tab's shell last showed its prompt, if kaeru knows.
    pub last_prompt_ms: Option<u64>,
    /// Whether `kaeru adopt` took on the tab, so that kaeru knows less
    /// about it than about a tab whose shell loads kaeru's line.
    pub adopted: bool,
}

/// How long after an agent started its tab's prompt must have shown, for
/// kaeru to know that the agent ended. Start times are whole seconds, so a
/// prompt that showed just before the agent started can look a little later.
const PROMPT_AFTER_AGENT_MS: u64 = 2_000;

/// What kaeru last saw of a note's tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// The folder the tab was last in.
    pub cwd: String,
    /// When the tab's shell last showed its prompt, in milliseconds since
    /// the Unix epoch, if its snippet records that.
    pub prompt_ms: Option<u64>,
}

/// Returns the tabs that notes belong to, in the order the picker shows them:
/// tabs with an agent session first, then the others, each oldest first.
/// Each note comes with what kaeru last saw of its tab. Notes without a
/// terminal are left out, because their tabs can't come back. An agent whose
/// tab showed its prompt after the agent started has ended, because the
/// prompt shows only once the agent no longer runs, so its tab comes back as
/// a plain shell. Of two sessions in one tab, the newer one comes back, as
/// [`newer`] decides.
pub fn group(notes: &[(Note, Seen)]) -> Vec<Tab> {
    let mut tabs = Vec::new();
    let mut shells: Vec<(ProcessRef, Option<u64>)> = Vec::new();
    for (index, (note, seen)) in notes.iter().enumerate() {
        if let Note::Shell(shell) = note
            && let Some(terminal) = &shell.terminal
        {
            shells.push((shell.process, seen.prompt_ms));
            tabs.push(Tab {
                notes: vec![index],
                cwd: seen.cwd.clone(),
                shell: Some(shell.shell.clone()),
                agent: None,
                terminal: terminal.clone(),
                started_ms: shell.process.started_ms,
                last_prompt_ms: seen.prompt_ms,
                adopted: shell.adopted(),
            });
        }
    }
    for (index, (note, _)) in notes.iter().enumerate() {
        let Note::Agent(agent) = note else { continue };
        let Some(terminal) = &agent.terminal else {
            continue;
        };
        let shell_tab = agent
            .shell
            .and_then(|shell| shells.iter().position(|(known, _)| *known == shell));
        match shell_tab {
            Some(position) => {
                let ended = shells[position].1.is_some_and(|prompt_ms| {
                    prompt_ms > agent.started_ms() + PROMPT_AFTER_AGENT_MS
                });
                let tab = &mut tabs[position];
                tab.notes.push(index);
                if !ended && tab.agent.as_ref().is_none_or(|known| newer(agent, known)) {
                    tab.cwd = agent.cwd.clone();
                    tab.agent = Some(agent.clone());
                }
            }
            None => tabs.push(Tab {
                notes: vec![index],
                cwd: agent.cwd.clone(),
                shell: agent.shell_name.clone(),
                agent: Some(agent.clone()),
                terminal: terminal.clone(),
                started_ms: agent.process.started_ms,
                last_prompt_ms: None,
                adopted: false,
            }),
        }
    }
    tabs.sort_by_key(|tab| (tab.agent.is_none(), tab.started_ms));
    tabs
}

/// Returns whether the session of `agent` started in its tab after the one
/// of `known`. A note from the agent's hook is newer than one that kaeru
/// wrote as it resumed a session: the hook runs only once the agent runs,
/// even when the agent's start time, in whole seconds, says otherwise.
fn newer(agent: &AgentNote, known: &AgentNote) -> bool {
    let order = |note: &AgentNote| (note.resumed_ms.is_none(), note.started_ms());
    order(known) < order(agent)
}

/// Returns the waiting tabs that the picker offers: the tabs that [`group`]
/// returns, without the kinds of tabs that the options leave out.
pub fn to_offer(waiting: &[(Note, Seen)], config: &Config) -> Vec<Tab> {
    let mut tabs = group(waiting);
    tabs.retain(|tab| {
        if tab.agent.is_some() {
            config.offer_agents
        } else {
            config.offer_shells
        }
    });
    tabs
}

/// How many closed tabs kaeru keeps, so that the state folder stays small.
const MOST_CLOSED_TABS: usize = 20;

/// Returns the closed tabs that can still be brought back, the one that
/// kaeru found closed last first, without the kinds of tabs that the options
/// leave out. There are at most [`MOST_CLOSED_TABS`].
pub fn recently_closed(closed: &[(Note, Seen)], config: &Config) -> Vec<Tab> {
    let mut tabs = to_offer(closed, config);
    tabs.sort_by_key(|tab| {
        let times = tab.notes.iter().map(|&index| closed[index].0.closed_ms());
        Reverse(times.max())
    });
    tabs.truncate(MOST_CLOSED_TABS);
    tabs
}

#[cfg(test)]
mod tests {
    #[test]
    fn closed_tabs_are_newest_first_and_the_oldest_fall_out() {
        let closed: Vec<(Note, Seen)> = (0..25u32)
            .flat_map(|number| {
                let pid = 10 + number * 10;
                let tab = [shell(pid, 1_000), agent(pid + 1, 2_000, Some((pid, 1_000)))];
                tab.map(|(mut note, seen)| {
                    note.set_closed_ms(Some(u64::from(number)));
                    (note, seen)
                })
            })
            .collect();
        let tabs = recently_closed(&closed, &Config::default());
        // The cap counts tabs, so each agent stays with its shell.
        assert_eq!(tabs.len(), MOST_CLOSED_TABS);
        assert!(tabs.iter().all(|tab| tab.notes.len() == 2));
        assert_eq!(tabs[0].notes, [48, 49]);
        assert_eq!(tabs[19].notes, [10, 11]);
        let no_agents = Config {
            offer_agents: false,
            ..Config::default()
        };
        assert!(recently_closed(&closed, &no_agents).is_empty());
    }

    #[test]
    fn an_adopted_shell_makes_an_adopted_tab() {
        let (Note::Shell(mut note), seen) = shell(20, 2_000) else {
            panic!("not a shell note");
        };
        note.adopted_ms = Some(9_000);
        let tabs = group(&[(Note::Shell(note), seen)]);
        assert!(tabs[0].adopted);
        assert!(!group(&[shell(20, 2_000)])[0].adopted);
    }

    use super::*;
    use crate::engine::note::ShellNote;
    use crate::engine::rules::TerminalShape;

    fn terminal() -> TerminalRef {
        TerminalRef {
            adapter: "windows-terminal".into(),
            process: ProcessRef {
                pid: 1,
                started_ms: 100,
            },
            shape: TerminalShape::Tabs,
            tab_id: None,
            window: None,
            profile: None,
            exe: None,
        }
    }

    fn shell(pid: u32, started_ms: u64) -> (Note, Seen) {
        let note = Note::Shell(ShellNote {
            process: ProcessRef { pid, started_ms },
            shell: "powershell".into(),
            cwd: r"C:\Users\demo".into(),
            terminal: Some(terminal()),
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            adopted_ms: None,
            not_remembered: false,
        });
        let seen = Seen {
            cwd: format!(r"C:\Users\demo\code\tab-{pid}"),
            prompt_ms: None,
        };
        (note, seen)
    }

    fn agent(pid: u32, started_ms: u64, shell: Option<(u32, u64)>) -> (Note, Seen) {
        let note = Note::Agent(AgentNote {
            process: ProcessRef { pid, started_ms },
            agent: "claude".into(),
            conversation: "00000000-0000-4000-8000-000000000001".into(),
            cwd: format!(r"C:\Users\demo\code\agent-{pid}"),
            shell: shell.map(|(pid, started_ms)| ProcessRef { pid, started_ms }),
            shell_name: Some("pwsh".into()),
            shell_exe: None,
            terminal: Some(terminal()),
            transcript: None,
            session: "win-1".into(),
            offered: false,
            closed_ms: None,
            resumed_ms: None,
        });
        (note, Seen::default())
    }

    /// The note that kaeru writes as it resumes a session in the tab of the
    /// shell `pid`, at `resumed_ms`.
    fn resumed(pid: u32, started_ms: u64, resumed_ms: u64) -> (Note, Seen) {
        let (mut note, seen) = agent(pid, started_ms, Some((pid, started_ms)));
        if let Note::Agent(agent) = &mut note {
            agent.agent = "codex".into();
            agent.resumed_ms = Some(resumed_ms);
        }
        (note, seen)
    }

    #[test]
    fn a_session_that_kaeru_resumed_comes_back_with_its_tab() {
        let notes = [shell(10, 1_000), resumed(10, 1_000, 1_800)];
        let tabs = group(&notes);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].notes, [0, 1]);
        assert_eq!(tabs[0].agent.as_ref().unwrap().agent, "codex");
    }

    #[test]
    fn a_prompt_before_kaeru_resumed_the_session_doesn_t_end_it() {
        // In a tab that its terminal restored, you run kaeru resume at a
        // prompt, well after the shell started.
        let (shell_note, mut seen) = shell(10, 1_000);
        seen.prompt_ms = Some(30_000);
        let notes = [(shell_note, seen.clone()), resumed(10, 1_000, 31_000)];
        assert!(group(&notes)[0].agent.is_some());
        // The prompt that shows once the agent ends does.
        seen.prompt_ms = Some(90_000);
        let notes = [(notes[0].0.clone(), seen), resumed(10, 1_000, 31_000)];
        assert!(group(&notes)[0].agent.is_none());
    }

    #[test]
    fn the_hook_s_note_comes_back_instead_of_the_one_kaeru_wrote() {
        // The agent's start time is in whole seconds, so it can look older
        // than the moment kaeru resumed the session.
        let (mut hook, seen) = agent(20, 1_000, Some((10, 1_000)));
        if let Note::Agent(note) = &mut hook {
            note.conversation = "00000000-0000-4000-8000-000000000002".into();
        }
        let notes = [shell(10, 1_000), resumed(10, 1_000, 1_800), (hook, seen)];
        let tabs = group(&notes);
        let back = tabs[0].agent.as_ref().unwrap();
        assert_eq!(back.conversation, "00000000-0000-4000-8000-000000000002");
        let reversed = [notes[0].clone(), notes[2].clone(), notes[1].clone()];
        let back = group(&reversed)[0].agent.clone().unwrap();
        assert_eq!(back.conversation, "00000000-0000-4000-8000-000000000002");
    }

    #[test]
    fn an_agent_that_ended_before_its_tab_showed_a_prompt_again_is_dropped() {
        let (shell_note, mut seen) = shell(10, 1_000);
        // The prompt showed again well after the agent started: it ended.
        seen.prompt_ms = Some(60_000);
        let notes = [(shell_note, seen), agent(20, 2_000, Some((10, 1_000)))];
        let tabs = group(&notes);
        assert_eq!(tabs[0].notes, [0, 1], "the agent's note still goes with it");
        assert!(tabs[0].agent.is_none());
        assert_eq!(tabs[0].cwd, r"C:\Users\demo\code\tab-10");
    }

    #[test]
    fn an_agent_still_runs_when_the_last_prompt_came_before_it() {
        let (shell_note, mut seen) = shell(10, 1_000);
        // The prompt the user typed the agent's command at, rounded later.
        seen.prompt_ms = Some(3_500);
        let notes = [(shell_note, seen), agent(20, 2_000, Some((10, 1_000)))];
        assert!(group(&notes)[0].agent.is_some());
    }

    #[test]
    fn an_agent_joins_the_tab_of_its_shell() {
        let notes = [shell(10, 1_000), agent(20, 2_000, Some((10, 1_000)))];
        let tabs = group(&notes);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].notes, [0, 1]);
        assert_eq!(tabs[0].shell.as_deref(), Some("powershell"));
        assert_eq!(tabs[0].cwd, r"C:\Users\demo\code\agent-20");
        assert!(tabs[0].agent.is_some());
    }

    #[test]
    fn an_agent_without_a_shell_note_is_a_tab_of_its_own() {
        let tabs = group(&[agent(20, 2_000, None)]);
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].shell.as_deref(), Some("pwsh"));
    }

    #[test]
    fn agent_tabs_come_first_then_the_oldest() {
        let notes = [
            shell(10, 3_000),
            shell(11, 1_000),
            shell(12, 2_000),
            agent(20, 4_000, Some((12, 2_000))),
        ];
        let tabs = group(&notes);
        let first: Vec<usize> = tabs.iter().map(|tab| tab.notes[0]).collect();
        assert_eq!(first, [2, 1, 0]);
    }

    #[test]
    fn the_options_leave_out_a_kind_of_tab() {
        let notes = [
            shell(10, 1_000),
            shell(11, 1_500),
            agent(20, 2_000, Some((11, 1_500))),
        ];
        let no_shells = Config {
            offer_shells: false,
            ..Config::default()
        };
        let no_agents = Config {
            offer_agents: false,
            ..Config::default()
        };
        assert_eq!(to_offer(&notes, &no_shells).len(), 1);
        assert!(to_offer(&notes, &no_shells)[0].agent.is_some());
        assert_eq!(to_offer(&notes, &no_agents).len(), 1);
        assert!(to_offer(&notes, &no_agents)[0].agent.is_none());
        assert_eq!(group(&notes).len(), 2, "every kind is listed");
    }

    #[test]
    fn a_note_without_a_terminal_is_left_out() {
        let (mut note, seen) = shell(10, 1_000);
        if let Note::Shell(shell) = &mut note {
            shell.terminal = None;
        }
        assert!(group(&[(note, seen)]).is_empty());
    }
}
