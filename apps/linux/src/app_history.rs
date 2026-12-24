//! The dictations on the Activity page, one section per day.
//!
//! Each entry shows the FINAL transcript (what was pasted). Copy
//! duplicates it to the clipboard; the ⋮ menu adds a word to the
//! dictionary, shows the raw STT output (identical while no
//! post-processor is enabled) and deletes the entry, with undo. Per-entry
//! WPM comes from stored words/duration ("—" when duration is 0).
//!
//! The whole history is in the list, so the scroller can reach any day at
//! once. A day gets its rows when it comes near the screen; until then its
//! section is empty and as high as its rows are expected to be.

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, Orientation, glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use super::app::AppState;
use super::app_scroller::{Mark, Scroller, Target};
use crate::i18n::{tr, trf};
use crate::settings::HistoryEntry;

fn day_key(epoch_secs: i64) -> i64 {
    super::app::local_day(epoch_secs)
}

fn time_label(epoch_secs: i64) -> String {
    glib::DateTime::from_unix_utc(epoch_secs)
        .ok()
        .and_then(|d| d.to_local().ok())
        .and_then(|d| d.format("%H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn entry_wpm(entry: &HistoryEntry) -> String {
    if entry.duration_secs > 0 {
        let wpm = entry.word_count as f64 * 60.0 / entry.duration_secs as f64;
        trf("home.wpm", &[("wpm", &format!("{:.0}", wpm))])
    } else {
        trf("home.wpm", &[("wpm", "—")])
    }
}

/// Where `query` (lowercase) first appears in `text`, in bytes of `text`.
fn find(text: &str, query: &str) -> Option<(usize, usize)> {
    text.char_indices().find_map(|(start, _)| {
        let mut rest = query;
        for (at, c) in text[start..].char_indices() {
            for lower in c.to_lowercase() {
                rest = rest.strip_prefix(lower)?;
                if rest.is_empty() {
                    return Some((start, start + at + c.len_utf8()));
                }
            }
        }
        None
    })
}

fn matching_history(
    store: &crate::store::Store,
    include_discarded: bool,
    query: &str,
) -> rusqlite::Result<Vec<HistoryEntry>> {
    let mut history = store.load_history(i64::MAX as usize, include_discarded)?;
    if !query.is_empty() {
        history.retain(|entry| {
            find(&entry.text, query).is_some() || find(&entry.raw_text, query).is_some()
        });
    }
    Ok(history)
}

/// How many entries of `new` come before the ones that were already there,
/// or `None` when the day changed in another way.
fn added_on_top(old: &[HistoryEntry], new: &[HistoryEntry]) -> Option<usize> {
    new.ends_with(old).then(|| new.len() - old.len())
}

#[derive(Clone, Default)]
pub(crate) struct HistoryViewState {
    query: Rc<RefCell<String>>,
    show_discarded: Rc<Cell<bool>>,
    expanded: Rc<RefCell<HashSet<String>>>,
}

/// One day of the list.
struct Day {
    day: i64,
    entries: Vec<HistoryEntry>,
    section: GtkBox,
    /// Name and date, on the left. It stays on screen with its entries.
    heading: GtkBox,
    name: Label,
    date: Label,
    /// Height that stands in for rows that are not there yet.
    spacer: GtkBox,
    rows: Option<GtkBox>,
}

impl Day {
    fn new(day: i64, entries: Vec<HistoryEntry>, compact: bool, height: i32) -> Self {
        let section = GtkBox::new(Orientation::Horizontal, 0);
        section.add_css_class("history-day");
        let heading = GtkBox::new(Orientation::Vertical, 0);
        heading.add_css_class("day-heading");
        heading.set_valign(gtk4::Align::Start);
        let name = Label::new(None);
        name.add_css_class("day-name");
        name.set_xalign(0.0);
        let date = Label::new(None);
        date.add_css_class("dim");
        date.add_css_class("day-date");
        date.set_xalign(0.0);
        heading.append(&name);
        heading.append(&date);
        if compact {
            section.set_orientation(Orientation::Vertical);
            heading.set_orientation(Orientation::Horizontal);
            heading.set_spacing(8);
        } else {
            heading.set_size_request(HEADING_WIDTH, -1);
        }
        section.append(&heading);
        let spacer = GtkBox::new(Orientation::Vertical, 0);
        spacer.set_size_request(-1, height);
        section.append(&spacer);
        Self {
            day,
            entries,
            section,
            heading,
            name,
            date,
            spacer,
            rows: None,
        }
    }

    fn set_names(&self, today: i64) {
        let (name, date) = crate::dates::heading(self.day, today);
        if self.name.text() != name {
            self.name.set_text(&name);
        }
        self.date.set_visible(!date.is_empty());
        self.date.set_text(&date);
    }
}

/// Gets the day (since 1970) at the top of the list.
type DayListener = Rc<dyn Fn(i64)>;
type MenuAction = Box<dyn Fn(&Rc<History>)>;

/// Column of the day names.
const HEADING_WIDTH: i32 = 124;
/// Column with the time and speed of an entry, or its buttons.
const META_WIDTH: i32 = 148;
const ENTRY_SPACING: i32 = 20;

/// The list and what moves with it. Rows reach it to refresh after a change.
pub(crate) struct History {
    state: Rc<AppState>,
    view: HistoryViewState,
    list: GtkBox,
    /// Covers the top of the list, so days start below it.
    search: GtkBox,
    scroll: glib::WeakRef<gtk4::ScrolledWindow>,
    scroller: Rc<Scroller>,
    days: RefCell<Vec<Day>>,
    /// What the rows on screen were built for: search, canceled, compact.
    shown: RefCell<(String, bool, bool)>,
    compact: Cell<bool>,
    /// The adjustment is being changed from here.
    busy: Cell<bool>,
    settling: Cell<bool>,
    /// An entry that is never shown: tells how high the others will be.
    sample: GtkBox,
    /// The list width the waiting days were measured for.
    measured: Cell<i32>,
    /// The day being read, see `anchor`, and the width and places it was
    /// noted with: a resize must not lead to another day.
    reading: Cell<Option<(i64, f64, f64)>>,
    noted_with: Cell<(i32, f64, f64)>,
    /// Told which day is at the top of the list.
    on_day: RefCell<Option<DayListener>>,
}

impl History {
    pub fn new(
        state: &Rc<AppState>,
        view: &HistoryViewState,
        list: &GtkBox,
        search: &GtkBox,
        scroll: &gtk4::ScrolledWindow,
        content: &GtkBox,
    ) -> Rc<Self> {
        let sample = GtkBox::new(Orientation::Vertical, 0);
        sample.set_visible(false);
        content.append(&sample);
        let this = Rc::new(Self {
            state: state.clone(),
            view: view.clone(),
            list: list.clone(),
            search: search.clone(),
            scroll: scroll.downgrade(),
            scroller: Scroller::new(),
            days: Default::default(),
            shown: Default::default(),
            compact: Default::default(),
            busy: Default::default(),
            settling: Default::default(),
            sample,
            measured: Default::default(),
            reading: Default::default(),
            noted_with: Default::default(),
            on_day: Default::default(),
        });
        let adjustment = scroll.vadjustment();
        adjustment.connect_value_changed({
            let this = Rc::downgrade(&this);
            move |_| {
                if let Some(this) = this.upgrade()
                    && !this.busy.get()
                    && !this.settling.get()
                {
                    this.settle();
                }
            }
        });
        // Sizes change while GTK places widgets; rows can only be added after.
        adjustment.connect_changed({
            let this = Rc::downgrade(&this);
            move |_| {
                if let Some(this) = this.upgrade()
                    && !this.busy.get()
                {
                    this.settle_soon();
                }
            }
        });
        this.scroller.connect(Rc::new(Handle(Rc::downgrade(&this))));
        list.connect_root_notify({
            let this = Rc::downgrade(&this);
            move |list| {
                let Some(root) = list.root().and_downcast::<gtk4::Window>() else {
                    return;
                };
                let this = this.clone();
                root.connect_focus_widget_notify(move |root| {
                    if let (Some(this), Some(focus)) =
                        (this.upgrade(), gtk4::prelude::GtkWindowExt::focus(root))
                    {
                        this.uncover(focus);
                    }
                });
            }
        });
        this
    }

    pub fn scroller(&self) -> &Rc<Scroller> {
        &self.scroller
    }

    pub fn connect_day(&self, on_day: DayListener) {
        self.on_day.replace(Some(on_day));
    }

    /// Day names go above the entries instead of beside them.
    pub fn set_compact(self: &Rc<Self>, compact: bool) {
        if self.compact.replace(compact) != compact {
            if let Some(sample) = self.sample.first_child() {
                self.sample.remove(&sample);
            }
            self.refresh();
        }
    }

    fn clear(&self) {
        self.days.borrow_mut().clear();
        while let Some(child) = self.list.first_child() {
            self.remove_section(&child);
        }
    }

    fn remove_section(&self, section: &gtk4::Widget) {
        // GTK would give the focus to another entry, and scroll there.
        if self.list.focus_child().as_ref() == Some(section) {
            self.scroller.area.grab_focus();
        }
        self.list.remove(section);
    }

    // ------------------------------------------------------ positions

    fn covered(&self) -> f64 {
        // Unlike `height()`, with its padding.
        self.search
            .compute_bounds(&self.search)
            .map_or(0.0, |bounds| bounds.height() as f64)
    }

    fn adjustment(&self) -> Option<gtk4::Adjustment> {
        self.scroll.upgrade().map(|scroll| scroll.vadjustment())
    }

    /// Where the list starts in what scrolls.
    fn list_top(&self) -> f64 {
        self.list
            .parent()
            .and_then(|parent| self.list.compute_bounds(&parent))
            .map_or(0.0, |bounds| bounds.y() as f64)
    }

    fn height(&self, day: &Day) -> f64 {
        let width = if self.list.width() > 0 {
            self.list.width()
        } else {
            -1
        };
        day.section.measure(Orientation::Vertical, width).1 as f64
    }

    /// The entry at the top of the list for a scroll value, counted through
    /// the whole history, with the part of it that is already gone.
    fn entry_at(&self, value: f64) -> f64 {
        let mut y = value + self.covered() - self.list_top();
        let mut before = 0.0;
        for day in self.days.borrow().iter() {
            let height = self.height(day);
            let count = day.entries.len() as f64;
            if y < height {
                return before + (y.max(0.0) / height) * count;
            }
            y -= height;
            before += count;
        }
        before
    }

    fn value_for(&self, entry: f64) -> f64 {
        let mut y = self.list_top() - self.covered();
        let mut left = entry;
        for day in self.days.borrow().iter() {
            let height = self.height(day);
            let count = day.entries.len() as f64;
            if left < count {
                return y + left / count * height;
            }
            y += height;
            left -= count;
        }
        y
    }

    /// The scroller covers what can be at the top of the list.
    fn last_entry(&self, adjustment: &gtk4::Adjustment) -> f64 {
        self.entry_at(adjustment.upper() - adjustment.page_size())
            .max(f64::EPSILON)
    }

    fn day_of(&self, entry: f64) -> Option<usize> {
        let days = self.days.borrow();
        let mut left = entry;
        for (n, day) in days.iter().enumerate() {
            // Half a row, so a day that is a pixel away counts as reached.
            if left + 0.02 < day.entries.len() as f64 {
                return Some(n);
            }
            left -= day.entries.len() as f64;
        }
        days.len().checked_sub(1)
    }

    fn first_entry_of(&self, n: usize) -> f64 {
        self.days.borrow()[..n]
            .iter()
            .map(|day| day.entries.len())
            .sum::<usize>() as f64
    }

    /// The day at the top of the screen, how far down in it, and its height.
    fn anchor(&self) -> Option<(i64, f64, f64)> {
        let mut y = self.adjustment()?.value() + self.covered() - self.list_top();
        self.days.borrow().iter().find_map(|day| {
            let height = self.height(day);
            let here = (0.0..height).contains(&y).then_some((day.day, y, height));
            y -= height;
            here
        })
    }

    /// The day, or the one that takes its place when it is not in the list.
    fn day_at_or_before(&self, day: i64) -> Option<usize> {
        let days = self.days.borrow();
        days.iter()
            .position(|shown| shown.day <= day)
            .or(days.len().checked_sub(1))
    }

    /// Heights changed: what was at the top of the screen goes back there.
    fn restore(&self, anchor: Option<(i64, f64, f64)>, place: impl Fn(f64, f64, f64) -> f64) {
        let (Some(adjustment), Some((key, y, height))) = (self.adjustment(), anchor) else {
            return;
        };
        let Some(n) = self.day_at_or_before(key) else {
            return;
        };
        let (day, now) = {
            let days = self.days.borrow();
            (days[n].day, self.height(&days[n]))
        };
        let into = if day == key {
            place(y, height, now)
        } else {
            0.0
        };
        let value = self.value_for(self.first_entry_of(n)) + into;
        // Less than a pixel is rounding, and would stop a running animation.
        if (value - adjustment.value()).abs() >= 1.0 {
            self.set_value(&adjustment, value);
        }
    }

    // ---------------------------------------------------------- moving

    /// Put an entry at the top of the list. The days it shows get their rows
    /// first: only then is it known where the entry is.
    fn go_to(self: &Rc<Self>, entry: f64) {
        let Some(adjustment) = self.adjustment() else {
            return;
        };
        self.busy.set(true);
        self.reading.set(None);
        let first = self.day_of(entry).unwrap_or(0);
        let mut height = 0.0;
        let days = self.days.borrow().len();
        for n in first..days {
            self.build(n);
            height += self.height(&self.days.borrow()[n]);
            if n > first && height > adjustment.page_size() * 1.5 {
                break;
            }
        }
        self.set_value(&adjustment, self.value_for(entry));
        self.busy.set(false);
        self.settle();
    }

    fn set_value(&self, adjustment: &gtk4::Adjustment, value: f64) {
        // GTK learns the new height at the next frame, and until then would
        // not go further than the old one.
        let height: f64 = self.days.borrow().iter().map(|day| self.height(day)).sum();
        let end = self.list_top() + height + self.list.margin_bottom() as f64;
        adjustment.set_upper(end.max(adjustment.page_size()));
        adjustment.set_value(value);
    }

    /// Show a day. Clears a search that hides it.
    pub fn open_day(self: &Rc<Self>, day: i64) {
        if !self.view.query.borrow().is_empty() {
            let discarded = self.view.show_discarded.get();
            let shown = |entry: &HistoryEntry| day_key(entry.recorded_at) == day;
            if matching_history(&self.state.store, discarded, "")
                .is_ok_and(|all| !all.iter().any(shown))
            {
                return;
            }
            self.search_entry().set_text("");
            self.refresh();
        }
        let Some(n) = self.days.borrow().iter().position(|shown| shown.day == day) else {
            return;
        };
        self.go_to(self.first_entry_of(n));
        // Says which of the days on screen it is.
        let heading = self.days.borrow()[n].heading.clone();
        heading.add_css_class("opened");
        glib::timeout_add_local_once(std::time::Duration::from_millis(1200), move || {
            heading.remove_css_class("opened");
        });
    }

    /// GTK scrolls to what gets the focus, but not out from under the search.
    fn uncover(self: &Rc<Self>, focus: gtk4::Widget) {
        if !focus.is_ancestor(&self.list) {
            return;
        }
        let this = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(this) = this.upgrade() else { return };
            let (Some(scroll), Some(adjustment)) = (this.scroll.upgrade(), this.adjustment())
            else {
                return;
            };
            if let Some(place) = focus.compute_bounds(&scroll) {
                let hidden = this.covered() + 8.0 - f64::from(place.y());
                // A text that starts above the screen is being read.
                if hidden > 0.0 && f64::from(place.height()) < adjustment.page_size() / 2.0 {
                    adjustment.set_value(adjustment.value() - hidden);
                }
            }
        });
    }

    fn search_entry(&self) -> gtk4::SearchEntry {
        super::app::find_named(self.search.upcast_ref(), "activity-search")
            .and_downcast()
            .expect("search field")
    }

    fn settle_soon(self: &Rc<Self>) {
        if self.settling.replace(true) {
            return;
        }
        let this = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = this.upgrade() {
                this.settling.set(false);
                this.settle();
            }
        });
    }

    /// After any change of place or size: rows for the days near the
    /// screen, the day name in view, the scroller and the calendar.
    fn settle(self: &Rc<Self>) {
        let Some(adjustment) = self.adjustment() else {
            return;
        };
        if self.list.width() == 0 {
            return;
        }
        let measured = self.measured.get();
        if measured == 0 {
            self.measure_waiting();
        } else if measured != self.list.width() {
            self.measure_soon();
        }
        self.busy.set(true);
        let places = (self.list.width(), self.list_top(), self.covered());
        if self.noted_with.replace(places) != places {
            // A name held far down keeps its day as high as it was.
            for day in self.days.borrow().iter() {
                day.heading.set_margin_top(0);
            }
            self.restore(self.reading.get(), |y, old, new| y / old * new);
        }
        self.build_near(&adjustment);
        self.reading.set(self.anchor());
        let entry = self.entry_at(adjustment.value());
        let current = self.day_of(entry);
        self.hold_heading(current, &adjustment);
        self.busy.set(false);

        let last = self.last_entry(&adjustment);
        let room = adjustment.upper() - adjustment.page_size();
        self.scroller
            .area
            .set_visible(room > 40.0 && !self.days.borrow().is_empty());
        self.scroller.set_marks(self.marks(last));
        if let Some(day) = current.map(|n| self.days.borrow()[n].day) {
            self.scroller.set_position(
                (entry / last).clamp(0.0, 1.0),
                &crate::dates::long(day, crate::dates::today()),
            );
            let on_day = self.on_day.borrow().clone();
            if let Some(on_day) = on_day {
                on_day(day);
            }
        }
    }

    fn marks(&self, last: f64) -> Vec<Mark> {
        let this_year = crate::dates::civil(crate::dates::today()).0;
        let mut before = 0.0;
        let mut previous = (this_year, 0);
        self.days
            .borrow()
            .iter()
            .map(|day| {
                let (year, month, _) = crate::dates::civil(day.day);
                let at = (before / last).min(1.0);
                before += day.entries.len() as f64;
                let name = crate::dates::month(day.day);
                let month_name = if previous.0 != year {
                    Some(format!("{name} ’{:02}", year.rem_euclid(100)))
                } else {
                    (previous.1 != month).then(|| name.to_string())
                };
                previous = (year, month);
                Mark {
                    at,
                    month: month_name,
                }
            })
            .collect()
    }

    /// Rows for every day up to a page away.
    fn build_near(self: &Rc<Self>, adjustment: &gtk4::Adjustment) {
        let page = adjustment.page_size();
        let top = adjustment.value() + self.covered();
        let anchor = self.anchor();
        let mut built = false;
        let mut y = self.list_top();
        let days = self.days.borrow().len();
        for n in 0..days {
            let height = self.height(&self.days.borrow()[n]);
            if y > top + page * 2.0 {
                break;
            }
            if y + height > top - page {
                built |= self.build(n);
            }
            y += height;
        }
        if built {
            self.restore(anchor, |y, old, new| y / old * new);
        }
    }

    /// How high the days without rows will be, at this width.
    fn measure_waiting(self: &Rc<Self>) {
        self.measured.set(self.list.width());
        let anchor = self.anchor();
        self.busy.set(true);
        for day in self.days.borrow().iter().filter(|day| day.rows.is_none()) {
            day.spacer
                .set_size_request(-1, self.expected_height(&day.entries));
        }
        self.restore(anchor, |y, old, new| y / old * new);
        self.busy.set(false);
    }

    /// Once a resize has ended.
    fn measure_soon(self: &Rc<Self>) {
        let width = self.list.width();
        self.measured.set(width);
        let this = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
            if let Some(this) = this.upgrade()
                && this.list.width() == width
            {
                this.measure_waiting();
                this.settle();
            }
        });
    }

    /// Whether the rows of a day had to be made.
    fn build(self: &Rc<Self>, n: usize) -> bool {
        if self.days.borrow()[n].rows.is_some() {
            return false;
        }
        let rows = GtkBox::new(Orientation::Vertical, 0);
        rows.set_hexpand(true);
        for entry in &self.days.borrow()[n].entries {
            rows.append(&self.entry_row(entry));
        }
        let mut days = self.days.borrow_mut();
        let day = &mut days[n];
        day.section.remove(&day.spacer);
        day.section.append(&rows);
        day.rows = Some(rows);
        true
    }

    /// The name of the day at the top stays in view while its entries pass.
    fn hold_heading(&self, current: Option<usize>, adjustment: &gtk4::Adjustment) {
        let mut y = self.list_top();
        let top = adjustment.value() + self.covered();
        for (n, day) in self.days.borrow().iter().enumerate() {
            let height = self.height(day);
            let margin = match &day.rows {
                Some(rows) if Some(n) == current && !self.compact.get() => {
                    // The heading measures itself with its margin.
                    let own =
                        day.heading.measure(Orientation::Vertical, -1).1 - day.heading.margin_top();
                    let width = self.list.width() - HEADING_WIDTH;
                    let rows = rows.measure(Orientation::Vertical, width).1;
                    (top - y).clamp(0.0, f64::from((rows - own).max(0)))
                }
                _ => 0.0,
            };
            if day.heading.margin_top() != margin as i32 {
                day.heading.set_margin_top(margin as i32);
            }
            y += height;
        }
    }

    // --------------------------------------------------------- content

    pub fn refresh(self: &Rc<Self>) {
        let query = self.view.query.borrow().trim().to_lowercase();
        let discarded = self.view.show_discarded.get();
        let history = match matching_history(&self.state.store, discarded, &query) {
            Ok(found) => found,
            Err(e) => {
                eprintln!("[home] history: {e}");
                super::app::toast(&self.list, tr("feedback.savefailed"));
                return;
            }
        };
        let shown = (query.clone(), discarded, self.compact.get());
        let before = self.shown.replace(shown.clone());
        let new_search = before.0 != query;
        let rebuilt = before != shown;
        let anchor = if new_search { None } else { self.anchor() };
        if rebuilt {
            self.clear();
        }
        let mut old = self.days.take();
        let today = crate::dates::today();
        let mut days: Vec<Day> = Vec::new();
        // The day being read only got new entries on top.
        let mut grew = false;
        // Newest first, so entries of one local day are together.
        for entries in history.chunk_by(|a, b| day_key(a.recorded_at) == day_key(b.recorded_at)) {
            let key = day_key(entries[0].recorded_at);
            // A new dictation must not close an open menu or drop a
            // selection, so what did not change stays as it is.
            let kept = old
                .iter()
                .position(|day| day.day == key)
                .filter(|&n| added_on_top(&old[n].entries, entries).is_some())
                .map(|n| old.remove(n));
            let day = if let Some(mut day) = kept {
                grew |= anchor.is_some_and(|(reading, ..)| reading == key);
                let added = entries.len() - day.entries.len();
                if let Some(rows) = &day.rows {
                    for entry in entries[..added].iter().rev() {
                        rows.prepend(&self.entry_row(entry));
                    }
                } else if added > 0 {
                    day.spacer
                        .set_size_request(-1, self.expected_height(entries));
                }
                day.entries = entries.to_vec();
                day
            } else {
                Day::new(
                    key,
                    entries.to_vec(),
                    self.compact.get(),
                    self.expected_height(entries),
                )
            };
            day.set_names(today);
            days.push(day);
        }

        // Only the sections that changed leave or join the list.
        let mut next = self.list.first_child();
        while let Some(child) = next {
            next = child.next_sibling();
            if !days.iter().any(|day| child == day.section) {
                self.remove_section(&child);
            }
        }
        if days.is_empty() {
            self.list.append(&empty_state(&self.state, &query));
        }
        let mut before: Option<&GtkBox> = None;
        for day in &days {
            if day.section.parent().is_none() {
                self.list.insert_child_after(&day.section, before);
            }
            before = Some(&day.section);
        }
        self.days.replace(days);

        self.busy.set(true);
        if let Some(n) = anchor.and_then(|(key, ..)| self.day_at_or_before(key)) {
            self.build(n);
        }
        self.restore(anchor, |y, old, new| {
            if rebuilt {
                y / old * new
            } else if grew {
                y + new - old
            } else {
                y
            }
        });
        self.busy.set(false);
        // Another search starts with its newest result.
        if new_search
            && self
                .adjustment()
                .is_some_and(|adjustment| adjustment.value() > self.value_for(0.0))
        {
            self.go_to(0.0);
        }
        // Now, so the list isn't empty for a moment.
        self.settle();
    }

    /// How high the rows of some entries will be. Only the texts are laid
    /// out: with years of history, measuring a row for each takes seconds.
    fn expected_height(self: &Rc<Self>, entries: &[HistoryEntry]) -> i32 {
        let width = match self.list.width() {
            0 => return entries.len() as i32 * 52,
            width if self.compact.get() => width,
            width => width - HEADING_WIDTH,
        };
        let sample = self.sample.first_child().unwrap_or_else(|| {
            let row = self.entry_row(&HistoryEntry::default());
            self.sample.append(&row);
            row.upcast()
        });
        let text = sample
            .first_child()
            .and_then(|clamp| clamp.first_child())
            .and_then(|body| body.first_child())
            .and_downcast::<Label>()
            .expect("text of an entry");
        let beside = match sample.last_child() {
            Some(side) if !self.compact.get() => {
                side.measure(Orientation::Horizontal, -1).1 + ENTRY_SPACING
            }
            _ => 0,
        };
        let layout = text.layout().copy();
        layout.set_width((width - beside).min(super::app::COLUMN_WIDTH) * pango::SCALE);
        let lines = |text: &str| {
            layout.set_text(text);
            layout.pixel_size().1
        };
        // One line can be lower than the time beside it.
        let least = sample.measure(Orientation::Vertical, width).1;
        text.set_text("\n");
        let around = sample.measure(Orientation::Vertical, width).1 - lines("\n");
        text.set_text("");
        entries
            .iter()
            .map(|entry| {
                let height = lines(if entry.discarded {
                    tr("home.discarded")
                } else {
                    &entry.text
                });
                (height + around).max(least)
            })
            .sum()
    }

    fn delete(self: &Rc<Self>, entry: &HistoryEntry) {
        if let Err(e) = self.state.store.delete_history(&entry.uuid) {
            eprintln!("[home] delete: {e}");
            super::app::toast(&self.list, tr("feedback.deletefailed"));
            return;
        }
        let data_dir = super::app_settings::data_dir(&self.state);
        crate::audio::set_deleted_audio_aside(&data_dir, &entry.uuid);
        self.changed();
        let this = self.clone();
        let entry = entry.clone();
        let uuid = entry.uuid.clone();
        let audio_dir = data_dir.clone();
        let toast = super::app::undo_toast(&self.list, tr("home.deleted"), move || {
            match this
                .state
                .store
                .restore_history(&entry, &this.state.node_id)
            {
                Ok(uuid) => {
                    crate::audio::restore_deleted_audio(&data_dir, &entry.uuid, &uuid);
                    this.changed();
                }
                Err(e) => {
                    eprintln!("[home] undo delete: {e}");
                    super::app::notify(tr("feedback.undofailed"));
                }
            }
        });
        toast.connect_dismissed(move |_| {
            crate::audio::remove_deleted_audio(&audio_dir, &uuid);
        });
    }

    fn changed(self: &Rc<Self>) {
        self.refresh();
        crate::net::sync_after_change(self.state.db_path.clone(), self.state.creds.clone());
    }

    fn entry_row(self: &Rc<Self>, entry: &HistoryEntry) -> GtkBox {
        let compact = self.compact.get();
        let row = GtkBox::new(
            if compact {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            },
            if compact { 4 } else { ENTRY_SPACING },
        );
        row.add_css_class("history-entry");
        let body = GtkBox::new(Orientation::Vertical, 0);
        // Lines longer than this are hard to follow.
        row.append(&super::app::start_clamp(&body));

        // The time and speed give their place to the buttons when the
        // pointer or the keyboard gets to the entry.
        let side = gtk4::Overlay::new();
        side.set_valign(gtk4::Align::Start);
        side.set_size_request(META_WIDTH, -1);
        let time = time_label(entry.recorded_at);
        let meta = Label::new(Some(&if entry.discarded {
            // A canceled recording has a length but no text.
            format!("{time} · {}s", entry.duration_secs)
        } else {
            format!("{time} · {}", entry_wpm(entry))
        }));
        meta.add_css_class("dim");
        meta.add_css_class("entry-meta");
        let actions = GtkBox::new(Orientation::Horizontal, 6);
        actions.add_css_class("entry-actions");
        actions.set_valign(gtk4::Align::Start);
        let end = if compact {
            side.set_halign(gtk4::Align::Start);
            gtk4::Align::Start
        } else {
            gtk4::Align::End
        };
        meta.set_halign(end);
        actions.set_halign(end);
        side.set_child(Some(&meta));
        side.add_overlay(&actions);
        side.set_measure_overlay(&actions, compact);
        row.append(&side);

        let list = Rc::downgrade(self);
        if entry.discarded {
            let canceled = Label::new(Some(tr("home.discarded")));
            canceled.add_css_class("history-text");
            canceled.add_css_class("dim");
            canceled.set_xalign(0.0);
            canceled.set_wrap(true);
            body.append(&canceled);
            let delete = Button::with_label(tr("home.delete"));
            delete.add_css_class("destructive-action");
            delete.set_focus_on_click(false);
            let entry = entry.clone();
            delete.connect_clicked(move |_| {
                if let Some(list) = list.upgrade() {
                    list.delete(&entry);
                }
            });
            actions.append(&delete);
            return row;
        }

        let text = Label::new(Some(entry.text.as_str()));
        text.set_xalign(0.0);
        text.set_wrap(true);
        text.set_wrap_mode(pango::WrapMode::WordChar);
        text.set_selectable(true);
        text.add_css_class("history-text");
        if let Some((start, end)) = Some(self.shown.borrow().0.as_str())
            .filter(|query| !query.is_empty())
            .and_then(|query| find(&entry.text, query))
        {
            text.set_attributes(Some(&highlight(start, end)));
        }
        body.append(&text);
        if self.view.expanded.borrow().contains(&entry.uuid) {
            body.append(&self.original_text(entry));
        }

        let copy = Button::with_label(tr("home.copy"));
        copy.set_focus_on_click(false);
        {
            let text = entry.text.clone();
            let list = list.clone();
            copy.connect_clicked(move |button| copy_transcript(button, &list, &text));
        }
        actions.append(&copy);
        let more = gtk4::MenuButton::new();
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some(tr("home.more")));
        more.update_property(&[gtk4::accessible::Property::Label(tr("home.more"))]);
        more.set_focus_on_click(false);
        actions.append(&more);
        {
            let entry = entry.clone();
            more.set_create_popup_func(move |more| {
                if let Some(list) = list.upgrade() {
                    more.set_popover(Some(&list.entry_menu(&entry, &text, &body)));
                }
            });
        }
        row
    }

    fn entry_menu(
        self: &Rc<Self>,
        entry: &HistoryEntry,
        text: &Label,
        body: &GtkBox,
    ) -> gtk4::Popover {
        let popover = gtk4::Popover::new();
        let items = GtkBox::new(Orientation::Vertical, 2);
        let item = |label: &str, action: MenuAction| {
            let list = Rc::downgrade(self);
            super::app::menu_item(&popover, &items, label, move || {
                if let Some(list) = list.upgrade() {
                    action(&list);
                }
            })
        };
        item(tr("home.addword.menu"), {
            let text = text.downgrade();
            Box::new(move |list| {
                let Some(text) = text.upgrade() else { return };
                let all = text.text();
                // Bounds are in characters, not bytes.
                let selected: String = text
                    .selection_bounds()
                    .map(|(start, end)| {
                        let (start, end) = (start as usize, end as usize);
                        all.chars().skip(start).take(end - start).collect()
                    })
                    .unwrap_or_default();
                super::app_dictionary::add_word_dialog(&text, &list.state, &all, &selected);
            })
        });
        // Below the text while it is shown.
        let original = body.last_child().filter(|child| child != text);
        let raw_label = if original.is_some() {
            "home.hideraw"
        } else {
            "home.viewraw"
        };
        item(tr(raw_label), {
            let body = body.downgrade();
            let entry = entry.clone();
            Box::new(move |list| {
                let Some(body) = body.upgrade() else { return };
                if let Some(original) = &original {
                    body.remove(original);
                    list.view.expanded.borrow_mut().remove(&entry.uuid);
                } else {
                    body.append(&list.original_text(&entry));
                    list.view.expanded.borrow_mut().insert(entry.uuid.clone());
                }
            })
        });
        item(tr("home.delete"), {
            let entry = entry.clone();
            Box::new(move |list| list.delete(&entry))
        })
        .add_css_class("destructive-action");
        popover.set_child(Some(&items));
        popover
    }

    /// What the speech engine returned, before cleanup.
    fn original_text(self: &Rc<Self>, entry: &HistoryEntry) -> GtkBox {
        let raw_box = GtkBox::new(Orientation::Vertical, 6);
        raw_box.add_css_class("raw-transcript");
        let raw_title = Label::new(Some(tr("home.raw.title")));
        raw_title.set_xalign(0.0);
        raw_title.add_css_class("dim");
        raw_title.set_hexpand(true);
        let raw_head = GtkBox::new(Orientation::Horizontal, 8);
        raw_head.append(&raw_title);
        let copy_raw = Button::with_label(tr("home.copyraw"));
        copy_raw.add_css_class("text-link");
        {
            let text = entry.raw_text.clone();
            let list = Rc::downgrade(self);
            copy_raw.connect_clicked(move |button| copy_transcript(button, &list, &text));
        }
        raw_head.append(&copy_raw);
        raw_box.append(&raw_head);
        let raw = Label::new(Some(entry.raw_text.as_str()));
        raw.set_xalign(0.0);
        raw.set_wrap(true);
        raw.set_wrap_mode(pango::WrapMode::WordChar);
        raw.set_selectable(true);
        raw.add_css_class("dim");
        raw_box.append(&raw);
        if entry.raw_text == entry.text {
            let note = Label::new(Some(tr("home.raw.passthrough")));
            note.set_xalign(0.0);
            note.set_wrap(true);
            note.add_css_class("dim");
            raw_box.append(&note);
        }
        raw_box
    }
}

