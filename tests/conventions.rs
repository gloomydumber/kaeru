//! Checks the rules in CONVENTIONS.md that a program can check. When a check
//! fails, fix the file it names. Change a check only together with the rule
//! it checks.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;

/// The characters that rule 5 rules out in docs and comments. They are
/// written as escapes, so that this file doesn't contain them itself.
const BANNED: [(char, &str); 12] = [
    ('\u{2014}', "an em dash"),
    ('\u{2013}', "an en dash"),
    ('\u{b7}', "a middle dot"),
    ('\u{2022}', "a bullet character"),
    ('\u{2026}', "an ellipsis character; write ... instead"),
    ('\u{2192}', "an arrow"),
    ('\u{2190}', "an arrow"),
    ('\u{21d2}', "an arrow"),
    ('\u{2318}', "a key symbol; write Cmd instead"),
    ('\u{2325}', "a key symbol; write Option instead"),
    ('\u{21e7}', "a key symbol; write Shift instead"),
    ('\u{2303}', "a key symbol; write Ctrl instead"),
];

/// How wide a comment line may be, not counting its indentation (rule 4).
const COMMENT_WIDTH: usize = 80;

/// How wide any line may be, as in the Rust Style Guide.
const MAX_WIDTH: usize = 100;

/// Lines that `.gitignore` must have, so that nobody commits these files by
/// mistake (rule 2). Each one comes from a template that `.gitignore` names.
const MUST_BE_IGNORED: [&str; 5] = [
    "CLAUDE.local.md",
    "Thumbs.db",
    "*.stackdump",
    ".DS_Store",
    ".directory",
];

/// Returns the repository's root folder.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A text file of the repository.
struct File {
    /// The path from the root, with `/` separators.
    path: String,
    text: String,
}

impl File {
    /// Returns `path:line` for a byte offset into the text.
    fn at(&self, offset: usize) -> String {
        let line = self.text[..offset].matches('\n').count() + 1;
        format!("{}:{line}", self.path)
    }
}

/// Returns the files that git would commit: tracked ones, plus new ones that
/// aren't ignored. Without git, it returns every file except build output.
fn files() -> Vec<File> {
    let listed = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(String::from)
                .collect()
        });
    listed
        .unwrap_or_else(walk)
        .into_iter()
        .filter_map(|path| {
            // Binary files, and files deleted since the last commit, are
            // skipped.
            let text = fs::read_to_string(root().join(&path)).ok()?;
            Some(File { path, text })
        })
        .collect()
}

