//! The motions every panel shares: vim's keys and the arrows, with a count.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::grid::Grid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Motion {
    Rows(isize),
    Columns(isize),
    /// To a row, counted from 0.
    ToRow(usize),
    LastRow,
    FirstColumn,
    LastColumn,
}

impl Motion {
    /// The motion of `key`, if it is one; `page` is how many rows show.
    pub(super) fn of(key: KeyEvent, count: Option<usize>, page: usize) -> Option<Motion> {
        let steps = count.unwrap_or(1).min(isize::MAX as usize) as isize;
        let page = page.max(2) as isize;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('d') => Some(Motion::Rows(steps.saturating_mul(page / 2))),
                KeyCode::Char('u') => Some(Motion::Rows(-steps.saturating_mul(page / 2))),
                KeyCode::Char('f') => Some(Motion::Rows(steps.saturating_mul(page))),
                KeyCode::Char('b') => Some(Motion::Rows(-steps.saturating_mul(page))),
                _ => None,
            };
        }
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => Some(Motion::Rows(steps)),
            KeyCode::Char('k') | KeyCode::Up => Some(Motion::Rows(-steps)),
            KeyCode::Char('h') | KeyCode::Left => Some(Motion::Columns(-steps)),
            KeyCode::Char('l') | KeyCode::Right => Some(Motion::Columns(steps)),
            KeyCode::PageDown => Some(Motion::Rows(steps.saturating_mul(page))),
            KeyCode::PageUp => Some(Motion::Rows(-steps.saturating_mul(page))),
            KeyCode::Char('G') => {
                Some(count.map_or(Motion::LastRow, |row| Motion::ToRow(row.saturating_sub(1))))
            }
            KeyCode::Char('0') | KeyCode::Home => Some(Motion::FirstColumn),
            KeyCode::Char('$') | KeyCode::End => Some(Motion::LastColumn),
            _ => None,
        }
    }

    /// Where the motion leads in a list of `length` entries.
    pub(super) fn in_list(self, selected: usize, length: usize) -> usize {
        let last = length.saturating_sub(1);
        match self {
            Motion::Rows(delta) => selected.saturating_add_signed(delta).min(last),
            Motion::ToRow(row) => row.min(last),
            Motion::LastRow => last,
            Motion::Columns(_) | Motion::FirstColumn | Motion::LastColumn => selected.min(last),
        }
    }

    pub(super) fn in_grid(self, grid: &mut Grid) {
        match self {
            Motion::Rows(delta) => grid.move_row(delta),
            Motion::Columns(delta) => grid.move_column(delta),
            Motion::ToRow(row) => grid.move_to_row(row),
            Motion::LastRow => grid.last_row(),
            Motion::FirstColumn => grid.first_column(),
            Motion::LastColumn => grid.last_column(),
        }
    }

    /// Where the motion leads in a text scrolled by lines. The interface
    /// brings it back to the last line there is.
    pub(super) fn in_scroll(self, scroll: u16) -> u16 {
        let line = match self {
            Motion::Rows(delta) => usize::from(scroll).saturating_add_signed(delta),
            Motion::ToRow(row) => row,
            Motion::LastRow => usize::from(u16::MAX),
            _ => usize::from(scroll),
        };
        u16::try_from(line).unwrap_or(u16::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(character: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
    }

    #[test]
    fn a_count_repeats_a_step_and_names_the_row_of_g() {
        assert_eq!(Motion::of(key('j'), Some(5), 20), Some(Motion::Rows(5)));
        assert_eq!(Motion::of(key('G'), Some(5), 20), Some(Motion::ToRow(4)));
        assert_eq!(Motion::of(key('G'), None, 20), Some(Motion::LastRow));
        let half = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert_eq!(Motion::of(half, Some(2), 20), Some(Motion::Rows(-20)));
        assert_eq!(Motion::of(key('z'), None, 20), None);
    }

    #[test]
    fn a_motion_stays_inside_the_list() {
        assert_eq!(Motion::Rows(isize::MAX).in_list(3, 10), 9);
        assert_eq!(Motion::Rows(isize::MIN).in_list(3, 10), 0);
        assert_eq!(Motion::ToRow(4).in_list(0, 0), 0);
        assert_eq!(Motion::LastRow.in_scroll(3), u16::MAX);
    }
}
