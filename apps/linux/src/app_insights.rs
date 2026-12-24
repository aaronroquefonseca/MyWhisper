//! Usage totals and the speaking activity calendar of the Activity page.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Grid, Label, Orientation, Overlay};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::app::AppState;
use crate::dates;
use crate::i18n::{tr, trf};

const WEEKS: i32 = 24;
const CELL: i32 = 9;
const GAP: i32 = 3;

/// Recompute stats straight from the database (same derivation as
/// `AppState::load`, so live refreshes match startup values).
fn refresh_stats(state: &Rc<AppState>) -> crate::settings::UsageStats {
    let mut stats = state.store.usage_stats().unwrap_or_default();
    stats.streak_days = super::app::streak_days(&state.store);
    stats
}

fn compact_words(n: u64) -> String {
    if n >= 1000 {
        let k = n as f64 / 1000.0;
        if k >= 100.0 {
            format!("{:.0}K", k)
        } else if k >= 10.0 {
            format!("{:.1}K", k)
        } else {
            format!("{:.1}K", (k * 10.0).round() / 10.0)
        }
    } else {
        n.to_string()
    }
}

/// Real per-day aggregates from the database: epoch day -> words.
/// Empty map means no recorded activity (honest empty heatmap).
fn aggregate_map(state: &AppState) -> HashMap<i64, i64> {
    state
        .store
        .daily_aggregates((WEEKS * 7 + 7) as u32)
        .unwrap_or_default()
        .into_iter()
        .map(|(day, words, _)| (day, words))
        .collect()
}

/// GitHub-style level from a real word count.
fn level_of(words: i64) -> i32 {
    if words <= 0 {
        0
    } else if words < 50 {
        1
    } else if words < 200 {
        2
    } else {
        3
    }
}

/// Epoch day for a heatmap cell: `week` columns from the left, `day` rows down.
fn cell_epoch_day(week: i32, day: i32) -> i64 {
    let today = dates::today();
    let saturday = today + 6 - dates::weekday_index(today);
    saturday - ((WEEKS - 1 - week) * 7 + (6 - day)) as i64
}

fn level_class(cell: &GtkBox, level: i32) {
    cell.add_css_class("heat");
    if level > 0 {
        cell.add_css_class(&format!("heat-{level}"));
    }
}

/// The calendar cells by epoch day, and the one that is marked.
#[derive(Default)]
struct Calendar {
    cells: RefCell<HashMap<i64, GtkBox>>,
    marked: Cell<Option<i64>>,
    /// The day the arrow keys are at.
    cursor: Cell<Option<i64>>,
}

impl Calendar {
    /// Outline the day the history is at.
    fn mark(&self, day: i64) {
        if self.marked.get() == Some(day) {
            return;
        }
        let cells = self.cells.borrow();
        if let Some(cell) = self.marked.take().and_then(|old| cells.get(&old)) {
            cell.remove_css_class("current");
        }
        if let Some(cell) = cells.get(&day) {
            cell.add_css_class("current");
            self.marked.set(Some(day));
        }
    }

    /// Move the arrow keys' day, and say it to a screen reader.
    fn point(&self, calendar: &Overlay, day: i64) {
        let cells = self.cells.borrow();
        let Some(cell) = cells.get(&day) else { return };
        if let Some(old) = self
            .cursor
            .replace(Some(day))
            .and_then(|old| cells.get(&old))
        {
            old.remove_css_class("cursor");
        }
        cell.add_css_class("cursor");
        calendar.update_property(&[
            gtk4::accessible::Property::ValueMin(cell_epoch_day(0, 0) as f64),
            gtk4::accessible::Property::ValueMax(dates::today() as f64),
            gtk4::accessible::Property::ValueNow(day as f64),
            gtk4::accessible::Property::ValueText(&cell.tooltip_text().unwrap_or_default()),
        ]);
    }

    /// Arrow keys, on a grid with a column for each week.
    fn key(&self, calendar: &Overlay, key: gtk4::gdk::Key) -> bool {
        use gtk4::gdk::Key;
        let (first, today) = (cell_epoch_day(0, 0), dates::today());
        let at = self.cursor.get().unwrap_or(today);
        let day = match key {
            Key::Up => at - 1,
            Key::Down => at + 1,
            Key::Left => at - 7,
            Key::Right => at + 7,
            Key::Home => first,
            Key::End => today,
            _ => return false,
        };
        self.point(calendar, day.clamp(first, today));
        true
    }

