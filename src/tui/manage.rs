//! The screen of `kaeru list` in a terminal, where you manage what kaeru
//! keeps: you turn remembering on or off for an open tab, and forget a tab
//! that waits to come back. Its state changes only through [`Manager::press`]
//! and the methods that record what was done, so that the keys can be tested
//! without a terminal.

use std::io;
use std::path::PathBuf;

use anyhow::Result;
use ratatui::Terminal;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::picker::{self, CHECK_WIDTH, CURSOR, Entry, NO_CURSOR, frame_block, framed, scroll_for};

/// The part of the list a tab is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The tab is open.
    Open,
    /// The tab is gone, and waits to come back.
    Waiting,
    /// The tab's terminal brought it back by itself, and its agent session
    /// waits for `kaeru resume`.
    Left,
    /// You closed the tab, and `kaeru` can still bring it back.
    Closed,
}

/// The parts of the list, in the order they are shown.
pub const SECTIONS: [Section; 4] = [
    Section::Open,
    Section::Waiting,
    Section::Left,
    Section::Closed,
];

/// Whether kaeru remembers an open tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remember {
    /// It does, as it does every tab at first.
    On,
    /// You turned remembering off for the tab.
    Off,
    /// The tab's folder is in the `never-remember` option.
    Folder,
}

/// One tab in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The tab, as the list shows it.
    pub entry: Entry,
    /// The part of the list it is in.
    pub section: Section,
    /// The files of the tab's notes.
    pub paths: Vec<PathBuf>,
    /// The file of the tab's shell note, which holds whether kaeru remembers
    /// the tab, or `None` when the tab has no shell note.
    pub shell: Option<PathBuf>,
    /// Whether kaeru remembers the tab, for an open tab.
    pub remember: Remember,
}

/// A change to make to kaeru's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Turn remembering on or off for the open tab in this row.
    Toggle(usize),
    /// Forget the gone tab in this row.
    Forget(usize),
}

/// What a key press asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// A change to kaeru's notes.
    Act(Action),
    /// Leave the list.
    Quit,
}

/// The screen's state.
#[derive(Debug, Clone)]
pub struct Manager {
    /// The tabs, in the order they are shown: open ones first.
    pub rows: Vec<Row>,
    /// Whether the screen uses colors.
    pub color: bool,
    /// How many columns the screen has, which the lines are fitted to, or 0
    /// when that isn't known.
    pub width: usize,
    /// The row the cursor is on.
    cursor: usize,
    /// A line that says why a key did nothing, until the next key.
    message: Option<String>,
}

impl Manager {
    /// Returns the screen for these tabs, with the cursor on the first one.
    pub fn new(rows: Vec<Row>, color: bool) -> Self {
        Manager {
            rows,
            color,
            width: 0,
            cursor: 0,
            message: None,
        }
    }

