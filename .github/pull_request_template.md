<!--
Thanks for the pull request. The rules for this repository are in CONVENTIONS.md:
https://github.com/gloomydumber/kaeru/blob/master/CONVENTIONS.md

- The title follows Conventional Commits, such as `fix(terminals): reopen kitty tabs as windows`,
  because it becomes the commit message when the pull request is squash-merged (rule 6).
- One pull request makes one logical change.
- No line credits a tool, such as a Co-Authored-By line for a coding agent (rule 6).
- A change to AGENTS.md, CLAUDE.md or CONVENTIONS.md needs an issue first, unless you're a
  maintainer or a collaborator (rule 7).

The checkboxes at the end are steps that every pull request takes, so you can check them all.
Anything that depends on the change goes in the two sections above them.
-->

## What changes and why

<!-- Link the issue it closes, if there is one, such as: Closes #12 -->

## How you checked it

<!-- The system, terminal and shell you tried it in, and what you did. Mark what you couldn't check on a real machine with (verify). -->

## Before review

- [ ] `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass.
- [ ] This pull request updates everything the change would otherwise make untrue: comments, docs, tests, `--help` text and the roadmap, and `CHANGELOG.md` for a change that users would notice.
