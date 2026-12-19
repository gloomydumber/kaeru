//! The picker's two screens: the waiting and the recently closed tabs, which
//! the user picks from, and the options, which `kaeru options` also shows by
//! themselves. Its state changes only through [`Picker::press`], so that the
//! keys can be tested without a terminal.

use std::ffi::OsStr;
use std::io;
use std::ops::Range;

use anyhow::Result;
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::engine::config::Config;
use crate::engine::rules::SingleWindowClose;

use super::manage::{Section, section_title};

/// One tab, as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Whether an agent session ran in the tab, which puts the tab in the
    /// first section.
    pub agent: bool,
    /// The tab's name: its folder's name.
    pub name: String,
    /// What ran in the tab, such as `Claude Code` or `PowerShell`.
    pub what: String,
    /// When the tab was last used, such as `40 minutes ago`: when its agent's
    /// conversation last changed, or when its shell last showed a prompt.
    pub when: String,
    /// The tab's folder, with the home folder written as `~`.
    pub folder: String,
    /// The name of the terminal the tab ran in.
    pub terminal: String,
}

/// What the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Reopen the checked tabs, and forget the other waiting ones. The other
    /// closed ones stay as they are.
    Done,
    /// Decide later. The tabs keep waiting.
    Later,
}

/// The picker's two screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Tabs,
    Options,
}

/// The options, in the order the options screen shows them.
const OPTIONS: [&str; 6] = [
    "Offer tabs that ran an agent session",
    "Offer tabs that ran only a shell",
    "Show this list in the first new tab after the terminal closes",
    "Offer Git Bash windows that you closed",
    "Start Codex with --no-daemon in the tabs that kaeru tracks",
    "Resume agent sessions at the effort level they used last",
];

/// How wide the start of a tab's line is: the cursor and the checkbox.
pub(super) const CHECK_WIDTH: usize = 7;

/// What starts the line that the cursor is on, so that the cursor shows even
/// where the terminal's reversed colors are hard to see.
pub(super) const CURSOR: &str = " > ";

/// What starts the other lines, as wide as [`CURSOR`].
pub(super) const NO_CURSOR: &str = "   ";

/// The picker's state.
#[derive(Debug, Clone)]
pub struct Picker {
    /// The tabs, in the order they are shown: the waiting ones, with those
    /// that ran an agent session first, and then the closed ones.
    pub entries: Vec<Entry>,
    /// How many of `entries` are waiting. The ones after them are closed.
    waiting: usize,
    /// Which tabs are checked, by their place in `entries`.
    pub checked: Vec<bool>,
    /// The options, as the user left them.
    pub config: Config,
    /// Whether the picker uses colors. The cursor's line is reversed either
    /// way, which isn't a color.
    pub color: bool,
    /// How many columns the picker has, which the tabs' lines are fitted
    /// to, or 0 when that isn't known.
    pub width: usize,
    /// The tab the cursor is on, by its place in `entries`.
    cursor: usize,
    /// The option the cursor is on, on the options screen.
    option: usize,
    /// The screen that shows.
    screen: Screen,
    /// Whether only the options show, as for `kaeru options`, so that
    /// leaving them ends the picker.
    only_options: bool,
}

impl Picker {
    /// Returns a picker for these tabs, of which the first `waiting` wait to
    /// come back and the others are closed. Every waiting tab is checked and
    /// the cursor is on the first tab, so that Enter brings every waiting tab
    /// back.
    pub fn new(entries: Vec<Entry>, waiting: usize, config: Config) -> Self {
        let checked = (0..entries.len()).map(|index| index < waiting).collect();
        Picker {
            entries,
            waiting,
            checked,
            config,
            color: true,
            width: 0,
            cursor: 0,
            option: 0,
            screen: Screen::Tabs,
            only_options: false,
        }
    }

    /// Returns a picker that shows only the options, for `kaeru options`.
    pub fn options(config: Config) -> Self {
        Picker {
            screen: Screen::Options,
            only_options: true,
            ..Picker::new(Vec::new(), 0, config)
        }
    }

