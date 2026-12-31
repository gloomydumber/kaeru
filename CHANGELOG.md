# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/2.0.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html), as rule 8 of
[CONVENTIONS.md](CONVENTIONS.md) describes.

## [Unreleased]

## [0.1.21] - 2026-12-31

### Added

- Gemini CLI and Qwen Code sessions come back in their tabs, as Claude Code, Codex and Copilot
  CLI sessions do. `kaeru install` adds kaeru's hook to the agent's `settings.json`, for Gemini
  CLI when the `gemini` command is on your PATH. This is not yet tested with the agents
  themselves.
- Antigravity CLI sessions come back in their tabs too. `kaeru install` adds kaeru's hook to
  `~/.gemini/config/hooks.json` when Antigravity CLI's own folder, `~/.gemini/antigravity-cli`,
  exists. This is not yet tested with Antigravity CLI itself.
- pi and Oh My Pi sessions come back in their tabs too. They run extensions instead of hooks, so
  `kaeru install` writes an extension of kaeru's own, `kaeru.ts`, in the agent's `extensions`
  folder, `~/.pi/agent/extensions` or `~/.omp/agent/extensions`, and `kaeru doctor` says when it
  is missing or older than kaeru. This is not yet tested with the agents themselves.

### Fixed

- `kaeru install`, `kaeru uninstall` and `kaeru doctor` read an agent's hook file that starts with a
  byte order mark, as Windows PowerShell writes them. `kaeru install` used to leave such a file
  alone.
- `kaeru uninstall` keeps the order of the other keys in an agent's hook file when it takes
  kaeru's hook out.

## [0.1.20] - 2026-12-28

### Added

- kaeru can be installed with Homebrew on macOS and Linux, with
  `brew install gloomydumber/tap/kaeru`, and each release updates it.

### Fixed

- In PowerShell, a prompt theme that your profile sets up after kaeru's line, such as starship or
  Oh My Posh, no longer turns off kaeru's part of the prompt. Before, kaeru missed what happened
  in such tabs: the list didn't open by itself after the terminal closed, a tab came back in the
  folder where it started, and an agent session that had ended could be offered again.
- A Codex session that kaeru brought back is no longer lost when the terminal closes again before
  you send it a message. Codex tells kaeru about a session only at its first message, so the tab
  came back as a plain shell. Now the tab that kaeru reopens notes the session itself as it
  resumes it, for every agent, and so does `kaeru resume`.

## [0.1.19] - 2026-12-24

### Fixed

- `cargo install kaeru --locked` no longer warns about yanked dependencies. kaeru now uses
  serde 1.0.230 and pin-project-lite 0.2.19, because serde 1.0.229 (with serde_core and
  serde_derive) and pin-project-lite 0.2.18 were yanked from crates.io.

## [0.1.18] - 2026-12-24

### Fixed

- A Claude Code session comes back at its effort level even when its conversation ends with a
  message that Claude Code wrote by itself, such as "No response requested." or a notice that a
  usage limit was reached. Before, such a session came back at Claude Code's default level.

## [0.1.17] - 2026-12-19

### Added

- Claude Code and Codex sessions come back at the effort level they used last, such as `max`,
  instead of the agent's default level. kaeru reads the level from the end of the conversation
  file and adds it to the resume command, such as `claude --resume <id> --effort max`. The new
  `keep-effort` option, on by default, turns this off. Resuming at the level isn't tested with a
  real agent yet (verify).

## [0.1.16] - 2026-12-18

### Added

- Copilot CLI sessions: kaeru learns about them from Copilot CLI's `SessionStart` hook and resumes
  them with `copilot --resume <id>`. `kaeru install` adds the hook as a file of its own in
  Copilot CLI's `hooks` folder when the `copilot` command is on the PATH, and `kaeru uninstall`
  deletes it. Bringing a session back in a real terminal tab is not tested yet (verify).

- Tabs and windows that you closed by mistake can come back: `kaeru` and `kaeru list` show the
  last 20 closed tabs under Recently closed, until you restart the computer or sign out. They
  start unchecked, and kaeru never offers them by itself. Bringing back a closed window is not
  tested in a real terminal yet (verify).

