//! The Relations tab: the current table in the middle, those it references on
//! the left and those that reference it on the right, one box for each
//! foreign key.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{BorderType, Paragraph};

use super::{panel, render_centered};
use crate::application::{Application, Focus, Side};
use crate::core::catalog::ForeignKey;
use crate::format;
use crate::theme;

/// A side box: its border, and a line for each pair of columns.
const BORDERS: u16 = 2;
/// The columns between two boxes, for the arrow.
const GAP: u16 = 4;

pub fn render(frame: &mut Frame, area: Rect, application: &Application) {
    let Some(relation) = application.current_relation() else {
        return;
    };
    let [title_area, diagram_area] =
        Layout::vertical([Constraint::Length(2), Constraint::Fill(1)]).areas(area);
    let sides = [Side::References, Side::ReferencedBy].map(|side| application.related(side));
    let alone = sides.iter().all(Vec::is_empty);
    let note = if alone {
        "no foreign keys in or out"
    } else {
        "references ◀ this table ◀ referenced by"
    };
    let room = usize::from(area.width).saturating_sub(format::width(note) + 3);
    let title = Line::from(vec![
        Span::styled(
            format!(" {}  ", format::truncate(&relation.name.display(), room)),
            theme::bold(),
        ),
        Span::styled(note, theme::muted()),
    ]);
    frame.render_widget(Paragraph::new(title), title_area);
    let [left, _, center, _, right] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(GAP),
        Constraint::Fill(1),
        Constraint::Length(GAP),
        Constraint::Fill(1),
    ])
    .areas(diagram_area);
    if center.width < 12 || center.height < 3 {
        let message = "no room for the diagram: + zooms the panel";
        render_centered(
            frame,
            diagram_area,
            vec![Line::styled(message, theme::muted())],
        );
        return;
    }
    let left_boxes = render_side(frame, left, application, Side::References, &sides[0]);
    let right_boxes = render_side(frame, right, application, Side::ReferencedBy, &sides[1]);
    let center_box = render_center(frame, center, application);
    for side_box in &left_boxes {
        render_arrow(frame, side_box.right(), side_box, center_box);
    }
    for side_box in &right_boxes {
        render_arrow(frame, center_box.right(), side_box, center_box);
    }
}

/// The boxes of a side, from the one that keeps the selected one on screen;
/// gives where they are.
fn render_side(
    frame: &mut Frame,
    area: Rect,
    application: &Application,
    side: Side,
    keys: &[&ForeignKey],
) -> Vec<Rect> {
    let cursor = application.relations_cursor;
    let selected = (cursor.side == side).then_some(cursor.index);
    let height_of = |key: &ForeignKey| key.columns.len() as u16 + BORDERS;
    // Scrolled so that the selected box is the last one drawn, at worst.
    let mut first = 0;
    if let Some(selected) = selected {
        let up_to = |first: usize| {
            keys[first..=selected]
                .iter()
                .map(|key| height_of(key))
                .fold(0, u16::saturating_add)
        };
        while first < selected && up_to(first) > area.height {
            first += 1;
        }
    }
    let mut boxes = Vec::new();
    let mut top = area.y;
    for (index, key) in keys.iter().enumerate().skip(first) {
        let height = height_of(key).min(area.bottom() - top);
        if height <= BORDERS {
            break;
        }
        let place = Rect::new(area.x, top, area.width, height);
        let name = match side {
            Side::References => &key.referenced,
            _ => &key.relation,
        };
        let pairs: Vec<Line> = key
            .columns
            .iter()
            .zip(&key.referenced_columns)
            .map(|(column, referenced)| {
                let pair = format!(" {} → {}", format::name(column), format::name(referenced));
                let room = usize::from(area.width.saturating_sub(BORDERS));
                Line::styled(format::truncate(&pair, room), theme::muted())
            })
            .collect();
        let lit = selected == Some(index);
        render_box(frame, place, &name.display(), pairs, lit, application);
        boxes.push(place);
        top += height;
    }
    boxes
}

/// The current table with its keys and its first columns; gives its place.
fn render_center(frame: &mut Frame, area: Rect, application: &Application) -> Rect {
    let details = application.details.ready();
    let room = usize::from(area.width.saturating_sub(BORDERS));
    let mut lines: Vec<Line> = details
        .into_iter()
        .flat_map(|details| {
            details.columns.iter().map(|column| {
                let mark = if details.is_primary_key(&column.name) {
                    "◆"
                } else if details.is_foreign_key(&column.name) {
                    "→"
                } else {
                    " "
                };
                let name = format::truncate(&format::name(&column.name), room.saturating_sub(3));
                Line::from(vec![
                    Span::styled(format!(" {mark} "), Style::new().fg(theme::ACCENT)),
                    Span::raw(name),
                ])
            })
        })
        .collect();
    let most = usize::from(area.height.saturating_sub(BORDERS));
    if lines.len() > most {
        let hidden = lines.len() - most + 1;
        lines.truncate(most - 1);
        lines.push(Line::styled(format!(" … {hidden} more"), theme::faint()));
    }
    let height = (lines.len() as u16 + BORDERS).max(3);
    let place = Rect { height, ..area };
    let name = application.current_relation().map(|one| one.name.display());
    let lit = application.relations_cursor.side == Side::Center;
    render_box(
        frame,
        place,
        &name.unwrap_or_default(),
        lines,
        lit,
        application,
    );
    place
}

/// A table; the selected one has a thick border, so that the colour is not
/// the only sign.
fn render_box(
    frame: &mut Frame,
    place: Rect,
    name: &str,
    lines: Vec<Line<'static>>,
    lit: bool,
    application: &Application,
) {
    let focused = lit && application.focus == Focus::Results;
    let name = format::truncate(name, usize::from(place.width.saturating_sub(4)));
    let mut block = panel(focused).title(Span::styled(format!(" {name} "), theme::title(focused)));
    if lit {
        block = block.border_type(BorderType::Thick);
    }
    frame.render_widget(Paragraph::new(lines).block(block), place);
}

/// The arrow of a foreign key, in the gap that starts at `x`, on the first
/// line of the side box: it always points left, to the referenced table.
fn render_arrow(frame: &mut Frame, x: u16, side_box: &Rect, center_box: Rect) {
    let y = side_box.y + 1;
    let style = if y < center_box.bottom() {
        theme::muted()
    } else {
        theme::faint()
    };
    let place = Rect::new(x, y, GAP, 1);
    frame.render_widget(Paragraph::new(Line::styled("◀───", style)), place);
}