    /// Handles one key, and returns the user's choice once there is one.
    pub fn press(&mut self, key: KeyEvent) -> Option<Choice> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Choice::Later);
        }
        match self.screen {
            Screen::Tabs => self.press_on_tabs(key.code),
            Screen::Options => self.press_on_options(key.code),
        }
    }

    /// Handles a key on the tabs screen. Space checks or unchecks the tab
    /// under the cursor, and Enter finishes, wherever the cursor is.
    fn press_on_tabs(&mut self, code: KeyCode) -> Option<Choice> {
        let last = self.entries.len().saturating_sub(1);
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (self.cursor + 1).min(last),
            KeyCode::Enter | KeyCode::Char('d') => return Some(Choice::Done),
            KeyCode::Char(' ') => {
                if let Some(checked) = self.checked.get_mut(self.cursor) {
                    *checked = !*checked;
                }
            }
            KeyCode::Char('a') => {
                let all = self.all_checked();
                let part = self.part_under_cursor();
                self.checked[part].fill(!all);
            }
            KeyCode::Char('n' | 'q') | KeyCode::Esc => return Some(Choice::Later),
            KeyCode::Char('o') => self.screen = Screen::Options,
            _ => {}
        }
        None
    }

    /// Returns the places of the waiting tabs when the cursor is on one, and
    /// of the closed tabs otherwise. The `a` key works on this part, so that
    /// it never mixes the two.
    fn part_under_cursor(&self) -> Range<usize> {
        if self.cursor < self.waiting {
            0..self.waiting
        } else {
            self.waiting..self.entries.len()
        }
    }

    /// Returns whether every tab of the part that the cursor is in is
    /// checked.
    fn all_checked(&self) -> bool {
        self.checked[self.part_under_cursor()]
            .iter()
            .all(|checked| *checked)
    }

    /// Returns how many tabs Enter forgets: the waiting ones that aren't
    /// checked.
    pub fn forgotten(&self) -> usize {
        self.checked[..self.waiting]
            .iter()
            .filter(|checked| !**checked)
            .count()
    }

    /// Handles a key on the options screen. Leaving it goes back to the
    /// tabs, or ends the picker when only the options show.
    fn press_on_options(&mut self, code: KeyCode) -> Option<Choice> {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.option = self.option.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.option = (self.option + 1).min(OPTIONS.len() - 1);
            }
            KeyCode::Char(' ') | KeyCode::Enter => self.toggle_option(),
            KeyCode::Char('o' | 'q') | KeyCode::Esc if self.only_options => {
                return Some(Choice::Later);
            }
            KeyCode::Char('o' | 'q') | KeyCode::Esc => self.screen = Screen::Tabs,
            _ => {}
        }
        None
    }

    /// Changes the option that the cursor is on.
    fn toggle_option(&mut self) {
        let config = &mut self.config;
        match self.option {
            0 => config.offer_agents = !config.offer_agents,
            1 => config.offer_shells = !config.offer_shells,
            2 => config.ask_on_start = !config.ask_on_start,
            3 => {
                config.single_window_close = match config.single_window_close {
                    SingleWindowClose::Forget => SingleWindowClose::Offer,
                    SingleWindowClose::Offer => SingleWindowClose::Forget,
                };
            }
            4 => config.codex_no_daemon = !config.codex_no_daemon,
            _ => config.keep_effort = !config.keep_effort,
        }
    }

    /// Returns whether an option is on, by its place in `OPTIONS`.
    fn option_is_on(&self, index: usize) -> bool {
        match index {
            0 => self.config.offer_agents,
            1 => self.config.offer_shells,
            2 => self.config.ask_on_start,
            3 => self.config.single_window_close == SingleWindowClose::Offer,
            4 => self.config.codex_no_daemon,
            _ => self.config.keep_effort,
        }
    }

    /// Returns the lines of the screen that shows.
    fn lines(&self) -> Vec<Line<'static>> {
        match self.screen {
            Screen::Tabs => self.tab_lines(),
            Screen::Options => self.option_lines(),
        }
    }

    /// Returns the lines of the tabs screen.
    fn tab_lines(&self) -> Vec<Line<'static>> {
        let count = self.entries.len();
        let tabs = |count: usize| {
            if count == 1 {
                "1 tab".to_string()
            } else {
                format!("{count} tabs")
            }
        };
        // When every tab ran in one terminal, the heading names it, and the
        // lines leave it out.
        let of = one_terminal(&self.entries)
            .map(|terminal| format!(" of {terminal}"))
            .unwrap_or_default();
        // The closed tabs are counted apart, so that the number of tabs that
        // can come back is the number that went away with their terminal.
        let heading = match (self.waiting, count - self.waiting) {
            (waiting, 0) => format!("{}{of} can come back", tabs(waiting)),
            (0, closed) => format!("{}{of} that you closed can come back", tabs(closed)),
            (waiting, closed) => {
                format!(
                    "{}{of} can come back, and {closed} that you closed",
                    tabs(waiting)
                )
            }
        };
        let mut lines = vec![Line::from(format!(" 🐸 kaeru: {heading}")), Line::default()];
        let fit = (self.width > CHECK_WIDTH).then(|| self.width - CHECK_WIDTH);
        let mut texts = table(&self.entries, fit);
        let header = texts.remove(0);
        lines.push(Line::styled(
            format!("{}{header}", " ".repeat(CHECK_WIDTH)),
            self.paint(Color::DarkGray).add_modifier(Modifier::BOLD),
        ));
        let (waiting, closed): (Vec<usize>, Vec<usize>) =
            (0..count).partition(|&index| index < self.waiting);
        let (agents, shells): (Vec<usize>, Vec<usize>) = waiting
            .into_iter()
            .partition(|&index| self.entries[index].agent);
        for (title, places) in [
            ("Agent sessions", agents),
            ("Shells", shells),
            (section_title(Section::Closed), closed),
        ] {
            if places.is_empty() {
                continue;
            }
            let bold = Style::new().add_modifier(Modifier::BOLD);
            lines.push(Line::styled(format!("  {title} ({})", places.len()), bold));
            for index in places {
                let under_cursor = index == self.cursor;
                lines.push(self.check_line(self.checked[index], &texts[index], under_cursor));
            }
        }
        lines.push(Line::default());
        lines.push(self.done_text());
        // The label says what a does next, as it flips every box one way.
        let all = if self.all_checked() {
            "clear all"
        } else {
            "check all"
        };
        lines.push(self.keys(&[
            ("up/down", "move"),
            ("space", "check"),
            ("a", all),
            ("esc", "later"),
            ("o", "options"),
        ]));
        lines
    }

    /// Returns the line that says what Enter does: how many tabs it reopens,
    /// and how many it forgets.
    fn done_text(&self) -> Line<'static> {
        let reopen = self.checked.iter().filter(|checked| **checked).count();
        let forget = self.forgotten();
        let counts = [
            ("reopen", reopen, Color::Green),
            ("forget", forget, Color::Red),
        ]
        .into_iter()
        .filter(|&(_, count, _)| count > 0);
        let mut spans = vec![
            Span::raw("  "),
            Span::styled("<enter>", self.paint(Color::Cyan)),
            Span::raw(" "),
        ];
        if reopen + forget == 0 {
            spans.push(Span::raw("reopen nothing"));
        }
        for (index, (what, count, color)) in counts.enumerate() {
            if index > 0 {
                spans.push(Span::raw(", "));
            }
            spans.push(Span::styled(format!("{what} {count}"), self.paint(color)));
        }
        Line::from(spans)
    }

    /// Returns the lines of the options screen.
    fn option_lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![Line::from(" 🐸 kaeru options"), Line::default()];
        for (index, option) in OPTIONS.iter().enumerate() {
            let under_cursor = index == self.option;
            lines.push(self.check_line(self.option_is_on(index), option, under_cursor));
        }
        lines.push(Line::default());
        let mut keys = if self.only_options {
            self.keys(&[("space", "change"), ("esc", "save and leave")])
        } else {
            self.keys(&[("space", "change"), ("esc", "back")])
        };
        if !self.only_options {
            keys.push_span("   (changes apply the next time this list opens)");
        }
        lines.push(keys);
        lines
    }

    /// Returns a line with a checkbox: `[x]` in green when it is checked, and
    /// `[ ]` dimmed when it isn't. The line the cursor is on starts with `>`
    /// and is reversed instead, without colors.
    fn check_line(&self, checked: bool, text: &str, under_cursor: bool) -> Line<'static> {
        let mark = if checked { "[x]" } else { "[ ]" };
        if under_cursor {
            let reversed = Style::new().add_modifier(Modifier::REVERSED);
            return Line::styled(format!("{CURSOR}{mark} {text}"), reversed);
        }
        let color = if checked {
            Color::Green
        } else {
            Color::DarkGray
        };
        Line::from(vec![
            Span::raw(NO_CURSOR),
            Span::styled(mark, self.paint(color)),
            Span::raw(format!(" {text}")),
        ])
    }

    /// Returns the line that lists the keys, with each key colored, so that
    /// it stands out from what it does.
    fn keys(&self, keys: &[(&str, &str)]) -> Line<'static> {
        let mut spans = vec![Span::raw("  ")];
        for (index, (key, action)) in keys.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("   "));
            }
            spans.push(Span::styled(format!("<{key}>"), self.paint(Color::Cyan)));
            spans.push(Span::raw(format!(" {action}")));
        }
        Line::from(spans)
    }

    /// Returns a style with this text color, or no style when colors are
    /// off. These are the terminal's basic colors, which follow its color
    /// theme.
    fn paint(&self, color: Color) -> Style {
        if self.color {
            Style::new().fg(color)
        } else {
            Style::new()
        }
    }
}