    /// (Re)build the month row and the day grid from live aggregates.
    fn fill(&self, calendar: &Overlay, state: &AppState) {
        let column = GtkBox::new(Orientation::Vertical, 0);
        calendar.set_child(Some(&column));
        let marked = self.marked.take();
        let mut cells = self.cells.borrow_mut();
        cells.clear();
        let months = gtk4::Fixed::new();
        let pitch = CELL + GAP;
        months.set_size_request(WEEKS * pitch - GAP, 22);
        let month_of = |week| dates::civil(cell_epoch_day(week, 0)).1;
        let mut previous = 0;
        for week in 0..WEEKS {
            let month = month_of(week);
            if month == previous {
                continue;
            }
            previous = month;
            let label = Label::new(Some(dates::month(cell_epoch_day(week, 0))));
            label.add_css_class("dim");
            label.add_css_class("calendar-month");
            let next_month = (week + 1..WEEKS)
                .find(|&other| month_of(other) != month)
                .unwrap_or(WEEKS);
            let (_, label_width, _, _) = label.measure(Orientation::Horizontal, -1);
            if (next_month - week) * pitch >= label_width + 4 {
                months.put(&label, f64::from(week * pitch), 0.0);
            }
        }
        column.append(&months);

        let grid = Grid::new();
        grid.set_row_spacing(GAP as u32);
        grid.set_column_spacing(GAP as u32);
        let aggregates = aggregate_map(state);
        let today = dates::today();
        for week in 0..WEEKS {
            for day in 0..7 {
                let epoch = cell_epoch_day(week, day);
                if epoch > today {
                    continue;
                }
                let words = aggregates.get(&epoch).copied().unwrap_or(0);
                let cell = GtkBox::new(Orientation::Horizontal, 0);
                cell.set_size_request(CELL, CELL);
                level_class(&cell, level_of(words));
                if words > 0 {
                    cell.set_cursor_from_name(Some("pointer"));
                }
                let unit = tr(if words == 1 {
                    "insights.word.one"
                } else {
                    "insights.word.many"
                });
                cell.set_tooltip_text(Some(&trf(
                    "insights.heat.tooltip",
                    &[
                        ("date", &dates::long(epoch, today)),
                        ("words", &words.to_string()),
                        ("unit", unit),
                    ],
                )));
                grid.attach(&cell, week, day, 1, 1);
                cells.insert(epoch, cell);
            }
        }
        column.append(&grid);
        drop(cells);
        if let Some(day) = marked {
            self.mark(day);
        }
        if let Some(day) = self.cursor.take() {
            self.point(calendar, day);
        }
    }

    fn day_at(&self, calendar: &Overlay, x: f64, y: f64) -> Option<i64> {
        let hit = calendar.pick(x, y, gtk4::PickFlags::DEFAULT)?;
        self.cells
            .borrow()
            .iter()
            .find_map(|(&day, cell)| (hit == *cell).then_some(day))
    }
}

/// A small heading with content below, for the column on the right.
pub(crate) fn rail_section(title: &str, children: &[&gtk4::Widget]) -> GtkBox {
    let section = GtkBox::new(Orientation::Vertical, 12);
    section.add_css_class("rail-section");
    let heading = Label::new(Some(title));
    heading.add_css_class("rail-title");
    heading.set_xalign(0.0);
    section.append(&heading);
    for child in children {
        section.append(*child);
    }
    section
}

/// A sentence in the right column, where `**` marks what stands out.
pub(crate) fn rail_text() -> Label {
    let text = Label::new(None);
    text.add_css_class("rail-text");
    text.set_xalign(0.0);
    text.set_wrap(true);
    // Wraps in the column instead of widening it.
    text.set_max_width_chars(20);
    text
}