/// How the scroller reaches the list, without keeping it alive.
struct Handle(Weak<History>);

impl Target for Handle {
    fn seek(&self, at: f64) {
        let Some(list) = self.0.upgrade() else { return };
        let Some(adjustment) = list.adjustment() else {
            return;
        };
        if at <= 0.0 {
            // Above the list too: the shortcut and the status.
            adjustment.set_value(0.0);
        } else if at >= 1.0 {
            list.go_to(list.last_entry(&adjustment));
            adjustment.set_value(adjustment.upper());
        } else {
            list.go_to(at * list.last_entry(&adjustment));
        }
    }

    fn step(&self, days: i32) {
        let Some(list) = self.0.upgrade() else { return };
        let Some(adjustment) = list.adjustment() else {
            return;
        };
        let Some(n) = list.day_of(list.entry_at(adjustment.value())) else {
            return;
        };
        let last = list.days.borrow().len() as i32 - 1;
        let n = (n as i32 + days).clamp(0, last) as usize;
        list.go_to(list.first_entry_of(n));
    }

    fn describe(&self, at: f64) -> Option<(String, String)> {
        let list = self.0.upgrade()?;
        let n = list.day_of(at * list.last_entry(&list.adjustment()?))?;
        let days = list.days.borrow();
        let count = days[n].entries.len();
        Some((
            crate::dates::long(days[n].day, crate::dates::today()),
            if count == 1 {
                tr("home.count.one").to_string()
            } else {
                trf("home.count.many", &[("n", &count.to_string())])
            },
        ))
    }
}