### Changed

- In Windows Terminal, kaeru opens all the restored tabs at once, in the window used last, and
  each tab with an agent session waits a second longer than the one before it to resume it, with
  a line that says so. Before, a window that you clicked or tore off during the restore got the
  tabs that opened after it.

### Fixed

- In a tab that kaeru reopened, for example in Windows Terminal, `kaeru` acted like the list that
  a new tab shows by itself, and could close its own tab after bringing the others back. The
  terminals that kaeru starts no longer pass kaeru's own variables to the tabs they open.
- With the `codex-no-daemon` option on, `codex` works again with a Codex older than 0.156, which
  stopped at the unknown `--no-daemon`. kaeru adds it only when Codex lists it in its help, and
  `kaeru doctor` says when your Codex lacks it.

## [0.1.15] - 2026-12-06

### Fixed

- In zsh with Powerlevel10k's instant prompt, kaeru's messages no longer cause a warning about
  console output during zsh initialization, and the list of waiting tabs and a resumed agent
  session at a tab's first prompt show and take keys. kaeru shows its messages at the first
  prompt.

## [0.1.14] - 2026-12-04

### Changed

- `kaeru uninstall` lists the changes it would make and asks once whether to make them all, as
  `kaeru install` does, and prints a line for each part, with a colored label.

### Fixed

- iTerm2 tabs from several windows come back in their own windows, as Ghostty's do since 0.1.13,
  instead of all in iTerm2's current window. Tabs that are already open learn their window when
  the next tab opens, or when you run `kaeru adopt`.

## [0.1.13] - 2026-12-04

### Changed

- On the screen of `kaeru list`, a key that does nothing on the tab under the cursor is gray, such
  as `x` on an open tab.

### Fixed

- Ghostty tabs from several windows come back in their own windows on macOS, instead of all in
  one window. Tabs that are already open learn their window when the next tab opens, or when
  you run `kaeru adopt`.

## [0.1.12] - 2026-12-03

### Added

- `kaeru list` in a terminal shows a screen where Space turns remembering off or on for an open
  tab, and `x` forgets a tab that waits to come back. A tab that kaeru doesn't remember isn't
  offered once it is gone, and its agent session isn't resumed. When you leave, it prints the
  list, which marks the open tabs that kaeru doesn't remember.
- The `never-remember` option lists folders whose tabs kaeru never brings back, nor their agent
  sessions. It starts with `~/.ssh`.
- `kaeru install` lists the changes it would make and asks once whether to make them all.
  Answer `e` to decide on each one, as before.
- The `kaeru` list shows the tabs as a table, with a row that names the columns, inside a frame.
- `kaeru adopt` says when it asks Ghostty for the ids of tabs, which takes a moment for each.
- `kaeru doctor` and `kaeru install` print the names of the parts in bold, and their last line in
  color. `kaeru doctor` says how many problems it found.

### Fixed

- `kaeru adopt`'s lines about Ghostty's ids no longer have a gap of spaces in the middle.

## [0.1.11] - 2026-12-03

### Added

- On macOS, `kaeru doctor` counts the open Ghostty tabs that kaeru tracks, and says how many
  have Ghostty's id and whether to run `kaeru adopt` for the others.

### Fixed

- On macOS, `kaeru adopt` now finds the open tabs of Ghostty, Terminal, iTerm2 and Warp. macOS
  doesn't give other programs a shell's environment, so it found none before, and now it
  recognizes a tab by the processes that started its shell.
- `kaeru adopt` says "1 tab now has Ghostty's id" for one tab, instead of "1 tab now have".

## [0.1.10] - 2026-12-03

### Added

- On macOS, `kaeru adopt` asks Ghostty for the ids of its open tabs whose notes have none, such
  as tabs opened before 0.1.9, also while an agent runs in them. With the id, kaeru resumes the
  tab's session when Ghostty brings the tab back, instead of offering the tab again.

## [0.1.9] - 2026-12-02

### Added

