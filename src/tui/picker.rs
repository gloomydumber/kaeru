//! The picker's two screens: the waiting tabs, which the user picks from, and
//! the options. Its state changes only through [`Picker::press`], so that the
//! keys can be tested without a terminal.

use std::io;

use anyhow::Result;
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::engine::config::Config;
use crate::engine::rules::SingleWindowClose;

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
    /// When the agent's conversation was last used, such as `40 minutes ago`.
    pub when: String,
    /// The tab's folder, with the home folder written as `~`.
    pub folder: String,
    /// The name of the terminal the tab ran in.
    pub terminal: String,
}

/// What the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Reopen the selected tabs, and forget the others.
    Reopen,
    /// Decide later. The tabs keep waiting.
    Later,
    /// Forget all the tabs.
    Forget,
}

/// The picker's two screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Tabs,
    Options,
}

/// The options, in the order the options screen shows them.
const OPTIONS: [&str; 4] = [
    "Offer tabs that ran an agent session",
    "Offer tabs that ran only a shell",
    "Show this list in the first new tab after the terminal closes",
    "Offer the tab of a single-window terminal that you closed",
];

/// The picker's state.
#[derive(Debug, Clone)]
pub struct Picker {
    /// The tabs, in the order they are shown: tabs with an agent session
    /// first.
    pub entries: Vec<Entry>,
    /// Which tabs are selected, by their place in `entries`.
    pub selected: Vec<bool>,
    /// The options, as the user left them.
    pub config: Config,
    /// The tab the cursor is on.
    cursor: usize,
    /// The option the cursor is on, on the options screen.
    option: usize,
    /// The screen that shows.
    screen: Screen,
}

impl Picker {
    /// Returns a picker for these tabs, with every tab selected.
    pub fn new(entries: Vec<Entry>, config: Config) -> Self {
        let selected = vec![true; entries.len()];
        Picker {
            entries,
            selected,
            config,
            cursor: 0,
            option: 0,
            screen: Screen::Tabs,
        }
    }

    /// Handles one key, and returns the user's choice once there is one.
    pub fn press(&mut self, key: KeyEvent) -> Option<Choice> {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Choice::Later);
        }
        match self.screen {
            Screen::Tabs => self.press_on_tabs(key.code),
            Screen::Options => {
                self.press_on_options(key.code);
                None
            }
        }
    }

    /// Handles a key on the tabs screen.
    fn press_on_tabs(&mut self, code: KeyCode) -> Option<Choice> {
        let last = self.entries.len().saturating_sub(1);
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (self.cursor + 1).min(last),
            KeyCode::Char(' ') => {
                if let Some(selected) = self.selected.get_mut(self.cursor) {
                    *selected = !*selected;
                }
            }
            KeyCode::Char('a') => {
                let all = self.selected.iter().all(|selected| *selected);
                self.selected.fill(!all);
            }
            KeyCode::Enter => return Some(Choice::Reopen),
            KeyCode::Char('n' | 'q') | KeyCode::Esc => return Some(Choice::Later),
            KeyCode::Char('x') => return Some(Choice::Forget),
            KeyCode::Char('o') => self.screen = Screen::Options,
            _ => {}
        }
        None
    }

    /// Handles a key on the options screen.
    fn press_on_options(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.option = self.option.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.option = (self.option + 1).min(OPTIONS.len() - 1);
            }
            KeyCode::Char(' ') | KeyCode::Enter => self.toggle_option(),
            KeyCode::Char('o' | 'q') | KeyCode::Esc => self.screen = Screen::Tabs,
            _ => {}
        }
    }

    /// Changes the option that the cursor is on.
    fn toggle_option(&mut self) {
        let config = &mut self.config;
        match self.option {
            0 => config.offer_agents = !config.offer_agents,
            1 => config.offer_shells = !config.offer_shells,
            2 => config.ask_on_start = !config.ask_on_start,
            _ => {
                config.single_window_close = match config.single_window_close {
                    SingleWindowClose::Forget => SingleWindowClose::Offer,
                    SingleWindowClose::Offer => SingleWindowClose::Forget,
                };
            }
        }
    }

    /// Returns whether an option is on, by its place in `OPTIONS`.
    fn option_is_on(&self, index: usize) -> bool {
        match index {
            0 => self.config.offer_agents,
            1 => self.config.offer_shells,
            2 => self.config.ask_on_start,
            _ => self.config.single_window_close == SingleWindowClose::Offer,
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
        let were_open = if count == 1 {
            "1 tab was open".to_string()
        } else {
            format!("{count} tabs were open")
        };
        let mut lines = vec![
            Line::from(format!(" 🐸 kaeru: {were_open} when your terminal closed")),
            Line::default(),
        ];
        let texts = columns(&self.entries);
        for (title, agent) in [("Agent sessions", true), ("Shells", false)] {
            if !self.entries.iter().any(|entry| entry.agent == agent) {
                continue;
            }
            lines.push(Line::from(format!("  {title}")));
            for (index, entry) in self.entries.iter().enumerate() {
                if entry.agent != agent {
                    continue;
                }
                let mark = if self.selected[index] { "[x]" } else { "[ ]" };
                let text = format!("   {mark} {}", texts[index]);
                lines.push(Line::styled(text, self.style(index == self.cursor)));
            }
        }
        lines.push(Line::default());
        lines.push(Line::from(
            "  space toggle   a all   enter reopen   n later   x forget   o options",
        ));
        lines
    }

    /// Returns the lines of the options screen.
    fn option_lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![Line::from(" 🐸 kaeru options"), Line::default()];
        for (index, option) in OPTIONS.iter().enumerate() {
            let mark = if self.option_is_on(index) {
                "[x]"
            } else {
                "[ ]"
            };
            let text = format!("   {mark} {option}");
            lines.push(Line::styled(text, self.style(index == self.option)));
        }
        lines.push(Line::default());
        lines.push(Line::from(
            "  space change   esc back   (changes apply the next time this list opens)",
        ));
        lines
    }

    /// Returns the style of a line: reversed for the line the cursor is on.
    fn style(&self, under_cursor: bool) -> Style {
        if under_cursor {
            Style::new().add_modifier(Modifier::REVERSED)
        } else {
            Style::new()
        }
    }
}

