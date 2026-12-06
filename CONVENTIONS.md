# Conventions

These rules apply to everything in this repository: code, comments, tests, docs, commit
messages, branch names, pull requests and issues. They apply to everyone who writes any of it,
people and coding agents alike.

Rule 1, integrity, comes first. Every other rule, and every file, follows it.

## 1. Integrity

The code, its comments, the tests and the docs agree with each other and with what kaeru
actually does.

- Each fact is written in one place. Anywhere else, give at most a one-line summary and a link.
  For example, the exact rule for tabs is `decide` in `src/engine/rules.rs`, and
  `docs/architecture.md` explains it. The README roadmap is the only place that tracks what is
  built.
- A change updates everything it would otherwise make untrue in the same commit: comments,
  docs, tests, `--help` text and the roadmap.
- Only true things are written. A doc says whether it describes the design or what is built. A
  fact that hasn't been checked on a real machine is marked (verify). A command that isn't
  built yet says so when you run it.
- When two places disagree, find out which one is right and fix the other. Don't add a third
  version.
- The docs can be behind the code, but they don't drift from it. Being behind means that
  something built isn't described yet, which is normal for a while, because docs follow the
  code. Drift means that a doc says something that is no longer true, such as an option that was
  renamed or a step that changed. Drift is removed as soon as it is found, and a change that
  would cause it updates the docs in the same commit, as the rule above says.
- When a program can check a rule, a test checks it. `tests/conventions.rs` checks the rules
  listed at the end of this page, and CI runs it with the other tests.

## 2. Generality

The repository is public and meant for everyone, so nothing in it is about one person, one
machine or one moment.

- No personal data: no names or usernames (except the project's own account in LICENSE and in
  links), email addresses, home folders, machine names, real project names, session or
  conversation ids, keys or tokens.
- No incidents. Don't write what happened to someone, or when. Write the rule or the fact that
  came out of it, together with its reason, in the form "X, to avoid Y" or "X, so that Y". For
  example, not "On [date], a crash left a broken note", but "Notes are written to a temporary
  file and then renamed, to avoid half-written notes after a crash".
- No dates, except the copyright year in LICENSE and release dates in a changelog.
- Examples are clearly made up, such as `~/code/api-server`, `C:\Users\demo\code\mobile-app` and
  `00000000-0000-4000-8000-000000000001`.
- Code finds paths, usernames and settings at run time. Nothing machine-specific is written
  into it.
- Personal notes and machine-specific setup stay outside the repository, or in a file that
  `.gitignore` ignores, such as `CLAUDE.local.md` (rule 7).
- `.gitignore` holds only what every contributor wants ignored: GitHub's templates named at its
  top, unchanged, and files that kaeru's own build creates. The templates include the ones for
  Windows, macOS and Linux, so that nobody commits files that their OS creates, such as
  `Thumbs.db` or `.DS_Store`. Files that your editor creates, such as `.vscode/`, go in your
  global ignore file (by default `~/.config/git/ignore`), as git's documentation recommends, so
  that `.gitignore` doesn't need a template for every editor.

## 3. Rust code

kaeru follows the common Rust conventions, so that it reads like most Rust code.

- Formatting is what `cargo fmt` produces with its default settings, which follow the
  [Rust Style Guide](https://doc.rust-lang.org/style-guide/). There is no `rustfmt.toml`.
- Names follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/naming.html):
  `UpperCamelCase` for types, traits and enum variants, `snake_case` for functions, methods,
  modules, fields and variables, and `SCREAMING_SNAKE_CASE` for constants and statics. An
  acronym counts as one word (`Uuid`, not `UUID`). Conversions are named `as_...`, `to_...` and
  `into_...`, and getters have no `get_` prefix.
- `cargo clippy --all-targets -- -D warnings` passes. A lint is silenced with
  `#[expect(lint, reason = "...")]`, not with `#[allow]`, so that the compiler reports the
  attribute once it is no longer needed.
- Errors are returned with `?` and `anyhow`, with context added where it helps whoever reads the
  message. Code outside tests doesn't call `unwrap()`, and it calls `expect()` only with a
  message that says why the value can't be missing.
- `unsafe` is used only in the thin layer that calls the OS, and every `unsafe` block has a
  `// SAFETY:` comment that explains why it is sound.
- Decisions are pure functions over plain data, and the code that calls the OS stays thin, so
  that every decision can be tested with made-up input.
- OS-specific code is behind `#[cfg(target_os = "...")]`. Everything else builds and is tested
  on every OS.
- Unit tests are in a `tests` module at the end of the file they test. A test's name says what
  it checks, as a sentence: `a_tab_closed_while_its_terminal_runs_is_closed`.
- New dependencies are well known and widely used, and the pull request says why they are
  needed.