- On macOS, kaeru resumes agent sessions in the tabs that Ghostty 1.3 or later brings back by
  itself, as it does for Terminal and iTerm2, so you can keep Ghostty's own restore on. kaeru
  asks Ghostty which tab is which through its AppleScript, by briefly setting a new tab's title.

### Fixed

- `kaeru doctor` no longer says that Ghostty's config sets `window-save-state` to `default`
  when the config doesn't set it at all.

## [0.1.8] - 2026-12-02

### Added

- `kaeru adopt` tracks the tabs that were open before kaeru was set up, and the Claude Code and
  Codex sessions in them, so that they can come back too. `kaeru install` offers it as its last
  step. kaeru reads these tabs from outside, so it knows less about them; the README says what.
  It is tested on Windows, and not yet on a real Mac or Linux desktop.

### Fixed

- When kaeru reopens tabs, each reopened tab says how many are back, such as
  `kaeru: 3 of 10 tabs are back`, and the last one says that's all of them. The terminal shows
  each new tab as it opens, so the same count in the list's tab was out of sight.

## [0.1.7] - 2026-12-01

### Changed

- `kaeru install` starts with a tadpole that turns into kaeru's frog, drawn at 20 frames a second.
  Any key skips to the end, except in Git Bash's own window, where it plays to the end. Without
  colors, or where the terminal is too small, the frog is drawn in characters as before.
- `kaeru install` prints one line for each part it sets up, with a colored label as in
  `kaeru doctor`: `ok` when it was set up already, `added` or `skipped` after it asks, and a
  summary at the end. Its questions are shorter, with paths starting at `~`.
- The list of tabs that can come back: Enter reopens the checked tabs wherever the cursor is,
  Space checks or unchecks the tab under it, and the cursor starts on the first tab. The keys
  line names the arrow keys. The heading names the terminal when every tab ran in one, instead
  of every line. Long folders are shortened from the left to fit the window, and shell tabs
  show when their prompt last showed.
- The options screen also has `codex-no-daemon`, and names the single-window option after Git
  Bash.
- `kaeru doctor` prints the same checklist as `kaeru install`, with each part's name in a
  column and long lines wrapped under their start. The note about trusting Codex's hook shows
  only until Codex trusts it, and the note for a doctor run inside an agent says how to check
  the tab.
- `kaeru list` lists the tabs that their terminal brought back by itself, where `kaeru resume`
  continues their sessions, apart from the tabs waiting to come back, and fits its lines to the
  window.

## [0.1.6] - 2026-12-01

### Added

- fish: `kaeru init fish` prints the snippet for fish 3.1 and later, and `kaeru install` adds
  `kaeru init fish | source` to `config.fish` when fish is installed. On Linux, `kaeru install`
  also adds bash's line to `~/.bashrc`.
- Linux: kaeru tracks the tabs of GNOME Terminal, kitty, WezTerm and Ghostty, in bash, zsh and
  fish, and after the terminal closes, it reopens them in their folders, with their agent
  sessions resumed. GNOME Terminal and WezTerm get them back as tabs, and kitty and Ghostty as
  windows, because those don't let other programs open tabs. A reopened tab starts your shell,
  which runs the resume command at its first prompt, from the `KAERU_RUN` variable.
- Release binaries for Linux, for x86-64 and ARM64, which the shell installer installs.

### Changed

- `kaeru doctor` shows its labels in color: `ok` in green, `problem` in red and `note` in
  yellow, unless `NO_COLOR` is set or the output isn't a terminal.

## [0.1.5] - 2026-12-01

### Added

- zsh: `kaeru init zsh` prints the snippet for `~/.zshrc`, and `kaeru install` adds it on macOS
  and Linux.
- Terminal on macOS: kaeru tracks its tabs, and after you quit Terminal, it reopens them, each
  as a window in its folder, with its agent session resumed. When Terminal brings windows back
  by itself, as after a crash or a restart that reopens windows, a tab that had an agent
  session says so, and `kaeru resume` continues the session there.
- iTerm2 on macOS: kaeru tracks its tabs, and after you quit iTerm2, it reopens them, each in its
  folder and with its agent session resumed. When iTerm2 brings tabs back by itself, as after a
  restart that reopens windows, a tab that had an agent session says so, and `kaeru resume`
  continues the session there. When iTerm2 crashes, its tabs and their sessions keep running,
  and iTerm2 takes them back when it starts again.