    /// Handles a key press, and returns what it asks for, if anything.
    pub fn press(&mut self, key: KeyEvent) -> Option<Step> {
        self.message = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Step::Quit);
        }
        let last = self.rows.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.cursor = (self.cursor + 1).min(last),
            KeyCode::Char('q') | KeyCode::Esc | KeyCode::Enter => return Some(Step::Quit),
            KeyCode::Char(' ') => return self.toggle(),
            KeyCode::Char('x') | KeyCode::Delete => return self.forget(),
            _ => {}
        }
        None
    }

    /// Returns the action that Space asks for on the row under the cursor,
    /// or says why there is none.
    fn toggle(&mut self) -> Option<Step> {
        let row = self.rows.get(self.cursor)?;
        if can_toggle(row) {
            return Some(Step::Act(Action::Toggle(self.cursor)));
        }
        let why = match (row.section, row.remember) {
            (Section::Open, Remember::Folder) => {
                "Its folder is in never-remember, in kaeru's options file, so it stays off."
            }
            (Section::Open, _) => "kaeru doesn't track this tab's shell, so it can't.",
            _ => "Space is for open tabs. To forget a tab that is gone, press x.",
        };
        self.message = Some(why.into());
        None
    }

    /// Returns the action that x asks for on the row under the cursor, or
    /// says why there is none.
    fn forget(&mut self) -> Option<Step> {
        let row = self.rows.get(self.cursor)?;
        if !can_forget(row) {
            self.message = Some(
                "An open tab can't be forgotten. To keep it from coming back, press Space.".into(),
            );
            return None;
        }
        Some(Step::Act(Action::Forget(self.cursor)))
    }

    /// Records that an action was done.
    pub fn done(&mut self, action: Action) {
        match action {
            Action::Toggle(index) => {
                if let Some(row) = self.rows.get_mut(index) {
                    row.remember = match row.remember {
                        Remember::On => Remember::Off,
                        Remember::Off => Remember::On,
                        Remember::Folder => Remember::Folder,
                    };
                }
            }
            Action::Forget(index) => {
                if index < self.rows.len() {
                    self.rows.remove(index);
                }
                self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
            }
        }
    }

    /// Records that an action failed, and why.
    pub fn failed(&mut self, error: &anyhow::Error) {
        self.message = Some(format!("{error:#}"));
    }

    /// Returns the screen's lines.
    fn lines(&self) -> Vec<Line<'static>> {
        let count = self.rows.len();
        let tabs = if count == 1 {
            "1 tab".to_string()
        } else {
            format!("{count} tabs")
        };
        let mut lines = vec![
            Line::from(format!(" 🐸 kaeru: {tabs} tracked")),
            Line::default(),
        ];
        if count == 0 {
            lines.push(Line::from("  No tabs are tracked now."));
        } else {
            let fit = (self.width > CHECK_WIDTH).then(|| self.width - CHECK_WIDTH);
            let entries: Vec<Entry> = self.rows.iter().map(|row| row.entry.clone()).collect();
            let mut texts = picker::table(&entries, fit);
            let header = texts.remove(0);
            lines.push(Line::styled(
                format!("{}{header}", " ".repeat(CHECK_WIDTH)),
                self.paint(Color::DarkGray).add_modifier(Modifier::BOLD),
            ));
            for section in SECTIONS {
                let in_it = self
                    .rows
                    .iter()
                    .filter(|row| row.section == section)
                    .count();
                if in_it == 0 {
                    continue;
                }
                let bold = Style::new().add_modifier(Modifier::BOLD);
                lines.push(Line::styled(
                    format!("  {} ({in_it})", section_title(section)),
                    bold,
                ));
                for (index, row) in self.rows.iter().enumerate() {
                    if row.section == section {
                        lines.push(self.row_line(row, &texts[index], index == self.cursor));
                    }
                }
            }
        }
        lines.push(Line::default());
        let about = self
            .message
            .clone()
            .or_else(|| self.rows.get(self.cursor).map(about));
        lines.push(Line::from(format!("  {}", about.unwrap_or_default())));
        lines.push(self.keys());
        lines
    }

    /// Returns a tab's line: an open tab's starts with `[x]` when kaeru
    /// remembers it, `[ ]` when you turned that off, and `[-]` when its
    /// folder keeps it off. The line the cursor is on starts with `>` and is
    /// reversed instead, without colors.
    fn row_line(&self, row: &Row, text: &str, under_cursor: bool) -> Line<'static> {
        let (mark, color) = match (row.section, row.remember) {
            (Section::Open, Remember::On) => ("[x]", Color::Green),
            (Section::Open, Remember::Off) => ("[ ]", Color::DarkGray),
            (Section::Open, Remember::Folder) => ("[-]", Color::DarkGray),
            _ => ("   ", Color::Reset),
        };
        if under_cursor {
            let reversed = Style::new().add_modifier(Modifier::REVERSED);
            return Line::styled(format!("{CURSOR}{mark} {text}"), reversed);
        }
        Line::from(vec![
            Span::raw(NO_CURSOR),
            Span::styled(mark, self.paint(color)),
            Span::raw(format!(" {text}")),
        ])
    }

    /// Returns the line that lists the keys. A key that does nothing on the
    /// row under the cursor is gray, so that you see it before you press it.
    fn keys(&self) -> Line<'static> {
        let row = self.rows.get(self.cursor);
        let keys = [
            ("up/down", "move", true),
            ("space", "remember on/off", row.is_some_and(can_toggle)),
            ("x", "forget", row.is_some_and(can_forget)),
            ("q", "quit", true),
        ];
        let mut spans = vec![Span::raw("  ")];
        for (index, (key, action, works)) in keys.into_iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw("   "));
            }
            let (key_color, action_style) = if works {
                (Color::Cyan, Style::new())
            } else {
                (Color::DarkGray, self.paint(Color::DarkGray))
            };
            spans.push(Span::styled(format!("<{key}>"), self.paint(key_color)));
            spans.push(Span::styled(format!(" {action}"), action_style));
        }
        Line::from(spans)
    }

    /// Returns a style with this text color, or no style when colors are
    /// off.
    fn paint(&self, color: Color) -> Style {
        if self.color {
            Style::new().fg(color)
        } else {
            Style::new()
        }
    }
}

/// Returns the title of a part of the list.
pub fn section_title(section: Section) -> &'static str {
    match section {
        Section::Open => "Open",
        Section::Waiting => "Waiting to come back",
        Section::Left => "Brought back by their terminal (run kaeru resume in the tab)",
        Section::Closed => "Recently closed",
    }
}