/// The search and the canceled recordings filter.
pub(crate) fn search_row(view: &HistoryViewState) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 18);
    row.add_css_class("history-search");
    let search = gtk4::SearchEntry::new();
    search.set_widget_name("activity-search");
    search.set_placeholder_text(Some(tr("home.search")));
    search.update_property(&[gtk4::accessible::Property::Label(tr("home.search"))]);
    search.set_text(&view.query.borrow());
    search.set_hexpand(true);
    row.append(&search);
    let toggle = gtk4::CheckButton::with_label(tr("home.showdiscarded"));
    toggle.set_widget_name("activity-discarded");
    toggle.set_active(view.show_discarded.get());
    row.append(&toggle);
    row
}

pub(crate) fn connect_search(row: &GtkBox, history: &Rc<History>) {
    let search = history.search_entry();
    search.connect_changed({
        let query = history.view.query.clone();
        move |search| *query.borrow_mut() = search.text().to_string()
    });
    search.connect_search_changed({
        let history = Rc::downgrade(history);
        move |_| {
            if let Some(history) = history.upgrade() {
                history.refresh();
            }
        }
    });
    if let Some(toggle) = row.last_child().and_downcast::<gtk4::CheckButton>() {
        let history = Rc::downgrade(history);
        toggle.connect_toggled(move |toggle| {
            if let Some(history) = history.upgrade() {
                history.view.show_discarded.set(toggle.is_active());
                history.refresh();
            }
        });
    }
}