/// Returns whether the picker may use colors, given the value of `NO_COLOR`:
/// not when it is set to anything, as <https://no-color.org> asks.
pub fn colors_allowed(no_color: Option<&OsStr>) -> bool {
    no_color.is_none_or(OsStr::is_empty)
}

/// Returns the terminal that every tab ran in, when they all ran in one.
pub fn one_terminal(entries: &[Entry]) -> Option<&str> {
    let first = &entries.first()?.terminal;
    entries
        .iter()
        .all(|entry| entry.terminal == *first)
        .then_some(first.as_str())
}

/// The column of folders, and of names, by their place in [`cells`].
const NAME: usize = 0;
const FOLDER: usize = 3;
const TERMINAL: usize = 4;

/// The gap between two columns.
const GAP: &str = "   ";

/// Returns each tab as one line of text, in columns that line up: its name,
/// what ran in it, when, its folder and its terminal. The picker and
/// `kaeru list` both show tabs this way. A column that is empty for every
/// tab is left out, and so is the terminal when every tab has the same one.
/// When the lines would be wider than `fit`, folders are shortened from the
/// left, since their ends say the most, and then names from the right.
pub fn columns(entries: &[Entry], fit: Option<usize>) -> Vec<String> {
    laid_out(entries, fit, false)
}

