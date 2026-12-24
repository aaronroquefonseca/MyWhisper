//! Activity combines dictation status, history grouped by day, and usage.
//!
//! Each entry shows the FINAL transcript (what was pasted). Copy
//! duplicates it to the clipboard; the ⋮ menu adds a word to the
//! dictionary, shows the raw STT output (identical while no
//! post-processor is enabled) and deletes the entry, with undo. Per-entry WPM comes
//! from stored words/duration ("—" when duration is 0).

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, Orientation, Switch, glib};
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use super::app::{AppState, centered_column};
use crate::i18n::{tr, trf};
use crate::settings::HistoryEntry;
use crate::transcribe::Missing;

fn clear_box(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// Local-midnight day key (days since epoch) for grouping.
fn day_key(epoch_secs: i64) -> i64 {
    super::app::local_day(epoch_secs)
}

fn day_label(epoch_secs: i64) -> String {
    let today = day_key(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(epoch_secs),
    );
    let day = day_key(epoch_secs);
    if day == today {
        return tr("home.today").to_string();
    }
    if day == today - 1 {
        return tr("home.yesterday").to_string();
    }
    gtk4::glib::DateTime::from_unix_utc(epoch_secs)
        .ok()
        .and_then(|d| d.to_local().ok())
        .map(|d| {
            d.format("%Y-%m-%d")
                .map(|s| s.to_string())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn time_label(epoch_secs: i64) -> String {
    gtk4::glib::DateTime::from_unix_utc(epoch_secs)
        .ok()
        .and_then(|d| d.to_local().ok())
        .map(|d| d.format("%H:%M").map(|s| s.to_string()).unwrap_or_default())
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

fn matches_query(entry: &HistoryEntry, query: &str) -> bool {
    entry.text.to_lowercase().contains(query) || entry.raw_text.to_lowercase().contains(query)
}

/// The newest `limit` entries matching `query` (all of them when it is
/// empty), and whether older ones exist.
fn visible_history(
    store: &crate::store::Store,
    include_discarded: bool,
    query: &str,
    limit: usize,
) -> rusqlite::Result<(Vec<HistoryEntry>, bool)> {
    let query = query.trim().to_lowercase();
    // A search looks at everything, not only at what is on screen.
    let read = if query.is_empty() {
        limit + 1
    } else {
        i64::MAX as usize
    };
    let mut found: Vec<_> = store
        .load_history(read, include_discarded)?
        .into_iter()
        .filter(|entry| query.is_empty() || matches_query(entry, &query))
        .take(limit + 1)
        .collect();
    let more = found.len() > limit;
    found.truncate(limit);
    Ok((found, more))
}

/// How many entries are new at the top of a list that is otherwise the
/// same. `None` when the list has to be built again.
fn added_on_top(old: &[HistoryEntry], new: &[HistoryEntry], more: bool) -> Option<usize> {
    let first = old.first()?;
    let added = new.iter().position(|entry| entry.uuid == first.uuid)?;
    let rest = &new[added..];
    let same = old.starts_with(rest) && (rest.len() == old.len() || more);
    let same_day = day_key(new[0].recorded_at) == day_key(first.recorded_at);
    (same && same_day).then_some(added)
}

/// The dictations on screen. Rows reach it to refresh after a change.
struct HistoryList {
    state: Rc<AppState>,
    view: HistoryViewState,
    list: gtk4::glib::WeakRef<GtkBox>,
    older: gtk4::glib::WeakRef<Button>,
    shown: RefCell<(String, Vec<HistoryEntry>)>,
}

impl HistoryList {
    fn refresh(self: &Rc<Self>) {
        let (Some(list), Some(older)) = (self.list.upgrade(), self.older.upgrade()) else {
            return;
        };
        let query = self.view.query.borrow().trim().to_string();
        let (history, more) = match visible_history(
            &self.state.store,
            self.view.show_discarded.get(),
            &query,
            self.view.limit.get(),
        ) {
            Ok(found) => found,
            Err(e) => {
                eprintln!("[home] history: {e}");
                super::app::toast(&list, tr("feedback.savefailed"));
                return;
            }
        };
        older.set_visible(more);
        let (old_query, old) = self.shown.replace((query.clone(), history.clone()));
        let added = (old_query == query)
            .then(|| added_on_top(&old, &history, more))
            .flatten();
        let today = list
            .first_child()
            .and_then(|heading| heading.next_sibling())
            .and_downcast::<GtkBox>();
        if let (Some(added), Some(today)) = (added, today) {
            // A new dictation must not close an open menu or drop a selection.
            for entry in history[..added].iter().rev() {
                today.prepend(&entry_row(self, entry));
            }
        } else {
            self.fill(&list, &history, &query);
        }
    }

    fn fill(self: &Rc<Self>, container: &GtkBox, history: &[HistoryEntry], query: &str) {
        clear_box(container);
        if history.is_empty() {
            container.append(&empty_state(&self.state, query));
            return;
        }
        // Newest first, so entries of one local day are together.
        for day in history.chunk_by(|a, b| day_key(a.recorded_at) == day_key(b.recorded_at)) {
            let header = Label::new(Some(day_label(day[0].recorded_at).as_str()));
            header.add_css_class("page-subtitle");
            header.set_xalign(0.0);
            container.append(&header);
            let rows = GtkBox::new(Orientation::Vertical, 0);
            rows.add_css_class("card");
            rows.add_css_class("history-day");
            for entry in day {
                rows.append(&entry_row(self, entry));
            }
            container.append(&rows);
        }
    }

    fn delete(self: &Rc<Self>, entry: &HistoryEntry) {
        let Some(list) = self.list.upgrade() else {
            return;
        };
        if let Err(e) = self.state.store.delete_history(&entry.uuid) {
            eprintln!("[home] delete: {e}");
            super::app::toast(&list, tr("feedback.deletefailed"));
            return;
        }
        let data_dir = super::app_settings::data_dir(&self.state);
        crate::audio::set_deleted_audio_aside(&data_dir, &entry.uuid);
        self.changed();
        let this = self.clone();
        let entry = entry.clone();
        let uuid = entry.uuid.clone();
        let audio_dir = data_dir.clone();
        let toast = super::app::undo_toast(&list, tr("home.deleted"), move || {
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

fn copy_transcript(button: &Button, state: &AppState, text: &str) {
    let backend = state.settings.borrow().preferences.copy_backend;
    match crate::clipboard::copy_text(text, false, backend) {
        Ok(()) => super::app::toast(button, tr("feedback.copied")),
        Err(e) => {
            eprintln!("[home] copy: {e}");
            super::app::toast(button, tr("feedback.copyfailed"));
        }
    }
}

fn entry_row(list: &Rc<HistoryList>, entry: &HistoryEntry) -> GtkBox {
    let row = GtkBox::new(Orientation::Vertical, 2);
    row.add_css_class("history-entry");
    // Time and speed on the left, copy and the menu on the right.
    let head = GtkBox::new(Orientation::Horizontal, 8);
    let time = time_label(entry.recorded_at);
    // A canceled recording has a length but no text.
    let meta = Label::new(Some(&if entry.discarded {
        format!(
            "{time} · {}s · {}",
            entry.duration_secs,
            tr("home.discarded")
        )
    } else {
        format!("{time} · {}", entry_wpm(entry))
    }));
    meta.set_xalign(0.0);
    meta.set_wrap(true);
    meta.add_css_class("dim");
    meta.set_hexpand(true);
    head.append(&meta);
    row.append(&head);
    if entry.discarded {
        let delete = Button::with_label(tr("home.delete"));
        delete.add_css_class("destructive-action");
        let list = list.clone();
        let entry = entry.clone();
        delete.connect_clicked(move |_| list.delete(&entry));
        head.append(&delete);
        return row;
    }
    let copy = Button::with_label(tr("home.copy"));
    {
        let text = entry.text.clone();
        let list = list.clone();
        copy.connect_clicked(move |button| copy_transcript(button, &list.state, &text));
    }
    head.append(&copy);
    let more = gtk4::MenuButton::new();
    more.set_icon_name("view-more-symbolic");
    more.set_tooltip_text(Some(tr("home.more")));
    more.update_property(&[gtk4::accessible::Property::Label(tr("home.more"))]);
    more.add_css_class("flat");
    head.append(&more);

    let text = Label::new(Some(entry.text.as_str()));
    text.set_xalign(0.0);
    text.set_wrap(true);
    text.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    text.set_selectable(true);
    text.add_css_class("history-text");
    row.append(&text);

    let raw_box = original_text(list, entry);
    raw_box.set_visible(list.view.expanded.borrow().contains(&entry.uuid));
    row.append(&raw_box);
    {
        let list = list.clone();
        let entry = entry.clone();
        more.set_create_popup_func(move |more| {
            more.set_popover(Some(&entry_menu(&list, &entry, &text, &raw_box)));
        });
    }
    row
}

fn entry_menu(
    list: &Rc<HistoryList>,
    entry: &HistoryEntry,
    text: &Label,
    raw_box: &GtkBox,
) -> gtk4::Popover {
    let popover = gtk4::Popover::new();
    let items = GtkBox::new(Orientation::Vertical, 2);
    let item = |label: &str, action: Box<dyn Fn()>| {
        let button = Button::with_label(label);
        button.add_css_class("flat");
        if let Some(label) = button.child().and_downcast::<Label>() {
            label.set_xalign(0.0);
        }
        let popover = popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            action();
        });
        items.append(&button);
        button
    };
    item(tr("home.addword.menu"), {
        let list = list.clone();
        let text = text.clone();
        Box::new(move || {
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
    let shown = raw_box.is_visible();
    let raw_label = if shown {
        "home.hideraw"
    } else {
        "home.viewraw"
    };
    item(tr(raw_label), {
        let expanded = list.view.expanded.clone();
        let raw_box = raw_box.clone();
        let uuid = entry.uuid.clone();
        Box::new(move || {
            raw_box.set_visible(!shown);
            if shown {
                expanded.borrow_mut().remove(&uuid);
            } else {
                expanded.borrow_mut().insert(uuid.clone());
            }
        })
    });
    item(tr("home.delete"), {
        let list = list.clone();
        let entry = entry.clone();
        Box::new(move || list.delete(&entry))
    })
    .add_css_class("destructive-action");
    popover.set_child(Some(&items));
    popover
}

/// What the speech engine returned, before cleanup.
fn original_text(list: &Rc<HistoryList>, entry: &HistoryEntry) -> GtkBox {
    let raw_box = GtkBox::new(Orientation::Vertical, 6);
    raw_box.add_css_class("raw-transcript");
    let raw_title = Label::new(Some(tr("home.raw.title")));
    raw_title.set_xalign(0.0);
    raw_title.add_css_class("dim");
    raw_title.set_hexpand(true);
    let raw_head = GtkBox::new(Orientation::Horizontal, 8);
    raw_head.append(&raw_title);
    let copy_raw = Button::with_label(tr("home.copyraw"));
    {
        let text = entry.raw_text.clone();
        let list = list.clone();
        copy_raw.connect_clicked(move |button| copy_transcript(button, &list.state, &text));
    }
    raw_head.append(&copy_raw);
    raw_box.append(&raw_head);
    let raw = Label::new(Some(entry.raw_text.as_str()));
    raw.set_xalign(0.0);
    raw.set_wrap(true);
    raw.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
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

const HISTORY_PAGE: usize = 200;

#[derive(Clone)]
pub(crate) struct HistoryViewState {
    query: Rc<RefCell<String>>,
    show_discarded: Rc<Cell<bool>>,
    expanded: Rc<RefCell<HashSet<String>>>,
    limit: Rc<Cell<usize>>,
}

impl Default for HistoryViewState {
    fn default() -> Self {
        Self {
            query: Default::default(),
            show_discarded: Default::default(),
            expanded: Default::default(),
            limit: Rc::new(Cell::new(HISTORY_PAGE)),
        }
    }
}

/// Dictations that produced no text, with Retry and Delete. Returns the
/// refresh run by the page's poll: the service does the work.
fn failed_card(overview: &GtkBox, state: &Rc<AppState>) -> Rc<dyn Fn()> {
    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("card");
    card.set_widget_name("failed-dictations");
    let title = Label::new(None);
    title.add_css_class("section-title");
    title.set_xalign(0.0);
    title.set_wrap(true);
    card.append(&title);
    let body = Label::new(None);
    body.add_css_class("dim");
    body.set_xalign(0.0);
    body.set_wrap(true);
    card.append(&body);
    let actions = GtkBox::new(Orientation::Horizontal, 6);
    let retry = Button::with_label(tr("home.failed.retry"));
    retry.add_css_class("suggested-action");
    actions.append(&retry);
    let delete = Button::with_label(tr("action.delete"));
    super::app::connect_confirmed(
        &delete,
        tr("home.failed.confirm.title"),
        tr("home.failed.confirm.body"),
        tr("action.delete"),
        |_| crate::failed_audio::delete_all(),
    );
    actions.append(&delete);
    card.append(&actions);
    overview.append(&card);

    // The recordings as they were when Retry was pressed.
    let retrying: Rc<RefCell<Vec<crate::failed_audio::Failed>>> = Default::default();
    let failed_again = Rc::new(Cell::new(false));
    let refresh: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let retry = retry.clone();
        let retrying = retrying.clone();
        let failed_again = failed_again.clone();
        move || {
            let failed = crate::failed_audio::list();
            if !retrying.borrow().is_empty() {
                // Still listed and untouched: the service has not reached it yet.
                let waiting = state.service_alive.get()
                    && failed.iter().any(|f| retrying.borrow().contains(f));
                if !waiting {
                    let paths: Vec<_> = retrying.take().into_iter().map(|f| f.path).collect();
                    failed_again.set(failed.iter().any(|f| paths.contains(&f.path)));
                }
            }
            card.set_visible(!failed.is_empty());
            if failed.is_empty() {
                failed_again.set(false);
                return;
            }
            title.set_text(&if failed.len() == 1 {
                tr("home.failed.one").to_string()
            } else {
                trf("home.failed.many", &[("n", &failed.len().to_string())])
            });
            body.set_text(tr(if failed_again.get() {
                "home.failed.again"
            } else {
                "home.failed.body"
            }));
            let busy = !retrying.borrow().is_empty();
            retry.set_sensitive(!busy && state.service_alive.get());
            retry.set_label(tr(if busy {
                "home.failed.retrying"
            } else {
                "home.failed.retry"
            }));
        }
    });
    retry.connect_clicked({
        let refresh = refresh.clone();
        move |_| {
            // Before sending: a retry can fail within milliseconds.
            *retrying.borrow_mut() = crate::failed_audio::list();
            failed_again.set(false);
            if let Err(e) = crate::hotkey::command::send("retry") {
                eprintln!("[home] retry: {e}");
                retrying.borrow_mut().clear();
                failed_again.set(true);
            }
            refresh();
        }
    });
    refresh();
    refresh
}

fn status_card(overview: &GtkBox, state: &Rc<AppState>) -> Rc<dyn Fn()> {
    let state_dir = crate::paths::AppPaths::create()
        .map(|p| p.state_dir)
        .unwrap_or_default();
    let banner = GtkBox::new(Orientation::Vertical, 10);
    banner.set_widget_name("activity-status");
    banner.add_css_class("card");
    banner.add_css_class("status-banner");
    let status = GtkBox::new(Orientation::Horizontal, 8);
    let dot = Label::new(Some("●"));
    status.append(&dot);
    let service_info = GtkBox::new(Orientation::Vertical, 2);
    service_info.set_hexpand(true);
    let banner_label = Label::new(None);
    banner_label.add_css_class("row-label");
    banner_label.set_xalign(0.0);
    banner_label.set_wrap(true);
    service_info.append(&banner_label);
    let shortcut_hint = Label::new(None);
    shortcut_hint.add_css_class("dim");
    shortcut_hint.set_xalign(0.0);
    shortcut_hint.set_wrap(true);
    service_info.append(&shortcut_hint);
    status.append(&service_info);
    banner.append(&status);
    let start = Button::with_label(tr("home.start"));
    start.add_css_class("suggested-action");
    start.set_halign(gtk4::Align::Start);
    {
        start.connect_clicked(move |button| {
            button.set_sensitive(false);
            button.set_label(tr("home.starting"));
            let result = std::sync::Arc::new(std::sync::Mutex::new(None));
            let sender = result.clone();
            std::thread::spawn(move || {
                let run = |action| {
                    std::process::Command::new("systemctl")
                        .args(["--user", action, "mywhisper.service"])
                        .stdin(std::process::Stdio::null())
                        .output()
                        .is_ok_and(|o| o.status.success())
                };
                let success = run("start");
                // Packages install the service disabled. Without this, dictation
                // would be gone after the next login. NixOS manages it itself.
                if success && !run("enable") {
                    eprintln!("[home] the service won't start by itself at login");
                }
                *sender.lock().unwrap() = Some(success);
            });
            let button = button.clone();
            gtk4::glib::timeout_add_local(Duration::from_millis(150), move || {
                if let Some(success) = result.lock().unwrap().take() {
                    button.set_sensitive(true);
                    button.set_label(tr("home.start"));
                    super::app::toast(
                        &button,
                        tr(if success {
                            "home.start.ok"
                        } else {
                            "home.start.failed"
                        }),
                    );
                    gtk4::glib::ControlFlow::Break
                } else {
                    gtk4::glib::ControlFlow::Continue
                }
            });
        });
    }
    let shortcuts = Button::with_label(tr("home.changeshortcut"));
    shortcuts.add_css_class("text-link");
    shortcuts.set_valign(gtk4::Align::Center);
    shortcuts.connect_clicked(|button| super::app::navigate(button, "settings", "Hotkeys"));
    status.append(&shortcuts);
    let hk_switch = Switch::new();
    hk_switch.set_active(state.settings.borrow().hotkeys.hotkeys_enabled);
    hk_switch.set_valign(gtk4::Align::Center);
    hk_switch.update_property(&[gtk4::accessible::Property::Label(tr("home.hotkeys"))]);
    {
        let state = state.clone();
        hk_switch.connect_state_set(move |_, active| {
            state.settings.borrow_mut().hotkeys.hotkeys_enabled = active;
            super::app_settings::persist_prefs(state.clone())();
            gtk4::glib::Propagation::Proceed
        });
    }
    hk_switch.set_tooltip_text(Some(tr("home.hotkeys")));
    status.append(&hk_switch);
    let actions = gtk4::FlowBox::new();
    actions.set_selection_mode(gtk4::SelectionMode::None);
    actions.set_halign(gtk4::Align::Start);
    actions.set_column_spacing(6);
    actions.set_row_spacing(6);
    let start_slot = gtk4::FlowBoxChild::new();
    start_slot.set_child(Some(&start));
    actions.append(&start_slot);
    let setup = Button::with_label(tr("home.setup"));
    let problem = Rc::new(Cell::new(""));
    {
        let problem = problem.clone();
        setup.connect_clicked(move |button| match problem.get() {
            "home.svc.nopermission" | "home.svc.noshortcut" => {
                super::app::navigate(button, "settings", "Hotkeys");
            }
            key => {
                super::app::navigate(button, "providers", "Speech to Text");
                let section = match key {
                    "home.svc.nomodel" => "speech-models",
                    "home.svc.noengine" => "speech-engines",
                    _ => return,
                };
                let section = button
                    .root()
                    .and_then(|root| super::app::find_named(root.upcast_ref(), section))
                    .and_downcast::<gtk4::Expander>();
                if let Some(section) = section {
                    section.set_expanded(true);
                    // Focus also scrolls to it.
                    section.grab_focus();
                }
            }
        });
    }
    actions.append(&setup);
    banner.append(&actions);
    overview.append(&banner);

    let update_row = GtkBox::new(Orientation::Horizontal, 8);
    update_row.set_visible(false);
    let update_label = Label::new(None);
    update_label.add_css_class("dim");
    update_label.set_xalign(0.0);
    update_label.set_wrap(true);
    update_label.set_hexpand(true);
    update_row.append(&update_label);
    update_row.append(&super::app::update_button());
    overview.append(&update_row);
    let refresh_banner: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let hk_switch = hk_switch.clone();
        move || {
            if let Some(v) = crate::update::available_update() {
                update_label.set_text(&trf("home.update", &[("version", &v)]));
                update_row.set_visible(true);
            }
            let settings = state.settings.borrow();
            let enabled = settings.hotkeys.hotkeys_enabled;
            let binding = settings.hotkeys.effective_hotkeys().into_iter().next();
            let provider_missing =
                !settings.stt.entries.is_empty() && settings.stt.chain().is_empty();
            let missing = state
                .db_path
                .parent()
                .and_then(|dir| crate::transcribe::engine_missing(&settings.stt, dir));
            if let Some(binding) = binding {
                let key = match binding.mode {
                    crate::settings::ActivationMode::Push => "home.shortcut.hold",
                    crate::settings::ActivationMode::Tap => "home.shortcut.toggle",
                    crate::settings::ActivationMode::Smart => "home.shortcut.smart",
                };
                shortcut_hint.set_text(&trf(key, &[("key", &binding.combo)]));
            }
            drop(settings);
            if hk_switch.is_active() != enabled {
                hk_switch.set_active(enabled);
            }
            let heartbeat = crate::service::read_heartbeat(&state_dir);
            state.service_alive.set(heartbeat.is_some());
            start_slot.set_visible(heartbeat.is_none());
            let hotkey_problem = heartbeat
                .as_ref()
                .and_then(|hb| hb.get("hotkey_problem")?.as_str())
                .unwrap_or_default()
                .to_string();
            let key = match heartbeat {
                None => "home.svc.off",
                Some(_) if provider_missing => "home.svc.provider",
                Some(_) if missing == Some(Missing::Model) => "home.svc.nomodel",
                Some(_) if missing == Some(Missing::Engine) => "home.svc.noengine",
                Some(_) if missing.is_some() => "home.svc.unhealthy",
                Some(hb)
                    if hb
                        .get("engine_failures")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        >= 3 =>
                {
                    "home.svc.unhealthy"
                }
                Some(_) if !enabled => "home.paused",
                Some(_) if hotkey_problem == "no_permission" => "home.svc.nopermission",
                Some(_) if hotkey_problem == "unavailable" => "home.svc.noshortcut",
                Some(hb)
                    if hb
                        .get("hotkeys_listening")
                        .and_then(|value| value.as_bool())
                        == Some(false) =>
                {
                    "home.svc.resuming"
                }
                Some(_) => "home.svc.on",
            };
            banner_label.set_text(tr(key));
            // Either there is something to fix, or this is how to dictate.
            let works = matches!(key, "home.svc.on" | "home.paused" | "home.svc.resuming");
            actions.set_visible(!works);
            shortcut_hint.set_visible(works);
            if key == "home.svc.off" {
                setup.remove_css_class("suggested-action");
            } else {
                setup.add_css_class("suggested-action");
            }
            problem.set(key);
            setup.set_label(tr(match key {
                "home.svc.nomodel" => "home.viewmodels",
                "home.svc.noengine" => "home.viewengines",
                "home.svc.nopermission" | "home.svc.noshortcut" => "home.fixshortcut",
                _ => "home.setup",
            }));
            dot.remove_css_class("cap-ok");
            dot.remove_css_class("cap-no");
            dot.remove_css_class("dim");
            dot.add_css_class(if key == "home.svc.on" {
                "cap-ok"
            } else if matches!(key, "home.paused" | "home.svc.resuming") {
                "dim"
            } else {
                "cap-no"
            });
        }
    });
    refresh_banner();
    refresh_banner
}

fn history_panel(
    history: &GtkBox,
    state: &Rc<AppState>,
    view: &HistoryViewState,
) -> Rc<HistoryList> {
    let history_header = GtkBox::new(Orientation::Horizontal, 8);
    let title = Label::new(Some(tr("home.history")));
    title.add_css_class("section-title");
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_hexpand(true);
    history_header.append(&title);
    let privacy = Button::with_label(tr("home.privacy"));
    privacy.add_css_class("text-link");
    privacy.connect_clicked(|button| super::app::navigate(button, "settings", "Privacy & Data"));
    history_header.append(&privacy);
    history.append(&history_header);

    let search = gtk4::SearchEntry::new();
    search.set_widget_name("activity-search");
    search.set_placeholder_text(Some(tr("home.search")));
    search.update_property(&[gtk4::accessible::Property::Label(tr("home.search"))]);
    search.set_text(&view.query.borrow());
    history.append(&search);
    let toggle = gtk4::CheckButton::with_label(tr("home.showdiscarded"));
    toggle.set_widget_name("activity-discarded");
    toggle.set_active(view.show_discarded.get());
    history.append(&toggle);
    let list = GtkBox::new(Orientation::Vertical, 8);
    history.append(&list);
    let older = Button::with_label(tr("home.older"));
    older.set_halign(gtk4::Align::Center);
    history.append(&older);

    let shown = Rc::new(HistoryList {
        state: state.clone(),
        view: view.clone(),
        list: list.downgrade(),
        older: older.downgrade(),
        shown: Default::default(),
    });
    shown.refresh();
    {
        let shown = shown.clone();
        older.connect_clicked(move |_| {
            let limit = &shown.view.limit;
            limit.set(limit.get() + HISTORY_PAGE);
            shown.refresh();
        });
    }
    {
        let query = view.query.clone();
        search.connect_changed(move |search| *query.borrow_mut() = search.text().to_string());
        let shown = shown.clone();
        search.connect_search_changed(move |_| shown.refresh());
    }
    {
        let shown = shown.clone();
        toggle.connect_toggled(move |toggle| {
            shown.view.show_discarded.set(toggle.is_active());
            shown.refresh();
        });
    }
    shown
}

pub(crate) fn page(state: &Rc<AppState>, view: &HistoryViewState) -> libadwaita::BreakpointBin {
    let root = libadwaita::BreakpointBin::new();
    root.set_size_request(340, 160);
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_widget_name("activity-scroll");
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    root.set_child(Some(&scrolled));
    let outer = GtkBox::new(Orientation::Vertical, 0);
    scrolled.set_child(Some(&outer));
    let col = centered_column(&outer, 1050);
    col.add_css_class("page");
    super::app::page_heading(&col, tr("nav.insights"), "");

    let alerts = GtkBox::new(Orientation::Vertical, 16);
    col.append(&alerts);
    let refresh_banner = status_card(&alerts, state);
    let refresh_failed = failed_card(&alerts, state);

    let panes = GtkBox::new(Orientation::Horizontal, 24);
    panes.set_margin_top(8);
    col.append(&panes);
    let history = GtkBox::new(Orientation::Vertical, 8);
    history.set_hexpand(true);
    history.set_valign(gtk4::Align::Start);
    panes.append(&history);
    let shown = history_panel(&history, state, view);

    // Beside the history when there is room, folded above it when not.
    let usage = super::app_insights::panel(state);
    usage.set_margin_top(8);
    let usage_title = Label::new(Some(tr("insights.usage")));
    usage_title.add_css_class("section-title");
    let expander = gtk4::Expander::new(None);
    expander.set_widget_name("activity-usage");
    expander.set_label_widget(Some(&usage_title));
    expander.set_expanded(true);
    expander.set_child(Some(&usage));
    usage
        .bind_property("visible", &expander, "visible")
        .sync_create()
        .build();
    let usage_slot = libadwaita::Clamp::new();
    usage_slot.set_size_request(340, -1);
    usage_slot.set_maximum_size(340);
    usage_slot.set_tightening_threshold(760);
    usage_slot.set_valign(gtk4::Align::Start);
    usage_slot.set_child(Some(&expander));
    expander
        .bind_property("visible", &usage_slot, "visible")
        .sync_create()
        .build();
    panes.append(&usage_slot);
    let narrow = libadwaita::Breakpoint::new(
        libadwaita::BreakpointCondition::parse("max-width: 810sp").unwrap(),
    );
    narrow.add_setter(
        &panes,
        "orientation",
        Some(&Orientation::Vertical.to_value()),
    );
    narrow.add_setter(&panes, "spacing", Some(&12i32.to_value()));
    narrow.add_setter(&usage_slot, "width-request", Some(&(-1i32).to_value()));
    narrow.add_setter(&usage_slot, "maximum-size", Some(&760i32.to_value()));
    narrow.add_setter(&expander, "expanded", Some(&false.to_value()));
    narrow.connect_apply(gtk4::glib::clone!(
        #[weak]
        panes,
        #[weak]
        usage_slot,
        move |_| panes.reorder_child_after(&usage_slot, gtk4::Widget::NONE)
    ));
    narrow.connect_unapply(gtk4::glib::clone!(
        #[weak]
        panes,
        #[weak]
        history,
        #[weak]
        usage_slot,
        move |_| panes.reorder_child_after(&usage_slot, Some(&history))
    ));
    root.add_breakpoint(narrow);

    let state = state.clone();
    let seen = Cell::new((
        crate::store::data_gen(),
        crate::store::read_gen(&state.store),
    ));
    let weak_root = root.downgrade();
    gtk4::glib::timeout_add_local(Duration::from_millis(1500), move || {
        if weak_root.upgrade().is_none() {
            return gtk4::glib::ControlFlow::Break;
        }
        let token = (
            crate::store::data_gen(),
            crate::store::read_gen(&state.store),
        );
        refresh_banner();
        refresh_failed();
        if seen.replace(token) != token {
            shown.refresh();
        }
        gtk4::glib::ControlFlow::Continue
    });
    root
}

#[cfg(test)]
mod tests {
    use super::{added_on_top, visible_history};
    use crate::settings::HistoryEntry;

    #[test]
    fn only_new_dictations_of_the_same_day_are_added_in_place() {
        let entry = |uuid: &str, recorded_at| HistoryEntry {
            uuid: uuid.into(),
            recorded_at,
            ..Default::default()
        };
        let day = 86_400 * 1000 + 43_200;
        let old = [entry("b", day + 1), entry("a", day)];
        let new = [entry("c", day + 2), entry("b", day + 1), entry("a", day)];
        assert_eq!(added_on_top(&old, &old, false), Some(0));
        assert_eq!(added_on_top(&old, &new, false), Some(1));
        // The oldest one left the page, or was deleted.
        assert_eq!(added_on_top(&old, &new[..2], true), Some(1));
        assert_eq!(added_on_top(&old, &new[..2], false), None);
        assert_eq!(added_on_top(&old, &old[1..], false), None);
        assert_eq!(added_on_top(&[], &new, false), None);
        let tomorrow = [entry("d", day + 86_400 * 2), new[1].clone(), new[2].clone()];
        assert_eq!(added_on_top(&old, &tomorrow, false), None);
    }

    #[test]
    fn search_reaches_entries_older_than_the_page() {
        let store = crate::store::Store::open_memory().unwrap();
        store
            .add_history("Ábaco", "Ábaco antiguo", 2, 1, "node")
            .unwrap();
        for n in 0..5 {
            store
                .add_history("raw", &format!("dictation {n}"), 2, 1, "node")
                .unwrap();
        }
        let (page, more) = visible_history(&store, false, "", 3).unwrap();
        assert_eq!((page.len(), more), (3, true));
        let (all, more) = visible_history(&store, false, " ", 6).unwrap();
        assert_eq!((all.len(), more), (6, false));
        let (found, more) = visible_history(&store, false, "ábaco", 3).unwrap();
        assert_eq!((found.len(), more), (1, false));
    }
}