/// Returns each tab as one line of text, in columns that line up: its name,
/// what ran in it, when, its folder and its terminal. The picker and
/// `kaeru list` both show tabs this way. A column that is empty for every
/// tab is left out.
pub fn columns(entries: &[Entry]) -> Vec<String> {
    let mut widths = [0; 5];
    for entry in entries {
        for (width, cell) in widths.iter_mut().zip(cells(entry)) {
            *width = (*width).max(cell.width());
        }
    }
    entries
        .iter()
        .map(|entry| {
            let shown: Vec<String> = cells(entry)
                .into_iter()
                .zip(widths)
                .filter(|&(_, width)| width > 0)
                .map(|(cell, width)| pad(cell, width))
                .collect();
            shown.join("   ").trim_end().to_string()
        })
        .collect()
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
        let lines = picker.lines();
        terminal.draw(|frame| frame.render_widget(Paragraph::new(lines), frame.area()))?;
        if let Event::Key(key) = read()?
            && key.kind == KeyEventKind::Press
            && let Some(choice) = picker.press(key)
        {
            return Ok(choice);
        }
    }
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
            Config::default(),
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn every_tab_starts_selected() {
        assert_eq!(picker().selected, [true, true, true]);
    }

    #[test]
    fn space_toggles_the_tab_under_the_cursor() {
        let mut picker = picker();
        picker.press(key(KeyCode::Down));
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(picker.selected, [true, false, true]);
    }

    #[test]
    fn a_selects_all_or_none() {
        let mut picker = picker();
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.selected, [false, false, false]);
        picker.press(key(KeyCode::Char(' ')));
        picker.press(key(KeyCode::Char('a')));
        assert_eq!(picker.selected, [true, true, true]);
    }

    #[test]
    fn the_cursor_stays_on_the_list() {
        let mut picker = picker();
        picker.press(key(KeyCode::Up));
        for _ in 0..5 {
            picker.press(key(KeyCode::Down));
        }
        picker.press(key(KeyCode::Char(' ')));
        assert_eq!(picker.selected, [true, true, false]);
    }

    #[test]
    fn each_choice_has_its_key() {
        assert_eq!(picker().press(key(KeyCode::Enter)), Some(Choice::Reopen));
        assert_eq!(picker().press(key(KeyCode::Char('n'))), Some(Choice::Later));
        assert_eq!(picker().press(key(KeyCode::Esc)), Some(Choice::Later));
        assert_eq!(
            picker().press(key(KeyCode::Char('x'))),
            Some(Choice::Forget)
        );
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(picker().press(control_c), Some(Choice::Later));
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
        assert_eq!(picker.press(key(KeyCode::Enter)), Some(Choice::Reopen));
    }

    #[test]
    fn the_list_has_a_section_for_each_kind_of_tab() {
        let text: Vec<String> = picker()
            .tab_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert!(text[0].contains("3 tabs were open"));
        assert!(text.iter().any(|line| line == "  Agent sessions"));
        assert!(text.iter().any(|line| line == "  Shells"));
        let only_shells = Picker::new(vec![entry("web-ui", false)], Config::default());
        let text: Vec<String> = only_shells
            .tab_lines()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert!(text[0].contains("1 tab was open"));
        assert!(!text.iter().any(|line| line == "  Agent sessions"));
    }

    #[test]
    fn the_picker_shows_and_reads_key_presses_until_one_chooses() {
        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        let mut picker = picker();
        let release =
            KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Release);
        let mut events = [
            Event::FocusGained,
            Event::Key(key(KeyCode::Down)),
            // Windows also reports when a key is let go, which changes nothing.
            Event::Key(release),
            Event::Key(key(KeyCode::Char(' '))),
            Event::Key(key(KeyCode::Char('x'))),
        ]
        .into_iter();
        let read = || Ok(events.next().expect("x chooses"));
        let choice = choose(&mut terminal, &mut picker, read).unwrap();
        assert_eq!(choice, Choice::Forget);
        assert_eq!(picker.selected, [true, false, true]);
        let shown: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(Cell::symbol)
            .collect();
        assert!(shown.contains("3 tabs were open"));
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
            columns(&[agent, shell.clone()]),
            [
                r"api-server   Claude Code   40 minutes ago   ~\code\api-server   Windows Terminal"
                    .to_string(),
                format!(
                    r"web-ui{}PowerShell{}~\code\web-ui{}Windows Terminal",
                    gap(7),
                    gap(21),
                    gap(7)
                ),
            ]
        );
        assert_eq!(
            columns(&[shell]),
            [r"web-ui   PowerShell   ~\code\web-ui   Windows Terminal"]
        );
    }
}