/// The names of the columns, by their place in [`cells`].
const HEADERS: [&str; 5] = ["Name", "Session", "Last used", "Folder", "Terminal"];

/// Returns the tabs as [`columns`] does, after a first line that names the
/// columns that show, as the head of a table.
pub fn table(entries: &[Entry], fit: Option<usize>) -> Vec<String> {
    laid_out(entries, fit, true)
}

/// Returns the lines of [`columns`], and of [`table`] when `header` is set.
fn laid_out(entries: &[Entry], fit: Option<usize>, header: bool) -> Vec<String> {
    let mut widths = [0; 5];
    for entry in entries {
        for (width, cell) in widths.iter_mut().zip(cells(entry)) {
            *width = (*width).max(cell.width());
        }
    }
    if one_terminal(entries).is_some() {
        widths[TERMINAL] = 0;
    }
    if header {
        for (width, name) in widths.iter_mut().zip(HEADERS) {
            if *width > 0 {
                *width = (*width).max(name.width());
            }
        }
    }
    if let Some(fit) = fit {
        let shown = widths.iter().filter(|width| **width > 0).count();
        let total = widths.iter().sum::<usize>() + GAP.len() * shown.saturating_sub(1);
        let mut over = total.saturating_sub(fit);
        for (column, least) in [(FOLDER, 12), (NAME, 10)] {
            let cut = over.min(widths[column].saturating_sub(least));
            widths[column] -= cut;
            over -= cut;
        }
    }
    let head = header.then_some(HEADERS);
    head.into_iter()
        .chain(entries.iter().map(cells))
        .map(|cells| {
            let shown: Vec<String> = cells
                .into_iter()
                .zip(widths)
                .enumerate()
                .filter(|&(_, (_, width))| width > 0)
                .map(|(column, (cell, width))| pad(&shorten(cell, width, column == FOLDER), width))
                .collect();
            shown.join(GAP).trim_end().to_string()
        })
        .collect()
}

/// Returns `text` shortened to `width` columns with `...`, which replaces
/// its start when `keep_end` is set, and its end otherwise. Text that fits
/// stays as it is.
fn shorten(text: &str, width: usize, keep_end: bool) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let room = width.saturating_sub(3);
    let mut kept = Vec::new();
    let mut used = 0;
    let chars: Vec<char> = if keep_end {
        text.chars().rev().collect()
    } else {
        text.chars().collect()
    };
    for c in chars {
        let wide = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + wide > room {
            break;
        }
        used += wide;
        kept.push(c);
    }
    if keep_end {
        kept.reverse();
        format!("...{}", kept.into_iter().collect::<String>())
    } else {
        format!("{}...", kept.into_iter().collect::<String>())
    }
}