/// Returns every file under the root, except build output and git's own
/// folder.
fn walk() -> Vec<String> {
    let mut paths = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(root().join(&dir)).unwrap() {
            let entry = entry.unwrap();
            let path = dir.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                if !matches!(entry.file_name().to_str(), Some("target" | ".git")) {
                    dirs.push(path);
                }
            } else {
                paths.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    paths
}

/// Returns the comment in a line of Rust, if there is one: the text from the
/// first `//` that isn't inside a string.
fn comment(line: &str) -> Option<&str> {
    let mut in_string = false;
    let mut previous = ' ';
    for (index, c) in line.char_indices() {
        if c == '"' && previous != '\\' {
            in_string = !in_string;
        } else if c == '/' && previous == '/' && !in_string {
            return Some(&line[index - 1..]);
        }
        previous = c;
    }
    None
}

/// Fails the test with every problem found, one per line.
fn report(problems: Vec<String>) {
    assert!(problems.is_empty(), "\n{}\n", problems.join("\n"));
}

#[test]
fn no_personal_data() {
    let home = Regex::new(r"(?i)[\\/](?:users|home)[\\/]+([a-z0-9._-]+)").unwrap();
    let email =
        Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}").unwrap();
    let id = Regex::new(r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b")
        .unwrap();
    let mut problems = Vec::new();
    for file in files() {
        for found in home.captures_iter(&file.text) {
            if !found[1].eq_ignore_ascii_case("demo") {
                let place = file.at(found.get(0).unwrap().start());
                problems.push(format!("{place}: a real home folder; use `demo`"));
            }
        }
        for found in email.find_iter(&file.text) {
            let example = ["@example.com", "@example.org", "@example.net"]
                .iter()
                .any(|domain| found.as_str().ends_with(domain));
            if !example {
                problems.push(format!("{}: an email address", file.at(found.start())));
            }
        }
        for found in id.find_iter(&file.text) {
            if !found.as_str().starts_with("00000000-0000-") {
                let place = file.at(found.start());
                problems.push(format!(
                    "{place}: a real id; use 00000000-0000-4000-8000-..."
                ));
            }
        }
    }
    report(problems);
}

#[test]
fn no_dates_outside_a_changelog() {
    let date = Regex::new(
        r"\b(?:(?:19|20)\d\d[-/.]\d{1,2}[-/.]\d{1,2}|\d{1,2}[-/.]\d{1,2}[-/.](?:19|20)\d\d)\b",
    )
    .unwrap();
    let mut problems = Vec::new();
    for file in files() {
        if file.path.ends_with("CHANGELOG.md") {
            continue;
        }
        for found in date.find_iter(&file.text) {
            let place = file.at(found.start());
            problems.push(format!("{place}: a date ({})", found.as_str()));
        }
    }
    report(problems);
}

#[test]
fn personal_and_os_files_are_ignored() {
    let text = fs::read_to_string(root().join(".gitignore")).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let problems = MUST_BE_IGNORED
        .into_iter()
        .filter(|line| !lines.contains(line))
        .map(|line| format!(".gitignore doesn't ignore {line} (rule 2)"))
        .collect();
    report(problems);
}

#[test]
fn docs_and_comments_use_plain_punctuation() {
    let mut problems = Vec::new();
    for file in files() {
        let markdown = file.path.ends_with(".md");
        if !markdown && !file.path.ends_with(".rs") {
            continue;
        }
        for (index, line) in file.text.lines().enumerate() {
            let text = if markdown { Some(line) } else { comment(line) };
            for (banned, what) in BANNED {
                if text.is_some_and(|text| text.contains(banned)) {
                    problems.push(format!("{}:{}: {what}", file.path, index + 1));
                }
            }
        }
    }
    report(problems);
}

#[test]
fn comment_lines_fit_the_width() {
    let mut problems = Vec::new();
    for file in files() {
        if !file.path.ends_with(".rs") {
            continue;
        }
        for (index, line) in file.text.lines().enumerate() {
            let text = line.trim_start();
            // A link can't be wrapped, so a line with one may be longer.
            if !text.starts_with("//") || text.contains("://") {
                continue;
            }
            let indent = line.chars().count() - text.chars().count();
            let limit = COMMENT_WIDTH.min(MAX_WIDTH.saturating_sub(indent));
            let width = text.chars().count();
            if width > limit {
                let place = format!("{}:{}", file.path, index + 1);
                problems.push(format!(
                    "{place}: a comment line {width} characters wide; the limit is {limit}"
                ));
            }
        }
    }
    report(problems);
}

#[test]
fn links_and_paths_point_to_files_that_exist() {
    let link = Regex::new(r"\]\(([^)\s]+)\)").unwrap();
    let path =
        Regex::new(r"\b(?:docs|src|tests)/[A-Za-z0-9_./-]*[A-Za-z0-9_-]\.(?:md|rs)\b").unwrap();
    let mut problems = Vec::new();
    for file in files() {
        if file.path.ends_with(".md") {
            let folder = Path::new(&file.path).parent().unwrap_or(Path::new(""));
            for found in link.captures_iter(&file.text) {
                let target = &found[1];
                if target.contains("://")
                    || target.starts_with('#')
                    || target.starts_with("mailto:")
                {
                    continue;
                }
                let target = target.split('#').next().unwrap();
                if !root().join(folder).join(target).exists() {
                    let place = file.at(found.get(0).unwrap().start());
                    problems.push(format!("{place}: link to `{target}`, which doesn't exist"));
                }
            }
        }
        for found in path.find_iter(&file.text) {
            if !root().join(found.as_str()).exists() {
                let place = file.at(found.start());
                problems.push(format!("{place}: `{}` doesn't exist", found.as_str()));
            }
        }
    }
    report(problems);
}

#[test]
fn every_kaeru_command_named_anywhere_exists() {
    let mention = Regex::new(r"`kaeru((?: [^`]*)?)`").unwrap();
    let mut commands = BTreeSet::new();
    for file in files() {
        for found in mention.captures_iter(&file.text) {
            let words: Vec<String> = found[1]
                .split_whitespace()
                .take_while(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
                .take_while(|word| !word.starts_with('-'))
                .map(String::from)
                .collect();
            commands.insert(words);
        }
    }
    let problems = commands
        .into_iter()
        .filter(|words| {
            let help = Command::new(env!("CARGO_BIN_EXE_kaeru"))
                .args(words)
                .arg("--help")
                .output()
                .unwrap();
            !help.status.success()
        })
        .map(|words| format!("`kaeru {}` is named but doesn't exist", words.join(" ")))
        .collect();
    report(problems);
}

#[test]
fn the_code_map_covers_every_source_folder() {
    let map = fs::read_to_string(root().join("docs/architecture.md")).unwrap();
    let mut problems = Vec::new();
    for entry in fs::read_dir(root().join("src")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            let folder = format!("`src/{}/`", entry.file_name().to_string_lossy());
            if !map.contains(&folder) {
                problems.push(format!("docs/architecture.md doesn't map {folder}"));
            }
        }
    }
    report(problems);
}

#[test]
fn adding_a_terminal_names_every_adapter_method() {
    let code = fs::read_to_string(root().join("src/terminals/mod.rs")).unwrap();
    let doc = fs::read_to_string(root().join("docs/adding-a-terminal.md")).unwrap();
    let start = code
        .find("pub trait TerminalAdapter")
        .expect("the adapter trait moved; update this check");
    let body = &code[start..];
    let body = &body[..body.find("\n}").unwrap()];
    let method = Regex::new(r"fn (\w+)").unwrap();
    let problems = method
        .captures_iter(body)
        .map(|found| found[1].to_string())
        .filter(|name| !doc.contains(&format!("`{name}`")))
        .map(|name| format!("docs/adding-a-terminal.md doesn't explain `{name}`"))
        .collect();
    report(problems);
}

#[test]
fn claude_md_imports_the_shared_instructions() {
    let text = fs::read_to_string(root().join("CLAUDE.md")).unwrap();
    let imports: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix('@'))
        .collect();
    let mut problems = Vec::new();
    for needed in ["AGENTS.md", "CONVENTIONS.md"] {
        if !imports.contains(&needed) {
            problems.push(format!("CLAUDE.md doesn't import {needed}"));
        }
    }
    for import in imports {
        if !root().join(import).exists() {
            problems.push(format!("CLAUDE.md imports {import}, which doesn't exist"));
        }
    }
    report(problems);
}

#[test]
fn the_changelog_matches_the_version() {
    let changelog = fs::read_to_string(root().join("CHANGELOG.md")).unwrap();
    let heading = Regex::new(r"(?m)^## \[([^\]]+)\]").unwrap();
    let sections: Vec<&str> = heading
        .captures_iter(&changelog)
        .map(|found| found.get(1).unwrap().as_str())
        .collect();
    let mut problems = Vec::new();
    if sections.first() != Some(&"Unreleased") {
        problems.push("CHANGELOG.md doesn't start with an Unreleased section (rule 8)".to_string());
    }
    let version = env!("CARGO_PKG_VERSION");
    if let Some(newest) = sections.get(1) {
        if *newest != version {
            problems.push(format!(
                "CHANGELOG.md's newest release is {newest}, but Cargo.toml says {version} (rule 8)"
            ));
        }
    }
    report(problems);
}
