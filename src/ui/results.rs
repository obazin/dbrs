//! The results panel: its tabs, and the Results and Summary ones, which are
//! grids. The others have a module each.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::grid::{self, GridOptions};
use super::{
    chart, explain, numbered_title, panel, relations, render_centered, render_error,
    render_waiting, structure,
};
use crate::application::{Application, Focus, Loadable, Tab};
use crate::core::catalog::RelationKind;
use crate::core::catalog::RowEstimate;
use crate::core::query_output::MAX_OUTPUT_BYTES;
use crate::core::runner::Slot;
use crate::core::sql::browse::{Browse, SortDirection};
use crate::format;
use crate::theme;

/// The widest a condition shows above the rows.
const WIDEST_CHIP: usize = 40;

pub fn render(frame: &mut Frame, area: Rect, application: &mut Application) {
    let focused = application.focus == Focus::Results;
    let room = usize::from(area.width.saturating_sub(2));
    let tabs = tabs(application.tab, focused, room);
    let subject = subject(application, focused);
    let has_room = tabs.width() + subject.width() < room;
    let mut block = panel(focused).title(tabs);
    if has_room {
        block = block.title(subject.right_aligned());
    }
    let inner = block.inner(area);
    let bottom = match application.tab {
        Tab::Results => {
            let caption = result_caption(application);
            block = block.title_bottom(Line::styled(caption, theme::muted()));
            render_rows(frame, inner, application)
        }
        Tab::Structure => {
            structure::render(frame, inner, application);
            None
        }
        Tab::Summary => render_summary(frame, inner, application),
        Tab::Chart => chart::render(frame, inner, application),
        Tab::Explain => explain::render(frame, inner, application),
        Tab::Relations => {
            relations::render(frame, inner, application);
            None
        }
    };
    if let Some(bottom) = bottom {
        block = block.title_bottom(bottom.right_aligned());
    }
    frame.render_widget(block, area);
}

/// ` 4  Results  Structure  … `, the shown one lit; without `room` for them
/// all, the shown one alone: ` 4  ‹ Results › `.
fn tabs(shown: Tab, focused: bool, room: usize) -> Line<'static> {
    let mut number = numbered_title(Focus::Results, "", focused);
    number.pop();
    let lit = theme::badge(if focused { theme::ACCENT } else { theme::MUTED });
    let every = Tab::ALL.iter().map(|tab| {
        let style = if *tab == shown { lit } else { theme::muted() };
        Span::styled(format!(" {} ", tab.title()), style)
    });
    let line: Line = number.iter().cloned().chain(every).collect();
    if line.width() <= room {
        return line;
    }
    number.push(Span::styled(format!(" ‹ {} › ", shown.title()), lit));
    Line::from(number)
}

/// What the tab is about: the rows' source and their count, or the current
/// relation.
fn subject(application: &Application, focused: bool) -> Line<'static> {
    let relation = application.current_relation();
    let browse = application.browse();
    let shows_query = browse.is_some_and(|browse| browse.relation_name().is_none());
    if application.tab.is_about_the_statement() && shows_query {
        return Line::styled(" query ", theme::title(focused));
    }
    let Some(relation) = relation else {
        return Line::default();
    };
    let kind_style = match relation.kind {
        RelationKind::Table => theme::muted(),
        RelationKind::View => Style::new().fg(theme::VIEW),
    };
    let count = match &application.results.count {
        _ if shows_query => String::new(),
        Loadable::Ready(count) => format!(" {} rows", format::grouped_count(*count)),
        Loadable::Loading => " counting…".to_string(),
        _ => String::new(),
    };
    Line::from(vec![
        Span::styled(
            format!(" {} ", relation.name.display()),
            theme::title(focused),
        ),
        Span::styled(relation.kind.label(), kind_style),
        Span::styled(format!("{count} "), theme::muted()),
    ])
}

/// The rows of the statement, under its filters and sorts; gives the grid's
/// position line.
fn render_rows(
    frame: &mut Frame,
    area: Rect,
    application: &mut Application,
) -> Option<Line<'static>> {
    let Some(browse) = application.browse() else {
        let message = if application.catalog.relations.is_empty() {
            "This database has no tables or views."
        } else {
            "Open a table, or run a query: its rows show here."
        };
        render_centered(frame, area, vec![Line::styled(message, theme::muted())]);
        return None;
    };
    let chips_height = u16::from(!browse.is_whole() && area.height >= 8);
    let [chips_area, area] =
        Layout::vertical([Constraint::Length(chips_height), Constraint::Fill(1)]).areas(area);
    if chips_height > 0 {
        let chips = chips(browse, usize::from(chips_area.width));
        frame.render_widget(Paragraph::new(chips), chips_area);
    }
    if render_unread(frame, area, application) {
        return None;
    }
    let focused = application.focus == Focus::Results;
    let loading = application.results.loading_offset.is_some();
    let needle = application.search.text.to_lowercase();
    let what = format!("reading {}", application.source_name());
    let results = &mut application.results;
    let Some(grid) = results.grid.as_mut() else {
        render_waiting(frame, area, application, &what, Slot::Rows);
        return None;
    };
    if grid.columns.is_empty() {
        let message = if results.oversized {
            format!(
                "The results take more than the {} MiB dbrs reads: none of these rows had room.",
                MAX_OUTPUT_BYTES >> 20
            )
        } else {
            "The statement ran and returned no rows.".to_string()
        };
        render_centered(frame, area, vec![Line::styled(message, theme::muted())]);
        return None;
    }
    let sorts = results.browse.as_ref().map(|browse| &browse.sorts[..]);
    let options = GridOptions {
        focused,
        sorts: sorts.unwrap_or_default(),
        more_rows: !results.exhausted || results.truncated,
        needle: &needle,
    };
    let mut position = grid::render(frame, area, grid, &options);
    if loading {
        let reading = Span::styled(" reading…", Style::new().fg(theme::ACCENT));
        position.spans.insert(0, reading);
    }
    Some(position)
}