/// Returns the text of a tab's columns, in the order they are shown.
fn cells(entry: &Entry) -> [&str; 5] {
    [
        entry.name.as_str(),
        entry.what.as_str(),
        entry.when.as_str(),
        entry.folder.as_str(),
        entry.terminal.as_str(),
    ]
}

/// Returns `text` padded with spaces to `width` columns. Wide characters,
/// such as Korean, take two columns each.
fn pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}

/// Shows the picker until the user chooses, and returns the choice.
///
/// The picker shows on the terminal's alternate screen, as full-screen
/// programs do, so that the terminal brings back what the screen showed
/// before once the picker closes. Nothing of the picker stays behind then,
/// even when the window was resized while it showed.
///
/// # Errors
///
/// Fails when the terminal can't be drawn on or read from.
pub fn run(picker: &mut Picker) -> Result<Choice> {
    // A failed start may have set up part of the terminal already.
    let mut terminal = ratatui::try_init().inspect_err(|_| ratatui::restore())?;
    let choice = choose(&mut terminal, picker, event::read);
    ratatui::restore();
    choice
}

/// Draws the picker and reads events until the user chooses.
fn choose<B: Backend>(
    terminal: &mut Terminal<B>,
    picker: &mut Picker,
    mut read: impl FnMut() -> io::Result<Event>,
) -> Result<Choice>
where
    B::Error: Send + Sync + 'static,
{
    loop {
        let size = terminal.size()?;
        let mut area = Rect::new(0, 0, size.width, size.height);
        let framed = framed(area);
        if framed {
            // The frame is as wide as the screen, and as tall as the list
            // needs, so that a short list doesn't sit in a tall empty box.
            picker.width = usize::from(area.width.saturating_sub(2));
            let needed = u16::try_from(picker.lines().len() + 2).unwrap_or(u16::MAX);
            area.height = area.height.min(needed);
        }
        let inner = if framed {
            frame_block(picker.color).inner(area)
        } else {
            area
        };
        picker.width = usize::from(inner.width);
        let lines = picker.lines();
        terminal.draw(|frame| {
            if framed {
                frame.render_widget(frame_block(picker.color), area);
            }
            let scroll = scroll_for(&lines, inner.height);
            frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
        })?;
        if let Event::Key(key) = read()?
            && key.kind == KeyEventKind::Press
            && let Some(choice) = picker.press(key)
        {
            return Ok(choice);
        }
    }
}

/// Returns whether the picker draws a frame around itself on a screen this
/// big: not on a small one, which needs every column and line for the tabs.
pub(super) fn framed(area: Rect) -> bool {
    area.width >= 40 && area.height >= 10
}

/// Returns the frame around the picker: a line with rounded corners, dimmed
/// when colors are on.
pub(super) fn frame_block(color: bool) -> Block<'static> {
    let style = if color {
        Style::new().fg(Color::DarkGray)
    } else {
        Style::new()
    };
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(style)
}

/// How many lines below the cursor's line stay in view, so that the last
/// tab shows with the lines below it.
const LINES_BELOW_CURSOR: usize = 3;

