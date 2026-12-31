# kaeru 🐸

[![crates.io](https://img.shields.io/crates/v/kaeru)](https://crates.io/crates/kaeru)
[![License: MIT](https://img.shields.io/crates/l/kaeru)](LICENSE)

kaeru reopens your terminal tabs after the terminal closes or the computer restarts. Each tab
comes back in the folder it was in, and a tab that was running a coding agent, such as Claude
Code or Codex, comes back with the same conversation. It works with the terminal you already
use, such as Windows Terminal, iTerm2, Ghostty or GNOME Terminal, without tmux and without a
program running in the background.

To try it, [install kaeru](#install) and run `kaeru install` once. When your terminal quits or
crashes, or the computer restarts, open the terminal again: the first new tab lists the tabs that
can come back, and Enter brings them back. [How it works](#how-it-works) has the details for
each terminal.

![Windows Terminal with Claude Code, Codex and a shell in three tabs. The terminal closes and opens again, kaeru lists the tabs, and Enter brings them back with the same conversations.](docs/demo.gif)

**Status:** kaeru is in early development. It works on Windows: in Windows Terminal with
PowerShell or Git Bash, in Git Bash's own windows, and in Warp. On macOS, it works in Terminal,
iTerm2, Ghostty and Warp, with zsh. On Linux, it works in GNOME Terminal, kitty, WezTerm and
Ghostty, with bash, zsh and fish, so far as tested without a real Linux desktop. The
[roadmap](#roadmap) shows what comes next.

```
                   _..---.._                                        _..---.._
                .-'         '-.                                  .-'         '-.
              .'    .-"""-.    '.                              .'    .-"""-.    '.
             /     /       \     \                            /     /       \     \
            |     |   (O)   |     |                          |     |   (O)   |     |
             \     \       /     /                            \     \       /     /
          /   '.    '-...-'    .'                              '.    '-...-'    .'   \
         /      '-._       _.-'----------------------------------'-._       _.-'      \
        |                                                                              |
        |                                    .    .                                    |
        |      \                                                                /      |
        |       '.                                                            .'       |
         \        '-._                                                    _.-'        /
          \           '''---...__________________________________...---'''           /
           '.                                                                      .'
             '-._                                                              _.-'
                 '''---...____________________________________________...---'''
~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~
```

The name is Japanese. kaeru can be written 帰る, "to go home", 返る, "to return to how it was",
or 蛙, "frog". In Japan, a frog charm is a wish for a safe return.

## Why kaeru

A terminal closes more often than you plan: an update restarts the computer, the terminal
crashes, or you quit it by accident. With one tab, that costs a few seconds. With ten tabs in
different projects, several of them running coding agents in the middle of long conversations,
it costs much more: you have to remember which folders were open, open each one again, and find
out which conversation belonged to which project.

Some terminals bring back their own tabs, but that doesn't solve it:

- It depends on the terminal. Each one restores tabs in its own way, in its own cases, and often
  only when a setting is on. Some bring back tabs after a crash but not after you quit, or the
  other way around.
- Many terminals don't restore tabs at all. Each terminal has its own design, and some leave
  this out on purpose, to stay small and fast. That is a fair choice, so it may never come to
  them.
- A terminal that restores its tabs brings back at most the folder and the text on the screen.
  The program that ran there is gone, so an agent tab comes back as an empty prompt, and the
  conversation, with everything the agent knew about your work, stays behind.
- Your terminal can change. If you use more than one terminal, or switch to a new one, you have
  to learn and set up its restore all over again.

kaeru solves this outside the terminal, so it works the same way everywhere:

- It brings back agent sessions, not only tabs. Each agent tab comes back with the same
  conversation, resumed with the agent's own command, so you continue where you stopped.
- It works in many terminals, shells and systems, with the same list and the same keys.
- It brings back only what you lost. A tab you closed yourself stays closed unless you ask for it;
  only the tabs that went away with their whole terminal are offered again, and you choose which
  ones come back.
- It stays out of your way. There is no program running in the background: a line in your shell
  profile and a hook or an extension in each agent tell kaeru what it needs, and it keeps small
  notes on disk.
- It works with the terminal you already like. Where a terminal restores its own tabs, kaeru
  leaves the tabs to it and only resumes the agent sessions in them.

## How it works

When you open your terminal again, the first new tab lists the tabs that were open:

```
╭──────────────────────────────────────────────────────────────────────────────╮
│ 🐸 kaeru: 4 tabs of Windows Terminal can come back                           │
│                                                                              │
│       Name         Session       Last used        Folder                     │
│  Agent sessions (2)                                                          │
│ > [x] api-server   Claude Code   40 minutes ago   ~\code\api-server          │
│   [x] mobile-app   Codex         2 hours ago      ~\code\mobile-app          │
│  Shells (2)                                                                  │
│   [x] web-ui       PowerShell    5 minutes ago    ~\code\web-ui              │
│   [ ] ~            PowerShell    1 day ago        ~                          │
│                                                                              │
│  <enter> reopen 3, forget 1                                                  │
│  <up/down> move   <space> check   <a> check all   <esc> later   <o> options  │
╰──────────────────────────────────────────────────────────────────────────────╯
```

Every tab starts checked, so pressing Enter brings them all back. Each checked tab opens again in
its folder, in the terminal it came from, and agent sessions are resumed with the agent's own
command, such as `claude --resume <id>` or `codex resume <id>`, at the effort level they used
last. To leave a tab out, move the
cursor, marked with `>`, to it and press Space to uncheck it. The line above the keys says how
many tabs Enter reopens and forgets. `a` checks or clears every tab at once. Press Esc to decide
later, or `o` for the [options](#options). Run `kaeru` to see the list again at any time.

The time on each line is when the tab was last used: when its agent's conversation last changed,
or when its shell last showed a prompt. When all the tabs ran in one terminal, the heading names
it; otherwise, each line does. Long folders are shortened from the left to fit the window.

The tabs come back one at a time, about a second apart, so that a slower computer doesn't have
to start every shell and agent at once. In Windows Terminal, the tabs open together, so that
they all go to the same window even if you click another one meanwhile, and their agent
sessions resume a second apart. Each tab that comes back says how many are back, such as
`kaeru: 3 of 10 tabs are back`, and the last one says that's all of them, so you know when to
start typing. They come back in the order they were first opened. A
tab you moved by dragging it comes back where it was first opened, not where you moved it,
because Windows Terminal doesn't tell other programs where its tabs are. When the list showed
up by itself in a new tab, that tab closes once the others are back, so that you end up with the
tabs you had.

kaeru only offers tabs by itself when they went away together with their whole terminal, for
example when the terminal crashed or the computer restarted. A tab you closed yourself isn't one
of them. If you closed it by mistake, or a whole window, run `kaeru`: it lists the last 20 closed
tabs under Recently closed, unchecked. Check the ones you want with Space and press Enter. kaeru
keeps them until you restart the computer or sign out. Warp's tabs aren't listed.

To choose what kaeru keeps, run `kaeru list` in a terminal. It shows every tab that kaeru tracks. On
an open tab, Space turns remembering off or on: a tab that kaeru doesn't remember, such as a quick
`ssh` session, isn't offered once it is gone, and its agent session isn't resumed. On a tab that
waits to come back, or that you closed, `x` forgets it. Tabs in the folders of the `never-remember`
option, by default `~/.ssh`, are never remembered. When you leave with `q`, `kaeru list` prints the
list, which also shows which open tabs aren't remembered. When its output isn't a terminal, it only
prints the list.

Git Bash's own windows (mintty) have no tabs: each window is a terminal of its own. So by default,
kaeru brings them back after a restart or sign-out, and treats a window that you closed as a closed
tab. The options can make it offer closed windows too. Each one comes back as a window in its
folder, and the list shows in the first new Git Bash window.

Warp brings back its own tabs and their folders, but not the agent sessions in them. So kaeru
doesn't list Warp's tabs. Instead, a tab that Warp brought back says that it had a session:

```
kaeru: this tab had a Claude Code session. To resume it here, run kaeru resume.
```

Run `kaeru resume` in that tab to continue the session there. kaeru doesn't ask "resume it?"
when the tab opens, because Warp is still setting the tab up then, and could answer the
question by accident.

On macOS, Terminal and iTerm2 bring back their own tabs only sometimes, such as after a crash or a
restart that reopens windows. Their tabs that come back say the same, and kaeru reopens the others.
So does Ghostty, from version 1.3 on, where kaeru asks Ghostty which tab is which. For Ghostty tabs
that were open before kaeru 0.1.10, run `kaeru adopt` once in any tab with a plain prompt, which
asks Ghostty about them too. When kaeru reopens Ghostty or iTerm2 tabs from several windows, each
window's tabs come back together: the first window's in the window where you ran `kaeru`, and each
other window's in a new window. With an older Ghostty, `kaeru doctor` asks you to set
`window-save-state = never` in Ghostty's config, which leaves bringing back tabs to kaeru.

On Linux, GNOME Terminal and WezTerm bring back tabs as tabs of the window that shows the list.
kitty and Ghostty don't let other programs open tabs, so there each tab comes back as a window.

When Warp crashes on Windows, the programs in its tabs keep running without a window. Then the
tab says that its session still runs without a window, and `kaeru resume` ends that hidden
session first and resumes it in the tab.

The details are in [docs/architecture.md](docs/architecture.md).

## Install

Pick your system below. Each one takes three steps: install kaeru, run `kaeru install` once,
and check the setup with `kaeru doctor`. You don't need Rust for any of them.

### Windows

kaeru works in Windows Terminal with PowerShell or Git Bash, in Git Bash's own windows, and in
Warp.

1. Install kaeru. Run this in PowerShell:

   ```powershell
   powershell -ExecutionPolicy Bypass -c "irm https://github.com/gloomydumber/kaeru/releases/latest/download/kaeru-installer.ps1 | iex"
   ```

   It downloads `kaeru.exe` from the latest
   [release](https://github.com/gloomydumber/kaeru/releases), puts it in `.cargo\bin` in your
   home folder, and adds that folder to your PATH. Or, with [Scoop](https://scoop.sh):

   ```powershell
   scoop bucket add gloomydumber https://github.com/gloomydumber/scoop-bucket
   scoop install gloomydumber/kaeru
   ```

2. Open a new tab and run `kaeru install`. It adds a line to your PowerShell profile, and to
   Git Bash's `~/.bashrc` when you have Git Bash, and sets up your agents, as
   [What kaeru install does](#what-kaeru-install-does) describes.
3. Open a new tab and run `kaeru doctor`. It checks the setup and says what to fix.

### macOS

kaeru works in Terminal, iTerm2, Ghostty and Warp, with zsh and fish.

1. Install kaeru with [Homebrew](https://brew.sh):

   ```sh
   brew install gloomydumber/tap/kaeru
   ```

   Or, without Homebrew, run this in a terminal:

   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf https://github.com/gloomydumber/kaeru/releases/latest/download/kaeru-installer.sh | sh
   ```

   It downloads `kaeru` from the latest [release](https://github.com/gloomydumber/kaeru/releases)
   and puts it in `~/.cargo/bin`, which it adds to your PATH.
2. Open a new tab and run `kaeru install`. It adds a line to `~/.zshrc`, and to fish's
   `config.fish` when you have fish, and sets up your agents, as
   [What kaeru install does](#what-kaeru-install-does) describes.
3. Open a new tab and run `kaeru doctor`. It checks the setup and says what to fix.

### Linux

kaeru works in GNOME Terminal, kitty, WezTerm and Ghostty, with bash, zsh and fish.

1. Install kaeru. Run this in a terminal:

   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf https://github.com/gloomydumber/kaeru/releases/latest/download/kaeru-installer.sh | sh
   ```

   It downloads `kaeru` from the latest [release](https://github.com/gloomydumber/kaeru/releases)
   and puts it in `~/.cargo/bin`, which it adds to your PATH. Or, with
   [Homebrew](https://brew.sh):

   ```sh
   brew install gloomydumber/tap/kaeru
   ```

2. Open a new tab and run `kaeru install`. It adds a line to `~/.bashrc`, `~/.zshrc` and fish's
   `config.fish`, for the shells you have, and sets up your agents, as
   [What kaeru install does](#what-kaeru-install-does) describes.
3. Open a new tab and run `kaeru doctor`. It checks the setup and says what to fix.

### Other ways to install

- With Rust, on any system: `cargo install kaeru --locked` builds it.
- Download the archive for your system from the
  [release page](https://github.com/gloomydumber/kaeru/releases), and put `kaeru` or
  `kaeru.exe` in any folder on your PATH.

### What kaeru install does

To learn about your tabs, kaeru needs two things. `kaeru install` lists the changes it would
make and asks once whether to make them all, or answer `e` to decide on each one:

- the line in your shell's startup file, which tells kaeru about each new tab and keeps track
  of its folder;
- a `SessionStart` hook for each agent you use, Claude Code, Codex, Copilot CLI, Gemini CLI, Qwen
  Code and Antigravity CLI, or an extension of kaeru's own for pi and Oh My Pi, which tells kaeru
  which conversation runs in which tab. It keeps a copy of each agent's file as it was. For Copilot
  CLI, the hook is a file of its own, `hooks/kaeru.json` in Copilot CLI's folder, so there is
  nothing to copy, and `kaeru uninstall` deletes it. kaeru adds it when the `copilot` command is on
  your PATH, because Copilot in an editor can make that folder too. In the same way, it adds Gemini
  CLI's hook when the `gemini` command is on your PATH, because Antigravity keeps its files in
  Gemini CLI's folder too. Antigravity CLI's hook goes in `~/.gemini/config/hooks.json`, which
  Antigravity's app and editor read too, so they run kaeru's hook as well, and kaeru ignores their
  conversations. pi and Oh My Pi run extensions instead of hooks, so kaeru writes its own,
  `kaeru.ts`, in their `extensions` folders: `~/.pi/agent/extensions`, or the one in the folder that
  `PI_CODING_AGENT_DIR` names, and `~/.omp/agent/extensions`. `kaeru uninstall` deletes it, and when
  a newer kaeru comes with a newer extension, `kaeru doctor` says so and `kaeru install` updates it.

If you use Codex, it also asks whether the tabs it tracks should start Codex with
`--no-daemon`. Otherwise Codex runs its sessions in a shared background server, which hides
which tab a session runs in, so kaeru has to work that out from when and where the session
started. Codex's remote control needs that server, so the sessions started this way can't use
it.

Last, when tabs are already open, it asks whether to track them too. Their shells started
before the line was there, so without this, kaeru can't bring them back until you replace them
with new tabs. You can also do this later with `kaeru adopt`.

If you use Codex, start it once afterwards. It asks about the new kaeru hook: trust it, because
Codex runs a new hook only after you trust it. Codex's `/hooks` lists it too. Codex runs the
hook at a session's first message, so kaeru learns about a Codex session once you sent one;
until then, its tab comes back as a plain shell. Claude Code and Qwen Code run their hooks as
soon as they start.
Copilot CLI also runs its hook at a session's first message, for a new session and for one that
you resume, so its tab comes back as a plain shell until then too. A session that kaeru resumes
doesn't wait for the hook: the tab that kaeru reopens notes the session as it resumes it.

Gemini CLI runs its hook as soon as it starts, but only in a folder that you trust, so in other
folders its tab comes back as a plain shell. Set up kaeru while Gemini CLI isn't running:
Gemini CLI writes back its whole settings file when you change a setting in it, and that drops
a hook that was added while it ran.

Antigravity CLI runs its hook at a new conversation's first message, so its tab comes back as a
plain shell until then (verify).

pi and Oh My Pi run kaeru's extension as soon as a session starts, and again when you switch to
another session in them, such as with `/new` or `/resume`, so kaeru follows the session that each
tab shows (verify).

## Commands

| Command | What it does |
|---|---|
| `kaeru` | Shows the tabs that are waiting to come back and the ones you closed recently, and reopens the ones you pick. |
| `kaeru list` | Shows the tabs that kaeru tracks: the open ones, the ones waiting to come back, and the ones you closed recently. In a terminal, you can turn remembering off for an open tab, and forget one that is gone. |
| `kaeru install` | Sets kaeru up, as [What kaeru install does](#what-kaeru-install-does) describes. |
| `kaeru adopt` | Tracks the tabs that were open before kaeru was set up, and the Claude Code and Codex sessions in them, without changing the tabs. On macOS, it also asks Ghostty for the ids of its open tabs that kaeru doesn't have yet. |
| `kaeru doctor` | Checks the setup, and says what to fix. |
| `kaeru options` | Shows the options, and lets you change them. `o` in the list shows them too. |
| `kaeru resume` | Resumes the agent session that ran in this tab, in a terminal that brought the tab back by itself, such as Warp. |
| `kaeru uninstall` | Takes out everything that `kaeru install` added. Like `kaeru install`, it lists the changes and asks once, and prints a line for each part. It can also delete kaeru's notes and options. |

kaeru learns less about an adopted tab than about a new one, because it reads the tab from
outside. It updates the tab's folder whenever kaeru runs, such as when you open a new tab, so a
folder you went to after that is missed. Windows PowerShell and PowerShell 7 don't tell other
programs when you change folders, so a PowerShell tab comes back in the folder it started in, or
in the folder of the agent session that ran in it. kaeru finds a Codex session's tab from when
and where the session started, so it skips a session when two Codex windows could show it. On
macOS, an adopted tab of Terminal, iTerm2 or Warp has no tab id, so after a crash it can come
back twice, once from the terminal and once from the list, and Warp's tab doesn't resume its
session by itself. `kaeru list` and the list mark adopted tabs. A new tab that replaces one is tracked fully.

`kaeru --help` lists them too. The line in your profile, the agents' hooks and extensions and the
tabs that kaeru reopens run four more commands for you, so you never need to type them:
`kaeru init`, `kaeru shell start`, `kaeru shell resume` and `kaeru hook`.

## Options

Run `kaeru options` to see and change them, or press `o` in the list. In Git Bash's own window,
run `winpty kaeru options`, because the list needs a Windows console there. They are kept in
`%APPDATA%\kaeru\config.toml` on Windows, in
`~/Library/Application Support/kaeru/config.toml` on macOS, and in `~/.config/kaeru/config.toml`
on Linux.

| Option | In `config.toml` | Default | What it does |
|---|---|---|---|
| Offer tabs that ran an agent session | `offer-agents` | on | Lists tabs where an agent session, such as Claude Code, ran. |
| Offer tabs that ran only a shell | `offer-shells` | on | Lists plain shell tabs too. |
| Show this list in the first new tab | `ask-on-start` | on | Opens the list by itself after the terminal closed. When it's off, a new tab only says how many tabs wait, and you run `kaeru` to see them. |
| Offer Git Bash windows that you closed | `single-window-close` | `"forget"` | What closing a Git Bash window (mintty) means. `"forget"`: you closed it on purpose, like a tab, so kaeru lists it under Recently closed. `"offer"`: it is offered the next time, like a terminal that closed. |
| Start Codex with `--no-daemon` in the tabs that kaeru tracks | `codex-no-daemon` | set by `kaeru install` | Runs Codex sessions in their tab, so that kaeru knows exactly where each one is. It applies to tabs opened after the change. |
| Resume agent sessions at the effort level they used last | `keep-effort` | on | Brings a Claude Code or Codex session back at the effort level of its last answer, such as `max`, which the agent doesn't keep by itself when it resumes a session: `claude --resume <id> --effort max`. When it's off, or kaeru can't read the level, the session comes back at your agent's default level, as Copilot CLI, Gemini CLI, Qwen Code and Antigravity CLI sessions always do. pi and Oh My Pi bring a session back at its last level by themselves. Resuming at the level isn't tested with a real agent yet (verify). |
| (only in `config.toml`) | `never-remember` | `["~/.ssh"]` | Folders whose tabs kaeru never brings back, nor their agent sessions: a tab last in one of them, or in a folder inside one, is forgotten once it is gone. `~` stands for your home folder. Set it to `[]` to remember every folder. |

## Tips

Ways to get what kaeru doesn't do yet.

- Windows Terminal split panes: kaeru brings back the work of each pane, but as a tab of its
  own, because it doesn't know the layout yet. To join a tab back into another tab as a pane, go
  to it, open the command palette with Ctrl+Shift+P, type `move pane`, and choose the entry
  `Move pane` with the tab index of the other tab. What runs in it, such as a resumed agent
  session, keeps running.
- Tab names: a name that you give a tab in the terminal, such as with Rename tab in Windows
  Terminal, doesn't come back, because the terminal doesn't share it with the programs in the
  tab. To give a tab with an agent session a name that comes back, name the session in the agent
  instead, with `/rename` in Claude Code. The agent shows that name as the tab's title when kaeru
  resumes the session. A tab renamed in the terminal keeps its name and ignores the agent's.
  Codex's way of naming a session works the same way (verify).

## Roadmap

kaeru is built in milestones. Each milestone is finished and tested before the next one starts.

| Milestone | Scope | Status |
|---|---|---|
| M0 | Foundation: project layout, docs and CI | done |
| M1 | Windows Terminal and PowerShell, Claude Code and Codex, the picker | done |
| M2 | Git Bash (mintty) and bash | done |
| M3 | Warp: resume agent sessions in the tabs that Warp brings back | done |
| M4 | macOS: Terminal, iTerm2 and Ghostty, with zsh | done |
| M5 | Linux: GNOME Terminal, kitty, WezTerm and Ghostty, with bash, zsh and fish | done, tested without a real Linux desktop (verify) |
| M6 | The list and messages: easier to read and use, on Windows first, then macOS and Linux | done, tested on Windows and macOS; Linux not yet on a real desktop (verify) |
| M7 | Popular add-ons of each shell and terminal, one at a time, such as Oh My Zsh, Powerlevel10k, Oh My Posh and starship, and tmux: its sessions come back with their windows and panes after a restart, with each pane's agent session resumed | in progress: Powerlevel10k's instant prompt works with kaeru, and so do starship and Oh My Posh in PowerShell and bash, set up before or after kaeru's line |

`kaeru adopt` is tested on Windows. On macOS and Linux it is built on the same process information,
but not yet tested on a real Mac or Linux desktop (verify). It doesn't find Copilot CLI, Gemini CLI,
Qwen Code, Antigravity CLI, pi or Oh My Pi sessions yet. A Copilot CLI session's tab comes back once
the session gets a message after kaeru is set up, a Gemini CLI, Qwen Code, pi or Oh My Pi session's
tab once the agent starts again in it, and an Antigravity CLI session's tab once a new conversation
in it gets its first message.

Copilot CLI sessions are built on the same hook as Claude Code's. kaeru reads Copilot CLI's hook
input and finds its process on macOS, but bringing a session back in a real terminal tab is not
tested yet on any system (verify).

Gemini CLI, Qwen Code and Antigravity CLI sessions are built from the agents' documentation, and
from the source of Gemini CLI and Qwen Code, and not yet tested with the agents themselves (verify).
kaeru doesn't learn about a session that you switch to with Gemini CLI's `/resume`, because Gemini
CLI doesn't run its hook then, so the tab comes back with the session that it started with. In the
same way, it doesn't learn about an Antigravity CLI conversation that you resume yourself, with
`agy --conversation`, `agy -c` or `/resume`.

pi and Oh My Pi sessions are built from the agents' source, and not yet tested with the agents
themselves (verify). kaeru sets up Oh My Pi in `~/.omp/agent`, not in the folder of an Oh My Pi
profile, nor in the one that `PI_CODING_AGENT_DIR` names.

Later: the classic Windows console, more agents, re-running the command a tab was running, the
terminals' own split panes, more package managers (such as winget, which is in review), and a
documentation site, built with Starlight or Vocs (not decided yet).

## Contributing

Bug reports, questions and ideas help as much as code. To report a bug or ask for a feature,
[open an issue](https://github.com/gloomydumber/kaeru/issues/new/choose). To ask a question or
talk about an idea, start a [discussion](https://github.com/gloomydumber/kaeru/discussions).

To test kaeru on a system where it isn't tested yet, or to work on the code, see
[CONTRIBUTING.md](CONTRIBUTING.md).

[![Contributors](https://contrib.rocks/image?repo=gloomydumber/kaeru)](https://github.com/gloomydumber/kaeru/graphs/contributors)

## License

kaeru is released under the [MIT license](LICENSE).

kaeru is an independent project. It is not affiliated with or endorsed by Anthropic, OpenAI,
Microsoft, or the makers of any terminal it supports.
