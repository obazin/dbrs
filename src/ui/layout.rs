//! Where everything goes: the numbered panels, then the status line and the
//! hint line under them.

use ratatui::layout::{Constraint, Layout, Rect};

use crate::application::{Focus, Panels};

/// The smallest screen the panels fit in.
pub const MINIMUM_WIDTH: u16 = 60;
pub const MINIMUM_HEIGHT: u16 = 16;

/// From this height, the whole left column is open; below, the panel with the
/// focus takes it and the other shows one line.
const TALL_BODY: u16 = 32;
const FOLDED_HEIGHT: u16 = 3;

/// The least of each part, whatever size the user asks for.
const LEAST_SIDEBAR_WIDTH: u16 = 26;
const LEAST_MAIN_WIDTH: u16 = 34;
const LEAST_EDITOR_HEIGHT: u16 = 5;
const LEAST_RESULTS_HEIGHT: u16 = 7;

/// The parts of the screen. A panel that does not show has no area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenLayout {
    pub schema: Option<Rect>,
    pub history: Option<Rect>,
    pub editor: Option<Rect>,
    pub results: Option<Rect>,
    pub status: Rect,
    pub hints: Rect,
}

impl ScreenLayout {
    pub fn area_of(&self, focus: Focus) -> Option<Rect> {
        match focus {
            Focus::Schema => self.schema,
            Focus::History => self.history,
            Focus::Editor => self.editor,
            Focus::Results => self.results,
        }
    }
}

/// Divides `screen`; `None` when it is too small. `editor_lines` is how many
/// lines the statement has.
pub fn divide(
    screen: Rect,
    focus: Focus,
    panels: &Panels,
    editor_lines: usize,
) -> Option<ScreenLayout> {
    if screen.width < MINIMUM_WIDTH || screen.height < MINIMUM_HEIGHT {
        return None;
    }
    let [body, status, hints] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(screen);
    if panels.zoomed {
        let only = |panel: Focus| (panel == focus).then_some(body);
        return Some(ScreenLayout {
            schema: only(Focus::Schema),
            history: only(Focus::History),
            editor: only(Focus::Editor),
            results: only(Focus::Results),
            status,
            hints,
        });
    }
    let [sidebar, main] = Layout::horizontal([
        Constraint::Length(sidebar_width(body.width, panels.sidebar_width)),
        Constraint::Fill(1),
    ])
    .areas(body);
    let (schema_height, history_height) = match (body.height < TALL_BODY, focus) {
        (false, _) => (Constraint::Fill(2), Constraint::Fill(1)),
        (true, Focus::History) => (Constraint::Length(FOLDED_HEIGHT), Constraint::Fill(1)),
        (true, _) => (Constraint::Fill(1), Constraint::Length(FOLDED_HEIGHT)),
    };
    let [schema, history] = Layout::vertical([schema_height, history_height]).areas(sidebar);
    let editor_height = editor_height(body.height, panels.editor_height, editor_lines);
    let [editor, results] =
        Layout::vertical([Constraint::Length(editor_height), Constraint::Fill(1)]).areas(main);
    Some(ScreenLayout {
        schema: Some(schema),
        history: Some(history),
        editor: Some(editor),
        results: Some(results),
        status,
        hints,
    })
}

fn sidebar_width(width: u16, chosen: Option<u16>) -> u16 {
    let automatic = match width {
        120.. => 34,
        96.. => 30,
        _ => LEAST_SIDEBAR_WIDTH,
    };
    chosen
        .unwrap_or(automatic)
        .clamp(LEAST_SIDEBAR_WIDTH, width - LEAST_MAIN_WIDTH)
}

fn editor_height(height: u16, chosen: Option<u16>, lines: usize) -> u16 {
    let most = match chosen {
        Some(_) => height - LEAST_RESULTS_HEIGHT,
        None => height * 2 / 5,
    };
    let content = u16::try_from(lines).unwrap_or(u16::MAX).saturating_add(2);
    chosen
        .unwrap_or(content.max(8))
        .clamp(LEAST_EDITOR_HEIGHT, most.max(LEAST_EDITOR_HEIGHT))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(width: u16, height: u16, focus: Focus, panels: Panels) -> ScreenLayout {
        divide(Rect::new(0, 0, width, height), focus, &panels, 3).expect("room for the panels")
    }

    #[test]
    fn the_panels_fill_the_screen_above_two_lines() {
        let layout = layout(140, 42, Focus::Schema, Panels::default());
        let (editor, results) = (layout.editor.unwrap(), layout.results.unwrap());
        assert_eq!(layout.schema.unwrap().width, 34);
        assert_eq!(editor.height, 8);
        assert_eq!(editor.height + results.height, 40);
        assert_eq!((layout.status.y, layout.hints.y), (40, 41));
    }

    #[test]
    fn a_short_screen_opens_the_side_panel_with_the_focus() {
        let on_history = layout(80, 24, Focus::History, Panels::default());
        assert_eq!(on_history.schema.unwrap().height, 3);
        let elsewhere = layout(80, 24, Focus::Results, Panels::default());
        assert_eq!(elsewhere.history.unwrap().height, 3);
    }

    #[test]
    fn a_chosen_size_leaves_every_panel_its_least() {
        let panels = Panels {
            sidebar_width: Some(u16::MAX),
            editor_height: Some(u16::MAX),
            ..Panels::default()
        };
        let layout = layout(60, 16, Focus::Results, panels);
        assert_eq!(layout.schema.unwrap().width, 26);
        assert_eq!(layout.results.unwrap().height, 7);
    }

    #[test]
    fn a_zoomed_panel_is_alone() {
        let panels = Panels {
            zoomed: true,
            ..Panels::default()
        };
        let layout = layout(100, 30, Focus::Editor, panels);
        assert_eq!(layout.editor.unwrap(), Rect::new(0, 0, 100, 28));
        assert_eq!(layout.schema, None);
    }

    #[test]
    fn a_screen_too_small_has_no_layout() {
        let small = Rect::new(0, 0, 59, 40);
        assert_eq!(divide(small, Focus::Schema, &Panels::default(), 1), None);
    }
}