fn highlight(start: usize, end: usize) -> pango::AttrList {
    let attributes = pango::AttrList::new();
    // The accent of both palettes, see-through enough to read on.
    let color = pango::AttrColor::new_background(0x2a2a, 0xa5a5, 0xbaba);
    let alpha = pango::AttrInt::new_background_alpha(0x5c00);
    for mut attribute in [color.upcast(), alpha.upcast()] as [pango::Attribute; 2] {
        attribute.set_start_index(start as u32);
        attribute.set_end_index(end as u32);
        attributes.insert(attribute);
    }
    attributes
}

fn copy_transcript(button: &Button, list: &Weak<History>, text: &str) {
    let Some(list) = list.upgrade() else { return };
    let backend = list.state.settings.borrow().preferences.copy_backend;
    match crate::clipboard::copy_text(text, false, backend) {
        Ok(()) => super::app::toast(button, tr("feedback.copied")),
        Err(e) => {
            eprintln!("[home] copy: {e}");
            super::app::toast(button, tr("feedback.copyfailed"));
        }
    }
}

fn empty_state(state: &AppState, query: &str) -> GtkBox {
    let empty = GtkBox::new(Orientation::Vertical, 8);
    empty.add_css_class("empty-state");
    empty.set_halign(gtk4::Align::Center);
    empty.set_valign(gtk4::Align::Center);
    empty.set_vexpand(true);
    let icon = gtk4::Image::from_icon_name("audio-input-microphone-symbolic");
    icon.set_pixel_size(36);
    empty.append(&icon);
    let history_enabled = state.settings.borrow().privacy.history_enabled;
    let title = if !query.is_empty() {
        "home.noresults"
    } else if !history_enabled {
        "home.historyoff"
    } else {
        "home.empty.title"
    };
    let t = Label::new(Some(tr(title)));
    t.add_css_class("section-title");
    let hotkeys = state
        .settings
        .borrow()
        .hotkeys
        .effective_hotkeys()
        .iter()
        .map(|b| b.combo.clone())
        .collect::<Vec<_>>()
        .join(" / ");
    let hint = if !query.is_empty() {
        tr("home.noresults.hint").to_string()
    } else if !history_enabled {
        tr("home.historyoff.hint").to_string()
    } else {
        trf("home.empty.hint", &[("hotkey", &hotkeys)])
    };
    let h = Label::new(Some(&hint));
    h.set_wrap(true);
    h.set_max_width_chars(55);
    h.add_css_class("dim");
    h.set_justify(gtk4::Justification::Center);
    empty.append(&t);
    empty.append(&h);
    empty
}

