//! The panels and the tabs: which has the keys, which one fills the screen,
//! and the sizes the user gave them.

use super::Application;

/// The panels, in the order of their numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Schema,
    History,
    Editor,
    Results,
}

impl Focus {
    pub const ALL: [Focus; 4] = [Focus::Schema, Focus::History, Focus::Editor, Focus::Results];

    pub fn number(self) -> usize {
        position(&Focus::ALL, self) + 1
    }

    /// Whether the panel is in the left column.
    pub fn is_in_sidebar(self) -> bool {
        matches!(self, Focus::Schema | Focus::History)
    }
}

/// The views of the results panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Results,
    Structure,
    Summary,
    Chart,
    Explain,
    Relations,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Results,
        Tab::Structure,
        Tab::Summary,
        Tab::Chart,
        Tab::Explain,
        Tab::Relations,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Results => "Results",
            Tab::Structure => "Structure",
            Tab::Summary => "Summary",
            Tab::Chart => "Chart",
            Tab::Explain => "Explain",
            Tab::Relations => "Relations",
        }
    }

    /// Whether the tab is about the statement on screen; the others are about
    /// the current relation.
    pub fn is_about_the_statement(self) -> bool {
        matches!(self, Tab::Results | Tab::Chart | Tab::Explain)
    }
}

fn position<T: PartialEq>(all: &[T], one: T) -> usize {
    all.iter().position(|other| *other == one).unwrap_or(0)
}

/// The one `steps` after `one` in `all`, going round.
fn stepped<T: PartialEq + Copy>(all: &[T], one: T, steps: isize) -> T {
    let length = all.len() as isize;
    all[(position(all, one) as isize + steps).rem_euclid(length) as usize]
}

/// The sizes the panels had when last drawn, which resizing starts from and a
/// page of rows is measured by. The interface writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawnSizes {
    pub sidebar_width: u16,
    pub editor_height: u16,
    /// The rows inside the focused panel.
    pub page_height: u16,
}

impl Default for DrawnSizes {
    fn default() -> DrawnSizes {
        DrawnSizes {
            sidebar_width: 34,
            editor_height: 8,
            page_height: 20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Panels {
    /// The focused panel takes the place of all the others.
    pub zoomed: bool,
    /// The width the user gave the left column; without one it follows the
    /// screen.
    pub sidebar_width: Option<u16>,
    /// The height the user gave the SQL panel; without one it follows the
    /// statement.
    pub editor_height: Option<u16>,
    pub drawn: DrawnSizes,
}

impl Panels {
    fn widen_sidebar(&mut self, columns: isize) {
        self.sidebar_width = Some(resized(self.drawn.sidebar_width, columns));
    }

    fn heighten_editor(&mut self, rows: isize) {
        self.editor_height = Some(resized(self.drawn.editor_height, rows));
    }

    fn reset_sizes(&mut self) {
        self.sidebar_width = None;
        self.editor_height = None;
    }
}

fn resized(size: u16, change: isize) -> u16 {
    let size = usize::from(size).saturating_add_signed(change);
    u16::try_from(size).unwrap_or(u16::MAX)
}

/// A side of the focused panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Left,
    Down,
    Up,
    Right,
}

impl Direction {
    pub(super) fn of_key(character: char) -> Option<Direction> {
        match character {
            'h' => Some(Direction::Left),
            'j' => Some(Direction::Down),
            'k' => Some(Direction::Up),
            'l' => Some(Direction::Right),
            _ => None,
        }
    }
}

impl Application {
    pub(super) fn cycle_focus(&mut self, steps: isize) {
        self.focus = stepped(&Focus::ALL, self.focus, steps);
    }

    pub(super) fn focus_towards(&mut self, direction: Direction) {
        self.focus = match (direction, self.focus) {
            (Direction::Left, Focus::Editor) => Focus::Schema,
            (Direction::Left, Focus::Results) => Focus::History,
            (Direction::Right, Focus::Schema) => Focus::Editor,
            (Direction::Right, Focus::History) => Focus::Results,
            (Direction::Down, Focus::Schema) => Focus::History,
            (Direction::Down, Focus::Editor) => Focus::Results,
            (Direction::Up, Focus::History) => Focus::Schema,
            (Direction::Up, Focus::Results) => Focus::Editor,
            (_, focus) => focus,
        };
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    pub(super) fn cycle_tab(&mut self, steps: isize) {
        self.set_tab(stepped(&Tab::ALL, self.tab, steps));
    }

    /// The key after `Ctrl+w`: moves between the panels, or resizes the
    /// focused one by `count`.
    pub(super) fn handle_window_key(&mut self, character: char, count: usize) {
        let count = count.min(usize::from(u16::MAX)) as isize;
        let in_sidebar = self.focus.is_in_sidebar();
        let towards_sidebar = if in_sidebar { count } else { -count };
        let towards_editor = if self.focus == Focus::Editor {
            count
        } else {
            -count
        };
        match character {
            'w' => self.cycle_focus(1),
            'W' => self.cycle_focus(-1),
            '>' => self.panels.widen_sidebar(towards_sidebar),
            '<' => self.panels.widen_sidebar(-towards_sidebar),
            '+' if in_sidebar => self.panels.widen_sidebar(count),
            '-' if in_sidebar => self.panels.widen_sidebar(-count),
            '+' => self.panels.heighten_editor(towards_editor),
            '-' => self.panels.heighten_editor(-towards_editor),
            '=' => self.panels.reset_sizes(),
            other => {
                if let Some(direction) = Direction::of_key(other) {
                    self.focus_towards(direction);
                }
            }
        }
    }
}
