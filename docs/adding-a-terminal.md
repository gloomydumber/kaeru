# Adding a terminal

A terminal adapter teaches kaeru about one terminal app. The `TerminalAdapter` trait in
[src/terminals/mod.rs](../src/terminals/mod.rs) defines it, and its doc comments are the exact
contract. In short, an adapter answers eight questions:

1. Is this shell running in me? `find` gets the shell's environment variables and its process
   lineage (the shell first, then its parent, and so on), and returns the terminal's process if
   it is there.
2. What is my shape? `shape` is `Tabs` if one app process hosts many tabs, or `SingleWindow` if
   each window is its own process with one shell.
3. How do I open tabs? `reopen` gets the tabs to open (title, folder, profile, shell, and what
   to run in it, which for bash comes as a file for `bash --rcfile`) and opens them, in one
   window when possible, each after the tabs already there. A tab that resumes an agent session
   runs `kaeru shell resume` first, which notes the session for the new tab, and then the
   agent's resume command. `launch::command` gives the command that starts the tab's shell with
   both, as the example adapter uses it.
   It also gets the terminal's executable from the notes, so that the tabs come back in the same
   copy of the terminal. kaeru calls it once per tab, in the order the tabs were first opened,
   with a pause between, so that many tabs don't load the computer all at once, unless the
   terminal opens tabs together (question 8).
4. Does a tab keep its id when I restore my own session? `tab_id` returns that id. It is
   optional.
5. Which of my profiles does this tab use? `profile` returns it, for terminals that have
   profiles. It is optional too.
6. Does a Windows program in my tabs get a console? `gives_a_console` says no for mintty, so
   that the picker draws through `winpty` there. It is optional, and yes by default.