#[cfg(test)]
mod tests {
    use super::{added_on_top, find, matching_history};
    use crate::settings::HistoryEntry;

    #[test]
    fn only_new_dictations_are_added_in_place() {
        let entry = |uuid: &str| HistoryEntry {
            uuid: uuid.into(),
            ..Default::default()
        };
        let old = [entry("b"), entry("a")];
        let new = [entry("c"), entry("b"), entry("a")];
        assert_eq!(added_on_top(&old, &old), Some(0));
        assert_eq!(added_on_top(&old, &new), Some(1));
        // One was deleted, or arrived from another device in between.
        assert_eq!(added_on_top(&old, &new[..2]), None);
        assert_eq!(added_on_top(&old, &old[1..]), None);
        assert_eq!(
            added_on_top(&old, &[entry("b"), entry("c"), entry("a")]),
            None
        );
    }

    #[test]
    fn a_match_is_found_in_the_original_text() {
        assert_eq!(find("Say HELLO", "hello"), Some((4, 9)));
        // Lowercase İ is longer than the capital one.
        assert_eq!(find("İİ Ábaco", "ábaco"), Some((5, 11)));
        assert_eq!(find("aab", "ab"), Some((1, 3)));
        assert_eq!(find("short", "shorter"), None);
    }

    #[test]
    fn search_covers_the_whole_history_and_the_original_text() {
        let store = crate::store::Store::open_memory().unwrap();
        store
            .add_history("um Ábaco", "Antiguo", 2, 1, "node")
            .unwrap();
        for n in 0..5 {
            store
                .add_history("raw", &format!("dictation {n}"), 2, 1, "node")
                .unwrap();
        }
        assert_eq!(matching_history(&store, false, "").unwrap().len(), 6);
        assert_eq!(matching_history(&store, false, "ábaco").unwrap().len(), 1);
        assert_eq!(
            matching_history(&store, false, "dictation").unwrap().len(),
            5
        );
    }
}
