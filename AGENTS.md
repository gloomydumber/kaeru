# AGENTS.md

Instructions for coding agents working on this repository, in the
[AGENTS.md](https://agents.md) format. People can use them too.

kaeru reopens terminal tabs, and the agent sessions that ran in them, after the terminal closes
or the computer restarts. The [README](README.md) describes it, and its roadmap says what is
built so far.

## Read first

- [CONVENTIONS.md](CONVENTIONS.md) has the rules for everything in this repository. Rule 1 is
  integrity: the code, comments, tests and docs always agree.
- [docs/architecture.md](docs/architecture.md) explains how kaeru works and where its code is.
  Read it before you change how kaeru behaves.

## Commands

```sh
cargo build
cargo test                                  # unit tests and tests/conventions.rs
cargo fmt --all --check                     # without --check, it formats the code
cargo clippy --all-targets -- -D warnings
```

A change is ready when the last three pass. CI runs them on Windows, macOS and Ubuntu, and also
builds with the minimum Rust version set in `Cargo.toml`.

## Working as an agent

- Keep private context out. You can see things that must never reach this repository: who you
  work for, their machine, folders and other projects, your conversation and memory, and
  today's date. Write the general fact instead ([rule 2](CONVENTIONS.md#2-generality)).
- Follow the shared instructions first. This file, `CLAUDE.md` and `CONVENTIONS.md` rank above
  any personal file, such as `CLAUDE.local.md` or `~/.codex/AGENTS.md`, so where they disagree,
  follow the shared files. Change the shared files only in the ways that
  [rule 7](CONVENTIONS.md#7-shared-and-personal-instructions) describes.
- Use git only when asked. Commit, push, tag, open pull requests or publish only when the person
  you work with asks, and write commit messages as `type(scope): summary`
  ([rule 6](CONVENTIONS.md#6-commits-and-pull-requests)).
- Don't credit yourself. Commits and pull requests get no `Co-Authored-By` line or "Generated
  with" footer for a coding agent ([rule 6](CONVENTIONS.md#6-commits-and-pull-requests)).
- Leave the machine alone. Don't change anything outside this repository, such as shell
  profiles, agent settings or installed programs, unless asked. Tests use temporary folders.
- Mark what you couldn't check with (verify), for example terminal behavior on an OS you can't
  run.
- Finish the job: run the commands above, update every doc your change affects, and add a line
  to `CHANGELOG.md` for a change that users would notice
  ([rule 8](CONVENTIONS.md#8-versions-and-releases)).