7. Do I reopen my own tabs, with the same `tab_id`? `restores_its_own_tabs` says `Always` for
   Warp, so that kaeru leaves the tabs to the terminal and resumes their agent sessions in them,
   and `Sometimes` for iTerm2, which brings its tabs back only after some ways of closing, so
   that kaeru also reopens the tabs that iTerm2 didn't bring back, as
   [the architecture](architecture.md#terminals-that-restore-their-own-tabs) describes. It is
   optional, and `Never` by default.
8. Do I put each new tab in the window used last? `opens_tabs_together` says yes for Windows
   Terminal. kaeru then gives `reopen` all the tabs of a restore at once, so that a window you
   click meanwhile can't draw the later tabs into it, and sets each tab's `delay_s`, a second
   more for each tab that runs something, for the tab to wait before it runs it, so that the
   agents still start one after another. It is optional, and no by default.

`id` is the adapter's name in notes, and `name` is what the picker shows.

## Steps

1. Research the terminal with the checklist below, and add what you found to the table at the
   end of this page.
2. Copy [src/terminals/example.rs](../src/terminals/example.rs) to
   `src/terminals/<terminal>.rs`. It is a complete adapter with tests, and it is compiled with
   the rest of the code, so it always matches the trait. Put OS-specific parts behind
   `#[cfg(target_os = "...")]`.
3. Add the adapter to `terminals::all()`.
4. Adapt the tests, with made-up data only:
   - `find` with a fake lineage (`procs::fake::FakeTable`), shaped like the real process tree;
   - the command that `reopen` runs, for folders with spaces, quotes and non-ASCII characters.
     Build the command in a pure function and test that function, and keep the code that
     launches it thin. Start the terminal's program with `launch::new_command`, which leaves out
     kaeru's own variables, so that the tabs it opens don't inherit them.
5. Add a manual checklist to [testing.md](testing.md), and update the
   [roadmap](../README.md#roadmap).

## Research checklist

- Process tree, from the terminal down to the shell:
  - Windows: `Get-CimInstance Win32_Process | Select ProcessId, ParentProcessId, Name, CommandLine`
  - macOS and Linux: `ps -axo pid,ppid,lstart,comm`
- Environment variables that the terminal sets in the shell, such as `TERM_PROGRAM` or
  `WT_SESSION`.
- Shape: tabs in one process, or one process per window? Does the app keep running after its
  last window closes? (This is common on macOS.)
- Opening tabs from outside: a command-line tool, a URI scheme, AppleScript, D-Bus, or a config
  file. Can it open several tabs in one window, and run a command in the new tab?
- Session restore: does the terminal reopen its own tabs, and does a restored tab keep an id?
- Tab order: can another program read where each tab is? kaeru brings tabs back in the order
  they were first opened, because Windows Terminal can't tell it, so a tab that the user moved
  comes back where it was first opened. A terminal that reports tab positions would let kaeru
  restore moved tabs too. Write what you find in the table, for every terminal, so that kaeru
  can use the best that each terminal offers.
- Permissions: macOS asks the user to allow controlling other apps (Automation) the first time.

## What we know about each terminal

A row marked (verify) comes from documentation and hasn't been checked on a real machine yet.

| Terminal | OS | Shape | Process to look for | Hints in the shell | Opening tabs | Tab positions |
|---|---|---|---|---|---|---|
| Windows Terminal | Windows | tabs; all windows in one process | `WindowsTerminal.exe`, the parent of each tab's shell | `WT_SESSION`, `WT_PROFILE_ID` | `wt.exe -w 0 new-tab -p <profile> -d <dir> <command>`. A portable copy has its own `wt.exe` next to `WindowsTerminal.exe` | not readable by other programs, so tabs come back in the order they were opened |
| Git Bash (mintty) | Windows | single window | `mintty.exe`, the shell's MSYS parent, which Windows doesn't record | `TERM_PROGRAM=mintty` (inherited by programs started from it), `MSYSTEM` | `mintty.exe --dir <dir> -`, or `-e <program> <arguments>` to run a program | no tabs; each window stands alone |
| Warp | Windows, macOS; Linux (verify) | tabs; all windows in one process; restores its own tabs with the same `WARP_TERMINAL_SESSION_UUID` | `warp.exe`, the parent of each tab's shell; on macOS, Warp's terminal server, `stable terminal-server`, a program of `Warp.app` | `TERM_PROGRAM=WarpTerminal`, `WARP_TERMINAL_SESSION_UUID` | kaeru doesn't open tabs, because Warp restores them; launch configurations through a `warp://` link exist (verify) | Warp keeps them in its own database, which kaeru doesn't need |
| Terminal | macOS | tabs; all windows in one process; keeps running after the last window closes; restores its own tabs, with the same ids, after a crash or a quit that keeps windows | `Terminal`, above the shell's `login` | `TERM_PROGRAM=Apple_Terminal`, `TERM_SESSION_ID` | AppleScript `do script`, which opens a window and types a line; no command opens a tab | readable through AppleScript: each window's tabs, with their ttys |
| iTerm2 | macOS | tabs; the shells run in a server process, which outlives a crash of iTerm2 together with them; restores its tabs, with the same ids, after a quit that keeps windows | `iTermServer-<version>`, above the shell's `login` | `TERM_PROGRAM=iTerm.app`, `ITERM_SESSION_ID` (`w0t1p0:<id>`), `ITERM_PROFILE` | AppleScript `create tab with profile`, then `write text` | readable through AppleScript: each window's tabs, in order |
| Ghostty | macOS, Linux | tabs; all windows in one process; on macOS, restores its own tabs after a crash, unless `window-save-state = never`, and gives the shell no id for them, so kaeru reads the terminal's id through AppleScript, by the tab's title; on Linux, doesn't restore them | `ghostty`, above the shell's `login` on macOS, and above `/bin/sh -c` on Linux | `TERM_PROGRAM=ghostty`, `GHOSTTY_RESOURCES_DIR`, `GHOSTTY_SURFACE_ID` on Linux | on macOS, AppleScript `new tab` with a surface configuration, which sets the working directory and the initial input, since Ghostty 1.3, and its command-line tool can't open windows; on Linux, `ghostty --working-directory=<dir> -e <command>` opens a window, and nothing opens a tab | readable through AppleScript on macOS: each window's tabs and terminals, with their ids, titles and working directories; a terminal's id stays the same when Ghostty brings the tab back (verify) |
| GNOME Terminal | Linux | tabs; all windows in one `gnome-terminal-server`, which D-Bus starts; doesn't restore its tabs | `gnome-terminal-server` (named `gnome-terminal-` in the process table), the parent of each tab's shell | `GNOME_TERMINAL_SERVICE`, `GNOME_TERMINAL_SCREEN`, `VTE_VERSION` | `gnome-terminal --tab --working-directory=<dir> -- <command>`, in the window of the tab it runs in | not needed |
| kitty | Linux | tabs; each `kitty` process has its own windows; doesn't restore its tabs | `kitty`, the parent of each tab's shell, whose id is `KITTY_PID` | `KITTY_PID`, `KITTY_WINDOW_ID`, `TERM=xterm-kitty` | `kitty --directory=<dir> <command>` opens a window; `kitty @ launch --type=tab` only with remote control on, which is off by default | not needed |
| WezTerm | Linux | tabs; all windows in one `wezterm-gui`; doesn't restore its tabs | `wezterm-gui`, the parent of each tab's shell, which it starts as a login shell | `TERM_PROGRAM=WezTerm`, `WEZTERM_PANE`, `WEZTERM_UNIX_SOCKET` | `wezterm cli --no-auto-start spawn --cwd <dir> -- <command>`, in the window of the pane it runs in; `wezterm start --cwd <dir>` opens a window | not needed |
