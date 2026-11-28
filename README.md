# kaeru 🐸

kaeru reopens your terminal tabs after the terminal closes or the computer restarts. Each tab
comes back in the folder it was in, and a tab that was running a coding agent, such as Claude
Code or Codex, comes back with the same conversation.

The name is Japanese. kaeru can be written 帰る, "to go home", 返る, "to return to how it was",
or 蛙, "frog". In Japan, a frog charm is a wish for a safe return.

**Status:** kaeru is in early development and doesn't work yet. This README describes what is
being built, and the [roadmap](#roadmap) shows what is done.

## How it works

When you open your terminal again, the first new tab lists the tabs that were open:

```
 🐸 kaeru: 4 tabs were open when your terminal closed

  Agent sessions
   [x] api-server   Claude Code   40 minutes ago   ~/code/api-server   Windows Terminal
   [x] mobile-app   Codex         2 hours ago      ~/code/mobile-app   Windows Terminal
  Shells
   [x] web-ui       PowerShell                     ~/code/web-ui       Windows Terminal
   [ ] ~            bash                           ~                   Git Bash

  space toggle   a all   enter reopen   n later   x forget   o options
```

Press Enter, and each selected tab opens again in its folder, in the terminal it came from.
Agent sessions are resumed with the agent's own command, such as `claude --resume <id>` or
`codex resume <id>`. The tabs you didn't select are forgotten. Press `n` to decide later, `x` to
forget them all, or `o` for the options. Run `kaeru` to see the list again at any time.

A tab you closed yourself is not offered again. kaeru only brings back tabs that went away
together with their whole terminal, for example when the terminal crashed or the computer
restarted.

To learn about your tabs, kaeru needs two things, and `kaeru install` sets up both:

- a line in your shell profile, which tells kaeru about each new tab and keeps track of its
  folder;
- a hook for each agent you use, which tells kaeru which conversation runs in which tab.

The details are in [docs/architecture.md](docs/architecture.md).

## Roadmap

kaeru is built in milestones. Each milestone is finished and tested before the next one starts.

| Milestone | Scope | Status |
|---|---|---|
| M0 | Foundation: project layout, docs and CI | done |
| M1 | Windows Terminal and PowerShell, Claude Code and Codex, the picker | in progress |
| M2 | Git Bash (mintty) and bash | planned |
| M3 | Warp | planned |
| M4 | macOS: Terminal, iTerm2 and Ghostty, with zsh | planned |
| M5 | Linux: GNOME Terminal, kitty, WezTerm and Ghostty, with bash, zsh and fish | planned |

Later: the classic Windows console, more agents (such as Gemini CLI), re-running the command a
tab was running, split panes, and package managers (winget, Scoop and Homebrew).

## Contributing

Please read [CONVENTIONS.md](CONVENTIONS.md) first. [AGENTS.md](AGENTS.md) lists the build and
test commands. It is written for coding agents, but it works just as well for people.

- [Adding a terminal](docs/adding-a-terminal.md)
- [Testing](docs/testing.md)

## License

kaeru is released under the [MIT license](LICENSE).

kaeru is an independent project. It is not affiliated with or endorsed by Anthropic, OpenAI,
Microsoft, or the makers of any terminal it supports.