/// Returns how many lines to scroll the picker by, so that the line the
/// cursor is on, which is the reversed one, and a little below it fit on a
/// screen `height` lines tall. A list that fits doesn't scroll.
pub(super) fn scroll_for(lines: &[Line], height: u16) -> u16 {
    let height = usize::from(height);
    if lines.len() <= height || height == 0 {
        return 0;
    }
    let cursor = lines
        .iter()
        .position(|line| line.style.add_modifier.contains(Modifier::REVERSED))
        .unwrap_or(0);
    let bottom = (cursor + LINES_BELOW_CURSOR).min(lines.len() - 1);
    u16::try_from((bottom + 1).saturating_sub(height)).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;

    use super::*;

    fn entry(name: &str, agent: bool) -> Entry {
        Entry {
            agent,
            name: name.into(),
            what: if agent { "Claude Code" } else { "PowerShell" }.into(),
            when: String::new(),
            folder: format!(r"~\code\{name}"),
            terminal: "Windows Terminal".into(),
        }
    }

    fn picker() -> Picker {
        Picker::new(
            vec![
                entry("api-server", true),
                entry("web-ui", false),
                entry("프로젝트", false),
            ],
            3,
            Config::default(),
        )
    }

    /// Returns a picker with one waiting tab, and two closed ones.
    fn picker_with_closed_tabs() -> Picker {
        Picker::new(
            vec![
                entry("api-server", false),
                entry("web-ui", true),
                entry("docs", false),
            ],
            1,
            Config::default(),
        )
    }

    #[test]
    fn closed_tabs_start_unchecked_and_enter_keeps_them() {
        let mut picker = picker_with_closed_tabs();
        assert_eq!(picker.checked, [true, false, false]);
        assert_eq!(done_text(&picker).trim(), "<enter> reopen 1");
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(done_text(&picker).trim(), "<enter> forget 1");
        assert_eq!(picker.forgotten(), 1);
        let lines: Vec<String> = picker.tab_lines().iter().map(Line::to_string).collect();
        assert!(lines.iter().any(|line| line == "  Recently closed (2)"));
        // A closed tab is only in that section, with or without an agent.
        assert!(!lines.iter().any(|line| line.contains("Agent sessions")));
        assert!(
            lines[0].contains("1 tab of Windows Terminal can come back, and 2 that you closed")
        );
        let only_closed = Picker::new(vec![entry("docs", false)], 0, Config::default());
        assert_eq!(done_text(&only_closed).trim(), "<enter> reopen nothing");
        let heading = only_closed.tab_lines()[0].to_string();
        assert!(heading.contains("1 tab of Windows Terminal that you closed can come back"));
    }

    #[test]
    fn a_checks_the_part_that_the_cursor_is_in() {
        let mut picker = picker_with_closed_tabs();
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.checked, [false, false, false]);
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.checked, [false, true, true]);
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// Returns the line of the tabs screen that says what Enter does.
    fn done_text(picker: &Picker) -> String {
        picker
            .tab_lines()
            .iter()
            .map(Line::to_string)
            .find(|line| line.trim_start().starts_with("<enter>"))
            .expect("the tabs screen says what Enter does")
    }

    #[test]
    fn every_tab_starts_checked_and_enter_brings_them_all_back() {
        let mut picker = picker();
        assert_eq!(picker.checked, [true, true, true]);
        assert_eq!(picker.press(key(KeyCode::Enter)), Some(Choice::Done));
    }

    #[test]
    fn space_checks_the_tab_under_the_cursor_and_enter_finishes_anywhere() {
        let mut picker = picker();
        assert_eq!(picker.press(key(KeyCode::Char(' '))), None);
        assert_eq!(picker.checked, [false, true, true]);
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(picker.checked, [false, false, true]);
        assert_eq!(picker.press(key(KeyCode::Enter)), Some(Choice::Done));
    }

    #[test]
    fn a_checks_all_or_none() {
        let mut picker = picker();
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.checked, [false, false, false]);
        picker.press(key(KeyCode::Char(' ')));
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.checked, [true, true, true]);
    }

    #[test]
    fn the_all_key_says_what_it_does_next() {
        let keys = |picker: &Picker| picker.tab_lines().last().unwrap().to_string();
        let mut picker = picker();
        assert!(keys(&picker).contains("<a> clear all"));
        assert!(keys(&picker).contains("<up/down> move"));
        picker.press(key(KeyCode::Char('a')));
        assert!(keys(&picker).contains("<a> check all"));
        picker.press(key(KeyCode::Char(' ')));
        assert!(
            keys(&picker).contains("<a> check all"),
            "some are still unchecked"
        );
    }

    #[test]
    fn the_cursor_stays_between_the_first_and_the_last_tab() {
        let mut picker = picker();
        for _ in 0..5 {
            picker.press(key(KeyCode::Up));
        }
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(picker.checked, [false, true, true]);
        for _ in 0..5 {
            picker.press(key(KeyCode::Down));
        }
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(picker.checked, [false, true, false]);
    }

    #[test]
    fn each_choice_has_its_key() {
        assert_eq!(picker().press(key(KeyCode::Char('d'))), Some(Choice::Done));
        assert_eq!(picker().press(key(KeyCode::Char('n'))), Some(Choice::Later));
        assert_eq!(picker().press(key(KeyCode::Esc)), Some(Choice::Later));
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(picker().press(control_c), Some(Choice::Later));
    }

    #[test]
    fn the_options_alone_change_and_end_with_esc() {
        let mut picker = Picker::options(Config::default());
        let shown: Vec<String> = picker.lines().iter().map(Line::to_string).collect();
        assert!(
            shown
                .iter()
                .any(|line| line.starts_with(" > [x] Offer tabs that ran an agent"))
        );
        assert!(
            shown
                .iter()
                .any(|line| line.contains("<esc> save and leave"))
        );
        for _ in 0..3 {
            picker.press(key(KeyCode::Down));
        }
        assert_eq!(picker.press(key(KeyCode::Char(' '))), None);
        assert_eq!(picker.config.single_window_close, SingleWindowClose::Offer);
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        assert!(picker.config.codex_no_daemon);
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        assert!(!picker.config.keep_effort);
        assert_eq!(picker.press(key(KeyCode::Esc)), Some(Choice::Later));
    }

    #[test]
    fn a_line_says_what_enter_does() {
        let mut picker = picker();
        assert_eq!(done_text(&picker).trim(), "<enter> reopen 3");
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(done_text(&picker).trim(), "<enter> reopen 2, forget 1");
        picker.press(key(KeyCode::Char('a')));
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(done_text(&picker).trim(), "<enter> forget 3");
    }

    #[test]
    fn colors_mark_the_checkboxes_unless_they_are_off() {
        let mut picker = picker();
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        let colors = |picker: &Picker| -> Vec<Color> {
            let lines = picker.tab_lines();
            let spans = lines.iter().flat_map(|line| &line.spans);
            spans.filter_map(|span| span.style.fg).collect()
        };
        assert!(colors(&picker).contains(&Color::Green));
        // The tab under the cursor is reversed, so its own colors would
        // turn into backgrounds.
        let reversed: Vec<String> = picker
            .tab_lines()
            .iter()
            .filter(|line| line.style.add_modifier.contains(Modifier::REVERSED))
            .map(Line::to_string)
            .collect();
        let web_ui = format!(" > [ ] {}", columns(&picker.entries, None)[1]);
        assert_eq!(reversed, [web_ui]);
        picker.color = false;
        assert!(colors(&picker).is_empty());
    }

    #[test]
    fn no_color_turns_colors_off() {
        assert!(colors_allowed(None));
        assert!(colors_allowed(Some(OsStr::new(""))));
        assert!(!colors_allowed(Some(OsStr::new("1"))));
    }

    #[test]
    fn options_change_on_their_own_screen() {
        let mut picker = picker();
        picker.press(key(KeyCode::Char('o')));
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        assert!(!picker.config.offer_shells);
        assert_eq!(
            picker.press(key(KeyCode::Enter)),
            None,
            "Enter changes the option"
        );
        assert!(picker.config.offer_shells);
        picker.press(key(KeyCode::Esc));
        assert_eq!(picker.press(key(KeyCode::Enter)), Some(Choice::Done));
    }

    #[test]
    fn the_heading_names_the_terminal_that_every_tab_ran_in() {
        let heading = |picker: &Picker| picker.tab_lines()[0].to_string();
        assert!(heading(&picker()).contains("3 tabs of Windows Terminal can come back"));
        let mut mixed = vec![entry("web-ui", false), entry("api", false)];
        mixed[1].terminal = "Warp".into();
        let mixed = Picker::new(mixed, 2, Config::default());
        assert!(heading(&mixed).contains("2 tabs can come back"));
        assert!(columns(&mixed.entries, None)[1].ends_with("Warp"));
    }

    #[test]
    fn the_list_has_a_section_for_each_kind_of_tab_with_its_count() {
        let text: Vec<String> = picker()
            .tab_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert!(text[0].contains("3 tabs of Windows Terminal"));
        assert!(text.iter().any(|line| line == "  Agent sessions (1)"));
        assert!(text.iter().any(|line| line == "  Shells (2)"));
        let only_shells = Picker::new(vec![entry("web-ui", false)], 1, Config::default());
        let text: Vec<String> = only_shells
            .tab_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert!(text[0].contains("1 tab of Windows Terminal"));
        assert!(!text.iter().any(|line| line.starts_with("  Agent sessions")));
    }

    #[test]
    fn the_picker_shows_and_reads_key_presses_until_one_chooses() {
        let mut terminal = Terminal::new(TestBackend::new(80, 15)).unwrap();
        let mut picker = picker();
        let release =
            KeyEvent::new_with_kind(KeyCode::Up, KeyModifiers::NONE, KeyEventKind::Release);
        let mut events = [
            Event::FocusGained,
            Event::Key(key(KeyCode::Down)),
            Event::Key(key(KeyCode::Down)),
            // Windows also reports when a key is let go, which changes nothing.
            Event::Key(release),
            Event::Key(key(KeyCode::Char(' '))),
            Event::Key(key(KeyCode::Char('d'))),
        ]
        .into_iter();
        let read = || Ok(events.next().expect("d chooses"));
        let choice = choose(&mut terminal, &mut picker, read).unwrap();
        assert_eq!(choice, Choice::Done);
        assert_eq!(picker.checked, [true, true, false]);
        let shown: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(Cell::symbol)
            .collect();
        assert!(shown.contains("3 tabs of Windows Terminal"));
        // A frame with rounded corners goes around the list.
        assert!(shown.starts_with('╭'));
        assert!(shown.contains('╯'));
    }

    #[test]
    fn a_small_screen_has_no_frame() {
        assert!(framed(Rect::new(0, 0, 80, 24)));
        assert!(!framed(Rect::new(0, 0, 30, 24)));
        assert!(!framed(Rect::new(0, 0, 80, 8)));
    }

    #[test]
    fn the_table_names_the_columns_that_show() {
        let entries = vec![entry("web-ui", false), entry("api", true)];
        let lines = table(&entries, None);
        assert_eq!(lines.len(), 3);
        // Every tab ran in one terminal, so that column isn't named.
        assert!(lines[0].starts_with("Name"));
        assert!(lines[0].contains("Session"));
        assert!(lines[0].ends_with("Folder"));
        let folder = lines[0].find("Folder").unwrap();
        assert_eq!(lines[1].find(&entries[0].folder), Some(folder));
        let text: Vec<String> = picker()
            .tab_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert!(text[2].trim_start().starts_with("Name"));
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_cursor_in_view() {
        let entries: Vec<Entry> = (0..30).map(|i| entry(&format!("tab-{i}"), false)).collect();
        let mut picker = Picker::new(entries, 30, Config::default());
        let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
        let shown = |terminal: &Terminal<TestBackend>| -> String {
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(Cell::symbol)
                .collect()
        };
        // The cursor starts on the first tab, at the top of the list.
        let mut keys = [KeyCode::Char('d')].into_iter();
        choose(&mut terminal, &mut picker, || {
            Ok(Event::Key(key(keys.next().unwrap())))
        })
        .unwrap();
        assert!(shown(&terminal).contains("tab-0 "));
        assert!(!shown(&terminal).contains("reopen 30"));
        // Down to the last tab, and the end of the list shows.
        let mut picker = Picker::new(
            (0..30).map(|i| entry(&format!("tab-{i}"), false)).collect(),
            30,
            Config::default(),
        );
        let mut keys = std::iter::repeat_n(KeyCode::Down, 30).chain([KeyCode::Char('d')]);
        choose(&mut terminal, &mut picker, || {
            Ok(Event::Key(key(keys.next().unwrap())))
        })
        .unwrap();
        assert!(shown(&terminal).contains("tab-29 "));
        assert!(shown(&terminal).contains("<enter> reopen 30"));
    }

    #[test]
    fn a_list_that_fits_doesnt_scroll() {
        let lines = picker().tab_lines();
        assert_eq!(scroll_for(&lines, 40), 0);
    }

    #[test]
    fn wide_characters_are_padded_by_their_width() {
        assert_eq!(pad("프로", 6), "프로  ");
        assert_eq!(pad("web", 6), "web   ");
    }

    #[test]
    fn columns_line_up_and_leave_out_what_no_tab_has() {
        let mut agent = entry("api-server", true);
        agent.when = "40 minutes ago".into();
        let shell = entry("web-ui", false);
        let gap = |spaces: usize| " ".repeat(spaces);
        assert_eq!(
            columns(&[agent, shell.clone()], None),
            [
                r"api-server   Claude Code   40 minutes ago   ~\code\api-server".to_string(),
                format!(r"web-ui{}PowerShell{}~\code\web-ui", gap(7), gap(21)),
            ]
        );
        assert_eq!(
            columns(&[shell], None),
            [r"web-ui   PowerShell   ~\code\web-ui"]
        );
    }

    #[test]
    fn long_folders_are_shortened_from_the_left_to_fit() {
        let mut deep = entry("api-server", true);
        deep.folder = r"~\work\clients\demo\projects\api-server".into();
        let line = &columns(&[deep], Some(44))[0];
        assert_eq!(line, r"api-server   Claude Code   ...cts\api-server");
        assert!(line.width() <= 44);
        assert_eq!(shorten("프로젝트", 7, false), "프로...");
        assert_eq!(shorten("web-ui", 7, true), "web-ui");
    }
}