- Ghostty on macOS: kaeru tracks its tabs, and after Ghostty quit or crashed, it reopens them,
  each in its folder and with its agent session resumed. Ghostty brings back its own tabs after
  a crash too, without saying which they are, so `kaeru doctor` asks you to set
  `window-save-state = never` in Ghostty's config.
- Warp on macOS: kaeru tracks its tabs, and resumes their agent sessions in the tabs that Warp
  brings back, as on Windows.
- Release binaries for macOS, for Apple silicon and Intel Macs, with an installer script that
  puts `kaeru` in `~/.cargo/bin`.

### Fixed

- bash: the prompt saves the tab's folder also when the `noclobber` option is on.
- macOS: kaeru follows a tab's processes past `login`, which runs as root and which terminals
  start each tab's shell with, up to the terminal. Before, it stopped at `login`.

## [0.1.4] - 2026-12-01

### Fixed

- `kaeru resume` runs the session's resume command in the tab's shell, as if you typed it, and
  exits, so that no kaeru process waits while the session runs. Before, updating kaeru failed
  on Windows while a resumed session was open, because the waiting kaeru kept its file in use.
  Open shells get this with their next start.

## [0.1.3] - 2026-12-01

### Added

- Warp: kaeru tracks Warp's tabs, and when Warp brings a tab back by itself after it closed,
  crashed or the computer restarted, the tab says that it had an agent session, and the new
  `kaeru resume` continues the session there. Warp's tabs aren't listed, because Warp brings
  them back itself. When Warp crashes on Windows, the session keeps running without a window;
  the tab says so, and `kaeru resume` ends the hidden session before it resumes it.

## [0.1.2] - 2026-11-30

### Added

- bash: `kaeru init bash` prints the snippet for `~/.bashrc`, so that bash tabs in Windows
  Terminal, such as Git Bash's, are tracked and come back like PowerShell tabs.
- Git Bash windows (mintty): kaeru tracks them, and brings them back as windows in their
  folders. mintty windows are single windows, so by default a window you close is forgotten,
  and windows come back after a restart or sign-out. In mintty, the picker draws through
  `winpty`, which Git for Windows ships.
- Agent sessions in bash tabs and Git Bash windows come back too: the tab starts bash, which
  reads your login files, resumes the session in its folder, and stays a bash to type in. This
  includes Claude Code run through `winpty`, as Git Bash windows often need.
- `kaeru install` adds kaeru's line to Git Bash's `~/.bashrc` when Git for Windows is
  installed, and `kaeru uninstall` takes it out. `kaeru doctor` checks it, and that
  `~/.bash_profile` reads `~/.bashrc`.
- `kaeru options` shows the options and lets you change them at any time, not only from the
  list when tabs are waiting. The README lists every option with its default.
- In the list and the options, the line under the cursor starts with `>`, so that the cursor
  shows even when the terminal's highlight is hard to see.

## [0.1.1] - 2026-11-30

### Fixed

- A tab whose agent session ended before the terminal closed comes back as a plain shell, in
  its last folder, instead of resuming the session. The PowerShell prompt now marks when it
  last showed, which tells kaeru the session ended.
- Two lists open at once, such as the one a new tab shows and one you run with `kaeru`, could
  reopen the same tabs twice. Now the second says the list is already open in another tab.
- `kaeru install` and `kaeru uninstall` write through a profile or settings file that is a
  symbolic link, as in many dotfiles setups, instead of replacing the link with a plain file.
- A tab that couldn't be reopened keeps waiting with the folder it was last in, not the one
  it started in.
- A list with more tabs than the window has rows scrolls, so that the line the cursor is on, and
  the Done line with the keys below it, stay in view.
- `kaeru uninstall` finds kaeru's lines in a profile that an editor saved with a UTF-8 byte
  order mark in front of them, and kaeru no longer edits a UTF-16 big-endian profile, which it
  would have damaged; it asks you to add its line yourself.

## [0.1.0] - 2026-11-30