/// Says why the statement has no rows to show, when it failed or was cancelled:
/// the grid then holds those of the statement before.
pub(super) fn render_unread(frame: &mut Frame, area: Rect, application: &Application) -> bool {
    let results = &application.results;
    if let Some(error) = &results.error {
        render_error(frame, area, application.engine(), error);
    } else if results.cancelled {
        let message = "cancelled: r reads the rows";
        render_centered(frame, area, vec![Line::styled(message, theme::muted())]);
    }
    results.error.is_some() || results.cancelled
}

/// The conditions, then the sorts, of the rows: ` stock > 250   name ↑ `.
/// Those without room are only counted.
fn chips(browse: &Browse, width: usize) -> Line<'static> {
    let conditions = browse
        .conditions
        .iter()
        .map(|condition| format::truncate(&condition.display(), WIDEST_CHIP));
    let sorts = browse.sorts.iter().map(|sort| {
        let arrow = match sort.direction {
            SortDirection::Ascending => "↑",
            SortDirection::Descending => "↓",
        };
        format!(
            "{} {arrow}",
            format::truncate(&format::name(&sort.column), WIDEST_CHIP)
        )
    });
    let chips: Vec<String> = conditions.chain(sorts).collect();
    let mut line = Line::default();
    for (position, chip) in chips.iter().enumerate() {
        let after = chips.len() - position - 1;
        let count_room = if after == 0 { 0 } else { 9 };
        if line.width() + format::width(chip) + 3 + count_room > width {
            let more = format!("+{} more", after + 1);
            line.push_span(Span::styled(more, theme::muted()));
            break;
        }
        line.push_span(Span::styled(format!(" {chip} "), theme::chip()));
        line.push_span(Span::raw(" "));
    }
    line
}

/// How a query's result came: its time, and whether the row limit or a later
/// statement cut it.
fn result_caption(application: &Application) -> String {
    let results = &application.results;
    let (Some(_), None, Some(elapsed)) = (&results.grid, &results.error, results.elapsed) else {
        return String::new();
    };
    let mut text = format!(" {}", format::duration(elapsed));
    if results.oversized {
        text.push_str(" · stopped at the memory limit");
    } else if results.truncated {
        let limit = format::grouped_count(application.settings().row_limit as u64);
        text.push_str(&format!(" · stopped at {limit} rows"));
    }
    if results.result_count > 1 {
        text.push_str(&format!(" · last of {} results", results.result_count));
    }
    text.push(' ');
    text
}

/// The statistics of each column, on request.
fn render_summary(
    frame: &mut Frame,
    area: Rect,
    application: &mut Application,
) -> Option<Line<'static>> {
    let relation = application.current_relation()?;
    let name = relation.name.display();
    let estimate = relation
        .estimated_rows
        .map(|estimate| match estimate {
            RowEstimate::About(rows) => format!(" (about {} rows)", format::grouped_count(rows)),
            RowEstimate::MoreThan(rows) => {
                format!(" (more than {} rows)", format::grouped_count(rows))
            }
        })
        .unwrap_or_default();
    let focused = application.focus == Focus::Results;
    let engine = application.engine();
    match &mut application.summary {
        Loadable::Idle => {
            render_centered(
                frame,
                area,
                summary_invitation(engine.summary_heading(), name, &estimate),
            );
            None
        }
        Loadable::Loading => {
            let what = format!("summarizing {name}");
            render_waiting(frame, area, application, &what, Slot::Summary);
            None
        }
        Loadable::Failed(message) => {
            render_error(frame, area, engine, message);
            None
        }
        Loadable::Ready(grid) => {
            let options = GridOptions {
                focused,
                sorts: &[],
                more_rows: false,
                needle: "",
            };
            Some(grid::render(frame, area, grid, &options))
        }
    }
}

/// What the Summary tab shows before it runs: what it reads, and how to
/// start it.
fn summary_invitation(heading: &str, name: String, estimate: &str) -> Vec<Line<'static>> {
    vec![
        Line::from(vec![
            Span::styled(
                format!("{heading} "),
                Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(name, theme::bold()),
        ]),
        Line::default(),
        Line::styled(
            format!("Reads every row{estimate} for each column's minimum, maximum,"),
            theme::muted(),
        ),
        Line::styled(
            "distinct values, nulls, average, deviation and quartiles.",
            theme::muted(),
        ),
        Line::default(),
        Line::from(vec![
            Span::styled("⏎", theme::key()),
            Span::styled(" run    ", theme::muted()),
            Span::styled("esc", theme::key()),
            Span::styled(" cancels while it runs", theme::muted()),
        ]),
    ]
}