/// `open_day` runs when a day of the calendar is clicked. Returns the panel
/// and what marks the day the history is at.
pub fn panel(state: &Rc<AppState>, open_day: Rc<dyn Fn(i64)>) -> (GtkBox, Rc<dyn Fn(i64)>) {
    let panel = GtkBox::new(Orientation::Vertical, 0);
    let totals = rail_text();
    panel.append(&rail_section(tr("insights.usage"), &[totals.upcast_ref()]));

    let calendar = Rc::new(Calendar::default());
    // Unlike a box, it can have the focus itself.
    let column = Overlay::builder()
        .accessible_role(gtk4::AccessibleRole::Slider)
        .focusable(true)
        .halign(gtk4::Align::Start)
        .build();
    column.set_widget_name("activity-calendar");
    column.add_css_class("calendar");
    column.update_property(&[gtk4::accessible::Property::Label(tr("insights.activity"))]);
    let click = gtk4::GestureClick::new();
    click.connect_released({
        let (calendar, open_day) = (calendar.clone(), open_day.clone());
        move |click, _, x, y| {
            let day = click
                .widget()
                .and_downcast::<Overlay>()
                .and_then(|column| calendar.day_at(&column, x, y));
            if let Some(day) = day {
                open_day(day);
            }
        }
    });
    column.add_controller(click);
    let focus = gtk4::EventControllerFocus::new();
    focus.connect_enter({
        let calendar = calendar.clone();
        move |focus| {
            if let Some(column) = focus.widget().and_downcast::<Overlay>() {
                let day = calendar.cursor.get().or(calendar.marked.get());
                calendar.point(&column, day.unwrap_or_else(dates::today));
            }
        }
    });
    column.add_controller(focus);
    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed({
        let calendar = calendar.clone();
        move |keys, key, _, _| {
            use gtk4::gdk::Key;
            let Some(column) = keys.widget().and_downcast::<Overlay>() else {
                return gtk4::glib::Propagation::Proceed;
            };
            if matches!(key, Key::Return | Key::KP_Enter | Key::space) {
                if let Some(day) = calendar.cursor.get() {
                    open_day(day);
                }
            } else if !calendar.key(&column, key) {
                return gtk4::glib::Propagation::Proceed;
            }
            gtk4::glib::Propagation::Stop
        }
    });
    column.add_controller(keys);

    let legend = GtkBox::new(Orientation::Horizontal, 4);
    legend.add_css_class("calendar-legend");
    legend.set_size_request(WEEKS * (CELL + GAP) - GAP, -1);
    legend.set_halign(gtk4::Align::Start);
    let small = |text: &str| {
        let label = Label::new(Some(text));
        label.add_css_class("dim");
        label
    };
    let streak = small("");
    streak.set_hexpand(true);
    streak.set_xalign(0.0);
    legend.append(&streak);
    legend.append(&small(tr("insights.less")));
    for level in 0..4 {
        let cell = GtkBox::new(Orientation::Horizontal, 0);
        cell.set_size_request(CELL, CELL);
        cell.set_valign(gtk4::Align::Center);
        level_class(&cell, level);
        legend.append(&cell);
    }
    legend.append(&small(tr("insights.more")));
    panel.append(&rail_section(
        tr("insights.activity"),
        &[column.upcast_ref(), legend.upcast_ref()],
    ));

    let refresh = {
        let state = state.clone();
        let panel = panel.downgrade();
        let calendar = calendar.clone();
        move || {
            let Some(panel) = panel.upgrade() else { return };
            let stats = refresh_stats(&state);
            // Zeros and an empty calendar say nothing.
            panel.set_visible(stats.dictations > 0);
            totals.set_markup(&super::app::bold_markup(&trf(
                if stats.dictations == 1 {
                    "insights.totals.one"
                } else {
                    "insights.totals"
                },
                &[
                    ("words", &compact_words(stats.words_spoken)),
                    ("dictations", &stats.dictations.to_string()),
                    ("wpm", &format!("{:.0}", stats.words_per_minute)),
                ],
            )));
            streak.set_text(&match stats.streak_days {
                0 => String::new(),
                1 => tr("insights.streak.one").to_string(),
                days => trf("insights.streak.many", &[("n", &days.to_string())]),
            });
            calendar.fill(&column, &state);
        }
    };
    refresh();
    {
        let state = state.clone();
        let seen = Cell::new((crate::store::data_gen(), 0i64, dates::today()));
        let weak_panel = panel.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(1500), move || {
            if weak_panel.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            let token = (
                crate::store::data_gen(),
                crate::store::read_gen(&state.store),
                dates::today(),
            );
            if seen.replace(token) != token {
                refresh();
            }
            gtk4::glib::ControlFlow::Continue
        });
    }
    (panel, Rc::new(move |day| calendar.mark(day)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_ends_with_this_week() {
        let today = dates::today();
        let this_week: Vec<_> = (0..7).map(|day| cell_epoch_day(WEEKS - 1, day)).collect();
        assert!(this_week.contains(&today));
        assert_eq!(dates::weekday_index(this_week[0]), 0);
        assert_eq!(cell_epoch_day(0, 0), this_week[0] - 7 * (WEEKS - 1) as i64);
    }
}