### Added

- PowerShell tabs in Windows Terminal are tracked. Add
  `Invoke-Expression (& kaeru init powershell | Out-String)` to your PowerShell profile, and
  `kaeru list` shows the open tabs and the ones waiting to come back, one line per tab.
- Claude Code sessions are linked to their tabs, through a `SessionStart` hook in Claude Code's
  settings that runs `kaeru hook claude`. A session comes back in the folder it started in,
  even when Claude Code changed folders while it ran.
- Codex sessions are linked to their tabs the same way, through a `SessionStart` hook in Codex's
  `hooks.json` that runs `kaeru hook codex`. The next time Codex starts, it asks you to trust
  the hook, and it runs the hook once you do. When Codex's shared background server runs the
  hook, kaeru finds the session's window from the session's id, when it was created and its
  folder, and links nothing when it can't be sure.
- The picker. When Windows Terminal closed with tabs open, the first new tab lists them at its
  first prompt, once the profile has run, and `kaeru` lists them at any time. The list shows on a screen of its own, and your terminal's
  screen comes back as it was once you choose. Its last line, Done, reopens the checked tabs in
  Windows Terminal, each in its folder, resumes their Claude Code or Codex sessions, and forgets
  the unchecked ones, and it says first how many of each. Its options say which kinds of tabs
  are offered and whether the first new tab asks. It uses colors unless `NO_COLOR` is set.
  Each section shows how many tabs it has, and `a` checks or clears them all. The tabs come
  back one at a time, a second apart, in the order they were first opened, and a new tab that
  only showed the list closes once they are back.
- `kaeru install` greets you with kaeru's frog and sets kaeru up: the line in your PowerShell
  profiles, and a hook for Claude Code and Codex. It asks before each change and keeps a copy of each agent's file. It also
  offers to start Codex with `--no-daemon` in the tabs that kaeru tracks, so that kaeru knows
  exactly which tab each Codex session is in.
  `kaeru uninstall` takes it all out again, and `kaeru doctor` checks the setup, including
  whether Windows Terminal reopens its own tabs, which would bring them back twice.

### Changed

- Building kaeru needs Rust 1.89 or newer.

[Unreleased]: https://github.com/gloomydumber/kaeru/compare/v0.1.21...HEAD
[0.1.21]: https://github.com/gloomydumber/kaeru/compare/v0.1.20...v0.1.21
[0.1.20]: https://github.com/gloomydumber/kaeru/compare/v0.1.19...v0.1.20
[0.1.19]: https://github.com/gloomydumber/kaeru/compare/v0.1.18...v0.1.19
[0.1.18]: https://github.com/gloomydumber/kaeru/compare/v0.1.17...v0.1.18
[0.1.17]: https://github.com/gloomydumber/kaeru/compare/v0.1.16...v0.1.17
[0.1.16]: https://github.com/gloomydumber/kaeru/compare/v0.1.15...v0.1.16
[0.1.15]: https://github.com/gloomydumber/kaeru/compare/v0.1.14...v0.1.15
[0.1.14]: https://github.com/gloomydumber/kaeru/compare/v0.1.13...v0.1.14
[0.1.13]: https://github.com/gloomydumber/kaeru/compare/v0.1.12...v0.1.13
[0.1.12]: https://github.com/gloomydumber/kaeru/compare/v0.1.11...v0.1.12
[0.1.11]: https://github.com/gloomydumber/kaeru/compare/v0.1.10...v0.1.11
[0.1.10]: https://github.com/gloomydumber/kaeru/compare/v0.1.9...v0.1.10
[0.1.9]: https://github.com/gloomydumber/kaeru/compare/v0.1.8...v0.1.9
[0.1.8]: https://github.com/gloomydumber/kaeru/compare/v0.1.7...v0.1.8
[0.1.7]: https://github.com/gloomydumber/kaeru/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/gloomydumber/kaeru/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/gloomydumber/kaeru/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/gloomydumber/kaeru/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/gloomydumber/kaeru/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/gloomydumber/kaeru/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/gloomydumber/kaeru/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/gloomydumber/kaeru/releases/tag/v0.1.0
