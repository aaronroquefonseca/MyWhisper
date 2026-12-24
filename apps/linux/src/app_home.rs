//! Activity combines dictation status, usage, and history grouped by day.
//!
//! Each entry shows the FINAL transcript (what was pasted). Copy
//! duplicates it to the clipboard; the ⋮ row exposes the raw STT
//! output (identical while no post-processor is enabled) and delete
//! (tombstoned, so sync never resurrects it). Per-entry WPM comes
//! from stored words/duration ("—" when duration is 0).

use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, Orientation, Switch};
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use super::app::{AppState, centered_column};
use crate::i18n::{tr, trf};
use crate::settings::HistoryEntry;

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

fn fill_history(
    container: &GtkBox,
    state: &Rc<AppState>,
    history: &[HistoryEntry],
    expanded: &Rc<RefCell<HashSet<String>>>,
    query: &str,
) {
    clear_box(container);
    let query = query.trim();
    if history.is_empty() {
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
        container.append(&empty);
        return;
    }
    // Group newest-first entries by local day, preserving order.
    let mut days: Vec<i64> = Vec::new();
    let mut by_day: HashMap<i64, Vec<&HistoryEntry>> = HashMap::new();
    for entry in history {
        let day = day_key(entry.recorded_at);
        by_day.entry(day).or_insert_with(|| {
            days.push(day);
            Vec::new()
        });
        by_day.entry(day).or_default().push(entry);
    }
    for day in days {
        let header = Label::new(Some(day_label(by_day[&day][0].recorded_at).as_str()));
        header.add_css_class("page-subtitle");
        header.set_xalign(0.0);
        container.append(&header);
        for entry in by_day[&day].iter() {
            container.append(&entry_card(state, entry, expanded));
        }
    }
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

fn entry_card(
    state: &Rc<AppState>,
    entry: &HistoryEntry,
    expanded: &Rc<RefCell<HashSet<String>>>,
) -> GtkBox {
    if entry.discarded {
        return discarded_card(state, entry);
    }
    let card = GtkBox::new(Orientation::Vertical, 2);
    card.add_css_class("card");
    card.add_css_class("history-entry");

    // Header row: time · wpm left, copy + ⋮ right.
    let head = GtkBox::new(Orientation::Horizontal, 8);
    let meta = Label::new(Some(
        format!("{} · {}", time_label(entry.recorded_at), entry_wpm(entry)).as_str(),
    ));
    meta.set_xalign(0.0);
    meta.add_css_class("dim");
    meta.set_hexpand(true);
    head.append(&meta);
    let copy = Button::with_label(tr("home.copy"));
    {
        let text = entry.text.clone();
        let state = state.clone();
        copy.connect_clicked(move |button| copy_transcript(button, &state, &text));
    }
    head.append(&copy);
    let more = Button::from_icon_name("view-more-symbolic");
    more.set_tooltip_text(Some(tr("home.more")));
    more.update_property(&[gtk4::accessible::Property::Label(tr("home.more"))]);
    more.add_css_class("flat");
    head.append(&more);
    card.append(&head);

    let text = Label::new(Some(entry.text.as_str()));
    text.set_xalign(0.0);
    text.set_wrap(true);
    text.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    text.set_selectable(true);
    text.add_css_class("history-text");
    card.append(&text);

    // Action row (revealed by ⋮): raw toggle + delete.
    let actions = GtkBox::new(Orientation::Horizontal, 8);
    actions.set_visible(false);
    let raw_btn = Button::with_label(tr("home.viewraw"));
    let del_btn = Button::with_label(tr("home.delete"));
    del_btn.add_css_class("destructive-action");
    actions.append(&raw_btn);
    actions.append(&del_btn);
    card.append(&actions);
    {
        let actions = actions.clone();
        more.connect_clicked(move |_| {
            actions.set_visible(!actions.is_visible());
        });
    }
    {
        let state = state.clone();
        let uuid = entry.uuid.clone();
        del_btn.connect_clicked(move |button| {
            let state = state.clone();
            let uuid = uuid.clone();
            let button = button.clone();
            let card = button.parent().and_then(|p| p.parent());
            super::app::confirm(
                &button.clone(),
                tr("confirm.delete.title"),
                tr("confirm.delete.body"),
                tr("action.delete"),
                move || match state.store.delete_history(&uuid) {
                    Ok(()) => {
                        super::app::toast(&button, tr("feedback.deleted"));
                        if let Some(card) = &card {
                            card.set_visible(false);
                        }
                        crate::net::sync_after_change(state.db_path.clone(), state.creds.clone());
                    }
                    Err(e) => {
                        eprintln!("[home] delete: {e}");
                        super::app::toast(&button, tr("feedback.deletefailed"));
                    }
                },
            );
        });
    }

    // Raw transcript section (OpenWhispr-style inline expansion).
    let raw_box = GtkBox::new(Orientation::Vertical, 6);
    raw_box.add_css_class("raw-transcript");
    raw_box.set_visible(expanded.borrow().contains(&entry.uuid));
    let raw_title = Label::new(Some(tr("home.raw.title")));
    raw_title.set_xalign(0.0);
    raw_title.add_css_class("dim");
    raw_title.set_hexpand(true);
    let raw_head = GtkBox::new(Orientation::Horizontal, 8);
    raw_head.append(&raw_title);
    let copy_raw = Button::with_label(tr("home.copyraw"));
    {
        let text = entry.raw_text.clone();
        let state = state.clone();
        copy_raw.connect_clicked(move |button| copy_transcript(button, &state, &text));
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
    card.append(&raw_box);
    {
        let raw_box = raw_box.clone();
        let expanded = expanded.clone();
        let uuid = entry.uuid.clone();
        raw_btn.set_label(if raw_box.is_visible() {
            tr("home.hideraw")
        } else {
            tr("home.viewraw")
        });
        raw_btn.connect_clicked(move |button| {
            let show = !raw_box.is_visible();
            raw_box.set_visible(show);
            button.set_label(if show {
                tr("home.hideraw")
            } else {
                tr("home.viewraw")
            });
            if let Ok(mut set) = expanded.try_borrow_mut() {
                if show {
                    set.insert(uuid.clone());
                } else {
                    set.remove(&uuid);
                }
            }
        });
    }
    card
}

/// Midway-cancelled utterance: timestamp + duration, dimmed, no
/// text (never transcribed), delete only. Shown iff the discarded
/// toggle is on.
fn discarded_card(state: &Rc<AppState>, entry: &HistoryEntry) -> GtkBox {
    let card = GtkBox::new(Orientation::Vertical, 2);
    card.add_css_class("card");
    card.add_css_class("history-entry");
    let head = GtkBox::new(Orientation::Horizontal, 8);
    let meta = Label::new(Some(
        format!(
            "{} · {}s · {}",
            time_label(entry.recorded_at),
            entry.duration_secs,
            tr("home.discarded")
        )
        .as_str(),
    ));
    meta.set_xalign(0.0);
    meta.add_css_class("dim");
    meta.set_hexpand(true);
    head.append(&meta);
    let del_btn = Button::with_label(tr("home.delete"));
    del_btn.add_css_class("destructive-action");
    {
        let state = state.clone();
        let uuid = entry.uuid.clone();
        del_btn.connect_clicked(move |button| {
            let state = state.clone();
            let uuid = uuid.clone();
            let button = button.clone();
            let card = button.parent().and_then(|p| p.parent());
            super::app::confirm(
                &button.clone(),
                tr("confirm.delete.title"),
                tr("confirm.delete.body"),
                tr("action.delete"),
                move || match state.store.delete_history(&uuid) {
                    Ok(()) => {
                        super::app::toast(&button, tr("feedback.deleted"));
                        if let Some(card) = &card {
                            card.set_visible(false);
                        }
                        crate::net::sync_after_change(state.db_path.clone(), state.creds.clone());
                    }
                    Err(e) => {
                        eprintln!("[home] delete: {e}");
                        super::app::toast(&button, tr("feedback.deletefailed"));
                    }
                },
            );
        });
    }
    head.append(&del_btn);
    card.append(&head);
    card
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
    banner.add_css_class("card");
    banner.add_css_class("status-banner");
    let status = GtkBox::new(Orientation::Horizontal, 8);
    let dot = Label::new(Some("●"));
    dot.set_valign(gtk4::Align::Start);
    status.append(&dot);
    let service_info = GtkBox::new(Orientation::Vertical, 4);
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
                let success = std::process::Command::new("systemctl")
                    .args(["--user", "start", "mywhisper.service"])
                    .stdin(std::process::Stdio::null())
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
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
    let shortcut_row = GtkBox::new(Orientation::Horizontal, 8);
    let hk_label = Label::new(Some(tr("home.hotkeys")));
    hk_label.set_xalign(0.0);
    hk_label.set_wrap(true);
    hk_label.set_hexpand(true);
    shortcut_row.append(&hk_label);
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
    shortcut_row.append(&hk_switch);
    banner.append(&shortcut_row);
    let actions = gtk4::FlowBox::new();
    actions.set_selection_mode(gtk4::SelectionMode::None);
    actions.set_halign(gtk4::Align::Start);
    actions.set_column_spacing(6);
    actions.set_row_spacing(6);
    let start_slot = gtk4::FlowBoxChild::new();
    start_slot.set_child(Some(&start));
    actions.append(&start_slot);
    let setup = Button::with_label(tr("home.setup"));
    setup.connect_clicked(|button| super::app::navigate(button, "providers", "Speech to Text"));
    actions.append(&setup);
    let shortcuts = Button::with_label(tr("home.shortcuts"));
    shortcuts.connect_clicked(|button| super::app::navigate(button, "settings", "Hotkeys"));
    actions.append(&shortcuts);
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
            let key = match heartbeat {
                None => "home.svc.off",
                Some(hb)
                    if hb
                        .get("engine_failures")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        >= 3 =>
                {
                    "home.svc.unhealthy"
                }
                Some(_) if provider_missing => "home.svc.provider",
                Some(_) if !enabled => "home.paused",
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
            if matches!(key, "home.svc.unhealthy" | "home.svc.provider") {
                setup.add_css_class("suggested-action");
            } else {
                setup.remove_css_class("suggested-action");
            }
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

fn history_panel(history: &GtkBox, state: &Rc<AppState>, view: &HistoryViewState) -> Rc<dyn Fn()> {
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

    let refresh: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let view = view.clone();
        let list = list.downgrade();
        let older = older.downgrade();
        move || {
            let (Some(list), Some(older)) = (list.upgrade(), older.upgrade()) else {
                return;
            };
            let query = view.query.borrow();
            match visible_history(
                &state.store,
                view.show_discarded.get(),
                &query,
                view.limit.get(),
            ) {
                Ok((history, more)) => {
                    older.set_visible(more);
                    fill_history(&list, &state, &history, &view.expanded, &query);
                }
                Err(e) => {
                    eprintln!("[home] history: {e}");
                    super::app::toast(&list, tr("feedback.savefailed"));
                }
            }
        }
    });
    refresh();
    {
        let limit = view.limit.clone();
        let refresh = refresh.clone();
        older.connect_clicked(move |_| {
            limit.set(limit.get() + HISTORY_PAGE);
            refresh();
        });
    }
    {
        let query = view.query.clone();
        search.connect_changed(move |search| *query.borrow_mut() = search.text().to_string());
        let refresh = refresh.clone();
        search.connect_search_changed(move |_| refresh());
    }
    {
        let show_discarded = view.show_discarded.clone();
        let refresh = refresh.clone();
        toggle.connect_toggled(move |toggle| {
            show_discarded.set(toggle.is_active());
            refresh();
        });
    }
    refresh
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

    let panes = GtkBox::new(Orientation::Horizontal, 24);
    col.append(&panes);
    let overview_slot = libadwaita::Clamp::new();
    overview_slot.set_size_request(390, -1);
    overview_slot.set_maximum_size(390);
    overview_slot.set_valign(gtk4::Align::Start);
    let overview = GtkBox::new(Orientation::Vertical, 16);
    overview_slot.set_child(Some(&overview));
    panes.append(&overview_slot);
    let history = GtkBox::new(Orientation::Vertical, 8);
    history.set_hexpand(true);
    history.set_valign(gtk4::Align::Start);
    panes.append(&history);

    let refresh_banner = status_card(&overview, state);
    let refresh_failed = failed_card(&overview, state);
    let jump = Button::with_label(tr("home.history.jump"));
    jump.add_css_class("flat");
    jump.set_halign(gtk4::Align::Start);
    jump.set_visible(false);
    overview.append(&jump);
    let usage = super::app_insights::panel(state);
    overview.append(&usage);
    let refresh = history_panel(&history, state, view);
    {
        let history = history.downgrade();
        let col = col.downgrade();
        let scroll = scrolled.downgrade();
        jump.connect_clicked(move |_| {
            let (Some(history), Some(col), Some(scroll)) =
                (history.upgrade(), col.upgrade(), scroll.upgrade())
            else {
                return;
            };
            if let Some(bounds) = history.compute_bounds(&col) {
                scroll.vadjustment().set_value(f64::from(bounds.y()));
            }
        });
    }
    let narrow = libadwaita::Breakpoint::new(
        libadwaita::BreakpointCondition::parse("max-width: 810sp").unwrap(),
    );
    narrow.add_setter(
        &panes,
        "orientation",
        Some(&Orientation::Vertical.to_value()),
    );
    narrow.add_setter(&overview_slot, "width-request", Some(&(-1i32).to_value()));
    narrow.add_setter(&overview_slot, "maximum-size", Some(&760i32.to_value()));
    narrow.add_setter(&jump, "visible", Some(&true.to_value()));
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
            refresh();
        }
        gtk4::glib::ControlFlow::Continue
    });
    root
}

#[cfg(test)]
mod tests {
    use super::visible_history;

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