/// Returns what the row under the cursor means, and what its keys do.
fn about(row: &Row) -> String {
    match (row.section, row.remember) {
        (Section::Open, Remember::On) => {
            "kaeru brings this tab back, and resumes its agent session, if it goes away.".into()
        }
        (Section::Open, Remember::Off) => {
            "kaeru won't bring this tab back, or resume its agent session.".into()
        }
        (Section::Open, Remember::Folder) => {
            "Its folder is in never-remember, so kaeru won't bring it back.".into()
        }
        (Section::Waiting | Section::Closed, _) => {
            "Run kaeru to bring this tab back, or press x to forget it.".into()
        }
        (Section::Left, _) => {
            "Run kaeru resume in this tab to resume its session, or press x to forget it.".into()
        }
    }
}

/// Shows the screen until you quit, and makes each change you ask for with
/// `apply`, which writes kaeru's notes.
///
/// # Errors
///
/// Fails when the terminal can't be drawn on or read from.
pub fn run(manager: &mut Manager, apply: impl FnMut(Action, &Row) -> Result<()>) -> Result<()> {
    // A failed start may have set up part of the terminal already.
    let mut terminal = ratatui::try_init().inspect_err(|_| ratatui::restore())?;
    let result = show(&mut terminal, manager, event::read, apply);
    ratatui::restore();
    result
}

/// Draws the screen and reads events until you quit.
fn show<B: Backend>(
    terminal: &mut Terminal<B>,
    manager: &mut Manager,
    mut read: impl FnMut() -> io::Result<Event>,
    mut apply: impl FnMut(Action, &Row) -> Result<()>,
) -> Result<()>
where
    B::Error: Send + Sync + 'static,
{
    loop {
        let size = terminal.size()?;
        let mut area = Rect::new(0, 0, size.width, size.height);
        let framed = framed(area);
        if framed {
            manager.width = usize::from(area.width.saturating_sub(2));
            let needed = u16::try_from(manager.lines().len() + 2).unwrap_or(u16::MAX);
            area.height = area.height.min(needed);
        }
        let inner = if framed {
            frame_block(manager.color).inner(area)
        } else {
            area
        };
        manager.width = usize::from(inner.width);
        let lines = manager.lines();
        terminal.draw(|frame| {
            if framed {
                frame.render_widget(frame_block(manager.color), area);
            }
            let scroll = scroll_for(&lines, inner.height);
            frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
        })?;
        let Event::Key(key) = read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match manager.press(key) {
            Some(Step::Quit) => return Ok(()),
            Some(Step::Act(action)) => {
                let index = match action {
                    Action::Toggle(index) | Action::Forget(index) => index,
                };
                let row = manager.rows[index].clone();
                match apply(action, &row) {
                    Ok(()) => manager.done(action),
                    Err(error) => manager.failed(&error),
                }
            }
            None => {}
        }
    }
}

/// Says whether Space turns remembering on or off for this row: only for an
/// open tab whose shell kaeru tracks and whose folder isn't in
/// never-remember.
fn can_toggle(row: &Row) -> bool {
    row.section == Section::Open && row.remember != Remember::Folder && row.shell.is_some()
}

