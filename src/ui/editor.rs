//! The SQL panel: the statement in colour with its line numbers, and the
//! cursor while the panel has the keys.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::highlight::highlight_line;
use super::{numbered_title, panel, render_centered};
use crate::application::{Application, EditorMode, Focus};
use crate::format;
use crate::theme;

pub fn render(frame: &mut Frame, area: Rect, application: &mut Application) {
    let focused = application.focus == Focus::Editor;
    let block = titled_panel(application, focused, usize::from(area.width));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let editor = &mut application.editor;
    let (cursor_line, cursor_column) = editor.cursor();
    let number_width = editor.lines().len().to_string().len().max(2) as u16 + 2;
    let [numbers_area, text_area] =
        Layout::horizontal([Constraint::Length(number_width), Constraint::Fill(1)]).areas(inner);
    let height = usize::from(text_area.height).max(1);
    let line = editor.lines()[cursor_line].as_str();
    let before_cursor: String = line.chars().take(cursor_column).collect();
    let cursor_x = format::width(&before_cursor);
    editor.line_offset = window_start(editor.line_offset, cursor_line, height);
    let width = usize::from(text_area.width).max(1);
    editor.column_offset = window_start(editor.column_offset, cursor_x, width);

    if editor.is_blank() && editor.mode == EditorMode::Normal {
        let hint = Line::styled("i to write a query, ⏎ to run it", theme::faint());
        render_centered(frame, text_area, vec![hint]);
    }
    let shown = editor.line_offset..(editor.line_offset + height).min(editor.lines().len());
    let numbers: Vec<Line> = shown
        .clone()
        .map(|index| {
            let style = if focused && index == cursor_line {
                theme::muted()
            } else {
                theme::faint()
            };
            Line::styled(format!("{} ", index + 1), style).right_aligned()
        })
        .collect();
    let lines: Vec<Line> = editor.lines()[shown]
        .iter()
        .map(|line| highlight_line(line))
        .collect();
    let column_offset = u16::try_from(editor.column_offset).unwrap_or(u16::MAX);
    frame.render_widget(Paragraph::new(numbers), numbers_area);
    frame.render_widget(Paragraph::new(lines).scroll((0, column_offset)), text_area);

    if focused {
        let x = text_area.x + (cursor_x - editor.column_offset) as u16;
        let y = text_area.y + (cursor_line - editor.line_offset) as u16;
        if let Some(cell) = frame.buffer_mut().cell_mut((x, y)) {
            let shape = match editor.mode {
                EditorMode::Normal => Modifier::REVERSED,
                EditorMode::Insert => Modifier::REVERSED | Modifier::SLOW_BLINK,
            };
            cell.modifier.insert(shape);
        }
    }
}

/// The panel, titled with what the statement reads, and with the key that runs
/// it once it was edited.
fn titled_panel(application: &Application, focused: bool, width: usize) -> Block<'static> {
    let mut title = numbered_title(Focus::Editor, "SQL", focused);
    let state = match (application.editor.is_edited(), application.editor.mode) {
        (false, _) => "",
        (true, EditorMode::Normal) => " edited: ⏎ runs it ",
        (true, EditorMode::Insert) => " edited: F5 runs it ",
    };
    let taken = Line::from(title.clone()).width() + format::width(state);
    let source = format::truncate(&application.source_name(), width.saturating_sub(taken + 5));
    if !source.is_empty() {
        title.push(Span::styled(format!("· {source} "), theme::muted()));
    }
    let state = Line::styled(state, theme::key()).right_aligned();
    panel(focused).title(Line::from(title)).title(state)
}

/// Where a window of `size` that started at `start` starts now, to have
/// `position` in it.
fn window_start(start: usize, position: usize, size: usize) -> usize {
    start.clamp((position + 1).saturating_sub(size), position)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_moves_only_to_keep_the_cursor_in_it() {
        assert_eq!(window_start(0, 3, 5), 0);
        assert_eq!(window_start(0, 7, 5), 3);
        assert_eq!(window_start(3, 5, 5), 3);
        assert_eq!(window_start(3, 1, 5), 1);
    }
}