- The code keeps the [invariants](docs/architecture.md#invariants) of the architecture
  document.

## 4. Comments

Comments follow the comment guidelines of the Rust Style Guide:

- Line comments (`//`), not block comments (`/* */`), with one space after the `//`.
- Complete sentences that start with a capital letter and end with a period. A short note at
  the end of a line of code can be a fragment, such as `.skip(1) // the shell itself`.
- At most 80 characters per comment line, not counting the indentation.
- The same plain punctuation as the docs (rule 5).

What comments say:

- Why the code does something, not what it does. The code already says what.
- No commented-out code. A `TODO` comment names an issue, such as `// TODO(#12): ...`, so that
  unfinished work is tracked in one place.

Doc comments also follow
[RFC 1574](https://rust-lang.github.io/rfcs/1574-more-api-documentation-conventions.html):

- `///` for items, and `//!` only for modules. Doc comments go before attributes.
- Every type, trait and function outside tests has a doc comment, and so does every field or
  variant whose name doesn't say everything. Trait implementations don't repeat the trait's
  docs.
- The first line is a one-sentence summary. A function's summary is in the third person
  ("Returns the ..."), and a type's summary says what it is ("A process, identified by ...").
- When a function's errors or panics aren't clear from its summary, an `# Errors` or
  `# Panics` section describes them. Every `unsafe fn` has a `# Safety` section.
- In `src/main.rs`, the doc comments of commands and arguments are their `--help` text. They
  are short phrases without a final period, like the help of `cargo` and `git`.

## 5. Docs

- Plain, short sentences that are easy for non-native readers, addressed to "you". The READMEs
  of ripgrep and zoxide are good models for the tone.
- Plain punctuation: commas, periods, colons, semicolons and parentheses. No em dashes, en
  dashes, middle dots, bullet characters, ellipsis characters or arrows, and no bold for
  emphasis in running text.
- Key names are written as words, such as Cmd+Q or Ctrl+C, not as symbols. When a shortcut
  differs between systems, each one is given: Cmd+Q on macOS, Alt+F4 on Windows.
- Agents and terminals are described in general, with specific ones as examples, such as "an
  agent session (such as Claude Code or Codex)".
- Commands are written in backticks, such as `kaeru list`, so that the checks can find them.
- `README.md` is for users, `docs/` explains the design to contributors, and `AGENTS.md` has
  the commands for anyone who works on the code.

### Preparing for the documentation site

A documentation site for users is planned, once most of the roadmap is built. It will be built
with Starlight or Vocs, which is not decided yet. Until then, the docs are written so that they
can move to the site without being rewritten:

- A way to get what kaeru doesn't do yet, such as joining tabs back into split panes by hand,
  goes in the Tips section of `README.md`, as one short item that names the terminal or shell,
  so that it isn't lost. Each item stays true: it is marked (verify) until it is checked, and it
  is taken out when kaeru does the job itself, because it would drift otherwise (rule 1).
- Text that differs by system says so per system (Windows, macOS, Linux), so that the site can
  show it as tabs.
- When the site comes, it becomes the user guide, with the tips and the long parts of the
  README. The README keeps what kaeru is, how to install it, and a link to the site, and
  `docs/` stays for contributors. Each fact is still in one place (rule 1), and the checks of
  `tests/conventions.rs` are extended to the site's pages when it comes.

## 6. Commits and pull requests

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/),
so that the history shows what kind of change each commit is and whether it breaks anything.
Each commit is one logical change, and the first line of its message looks like
`feat(terminals): add the mintty adapter`.

- The first line is the type, an optional scope in parentheses, a colon, a space and a
  summary, at most 72 characters in all, so that it shows in full on GitHub.
- The summary is in the imperative ("add", not "added"), starts with a lowercase letter and has
  no period at the end.
- The scope names the part of kaeru that changes: a folder of `src/`, such as `engine` or
  `terminals`, or a doc, such as `readme` or `conventions`.
- After a blank line, the body says what changed and why, in lines of at most 72 characters.
- A breaking change, as rule 8 defines it, has a `!` before the colon, such as `feat(install)!:`,
  and ends with a `BREAKING CHANGE:` line that says what users have to do. The `!` says that
  the change breaks something for users. It doesn't mean that a fix is urgent.

The type is one of the eleven that `@commitlint/config-conventional` lists, the set that the
Conventional Commits specification points to:

| Type | For |
|---|---|
| `feat` | a new feature that users notice |
| `fix` | a bug fix that users notice |
| `docs` | docs only |
| `style` | formatting only, such as `cargo fmt`, with no change in behavior |
| `refactor` | a code change that neither fixes a bug nor adds a feature |
| `perf` | a change that makes kaeru faster |
| `test` | new or changed tests |
| `build` | the build or the dependencies, such as `Cargo.toml` and `Cargo.lock` |
| `ci` | the CI workflows |
| `chore` | anything else that doesn't change kaeru or its tests, such as `.gitignore` |
| `revert` | undoing an earlier commit, with that commit's first line as the summary |

- A `feat` or `fix` commit, or one with `!`, adds its line to `CHANGELOG.md` (rule 8).
- A pull request's title follows the same format, because it becomes the commit message when
  the pull request is squash-merged.
- Commit messages, branch names, pull requests and issues are public, so rule 2 applies to them.
- Commits and pull requests are credited to the people who make them. They have no lines that
  credit a tool, such as a `Co-Authored-By` line for a coding agent or a "Generated with"
  footer.
- A pull request is merged only when CI passes.

## 7. Shared and personal instructions

`AGENTS.md`, `CLAUDE.md` and this file are the shared instructions. Everyone who works on kaeru,
people and coding agents alike, follows them, so they change only in the ways below.

- To change a shared file, first open an issue that says what should change and why. Once there
  is agreement, open a pull request that links to it. The pull request is merged only after a
  maintainer approves it.
- Maintainers and collaborators can skip the issue and open the pull request directly, saying in
  it what changes and why. Maintainers run the project and merge pull requests. Collaborators
  are contributors with at least five merged pull requests whom a maintainer has invited to that
  role. A collaborator's pull request still needs a maintainer's approval.
- Keep your own instructions in a personal file that isn't committed and adds to the shared
  ones, such as `CLAUDE.local.md` for Claude Code, or `~/.codex/AGENTS.md`, which Codex reads
  in every project.
- A personal file comes under the shared files. It can add your own preferences, such as the
  language your agent answers in, but it can't change or loosen anything in the shared files.
  Where the two disagree, the shared files win.
- Don't put an `AGENTS.override.md` in this repository. Codex reads it instead of the
  `AGENTS.md` in the same folder, so it would replace the shared instructions instead of adding
  to them.

## 8. Versions and releases

kaeru uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html) the way Cargo applies it,
and keeps its changelog in the [Keep a Changelog](https://keepachangelog.com/en/2.0.0/) format.

- The version is written only in `Cargo.toml`, and it changes only in a release. Everything
  else, such as `kaeru --version`, reads it from there.
- The version describes what users and their setups rely on: the commands and their options,
  the profile line and hooks that `kaeru install` sets up, the config file, and the notes on
  disk. A breaking change makes one of them stop working, for example a removed option, or notes
  that the new version can't read.
- Before 1.0.0, a breaking change raises the minor number (0.1.3 to 0.2.0), and any other change
  raises the patch number (0.1.3 to 0.1.4), because Cargo treats the left-most non-zero number
  as the major one. From 1.0.0 on, a breaking change raises the major number, a new feature the
  minor number, and a fix the patch number.
- `CHANGELOG.md` lists every change that users would notice, under the six headings of Keep a
  Changelog: Added, Changed, Deprecated, Removed, Fixed and Security. The pull request that makes
  a change adds its line under Unreleased, so that the changelog never has to be written from
  memory.
- `Cargo.lock` is committed, and CI builds with `--locked`, so that a release uses the
  dependency versions that were tested.
- `rust-version` in `Cargo.toml` is the oldest Rust that builds kaeru, and CI checks it. Raising
  it is listed in the changelog.

A maintainer makes a release in four steps:

1. A pull request titled `chore: release 0.2.0` sets the version in `Cargo.toml`, updates
   `Cargo.lock`, and moves the Unreleased lines of `CHANGELOG.md` under the new version and the
   release date.
2. Once it is merged, the resulting commit on `master` is tagged `v0.2.0`, and the tag is pushed.
   Tags are never moved or deleted. A broken release is fixed by a new release, yanked from
   crates.io with `cargo yank`, and marked `[YANKED]` in the changelog.
3. CI builds the release binaries from the tag and publishes them as a GitHub release. Release
   binaries are never built on a personal machine, so that each one comes from the tagged
   source and no personal paths end up in it.
4. Once the GitHub release is out, CI publishes the crate to crates.io through crates.io's
   trusted publishing, so that no crates.io token is kept on any machine. Before the tag is
   pushed, `cargo package --list` shows that the crate holds only files meant to be public.

## What the checks cover

`tests/conventions.rs` fails when:

- a file contains a home folder other than `demo`, an email address, or an id that isn't one of
  the made-up `00000000-0000-...` ones (rule 2);
- a file other than a changelog contains a date written in digits (rule 2);
- `.gitignore` misses a personal or OS file that `tests/conventions.rs` lists (rule 2);
- a Markdown file or a comment contains a character that rule 5 rules out, or a key symbol
  (rules 4 and 5);
- a comment line is wider than 80 characters, not counting its indentation (rule 4);
- a link, or a path under `docs/`, `src/` or `tests/`, points to a file that doesn't exist
  (rule 1);
- a `kaeru` command written in backticks doesn't exist (rule 1);
- the code map in `docs/architecture.md` misses a folder of `src/`,
  `docs/adding-a-terminal.md` misses a method of the adapter trait, or `CLAUDE.md` doesn't
  import `AGENTS.md` and this file (rule 1);
- `CHANGELOG.md` doesn't start with an Unreleased section, or its newest release isn't the
  version in `Cargo.toml` (rule 8).

Everything else is checked in review.