/// Says whether x forgets this row: only a tab that is gone can be
/// forgotten.
fn can_forget(row: &Row) -> bool {
    row.section != Section::Open
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Cell;

    use super::*;

    fn row(name: &str, section: Section, remember: Remember) -> Row {
        Row {
            entry: Entry {
                agent: false,
                name: name.into(),
                what: "zsh".into(),
                when: "just now".into(),
                folder: format!("~/code/{name}"),
                terminal: "Ghostty".into(),
            },
            section,
            paths: vec![PathBuf::from(format!("{name}.json"))],
            shell: Some(PathBuf::from(format!("{name}.json"))),
            remember,
        }
    }

    fn manager() -> Manager {
        Manager::new(
            vec![
                row("api-server", Section::Open, Remember::On),
                row(".ssh", Section::Open, Remember::Folder),
                row("web-ui", Section::Waiting, Remember::On),
            ],
            false,
        )
    }

    #[test]
    fn a_closed_tab_shows_last_and_can_be_forgotten() {
        let mut manager = manager();
        manager
            .rows
            .push(row("docs", Section::Closed, Remember::On));
        let lines = text(&manager);
        let place = |wanted: &str| lines.iter().position(|line| line.contains(wanted));
        assert!(place("Recently closed (1)") > place("Waiting to come back (1)"));
        for _ in 0..3 {
            manager.press(key(KeyCode::Down));
        }
        assert_eq!(manager.press(key(KeyCode::Char(' '))), None);
        let step = manager.press(key(KeyCode::Char('x')));
        assert_eq!(step, Some(Step::Act(Action::Forget(3))));
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn text(manager: &Manager) -> Vec<String> {
        manager.lines().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn space_turns_remembering_on_and_off_for_an_open_tab() {
        let mut manager = manager();
        let step = manager.press(key(KeyCode::Char(' ')));
        assert_eq!(step, Some(Step::Act(Action::Toggle(0))));
        manager.done(Action::Toggle(0));
        assert_eq!(manager.rows[0].remember, Remember::Off);
        assert!(
            text(&manager)
                .iter()
                .any(|line| line.contains("> [ ] api-server"))
        );
        manager.done(Action::Toggle(0));
        assert_eq!(manager.rows[0].remember, Remember::On);
    }

    #[test]
    fn a_tab_in_a_never_remember_folder_stays_off() {
        let mut manager = manager();
        manager.press(key(KeyCode::Down));
        assert_eq!(manager.press(key(KeyCode::Char(' '))), None);
        assert!(
            text(&manager)
                .iter()
                .any(|line| line.contains("never-remember"))
        );
        // The next key clears the message.
        manager.press(key(KeyCode::Char('j')));
        assert!(!text(&manager).iter().any(|line| line.contains("stays off")));
    }

    #[test]
    fn a_key_that_does_nothing_on_the_row_is_gray() {
        let color_of = |manager: &Manager, key: &str| {
            manager
                .keys()
                .spans
                .iter()
                .find(|span| span.content == format!("<{key}>"))
                .and_then(|span| span.style.fg)
        };
        let mut manager = manager();
        manager.color = true;
        assert_eq!(color_of(&manager, "space"), Some(Color::Cyan));
        assert_eq!(color_of(&manager, "x"), Some(Color::DarkGray));
        manager.cursor = 1; // its folder is in never-remember
        assert_eq!(color_of(&manager, "space"), Some(Color::DarkGray));
        manager.cursor = 2; // gone
        assert_eq!(color_of(&manager, "space"), Some(Color::DarkGray));
        assert_eq!(color_of(&manager, "x"), Some(Color::Cyan));
        assert_eq!(color_of(&manager, "q"), Some(Color::Cyan));
    }

    #[test]
    fn x_forgets_only_a_gone_tab() {
        let mut manager = manager();
        assert_eq!(manager.press(key(KeyCode::Char('x'))), None);
        assert!(
            text(&manager)
                .iter()
                .any(|line| line.contains("can't be forgotten"))
        );
        manager.press(key(KeyCode::Down));
        manager.press(key(KeyCode::Down));
        let step = manager.press(key(KeyCode::Char('x')));
        assert_eq!(step, Some(Step::Act(Action::Forget(2))));
        manager.done(Action::Forget(2));
        assert_eq!(manager.rows.len(), 2);
        // The cursor stays on a row.
        assert_eq!(manager.cursor, 1);
        assert!(!text(&manager).iter().any(|line| line.contains("Waiting")));
    }

    #[test]
    fn q_esc_enter_and_control_c_quit() {
        for code in [KeyCode::Char('q'), KeyCode::Esc, KeyCode::Enter] {
            assert_eq!(manager().press(key(code)), Some(Step::Quit));
        }
        let control_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(manager().press(control_c), Some(Step::Quit));
    }

    #[test]
    fn the_screen_applies_each_change_and_shows_the_result() {
        let mut terminal = Terminal::new(TestBackend::new(90, 16)).unwrap();
        let mut manager = manager();
        manager.color = true;
        let mut events = [
            Event::Key(key(KeyCode::Char(' '))),
            Event::Key(key(KeyCode::Char('j'))),
            Event::Key(key(KeyCode::Char('j'))),
            Event::Key(key(KeyCode::Char('x'))),
            Event::Key(key(KeyCode::Char('q'))),
        ]
        .into_iter();
        let mut applied = Vec::new();
        show(
            &mut terminal,
            &mut manager,
            || Ok(events.next().expect("q quits")),
            |action, row| {
                applied.push((action, row.entry.name.clone()));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            applied,
            [
                (Action::Toggle(0), "api-server".to_string()),
                (Action::Forget(2), "web-ui".to_string())
            ]
        );
        let shown: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(Cell::symbol)
            .collect();
        assert!(shown.contains("2 tabs tracked"));
        assert!(shown.contains("[ ] api-server"));
    }

    #[test]
    fn a_failed_change_says_why_and_changes_nothing() {
        let mut terminal = Terminal::new(TestBackend::new(90, 16)).unwrap();
        let mut manager = manager();
        let mut events = [
            Event::Key(key(KeyCode::Char(' '))),
            Event::Key(key(KeyCode::Char('q'))),
        ]
        .into_iter();
        show(
            &mut terminal,
            &mut manager,
            || Ok(events.next().expect("q quits")),
            |_, _| anyhow::bail!("can't write the note"),
        )
        .unwrap();
        assert_eq!(manager.rows[0].remember, Remember::On);
        let shown: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(Cell::symbol)
            .collect();
        assert!(shown.contains("can't write the note"));
    }
}
