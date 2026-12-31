# Architecture

This document describes how kaeru works and where its code is. It describes the design; the
[roadmap](../README.md#roadmap) in the README says which parts are built.

## Overview

kaeru keeps a small note for every terminal tab, and for every agent session (such as Claude
Code or Codex) running in a tab. A note records two processes: the tab's own process, and the
process of the terminal the tab runs in. Later, kaeru checks which of the two still run, and
that tells it what happened to the tab:

| The tab's process | Its terminal | Terminal shape | What happened | What kaeru does |
|---|---|---|---|---|
| running | any state | any | The tab is still open. | Keeps the note. |
| gone | running | any | You closed the tab. | Doesn't offer it, and keeps it for a while as a [recently closed](#recently-closed-tabs) tab. |
| gone | gone | tabs | The whole terminal closed or crashed, or the computer restarted. | Offers to reopen the tab. |
| gone | gone | single window | The window closed, which is the same as closing the tab. | Treats the tab as closed, unless the computer restarted or you signed out since then. An option makes kaeru offer it anyway. |

A tab that kaeru found closed stays closed, whatever happens to its terminal later.

Each terminal's adapter knows the terminal's shape:

- Tabs: one app process hosts many tabs and windows, as in Windows Terminal, Warp and iTerm2.
  When one process hosts all the windows, closing one window while another stays open counts as
  closing the tabs in it.
- Single window: each window is its own process with one shell, as in Git Bash (mintty) and the
  classic Windows console.

On macOS, a terminal app keeps running after you close its last window, as Terminal, iTerm2 and
Ghostty do, so there the whole terminal goes away only when you quit the app with Cmd+Q. On Windows,
closing the last window, for example with Alt+F4, quits Windows Terminal.

A note that records no terminal is treated like a single window. A process that exists
but can't be inspected, for example because it runs elevated, counts as running, to avoid
offering a tab that may still be open. That holds only within the boot and sign-in session the
note was written in: no process outlives a restart or a sign-out, so in a later session such a
process has reused the id and counts as gone. Windows hides the start time of many system
processes, so after a restart an old id often belongs to one of them.

The exact rule is the `decide` function in `src/engine/rules.rs`, and its tests follow the
table above row by row.

## Code map

Files, modules and types are named here so that you can find them with a symbol search.

### `src/main.rs`

The command line, built with clap. Each command calls into the modules below.

### `src/engine/`

Notes (`note.rs`), the rule (`rules.rs`), the grouping of notes into tabs (`tabs.rs`), which
tabs kaeru doesn't remember (`remember.rs`) and the user's options (`config.rs`). A `Note` is either a `ShellNote` or an `AgentNote`. This
is where kaeru makes its decisions, and it never calls the OS, so that every decision can be
tested with made-up input.

### `src/procs/`

Process trees. `lineage` walks from a process up through its parents, and `liveness` tells
whether a process in a note still runs. Both work on the `ProcessTable` trait, which
`procs::system::SystemTable` provides from the OS, through sysinfo, and a test provides with
`procs::fake::FakeTable`.

### `src/os/`

The thin layer that calls the OS directly, and the only place with `unsafe` code. It holds the
session id that tells whether the computer restarted or you signed out (see
[Restarts and sign-outs](#restarts-and-sign-outs)), on Windows, whether kaeru's input is a
console, which the picker needs, and on macOS, the parent and the start time of a process that
sysinfo can't inspect (see [Process identity](#process-identity)).

### `src/store/`

Notes on disk: reading, writing and deleting them, the `.cwd` file of each shell tab, the lock
that lets one tab ask about waiting tabs, and the log. `review` applies the rule to every note
and deletes the notes that kaeru is done with (see [Housekeeping](#housekeeping)).

### `src/terminals/`

One adapter per terminal app, behind the `TerminalAdapter` trait, and `detect`, which finds the
terminal a shell runs in. `windows_terminal.rs` is the adapter for Windows Terminal, and
`mintty.rs` the one for mintty, the terminal of Git Bash, `warp.rs` the one for Warp,
`iterm2.rs` the one for iTerm2, `ghostty.rs` the one for Ghostty, `apple_terminal.rs` the
one for Terminal, the terminal that comes with macOS, `gnome_terminal.rs` the one for GNOME
Terminal, `kitty.rs` the one for kitty, and `wezterm.rs` the one for WezTerm. `applescript.rs`
runs the AppleScript that the adapters of macOS terminals open tabs with, and `launch.rs` starts
the programs that the adapters of Linux terminals open tabs with. `example.rs` is a complete
adapter for a made-up terminal. It is compiled with the tests, and you copy it when
[adding a terminal](adding-a-terminal.md).

### `src/shells/`

The snippets that `kaeru init <shell>` prints, one per shell (`powershell.ps1`, `bash.sh`,
`zsh.zsh`, `fish.fish`), and the `codex` function that the `codex-no-daemon` option adds to
each (`powershell-codex.ps1`, `bash-codex.sh`, which runs in bash and zsh, and
`fish-codex.fish`).

### `src/agents/`

One module per agent, such as `claude.rs` for Claude Code: what its hook sends, how to recognize its
process, and how to resume a conversation. `codex.rs` also decides which window shows a session that
Codex's shared server runs. `mod.rs` writes the agent notes, from a hook, or for a session that
kaeru resumes, before the agent starts (`record_resumed`). `pi-extension.ts` and
`oh-my-pi-extension.ts` are the extensions that `kaeru install` writes for pi and Oh My Pi, which
`pi.rs` and `oh_my_pi.rs` hold.

### `src/tui/`

The picker and its options screen (`picker.rs`), reopening the tabs that the user picks, what
`kaeru list` prints, the screen where `kaeru list` changes what kaeru remembers (`manage.rs`),
and the frog that `kaeru install` starts with. The frog grows from a
tadpole (`frog.rs`): each frame is drawn at 20 frames a second from a small scene of lit, rounded
shapes, not from stored pictures, with Braille characters, which have two by four dots each, so
that edges are finer than whole characters. It plays only where it can look right: in a
terminal, with colors on, and with room for it. Elsewhere, the frog is drawn in characters. The
animation writes its escape codes itself, so that it also plays in mintty, where a Windows program
has no console. There, kaeru takes mintty's default width of 80 columns, and no key can skip the
animation, since reading single keys needs a console.

### `src/install/`

`kaeru install` and `kaeru uninstall`, with the shell profiles, PowerShell's, bash's, zsh's
and fish's (`profile.rs`), and the agents' hook files (`hooks.rs`), `kaeru doctor` (`doctor.rs`),
and `kaeru adopt` (`adopt.rs`), which also keeps adopted tabs current.

### `tests/`

`conventions.rs`, which checks the repository against [CONVENTIONS.md](../CONVENTIONS.md).

## Process identity

Operating systems reuse process ids. kaeru identifies a process by its id and its start time
(`ProcessRef`), to avoid mistaking a new process that got an old id for the one in a note.
Parent ids can be stale in the same way. When a process's recorded parent started after the
process itself, the real parent has ended and its id was reused, so `lineage` stops there.

In Git Bash and other MSYS programs, Windows often doesn't know a process's real parent. MSYS
starts a program with a fork and an exec, which in Windows are two processes, and the first one
ends, so the program's recorded parent is gone. mintty starts its bash that way, and bash starts
`winpty` that way. MSYS keeps the real parent itself, and the Windows id of an MSYS process in
`/proc/<pid>/winpid`. So the bash snippet passes its parent to `kaeru shell start --parent`, and
kaeru follows the parent's lineage after the shell (`procs::with_parent`). A Windows program
that bash starts, such as an agent, keeps an intact lineage up to that bash.

On macOS, terminals start each tab's shell through `login`, which runs as root, so a tab's
lineage is the shell, `login`, and then the terminal. sysinfo reads a process's parent and start
time with a call that works only for the user's own processes, so for a process that it can't
inspect, such as `login`, kaeru reads them with the calls that `ps` uses, which work for every
process (`os::process_basics`). Without them, the lineage would end at `login`.

## Tracking a tab

`kaeru init <shell>` prints a snippet for the shell, and one line in the shell's profile or rc
file loads it, the same way zoxide and starship are set up. The snippet does four things:

1. When the shell starts, it runs `kaeru shell start` once. kaeru writes the tab's note, and if
   tabs are waiting and nobody has been asked about them yet, the tab shows the picker at its
   first prompt.
2. Whenever the folder changes, the shell writes it to the note's `.cwd` file itself, so that no
   process starts on each prompt. At the other prompts it only updates the file's time, so the
   file's time says when the prompt last showed.
3. It adds a `kaeru` function, which runs kaeru as it is, except for `kaeru resume`. For that,
   it runs `kaeru resume --shell <shell>`, which prints the code that goes to the session's
   folder and runs its resume command, and the shell runs that code, as if you typed it. So no
   kaeru process waits while the session runs. A kaeru that waits keeps its own file in use, and
   on Windows, updating kaeru can't replace a file that is in use.
4. In bash, zsh and fish, it takes the variable `KAERU_RUN` out of the environment, and runs the
   code in it at the first prompt, as if you typed it. kaeru starts a reopened tab's shell with
   that variable on Linux (see [Tabs on Linux](#tabs-on-linux)).

In PowerShell, the snippet adds a function, and an alias named `prompt` that runs it. PowerShell
runs an alias before a function of the same name, so at each prompt, kaeru's function runs first
and then calls the `prompt` function as it is at that moment. Prompt themes, such as starship and
Oh My Posh, replace the `prompt` function when they load, but not the alias, so kaeru's part of
the prompt runs whether the profile sets up the theme before or after kaeru's line. Before it
calls the theme, the function sets `$?` back, so that the theme still sees whether the last
command failed. `Get-Command prompt` shows the alias, and `$function:prompt` the theme's
function. This is tested in Windows PowerShell 5.1 with starship and Oh My Posh; PowerShell 7
calls the prompt by its name in the same way (verify).

In bash, the snippet puts a function first in `PROMPT_COMMAND`, so that prompt themes that set
`PROMPT_COMMAND` before it, such as starship, keep working, and it sets `$?` back when it
returns, so that they still see whether the last command failed. starship and Oh My Posh keep
the commands that `PROMPT_COMMAND` already has when they load after kaeru's line, which is
tested in Git Bash. bash writes the file with `pwd` redirected to it, because `$(pwd)` would start
a subshell. In Git Bash, it uses `pwd -W`, which prints the Windows path, such as `C:/code`, and
kaeru reads that as `C:\code`. The bash snippet runs in bash 3.2 and later, the bash that macOS
ships. In zsh, the snippet adds a `precmd` function with `add-zsh-hook`, so that other `precmd`
functions, such as prompt themes, keep working, and it also returns the last command's status.
The zsh snippet runs `kaeru shell start --defer-messages`, which prints kaeru's messages, such as
the reminder about waiting tabs, after the path of the `.cwd` file instead of to stderr, and
shows them at the first prompt. Powerlevel10k's instant prompt draws a prompt at the top of
`~/.zshrc`, and while the rest of the file runs, it redirects input to `/dev/null` and output to
a file, and warns about anything printed there. It keeps both redirected until it draws the real
prompt, after the `precmd` functions. So when the snippet has a message, the picker or a session
to resume at the first prompt, it first runs `p10k clear-instant-prompt`, which gives the shell
its terminal back, and with nothing to show, it leaves the instant prompt alone. That command
isn't in Powerlevel10k's help, but Powerlevel10k keeps its behavior, since it gets no new
features. This is tested on macOS.
bash and zsh write the file with `>|`, which writes even when the `noclobber` option is on.
In fish, the snippet handles the `fish_prompt` event, and fish keeps the last command's status
for the prompt around event handlers. fish's `>` always writes, because fish has no
`noclobber`. The fish snippet needs fish 3.1 or later.

`kaeru install` adds the line to `~/.bashrc` on Linux, to `~/.zshrc` (or the one in
`ZDOTDIR`) when zsh is installed, and to fish's `config.fish` (in `XDG_CONFIG_HOME`, by default
`~/.config/fish/`) when fish is installed. The line in `config.fish` is
`kaeru init fish | source`.

kaeru writes notes only for tabs of terminals that it has an adapter for, because only those can
be reopened. A shell inside another program in a tab, such as a nested shell or an editor,
belongs to that tab and gets no note of its own.

## Agent sessions

Each agent integration tells kaeru which conversation runs in which tab, and how to resume it.
Agents that can run a command when a session starts or resumes call `kaeru hook <agent>` from that
hook, with details about the session, such as its id and folder, as JSON on standard input. Claude
Code, Codex, Copilot CLI, Gemini CLI, Qwen Code and Antigravity CLI all have such a hook,
`SessionStart`, and all send the same fields, Antigravity CLI under camelCase names, such as
`conversationId`. Copilot CLI sends them under Claude Code's names to a hook declared under Claude
Code's event name, and in the same file shape, so kaeru writes that shape to its own file in Copilot
CLI's `hooks` folder. Copilot CLI sends no `transcript_path`: the conversation is
`session-state/<id>/events.jsonl` in its folder. Codex runs a hook only after you trust it: it asks
about a new hook when it starts, showing the hook's `statusMessage` as its name, and its `/hooks`
screen lists them all. On Windows, Codex's npm launcher runs in Node and starts the native
`codex.exe`, which runs the hook through `cmd.exe /C` (verify), so the hook finds `codex.exe` first.

Gemini CLI and Qwen Code read their hooks from their `settings.json`, in Claude Code's shape.
Gemini CLI runs them only in a folder that you trust, and Qwen Code in any folder. Both are
Node.js programs, so their process is `node`, which kaeru recognizes by the script it runs:
`gemini.js` in the `@google/gemini-cli` package, the `cli-entry.js` or `cli.js` of Qwen Code, or
on macOS and Linux, the `gemini` or `qwen` command that npm links to them. Both can start a copy
of themselves to run the session, Gemini CLI always and Qwen Code always on Windows, and the copy
runs the hook through a shell, such as bash, PowerShell or `cmd.exe`, so the hook finds that copy
first. On macOS and Linux, Qwen Code starts the hook in a session of its own, without a terminal,
which doesn't change the hook's parent.

Antigravity CLI is a native program, `agy`. It reads its hooks from `~/.gemini/config/hooks.json`,
which Antigravity's app and editor read too, in a shape of its own: sets of hooks, each under a
name, such as `{"kaeru": {"SessionStart": [{"type": "command", ...}]}}`. It runs a hook through `sh`
on macOS and Linux and through `cmd.exe` on Windows, and reads what the hook prints as JSON, so
`kaeru hook antigravity` prints `{}`. It runs `SessionStart` at a new conversation's first message,
and not for a conversation that it resumes. Its subagents run in its process and run the hook too,
each with an id of its own, so the hook ignores a session whose `rootConversationId` isn't its own
id: a subagent's note would take the place of its conversation's. The app and the editor have no
`agy` above the hook, and `agy server`, which can run conversations for other programs, runs the
hook outside any tab, so the hook ignores their sessions (verify).

pi and Oh My Pi, a fork of pi, run no hook commands, but they load each TypeScript file in their
`extensions` folder, so `kaeru install` writes an extension of kaeru's own there, `kaeru.ts`, from
`src/agents/pi-extension.ts` or `src/agents/oh-my-pi-extension.ts`. It starts `kaeru hook pi` or
`kaeru hook oh-my-pi` itself, without a shell or a window, and sends it the fields of Claude Code's
hook. It reports only sessions of the agent's terminal interface (`ctx.mode` is `tui`, and pi before
0.78.1 has only `ctx.hasUI`) that the agent saves to a file. pi sends `session_start` when it
starts, and again when you switch sessions with `/new`, `/resume` or `/fork`. Oh My Pi sends
`session_start` only when it starts, `session_switch` or `session_branch` when you switch sessions,
and nothing when `/move` moves a session to another folder, so its extension also checks after each
answer (`agent_end`), and reports only what changed. Oh My Pi's subagents run in its process, each
with its own copy of the extension, which skips them (`ctx.agent.kind` is `sub`). An error that
nothing handles, such as when kaeru isn't on the PATH, would end the agent's session, so the
extension catches every error.

pi is a Node.js program that names its process `pi`, so on macOS and Linux its command line is only
`pi`, and on Linux its name too (verify). On Windows, its process is `node`, running the `cli.js` of
its package, `@earendil-works/pi-coding-agent`, or `@mariozechner/pi-coding-agent` before, whether
npm or pi's own installer put it there. Oh My Pi is `omp`, a program built with Bun, or Bun running
Oh My Pi's script. On Windows, `omp` runs the session in a copy of itself, which it can restart, and
the copy runs the extension, so the hook finds that copy first.

The hook walks up the process tree to find the agent's process, and above it the tab: the shell that
the terminal started, which the agent runs in, possibly through other shells. It writes an agent
note, which replaces any earlier note of the same conversation. Runs that aren't interactive
sessions, such as `claude -p`, `codex exec`, `copilot -p`, `gemini -p`, `qwen -p`, `agy -p`, `pi -p`
or `omp -p`, are ignored, and so are sessions outside a tab of a known terminal. A Codex session
that Codex's shared server runs is found another way, which
[Codex's shared server](#codexs-shared-server) describes.

When the lineage doesn't reach a terminal, as for an agent in mintty, whose lineage ends at the
window's bash, the tab is the one of the nearest process above the agent that has a shell note
(`terminals::tab_or_noted`). In mintty, Claude Code often runs through `winpty`, as in
`alias claude='winpty claude'`, because it needs a console there, and then the lineage ends at
`winpty`, which bash starts with an MSYS fork. For that, the bash snippet exports
`KAERU_SHELL_PID`, the id of the tab's shell, which the agent and its hook inherit, and the hook
takes that shell's tab when the shell still runs.

When the agent isn't in the hook's process tree, the Claude Code integration looks the session
up in Claude Code's own list of running sessions, the `sessions` folder in its config folder.
That list isn't a documented interface, so it is only a fallback.

An agent note points to the `ProcessRef` of its shell, and that link makes an agent session and
its tab one entry in the picker, in any terminal. When the tab comes back, its shell starts in
the folder the session started in and runs the agent's resume command, such as
`claude --resume <id>` or `codex resume <id>`. The agents resume a session at their default effort
level, so with the `keep-effort` option on, the default, the command also sets the level of the
session's last answer: `--effort <level>` for Claude Code, and `-c model_reasoning_effort=<level>`
for Codex. kaeru reads the conversation file from its end to find it (`agents::find_from_end`),
and reads at most its last 16 MiB, so that a long conversation doesn't slow down the restore.
Claude Code records the level as `effort` with each answer. The answers of subagents
(`isSidechain`) don't count, and neither do the messages that Claude Code writes by itself, whose
model is `<synthetic>`, such as "No response requested." or a notice that a usage limit was
reached. They record no level, so skipping them brings a session that ends with one back at the
level of its last answer. Codex records the level as `effort` in the `turn_context` record that
starts each turn. These records aren't a documented interface, so the command gets only a level
that the agent's option takes, and none when the last answer or turn records none. An agent can
change folders while it runs, as
Claude Code does when it changes directory, and it reports the new folder at its next
`SessionStart`, such as after it compacts the conversation, so a later note of the same agent
process keeps the folder of the first. When there is nothing to resume (a Claude Code session that never got a
message has no conversation file), the agent starts fresh. Gemini CLI writes a session's file as
soon as the session starts, in `tmp/<project>/chats/` in its folder, named after the time the
session started and the first 8 characters of its id, and stops with an error when it is asked
to resume a session that has no messages. So kaeru resumes a Gemini CLI session only when the
file's first line names the session and the model answered in it (`gemini::is_resumable`). When
Gemini CLI resumes a session, the hook's `transcript_path` names a new file, which Gemini CLI
deletes once it has loaded the session's own, so kaeru looks the file up by the session's id when
the recorded one is gone. Qwen Code makes a session's file, `projects/<project>/chats/<id>.jsonl`
in its folder or in `QWEN_RUNTIME_DIR`, just before it writes the first message, and doesn't
resume a session whose file is empty, so kaeru resumes one only when its file isn't empty.
Antigravity CLI keeps each conversation in `conversations/` in `~/.gemini/antigravity-cli`, as
`<id>.db` or `<id>.pb`, and writes a transcript as the conversation goes on, which the hook names,
so kaeru resumes a conversation with `agy --conversation <id>` when one of these files exists.
Asked for a conversation that it doesn't have, it says so and starts a new one (verify).
pi keeps a session in `<when it started>_<id>.jsonl`, in a folder named after the session's folder,
in `sessions` in pi's folder (`PI_CODING_AGENT_DIR`, or `~/.pi/agent`) or in
`PI_CODING_AGENT_SESSION_DIR`. Oh My Pi keeps its sessions the same way, in `~/.omp/agent/sessions`,
or on macOS and Linux in `omp/sessions` in `XDG_DATA_HOME` once Oh My Pi moved its data there. pi
writes a session's file at its first message, and Oh My Pi even before, so kaeru resumes a session
of either only when its file has a message (`pi::has_message`). Given a session's id, pi asks
whether to copy a session of another folder into the one it runs in, and stops when it finds none in
the folder of sessions that it uses, so kaeru resumes a pi session as pi itself does:
`pi --session <id>` when its file is where pi keeps the sessions of the session's folder, and
otherwise `pi --session <file>`, which pi opens from any folder. Oh My Pi finds a session by its id
from any folder: `omp --resume <id>`. Both bring a session back with the model and thinking level it
used last, so they need no `keep-effort`.
If the agent ended but the tab stayed open, the tab comes back as a plain shell. kaeru knows the
agent ended when the tab's prompt
showed again after the agent started, or after kaeru resumed the session, for a note that kaeru
wrote (see below), from the time of the tab's `.cwd` file, because the shell shows its prompt
only once the agent no longer runs. Start times are whole seconds, so the
prompt must have shown at least two seconds after the agent started. A terminal that goes away
hangs up the program in each tab, and the agent ends with it. The shell can then run its prompt
function once more before it ends too, although that prompt never shows. So the zsh snippet
leaves the file alone when it can no longer open the terminal, `/dev/tty`, to avoid taking an
agent that the terminal ended for one that you quit. On macOS, this happens because `login`,
not the shell, leads the tab's session and gets the hangup. On Linux, the terminals start the
shell directly, the shell gets the hangup itself and ends at once, and bash ran no prompt after
a hangup in kitty, WezTerm, GNOME Terminal or Ghostty, so the bash snippet has no such check.

The agent's hook notes a session only once the agent runs it, and Codex runs its hook only at the
session's first message. So a tab that kaeru reopens to resume a session notes the session itself
first: after it goes to the folder, and before it waits its delay, if it has one, and starts the
agent, it runs `kaeru shell resume <agent> <id>`. That writes the session's note for the tab's shell
(`agents::record_resumed`). Its process is the shell, so the shell decides it, as it decides the
tab's own note, and it records when kaeru resumed the session, which counts as the session's start.
The agent's hook replaces it, as it replaces any earlier note of the same conversation. So when the
terminal closes again before the session's first message, the tab still comes back with its session.
A note from the hook counts as newer than one that kaeru wrote in the same tab, because the hook
runs only once the agent runs, while start times, in whole seconds, can say otherwise
(`tabs::group`). The tab notes the session only when the resume command names it, by its id, or by a
file whose name holds the id, as pi's command can. When the agent starts fresh, because there is
nothing to resume, the tab notes nothing. When `kaeru shell resume` fails, the tab still resumes the
session.

### Codex's shared server

Codex changes often, so these facts name the version they were checked against, Codex 0.172.
Check them again when Codex changes how its windows, sessions or hooks work.

- Plain `codex` runs the sessions of its windows in one shared background server,
  `codex app-server --managed-daemon`. This is the default since Codex 0.157
  ([openai/codex#47179](https://github.com/openai/codex/pull/47179)). A window runs its session
  itself when it starts with `--no-daemon`, `--profile` or most `-c` settings, or as
  administrator.
- The server runs the hooks of the sessions, with the environment that it got from the window
  that started it. So a hook's process tree leads to the server and not to the window's tab, and
  its environment can be another tab's.
- The `SessionStart` hook gets the session's id, folder, transcript path, model, permission mode
  and why it runs (`startup`, `resume`, `clear`, `compact` or `fork`), and nothing about the
  window. It runs at the session's first message, so kaeru notes a session that it resumes
  itself (see [Agent sessions](#agent-sessions)).
- Codex keeps no record of which window shows which session, and no setting in `config.toml`
  turns the server off. Its hooks know nothing about its windows by design
  ([openai/codex#48500](https://github.com/openai/codex/issues/48500)).
- Session ids are version 7 UUIDs, which hold the time the session was created, and the server
  creates a window's first session as the window starts.
- The first line of a session's file names the program that created it: `codex-tui` for a Codex
  window.
- Codex's remote control needs the shared server.

So kaeru recommends `--no-daemon`. A session then runs in its window, and the hook finds the tab
exactly, after `/new` and `/resume` too. When the `codex-no-daemon` option is on, the snippet
of each shell adds a `codex` function to the tabs that kaeru tracks. It adds `--no-daemon` when Codex
opens its interactive screen, that is, with no subcommand or with `resume`, `fork` or `agents`,
and runs other Codex commands as they are, because `codex remote-control` reads the flag
differently. Codex 0.156 added `--no-daemon`, and an older Codex stops at it, but has no shared
server either. So the first time it runs in a tab, the function reads `codex --help`, keeps
whether an option line names `--no-daemon`, and adds the flag only then. A tab that was open
while Codex was updated keeps the old answer until it is replaced. `kaeru doctor` reads the help
the same way (`codex::help_has_no_daemon`) and says when the flag is missing.

For a session that the server runs, kaeru looks for the window that shows it
(`codex::window_of`), with these clues, in this order:

1. A window that was started with the session's id, as `codex resume <id>` is, shows it. That
   is how kaeru itself reopens Codex tabs.
2. A new session belongs to the window in its folder that started up to 10 seconds before Codex
   created the session.
3. Otherwise, such as after `/new` or `/resume` in a running window, only a window that is alone
   in the session's folder is sure.

When more than one window fits, kaeru links none and says why in the log, and a guess never
moves a session that it placed before. Rules 2 and 3 skip a session whose file names a program
other than a Codex window. The session's tab is the one whose shell note names a process in the
window's lineage.

[openai/codex#44902](https://github.com/openai/codex/issues/44902) asks Codex to pass chosen
variables of a window to the hooks of its sessions. Once Codex does that, kaeru can read the tab
from them and drop these clues.

## Terminals

A terminal adapter recognizes its terminal in a shell's process tree, knows the terminal's
shape, and opens tabs in it. When more than one adapter matches, as for a shell inside VS Code
that was started from Windows Terminal, the terminal nearest to the shell wins. Tabs reopen in
the terminal they came from. Each terminal below has its own subsection, which says what kaeru
does there that differs from the rest.

### Tabs that ran an agent in bash

A bash tab that ran an agent comes back as `bash --rcfile <file> -i`, where kaeru wrote `<file>`
in the state folder's `run` folder. bash reads it instead of `~/.bashrc`: it reads the files
that a login shell reads, as Git Bash starts bash, so that the tab is set up as usual and kaeru's
line runs. Then it goes to the folder, notes the session (see [Agent sessions](#agent-sessions)),
waits its delay, if it has one (see [Windows Terminal](#windows-terminal)), and runs the resume
command. Once the agent ends, the tab is
an interactive bash. The tab stays one bash process from the terminal down, so that kaeru can
find it in the process tree, and its command line names kaeru's file, so that it doesn't ask
about waiting tabs. Windows Terminal and mintty both bring back bash tabs this way.

### Terminals that restore their own tabs

Some terminals reopen their own tabs after they closed or the computer restarted. Warp always does.
Terminal and iTerm2 do only after some ways of closing, such as a crash or a restart that reopens
windows, but not after you quit them. Ghostty does after a crash, or a restart that reopens windows,
unless its `window-save-state` is `never`. Windows Terminal does when "Open windows from a previous
session" is on. They bring back the tab and its folder, but not the programs that ran in it, so an
agent session in the tab is gone. When such a terminal gives a restored tab the same id as before,
and the adapter reports it (`tab_id`) and says that the terminal restores its tabs, always or
sometimes (`restores_its_own_tabs`), kaeru resumes the agent session there instead of reopening the
tab:

1. kaeru leaves out of the picker the tabs that the terminal brings back itself: every waiting
   tab of a terminal that always does, and of a terminal that only sometimes does, the tabs that
   came back, which a tab of the terminal with the same id shows.
2. When a restored tab's shell starts, `kaeru shell start` finds the notes with the tab's id
   from the terminal's run before, whose terminal process is gone. The old shell note is done.
   When an agent session ran in the tab, its note stays, and the tab prints one line: that it
   had a session, and that `kaeru resume` resumes it. The tab doesn't ask about the terminal's
   other waiting tabs, because the terminal may be bringing them back at the same moment. A tab
   of the terminal that has nothing to take over, such as one that kaeru had forgotten, may
   still ask, so the picker waits until the terminal has run for five seconds before it looks at
   the waiting tabs, which gives the tabs that come back time to take over their notes.
3. `kaeru resume`, which you run in the tab, deletes the note, notes the session for the tab's
   new shell, as a tab that kaeru reopens does (see [Agent sessions](#agent-sessions)), and runs
   the agent's resume command in the tab's shell, through the snippet's `kaeru` function (see
   [Tracking a tab](#tracking-a-tab)). Without the function, kaeru starts the command itself,
   as a process of its own with the tab's console, and waits for it.
4. Of a terminal that always restores its tabs, waiting notes whose tabs didn't come back two
   minutes after the terminal started never will, so the next tab that starts forgets them. Of
   a terminal that only sometimes does, they keep waiting, and the next new tab offers them, so
   that kaeru reopens the tabs that the terminal didn't bring back.

A terminal can end without ending the programs in its tabs. On Windows, a program in a tab is
attached to a console, and when the terminal crashes, its console host ends, but Windows doesn't end
the programs attached to it: they run on without a window. Then the agent session still runs, so it
isn't waiting, but its terminal is gone, and no window can show it again. kaeru calls such a session
an orphan. The restored tab says that its session still runs without a window, and `kaeru resume`
ends that session's process and its shell first, because two processes on one conversation would get
in each other's way, and then resumes it in the tab. A note that kaeru wrote as it resumed the
session names the shell as its process, so for such a note, kaeru ends the programs that run in
that shell, and then the shell. kaeru ends a process only when its id and start
time still match the note, so that it never ends another process that got the same id. On macOS, a
terminal that ends hangs up its tabs, and their programs end with them, except in iTerm2, whose
server keeps them running for iTerm2 to take back (see [iTerm2](#iterm2)). Claude Code ends with its
tab too. A program that neither reads its input nor ends on a hangup can outlive a Terminal that
quits. On Linux, the same is expected (verify). The rule is the same on every system, so no part of
it depends on the OS.

kaeru prints a line instead of asking "resume it?", because while a terminal restores a tab, it
sends the tab input of its own to set the shell up. Warp does, for one. A question at that
moment would read that input as the answer, and could start a session that you didn't want, or
keep the terminal's setup from reaching the shell. A command that you type once the tab is ready
can't be mistaken.

Ghostty doesn't tell a tab its id, but kaeru reads it through Ghostty's AppleScript (see
[Ghostty](#ghostty)). Windows Terminal gives a restored tab no id that kaeru can read, so for it
this isn't built, and `kaeru doctor` warns when it reopens its own tabs, because those tabs would
come back twice.

### Windows Terminal

Windows Terminal runs all of its windows and tabs in one `WindowsTerminal.exe` process. It starts
each tab's shell as a direct child of that process, and sets `WT_SESSION` and `WT_PROFILE_ID` in
the tab. Git Bash's profile is the exception: it starts a small launcher, Git's `bin\bash.exe`,
which starts the real bash, `usr\bin\bash.exe`, and waits for it. The adapter counts a shell as
a tab only when the variable is set and its parent is the terminal, or the launcher that the
terminal started, so that a shell inside another program in the tab, such as a nested shell or
an editor, isn't a tab of its own.

kaeru reopens all the tabs of a restore with one command, `wt.exe -w 0 new-tab ... ; new-tab ...`,
in the window used last. Opened one at a time, each tab would go to the window used last when
it opens, so a window that you click or tear off during the restore would get the tabs after
it. Instead, each tab that runs an agent waits before it resumes it: a second more than the tab
before it, with a line that says so, so that the agents still start one after another, as
[Asking once](#asking-once) describes. A restore whose command line would be longer than Windows
allows is split into a few commands, which run right after each other. A plain tab opens
with its profile, from `WT_PROFILE_ID`, and its folder, so that its profile starts its shell. A
tab that ran an agent starts PowerShell with `-EncodedCommand`, which goes to the folder, notes
the session (see [Agent sessions](#agent-sessions)), waits its delay and runs the agent's resume
command, so that no path needs quoting twice. When the tab's shell was bash,
it starts Git's launcher instead, next to the `usr\bin\bash.exe` that the agent note records, so
that Git Bash's environment is set up first, with kaeru's file (see
[Tabs that ran an agent in bash](#tabs-that-ran-an-agent-in-bash)).

kaeru runs the `wt.exe` next to the note's `WindowsTerminal.exe`, so that tabs come back in the
same copy of the terminal, such as a portable one. The Microsoft Store copy is in a folder that
can't be run from, so for it kaeru runs the `wt.exe` command that Windows provides.

### mintty (Git Bash)

mintty, the terminal of Git Bash, MSYS2 and Cygwin, runs each window as its own `mintty.exe`
process with one shell, so it is a single-window terminal. A window's shell is its child, which
kaeru knows from the `--parent` that the bash snippet passes (see
[Process identity](#process-identity)). mintty sets `TERM_PROGRAM=mintty`, but programs started
from a mintty window inherit that, so the adapter goes by the process tree.

kaeru reopens a window with `mintty.exe --dir <folder> -`, which starts the user's login shell in
the folder, using the `mintty.exe` from the note, or with `-e /usr/bin/bash --rcfile <file> -i`
for a window that ran an agent. For Git Bash, it also passes Git Bash's icon and taskbar group,
as Git Bash's own shortcut does, so that the window looks like Git Bash and shares its taskbar
icon, and it sets `MSYSTEM` to `MINGW64` when it isn't set, as Git Bash's launchers do, because
Git's login files need it to put Git's programs on the PATH.

A Windows program in mintty gets pipes instead of a console, so the picker can't draw there by
itself. Rust's `is_terminal` counts those pipes as a terminal, because MSYS programs can use them
as one, so kaeru asks Windows whether its input is a console. `winpty`, which Git for Windows
ships, gives a Windows program a console in mintty, so when the tab that asks is a mintty window,
`kaeru shell start` exits with code 5 instead of 3, and the snippet runs the picker through
`winpty`. A `kaeru` that you run in mintty yourself, and that can't draw, lists the waiting tabs
and says to run it through `winpty`.

### Warp

On Windows, Warp runs all of its windows and tabs in one `warp.exe` process, and starts each
tab's shell as a direct child of it. On macOS, Warp's app starts a terminal server, the same
program run as `stable terminal-server --parent-pid=<app>`, which starts the shells, and both
are named after Warp's channel, such as `stable`. So the adapter takes a program of a `Warp`
app on macOS for Warp, and the terminal server is the terminal's process in kaeru's notes. Warp
sets `TERM_PROGRAM=WarpTerminal` in the tab. It also sets
`WARP_TERMINAL_SESSION_UUID`, an id for the tab, which it keeps in its own database together
with the tab's folder, and which stays the same when Warp restores the tab after it closed or
crashed. Warp restores its tabs by itself, so kaeru resumes their agent sessions in them, as
[Terminals that restore their own tabs](#terminals-that-restore-their-own-tabs) describes, and
never reopens them. The adapter's `reopen` fails for that reason. Warp saves its tabs, and their
ids, a while after they change, so a tab opened just before a crash can come back as a new tab,
with a new id, and without its session.

Warp starts PowerShell with `-NoProfile` and a `-Command` of its own, and then sends the shell
the rest of its setup as input, which also loads your profile, and with it kaeru's line. On
Windows, Warp builds the shell's `PATH` from the one Windows keeps for the user, not from the
program that started Warp. On macOS, the shell gets the environment of the program that started
Warp, as in the other terminals there. On Linux, these facts are (verify).

How Warp ends decides whether its tabs' programs end with it, checked on Windows:

| How Warp ends | The tabs' shells and agents |
|---|---|
| You close its window, or Windows asks it to close, as at shutdown | end |
| `taskkill /F /T`, which ends Warp and everything it started | end |
| Warp crashes, or only its process is ended, as `Stop-Process` does | run on without a window, as orphans |
| The computer restarts, or you sign out | end, as every process does |

On macOS, the tabs' programs end in every case, because the terminal server ends together with
Warp's app, even when the app crashes or is ended with `kill -9`. Warp then brings back its
tabs, with the same ids, when it starts again.

### Tabs on macOS

A macOS terminal starts each tab's shell through `login`, as a login shell, which reads your
`~/.zprofile` and then `~/.zshrc` (see [Process identity](#process-identity) for how kaeru finds
the terminal past `login`). The terminals have no command-line tool that opens a tab, so their
adapters open tabs with AppleScript, through `osascript`. Each script is fixed, and the values
it needs, such as the folder, are passed to it as arguments, so that no value is ever quoted
inside a script (`terminals::applescript`). When kaeru runs in a tab of the terminal that it
opens a tab in, as the picker usually does, that terminal runs the script on itself, which
macOS allows without asking. Opening tabs of another terminal makes macOS ask you once whether
the terminal that kaeru runs in may control the other one, which Privacy and Security,
Automation, then lists.

A reopened tab starts your login shell, as the terminal's own tabs do, and kaeru types one line
into it, as if you typed it: `cd -- <folder>`, and for a tab that ran an agent, then
`&& { kaeru shell resume <agent> <id>; <resume command>; }`, which notes the session (see
[Agent sessions](#agent-sessions)) and resumes it. So the tab is set up exactly like your other
tabs, it stays one shell process from the terminal down, which kaeru finds in the process tree,
and once the agent ends, it is a shell to type in. zsh has no `--rcfile`, so the way bash tabs
come back on Windows (see [Tabs that ran an agent in bash](#tabs-that-ran-an-agent-in-bash))
doesn't work for it, and the typed line works the same in zsh and bash. It also goes into the
shell's history. For fish and PowerShell, kaeru types the same steps in their own syntax
(verify). The new tab's shell starts while the picker holds its lock, so it doesn't ask about
waiting tabs (see [Asking once](#asking-once)).

### Terminal

Terminal, the terminal that comes with macOS, runs all of its windows and tabs in one `Terminal`
process, which starts each tab's shell through `login`. It sets `TERM_PROGRAM=Apple_Terminal`
and `TERM_SESSION_ID`, an id for the tab, which Apple's `/etc/zshrc_Apple_Terminal` uses to save
each tab's history. When Terminal brings its windows back by itself, after a crash or a quit
that keeps windows, as at a restart that reopens windows, each tab keeps its id and its folder,
so kaeru resumes agent sessions in those tabs (see
[Terminals that restore their own tabs](#terminals-that-restore-their-own-tabs)). After you
quit it with Cmd+Q, it opens a new window when it starts again, and kaeru offers the tabs there.
When a tab still runs a program, Terminal asks whether to terminate it before it quits.

Terminal's AppleScript has no command that opens a tab, only `do script`, which opens a window
and types a line into its shell. So kaeru brings back each Terminal tab as a window of its own,
with the tab's line (see [Tabs on macOS](#tabs-on-macos)). When the window that showed the list
closes its shell, Terminal keeps the window open, showing that the process completed, unless
its profile closes windows when the shell exits.

### iTerm2

iTerm2 runs the shells of its tabs in a server process of its own, `iTermServer`, which iTerm2
starts. So a tab's lineage is the shell, `login`, the server, and while the iTerm2 that started
the server runs, iTerm2. The server is the terminal's process in kaeru's notes, because the tabs
live and end with it:

| What happens | The server and the tabs' programs | What iTerm2 does when it starts again |
|---|---|---|
| You close every window, and iTerm2 keeps running | the server keeps running, the tabs end | nothing |
| You quit iTerm2 | end, at once or up to about a minute later | opens a new window |
| You quit iTerm2 keeping its windows, as at a restart that reopens windows | end, or keep running for iTerm2 to take back | brings back the tabs: the ones that still run, or new shells with the same ids and folders |
| iTerm2 crashes, or only its process is ended | run on, and the server becomes a child of `launchd` | takes the running tabs back into windows |

So an agent session in iTerm2 outlives a crash of iTerm2, and kaeru has nothing to do. After a
quit, kaeru offers the tabs, and when iTerm2 brings them back itself, kaeru resumes their agent
sessions in them (see
[Terminals that restore their own tabs](#terminals-that-restore-their-own-tabs)). iTerm2 sets
`TERM_PROGRAM=iTerm.app`, `ITERM_PROFILE` and `ITERM_SESSION_ID`, such as `w0t1p0:<id>`, where
the part before the colon says where the tab is, and changes when tabs move. The id after it is
the tab id, which stays the same when iTerm2 brings the tab back.

kaeru reopens a tab with AppleScript's `create tab`, in iTerm2's current window and with the tab's
profile, or with the default profile when that profile is gone, and in a new window when iTerm2
has none or the tab starts a window. Tabs come back in their windows as Ghostty's do (see
[Ghostty](#ghostty)): each new tab's shell runs one AppleScript that lists every session's
`unique ID`, which is the tab id, with its window's `id`, and writes each tab's window into its
notes. A new window becomes iTerm2's current window, so the tabs after it join it. Asking
iTerm2 from its own tab needs no permission from macOS (verify). It then types the tab's line into the new tab with `write text` (see
[Tabs on macOS](#tabs-on-macos)). When iTerm2 asks whether to quit while a tab runs a program,
it waits for an answer before it quits.

### Ghostty

Ghostty runs all of its windows and tabs in one `ghostty` process, which starts each tab's shell
through `login`, and it sets `TERM_PROGRAM=ghostty` in the tab. It keeps running after you close
its last window. When it quits or crashes, it hangs up its tabs, and their programs end.

Ghostty brings back its own windows and tabs, with their folders, after a crash, or a quit that
keeps windows, as at a restart that reopens windows. When its `window-save-state` setting is
`always`, it does so after every quit, and when it is `never`, never. Its AppleScript gives each
window, tab and terminal an id. A terminal is a tab, or one split of a tab, and its id is a UUID
that Ghostty saves with its windows and gives the terminal again when it brings the tab back,
as Ghostty's source shows (`SurfaceView`'s `uuid`; verify on a Mac). A window's and a tab's ids
look like memory addresses, which likely change when Ghostty starts again.

Ghostty doesn't tell the tab's shell its terminal's id, and its AppleScript tells each
terminal's title and folder, but not its programs. Ghostty 1.4 adds a terminal's tty, which
would tell it directly, but 1.3 doesn't have it. So, in a new tab, `kaeru shell start` finds the
id through the title (`ghostty::probe_tab_id`): it sets the tab's title to a token that is new
each time, by writing the title's escape sequence to `/dev/tty`, runs one AppleScript that asks
Ghostty which terminal has that title, and then clears the title, which the shell's prompt sets
again. It does this before the first prompt, when nothing else sets the title, and only once
per shell. A token that no terminal or more than one shows gives no id, and `osascript` gets
two seconds at most. The note records the id as the tab's `tab_id`, and Ghostty restores its
tabs only sometimes, as Terminal and iTerm2 do, so a tab that Ghostty brings back takes over
its notes and says when an agent session waits there for `kaeru resume` (see
[Terminals that restore their own tabs](#terminals-that-restore-their-own-tabs)). Each split has
a terminal and a shell of its own, so it gets an id of its own. `kaeru resume` reads the id the
same way, and `kaeru doctor` reports Ghostty's own restore as `ok` when it can read the id, and
as a problem otherwise, with Ghostty older than 1.3, or with its AppleScript off
(`macos-applescript = false`), and then says to set `window-save-state = never`. When it can
read the ids, it also counts the open Ghostty tabs that kaeru tracks and how many have the id
in their notes, and says to run `kaeru adopt` for the others. Ghostty asking
itself needs no permission from macOS (verify).

A tab that opened before kaeru read Ghostty's ids, or that kaeru adopted, has no id in its note.
`kaeru adopt` gives each open one its id (`ghostty::probe_tab_ids_of`), the same way from
outside: `ps` names the device of the tab's shell, such as `/dev/ttys012`, which is yours, and
a title written there goes to Ghostty as the tab's own output does, also while a program such as
an agent runs in the tab. It asks one tab at a time, reads every terminal's title first, and
gives the tab back its title afterwards. A program that sets the title at the same moment, as
an agent may while it works, leaves the tab without an id, and running `kaeru adopt` again tries
once more. A program that prints at the same moment could show the token's escape sequence
mixed into its output on screen, but not in its input (verify). A Ghostty that you start from a tab of
another terminal also inherits that tab's variables, such as Terminal's `TERM_SESSION_ID`, which
Ghostty leaves as they are, so the adapter goes by `TERM_PROGRAM` and the process tree.

kaeru reopens a tab with AppleScript's `new tab`, in Ghostty's front window, or with
`new window` when Ghostty has none or the tab starts a window, and with the tab's folder as its
working directory. So that tabs come back in their windows, each Ghostty tab's notes keep the
id of its window (`window`): a new tab's shell, after it found its own id, and `kaeru adopt`
run one more AppleScript, which goes through each window's tabs, because a terminal doesn't
tell its window, and writes each tab's window into its notes
(`install::adopt::note_windows`, which iTerm2 shares, see [iTerm2](#iterm2)). The notes show the windows as they were when the last
tab opened, so a tab that you moved to another window afterwards comes back in its old one.
Window ids likely change when Ghostty starts again, so only tabs of the same Ghostty process
share a window. When kaeru reopens tabs (`tui::by_window`), it puts each window's tabs together,
in the order of each window's first tab. The first window's tabs join the front window, as tabs
without a window do, and the first tab of each other window starts a new window, which comes
to the front, so the window's next tabs join it. A window that you bring to the front while
kaeru reopens tabs gets the rest of the tabs of the window that kaeru is reopening (verify). For a
tab that ran an agent, the line that goes to the folder and resumes the session is the tab's
initial input, which Ghostty types into the new shell (see [Tabs on macOS](#tabs-on-macos)).
Ghostty has AppleScript since version 1.3, and only on macOS. Like iTerm2, Ghostty asks whether
to quit while a tab runs a program, and waits for the answer.

On Linux, Ghostty starts each tab's shell through `/bin/sh -c`, which stays as the shell's
parent, so the adapter walks past `sh` as it walks past `login` on macOS. Ghostty doesn't bring
back its tabs on Linux, and gives other programs no way to open a tab, so kaeru brings back each
Ghostty tab as a window, with `ghostty --working-directory=<folder>`, followed by `-e` and the
tab's command for a tab that ran an agent (see [Tabs on Linux](#tabs-on-linux)). Ghostty's
`window-save-state` has no effect on Linux, so `kaeru doctor` checks it only on macOS.

### Tabs on Linux

The Linux terminals start each tab's shell directly, with no `login` in between, and none of
them brings back its own tabs, so kaeru reopens them. When a terminal goes away, as when it
quits, crashes or is killed, it hangs up its tabs, and the shells and the programs in them end
at once. No terminal leaves programs running without a window, as Warp does on Windows.

A reopened tab that ran an agent starts your shell through `env`, with `KAERU_RUN` set to the
code that goes to the tab's folder, notes the session (see [Agent sessions](#agent-sessions))
and resumes it, such as
`env KAERU_RUN='cd -- /home/demo/code/api-server && { kaeru shell resume claude <id>; claude --resume <id>; }' zsh`
(`shells::shell_with_run`). `env` replaces itself with the shell, so the tab is one shell process
from the terminal down, which kaeru finds in the process tree. The shell reads your startup
files as in any other tab, and kaeru's line in them takes the variable out of the environment,
so that the agent doesn't inherit it, and runs the code at the first prompt, once the startup
files have set everything up, such as your PATH. The agent then runs in the tab's shell, with the
terminal, as if you typed the command, and when it ends, the prompt shows, which tells kaeru that
it ended. This works the same in bash, zsh and fish, which is why Linux doesn't use the way bash
tabs come back on Windows (see [Tabs that ran an agent in bash](#tabs-that-ran-an-agent-in-bash)).
`kaeru shell start` sees `KAERU_RUN` too, so the tab doesn't ask about waiting tabs. A plain tab
starts the terminal's own shell in its folder.

kaeru starts each terminal's program in a process group of its own, with no input or output
(`terminals::launch`), so that it keeps running when the picker's tab closes and its terminal
hangs up the programs that the tab started.

### GNOME Terminal

GNOME Terminal runs all of its windows and tabs in one `gnome-terminal-server` process, which
the desktop session starts through D-Bus, and which starts each tab's shell directly. Linux keeps
only the first 15 characters of a process's name, `gnome-terminal-`, so the adapter also goes by
the executable's path. The tab has `GNOME_TERMINAL_SERVICE` and `GNOME_TERMINAL_SCREEN`, an id
for the tab, which kaeru doesn't need, because GNOME Terminal doesn't bring back its tabs. kaeru
reopens a tab with `gnome-terminal --tab --working-directory=<folder>`, which asks the server
for a tab in the window that the picker runs in, followed by `--` and the tab's command for a
tab that ran an agent.

### kitty

Each `kitty` process runs its own windows and tabs, and starts each tab's shell directly. The tab
has `KITTY_PID`, the process id of its kitty, which programs started from the tab inherit, so a
shell is a tab when its parent is that kitty. kitty opens tabs for other programs only through
its remote control, which is off by default, so kaeru brings back each kitty tab as a window of
a new kitty, with `kitty --directory=<folder>`, followed by the tab's command for a tab that ran
an agent.

### WezTerm

WezTerm's GUI, `wezterm-gui`, runs the windows and tabs and starts each tab's shell directly, as
a login shell. The tab has `TERM_PROGRAM=WezTerm`, `WEZTERM_PANE`, an id for the pane, and
`WEZTERM_UNIX_SOCKET`, through which `wezterm cli` reaches the GUI. kaeru reopens a tab with
`wezterm cli --no-auto-start spawn --cwd <folder>`, which opens it in the window of the pane that
the picker runs in, followed by `--` and the tab's command for a tab that ran an agent. Outside
WezTerm, that can't reach a window, and kaeru starts the tab in a new window with
`wezterm start` instead. Without `--no-auto-start`, `wezterm cli` would start a server of its
own with no window.

## Notes on disk

Each note is a JSON file in kaeru's state folder:

- Windows: `%LOCALAPPDATA%\kaeru\notes\`
- macOS: `~/Library/Application Support/kaeru/notes/`
- Linux: `$XDG_STATE_HOME/kaeru/notes/`, usually `~/.local/state/kaeru/notes/`

A note's file name is its kind, process id and start time, such as
`shell-1234-1700000000000.json`. A shell note has a `.cwd` file next to it, where the shell keeps
its current folder. A note is written to a temporary file and then renamed, to avoid
half-written notes after a crash. Unknown fields are ignored, so that an older kaeru can read
notes from a newer one.

The state folder also holds `lock`, which lets one tab ask about waiting tabs, `kaeru.log`, and
the `run` folder, with the files that bash reads to bring back a tab with its agent session
(see [Terminals](#terminals)). kaeru deletes those files after a day.
The commands that a shell or an agent runs print nothing, so their problems go to the log.
Setting `KAERU_STATE_DIR` moves the state folder, for tests and for trying kaeru without
touching the real notes.

## Restarts and sign-outs

The single-window rule needs to know whether the computer restarted, or you signed out, since a
note was written. For that, each note stores a session id:

- Windows: an id in a volatile registry key, `HKEY_CURRENT_USER\Software\kaeru\Session`.
  Windows deletes volatile keys when you sign out or restart, which also covers Fast Startup,
  where the boot time stays the same.
- macOS and Linux: the boot time, plus the login session where there is one.

## Asking once

When tabs are waiting, the first new tab shows the picker. `kaeru shell start` takes the lock in
the state folder and marks the waiting notes as offered, to avoid two tabs that open at the same
moment both asking. It then exits with code 3, and the snippet runs `kaeru`, the picker, at the
tab's first prompt, once the profile has run. PowerShell reports how long the profiles took when
that is long, and that time would otherwise include the wait for the user. From PowerShell's
prompt function, kaeru runs as a process of its own with the console as its input and output,
because what a command in that function prints becomes the prompt. A shell that was started to run a
command, as a reopened agent tab is, never asks, and other new tabs print a one-line reminder
instead. The picker holds the same lock until it has reopened the tabs, so that a second
`kaeru` says that the list is already open elsewhere instead of reopening the same tabs, and a
new tab that opens meanwhile, such as one the picker reopens, says nothing. Running `kaeru`
shows the picker at any time. The picker shows on the terminal's
alternate screen, as full-screen programs do, so that when it closes, the terminal brings back
what the screen showed before, and nothing of the picker stays behind. Its colors are the
terminal's basic ones, which follow the user's color theme, and it uses none when `NO_COLOR` is
set.

In the picker, Space checks or unchecks the tab under the cursor, and Enter finishes, wherever the
cursor is, as in most checkbox lists. Every tab starts checked, so that Enter alone brings every tab
back, and a stray key never forgets a tab: a tab is forgotten only after Space unchecked it. The
[recently closed](#recently-closed-tabs) tabs come last and are the exception: they start unchecked,
and unchecked ones stay as they are. `a` checks or unchecks either the waiting tabs or the closed
ones, whichever the cursor is in. Enter reopens the checked tabs and forgets the other waiting ones,
and a line above the keys says first how many of each. The tabs show as a table, with a dimmed row
that names the columns, inside a frame with rounded corners that is as tall as the list needs. A
screen narrower than 40 columns or shorter than 10 lines gets no frame, so that the tabs keep that
room. The tabs' lines are fitted to the window: the terminal is named in the heading instead of on
each line when every tab ran in it, and long folders are shortened from the left, since their ends
say the most. kaeru first deletes the notes of the waiting tabs that weren't chosen. It deletes each
chosen tab's notes just before that tab opens, so that the new tab doesn't ask about them again, and
so that the tabs not opened yet keep waiting if kaeru is stopped partway. It writes back the notes
of tabs that couldn't be opened. A session that never got a message has no conversation file, so its
tab starts the agent fresh.

The tabs come back one at a time, a second apart, because every tab starts a shell and maybe an
agent, and starting them all at once can load a slower computer heavily. Windows Terminal is the
exception: its tabs open together, and their agents start a second apart (see
[Windows Terminal](#windows-terminal)). The terminal shows each
new tab as it opens, so the picker's own lines, such as `Reopening 3 of 10`, are out of sight.
So before it opens them, the picker writes the plan, each tab's number and folder, to the
`reopening` file in the state folder, and `kaeru shell start` in each new tab takes its own line
out of it, by its folder or else the first one, and prints how many tabs are back. A plan older
than two minutes counts for nothing, so that a tab opened later doesn't claim to be one of them. They come back in the
order they were first opened, by the start time of each tab's shell, or of its agent when the
shell has no note. That order is a guess at their places, not a record: Windows Terminal doesn't
tell other programs where a tab is, so a tab that the user moved comes back where it was first
opened, and tabs that one command opened together may come back in either order. A terminal
that can report its tabs' places could restore them exactly, which is why
[adding a terminal](adding-a-terminal.md) asks about it for each terminal.

When the snippet shows the picker by itself, in a new tab, it sets `KAERU_NEW_TAB` for `kaeru`.
If every chosen tab then comes back in the same copy of the terminal as that tab, `kaeru` exits
with code 4, and the snippet closes the tab, which would otherwise be one tab more than there
were. kaeru deletes that tab's note first, so that the tab isn't offered later, as a closed
single window could be. A tab where the user ran `kaeru` stays open. Through `winpty`, kaeru's
lineage doesn't lead back to the shell that asks, so it takes the shell from `KAERU_SHELL_PID`,
which the bash snippet exports.

A terminal that kaeru starts to open tabs gets neither of these variables (`launch::new_command`).
Windows Terminal gives the tabs it opens the environment of the program that asked for them, so
without that, every reopened tab would keep them: `kaeru` run there would act as the picker of a
new tab, which leaves out the recently closed tabs and can close its own tab, and an agent's hook
there could take another tab's shell from `KAERU_SHELL_PID`.

The picker's options say which kinds of tabs are offered, whether the first new tab asks, what
closing a single-window terminal means, whether tracked tabs start Codex with `--no-daemon`, and
whether resumed agent sessions keep their effort level. `o` in the picker shows them, and so does
`kaeru options`, by themselves, so that they can be changed while no tab waits. The line under
the cursor starts with `>`, on both screens, so that the cursor shows even where the terminal's
reversed colors are hard to see. The options are kept in `config.toml`, in the OS's folder
for app config, such as `%APPDATA%\kaeru\config.toml` on Windows, or in the state folder when
`KAERU_STATE_DIR` is set. When the options leave out every waiting tab, the notes are deleted,
because those tabs would never come back. The same file holds `codex-no-daemon`, which
`kaeru install` sets (see [Codex's shared server](#codexs-shared-server)).

## Setting up

`kaeru install` changes files that aren't kaeru's, so it shows each change and asks first, and
`kaeru uninstall` takes out exactly what it added. When there are two changes or more, each of
them lists them all and asks once (`install::approve`): Enter makes them all, `n` none, and `e`
asks about each, as with a single change. Both print the same checklist as `kaeru doctor`.
`kaeru uninstall` asks on its own whether to delete kaeru's notes and options, and no is the
default, because they can't be brought back. The question about Codex's `--no-daemon`, and the one about
adopting open tabs, are choices rather than setup, so they are always asked on their own.

- PowerShell profiles: the current user's console profile of Windows PowerShell, and of
  PowerShell 7 when `pwsh.exe` is on the PATH. Both are in the Documents folder that Windows
  reports, wherever it is redirected to, which is where PowerShell's `$PROFILE` points. kaeru
  adds a comment and the line `Invoke-Expression (& kaeru init powershell | Out-String)` at the
  end. It changes the file byte by byte, so that a profile saved in any code page keeps its
  encoding, and it decodes only a UTF-16 profile.
- Git Bash's `~/.bashrc`, when Git for Windows is installed, next to the `git.exe` on the PATH
  or in its default folder. `~` is `HOME` when it is set, as Git Bash takes it, and the user's
  folder otherwise. kaeru adds the same comment and the line `eval "$(kaeru init bash)"`, with
  Unix line endings, which bash needs. Git Bash starts bash as a login shell, which reads
  `~/.bash_profile` and not `~/.bashrc`, so kaeru checks that `~/.bash_profile` reads
  `~/.bashrc`, and says what to add when it doesn't. Git Bash writes such a `~/.bash_profile`
  itself when there is none.
- Agents' hook files: Claude Code's `settings.json` in its config folder (`CLAUDE_CONFIG_DIR`, or
  `~/.claude`), Codex's `hooks.json` in its home folder (`CODEX_HOME`, or `~/.codex`),
  `hooks/kaeru.json` in Copilot CLI's folder (`COPILOT_HOME`, or `~/.copilot`), Gemini CLI's
  `settings.json` in its folder (`.gemini` in `GEMINI_CLI_HOME`, or `~/.gemini`), Qwen Code's
  `settings.json` in its folder (`QWEN_HOME`, or `~/.qwen`), and `~/.gemini/config/hooks.json`,
  which Antigravity CLI shares with Antigravity's app and editor. kaeru adds a `SessionStart` hook
  that runs `kaeru hook claude`, `kaeru hook codex`, `kaeru hook copilot`, `kaeru hook gemini`,
  `kaeru hook qwen` or `kaeru hook antigravity`, in Antigravity's file in a set of hooks of its own,
  named `kaeru`. It keeps the rest of the file and its key order, also when it takes the hook out,
  and keeps a copy of the file as it was next to it. It reads a file that starts with a byte order
  mark, as Windows PowerShell writes them, and writes it back without one. Copilot CLI reads every
  `.json` file in its `hooks` folder, so its file is kaeru's own: kaeru keeps no copy of it, and
  `kaeru uninstall` deletes it. An agent whose folder doesn't exist isn't set up on the computer, so
  it gets no hook, even when the folder of its hook file doesn't exist yet. GitHub Copilot in an
  editor can make Copilot CLI's folder too, so Copilot CLI also needs its `copilot` command on the
  PATH, or kaeru's file from an earlier install. Antigravity keeps its files in Gemini CLI's folder,
  so Gemini CLI needs its `gemini` command on the PATH too, or kaeru's hook from an earlier install.
  Antigravity CLI's own folder is `~/.gemini/antigravity-cli`, which Antigravity's app and editor
  don't make (verify). Gemini CLI and Qwen Code allow comments in their `settings.json`, but kaeru
  reads only plain JSON, so it leaves a file with comments alone and says so. Gemini CLI reads its
  settings when it starts, and writes the whole file back when you change a setting in it, which
  drops a hook that was added while it ran. When Codex's `config.toml` declares hooks itself, kaeru
  asks you to add the hook there instead, because Codex warns when one folder has hooks in both
  files. Codex also writes which hooks you trust into `config.toml`, under `[hooks.state]`, which
  declares no hooks.
- kaeru's extensions for pi and Oh My Pi: `kaeru.ts` in the `extensions` folder of pi's folder
  (`PI_CODING_AGENT_DIR`, with a `~` at its start read as the home folder, or `~/.pi/agent`) and of
  Oh My Pi's, `~/.omp/agent`. Oh My Pi also uses the folder that `PI_CODING_AGENT_DIR` names, when
  it is set, and the folder of an Oh My Pi profile, but kaeru keeps that variable for pi and sets up
  neither, so that the two extensions never share one file. The file is kaeru's own: kaeru keeps no
  copy of it, and `kaeru uninstall` deletes it. A file there that doesn't name kaeru's hook command
  isn't kaeru's, and kaeru leaves it alone. When the file isn't the extension of this version of
  kaeru, `kaeru doctor` says it is older, and `kaeru install` writes it again. pi loads only some of
  the files in its `extensions` folder when the folder has an `index.ts`, an `index.js`, or a
  `package.json` that lists extensions under `pi`, so then `kaeru install` and `kaeru doctor` say to
  list kaeru's file in the `extensions` setting of pi's `settings.json`, which pi loads too.
- Codex's mode: when Codex is set up, kaeru asks whether the tabs it tracks should start Codex
  with `--no-daemon`, and keeps the answer as the `codex-no-daemon` option. The profile line
  then loads the `codex` function too, so taking the line out takes the function out.

`kaeru doctor` checks all of this: kaeru on the PATH, the profile lines, whether the tab it runs in
is tracked, the hooks and extensions, how kaeru finds the tabs of Codex sessions, and the last
problems in the log. To find its own tab in Git Bash, it skips the forked copies of bash between
itself and the shell, which have the same command line as the shell (`procs::without_forks`). It
also warns when Windows Terminal reopens its own tabs, because those tabs would come back twice. It
exits with 1 when something needs fixing. It prints the same checklist as `kaeru install`: each line
starts with a label, `ok` in green, `problem` in red, and `note` in yellow for what needs no fixing,
then the part's name in bold in a column, and then what it found, wrapped under its start when it is
longer than the terminal is wide. As in the picker, the labels have no color when `NO_COLOR` is set
or the output isn't a terminal. The last line, in the color of the outcome, says whether there are
problems, and how many. The note that Codex runs its hook only once you trust it shows until Codex's
`config.toml` records that you did, under `[hooks.state]`, by the hook's file and place (verify:
Codex doesn't document that format).

## Adopting open tabs

kaeru learns about a tab when its shell starts and runs the profile line, and about an agent
session when the session starts and runs the hook. The tabs that were open before
`kaeru install`, and the sessions in them, did neither. `kaeru adopt`, which `kaeru install`
offers as its last step, writes their notes from what can be read about them from outside. It
works the same on every OS, through sysinfo, and is tested on Windows (verify on macOS and
Linux).

- The tabs: every running PowerShell, bash, zsh or fish whose lineage makes it a tab's shell, by
  the same rule as `kaeru shell start` (`terminals::tab_of`), with its environment, which
  `SystemTable::environment` reads, since that is where the terminal's variables are, such as
  Windows Terminal's `WT_SESSION`. Windows gives the environment a process has now, and Linux
  (`/proc`) the one it started with, which holds the terminal's variables all the same, each
  only for your own processes, as the tab's shell is, and not for one that runs elevated. macOS
  gives other programs no environment at all, not even of your own processes, so there
  `adopt::tab_from_outside` tries each terminal's `TERM_PROGRAM` in turn, and the terminal
  whose processes started the shell, such as Ghostty's `login`, matches. An adopted tab on macOS
  therefore has no id from the environment, such as Terminal's `TERM_SESSION_ID` or Warp's
  `WARP_TERMINAL_SESSION_UUID`, and only Ghostty's tabs get one, from Ghostty itself. Git
  Bash's launcher only waits for the real bash, so it isn't one. A shell that has a note is
  skipped, so running it twice changes nothing more. Git Bash's own window (mintty) can't be
  adopted, because Windows doesn't record which process started its bash.
- The folder: the one the shell works in, as the OS keeps it. bash, zsh and fish keep it
  current, but PowerShell keeps its location to itself, so for PowerShell it is the folder the tab started
  in, unless an agent session runs in the tab, whose folder is then a better guess.
- Claude Code sessions: Claude Code's own list of running sessions, the files in the `sessions`
  folder of its config folder, gives each session's process, id and folder. A session is taken
  only for an interactive Claude Code process in an adopted or tracked tab, with the same id,
  that started at most a minute before the session. The list is not a documented interface, so
  a file that doesn't read is skipped.
- Codex sessions: Codex keeps each session in a file under `sessions/<year>/<month>/<day>/` in
  its home folder, named after the session's id, whose first line says where it runs and which
  program created it. kaeru reads the files of the sessions created since the oldest Codex
  window started, and of a session that a window was started with, and places each with
  `codex::window_of`, as it places a session of Codex's shared server. When a window could
  show more than one, as after `/new`, it takes the one whose file changed last. The note
  records the file, which resuming needs.

`kaeru adopt` also gives open Ghostty tabs whose notes have no id the id that Ghostty keeps
for them, as [Ghostty](#ghostty) describes.

An adopted tab's shell note has `adopted_ms`, when kaeru adopted it. An older kaeru ignores the
field. The tab is otherwise like any other: the rule decides what its note means, the picker
offers it, and `kaeru list` and the picker mark it. Its shell has no prompt function, so its
`.cwd` file never exists.

Since kaeru has no background process, it keeps adopted tabs current whenever it runs: when a
tab opens, when an agent session starts, and on `kaeru` and `kaeru list`
(`install::adopt::refresh`). It reads the folder of each adopted tab whose shell still runs, and
writes it to the note when it changed. It reads only those shells, and skips PowerShell's, so
that new tabs don't open slower. An agent session that ended while its terminal runs is deleted
as usual. What happened in an adopted tab since kaeru last ran is lost, such as a later change
of folder, or an agent session that you quit right before the terminal closed.

A running shell can't be made to run the profile line from outside, short of typing it into the
tab, which could land in a program that runs there, and a running agent reads its hooks only
when it starts. So an adopted tab is tracked fully only once you replace it with a new tab.

## Housekeeping

kaeru reviews its notes whenever it runs: when a tab opens, when an agent session starts, and on
`kaeru` and `kaeru list`. That is also when it finds out that a tab was closed. So a tab that you
closed right before the whole terminal, with nothing started in between, can be offered once.

### Recently closed tabs

A tab closed by mistake, or a whole window of them, can be brought back. The first review that
finds a tab closed writes `closed_ms`, the time of that review, into its notes. From then on the
rule takes the tab as closed, because a terminal that ends later would otherwise make it look like
a tab that went away with its terminal. A review that finds the tab's process running after all
takes `closed_ms` out again. An older kaeru ignores the field.

`kaeru list` shows these tabs under Recently closed, newest first, and `kaeru` offers them
unchecked. They never make a new tab ask, and a list that shows by itself leaves them out. The tabs
of one closed window are usually found by the same review, so they show next to each other. Bringing
back a closed window is not tested in a real terminal yet (verify).

`store::review` deletes the notes of a closed tab:

- in the next boot and sign-in session;
- when 20 tabs were closed after it (`tabs::recently_closed`), so that the state folder stays
  small;
- at once, when kaeru wouldn't bring the tab back: it isn't remembered, the options leave out its
  kind, its terminal is unknown, or its terminal always brings back its own tabs, as Warp does.

An agent's note is deleted at once when the agent ended and its shell still runs, because you quit
the agent and its tab is still open.

## Remembering

kaeru remembers every tab at first. A tab isn't remembered when you turned that off for it in
`kaeru list`, which sets `not_remembered` in its shell note, or when the folder it was last in
is one of the `never-remember` folders of the options, or inside one. An agent session isn't
remembered when its tab isn't, or when its own folder is in one of those folders. The rule is
`remember::not_remembered`, and `store::review` applies it: once a tab that isn't remembered is
gone, its notes are deleted, so that it is neither offered nor resumed, in any terminal, nor
listed as recently closed. While the tab is open, its note stays, so that
`kaeru adopt` doesn't take it on again and `kaeru list` can show it and turn remembering back
on. The flag belongs to the tab's shell: a terminal that brings the tab back by itself starts a
new shell, which kaeru remembers again. The folders are checked when the tab is gone, so a tab
that left a listed folder before is remembered.

`kaeru list` shows its screen (`tui::manage`) only where it can draw, and while it holds the
lock, so that the picker doesn't reopen a tab that the screen forgets at the same moment.
Otherwise, it only prints the list. Space writes the flag into the tab's shell note at once, and
`x` deletes a gone tab's notes at once, so leaving the screen in any way keeps every change. It
prints the list as it is when you leave, so that the terminal still shows it after the screen
closes.

## Invariants

These hold everywhere in the code. Breaking one is a bug.

- The engine never calls the OS.
- Nothing starts a process on each shell prompt.
- Agent hooks print nothing to standard output and always exit 0, to avoid breaking or
  cluttering the agent that runs them.
- kaeru never offers a tab that may still be open.
- kaeru asks before it changes a file it doesn't own, such as a shell profile or an agent's
  settings, and `kaeru uninstall` removes everything that `kaeru install` added.
- Names stored in notes (adapter ids, note kinds and field names) never change after a release.
  New fields are optional, so that older versions can still read newer notes.
- kaeru puts one command on the PATH, `kaeru`, and everything else is a subcommand, to avoid
  clashing with commands that other tools install. The one exception is the `codex` function,
  which you opt into in `kaeru install`. It only runs Codex itself, with `--no-daemon` added for
  Codex's interactive screen when Codex has that option.
- kaeru runs whenever a shell or an agent session starts, so it has to be fast. It reads process
  information from each OS's native process APIs, not from slower layers such as WMI.
