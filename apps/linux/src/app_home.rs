//! The Activity page: how to dictate, the history and the usage.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Label, Orientation, Switch};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use super::app::{AppState, Room};
use super::app_history::{History, HistoryViewState};
use crate::i18n::{tr, trf};
use crate::transcribe::Missing;
use libadwaita::prelude::*;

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

/// The page title says how to dictate, or what is in the way.
struct Title {
    row: GtkBox,
    before: Label,
    key: Label,
    after: Label,
}

impl Title {
    fn new(parent: &GtkBox) -> Self {
        let row = GtkBox::new(Orientation::Horizontal, 13);
        row.add_css_class("page-title");
        let [before, key, after] = [(); 3].map(|()| Label::new(None));
        for label in [&before, &after] {
            label.set_wrap(true);
            label.set_xalign(0.0);
        }
        key.add_css_class("key");
        key.set_valign(gtk4::Align::Center);
        let start = GtkBox::new(Orientation::Horizontal, 13);
        start.append(&before);
        start.append(&key);
        row.append(&start);
        row.append(&after);
        parent.append(&row);
        Self {
            row,
            before,
            key,
            after,
        }
    }

    /// `text` can hold a {key}, drawn as one.
    fn set(&self, text: &str, key: &str) {
        let (before, after) = text.split_once("{key}").unwrap_or((text, ""));
        self.before.set_text(before.trim());
        self.key.set_text(key);
        self.after.set_text(after.trim());
        self.key.set_visible(text.contains("{key}"));
        self.after.set_visible(!after.trim().is_empty());
    }
}

/// Title and status. Returns the refresh run by the page's poll, and the
/// rows that stack when the window is narrow.
fn status(overview: &GtkBox, state: &Rc<AppState>) -> (Rc<dyn Fn()>, [GtkBox; 2]) {
    let state_dir = crate::paths::AppPaths::create()
        .map(|p| p.state_dir)
        .unwrap_or_default();
    let title = Title::new(overview);
    let title_row = title.row.clone();
    let status = GtkBox::new(Orientation::Horizontal, 20);
    status.set_widget_name("activity-status");
    overview.append(&status);
    let actions = gtk4::FlowBox::new();
    actions.add_css_class("row-actions");
    actions.set_selection_mode(gtk4::SelectionMode::None);
    actions.set_hexpand(true);
    actions.set_halign(gtk4::Align::Start);
    actions.set_valign(gtk4::Align::Center);
    actions.set_max_children_per_line(4);
    actions.set_column_spacing(20);
    actions.set_row_spacing(6);
    status.append(&actions);
    let slot = |child: &gtk4::Widget| {
        let slot = gtk4::FlowBoxChild::new();
        slot.set_focusable(false);
        child.set_halign(gtk4::Align::Start);
        slot.set_child(Some(child));
        actions.append(&slot);
        slot
    };
    let ready = GtkBox::new(Orientation::Horizontal, 9);
    let dot = GtkBox::new(Orientation::Horizontal, 0);
    dot.add_css_class("status-dot");
    dot.set_valign(gtk4::Align::Center);
    ready.append(&dot);
    let ready_label = Label::new(None);
    ready.append(&ready_label);
    let ready_slot = slot(ready.upcast_ref());
    let start = Button::with_label(tr("home.start"));
    start.add_css_class("suggested-action");
    let start_slot = slot(start.upcast_ref());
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
            glib::timeout_add_local(Duration::from_millis(150), move || {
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
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }
    let shortcuts = Button::with_label(tr("home.changeshortcut"));
    shortcuts.add_css_class("text-link");
    shortcuts.connect_clicked(|button| super::app::navigate(button, "settings", "Hotkeys"));
    let shortcuts_slot = slot(shortcuts.upcast_ref());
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
                    .and_then(|root| super::app::find_named(root.upcast_ref(), section));
                if let Some(section) = section {
                    super::app_settings::open_section(&section);
                }
            }
        });
    }
    slot(setup.upcast_ref());

    let hotkeys = GtkBox::new(Orientation::Horizontal, 12);
    let hotkeys_label = Label::new(Some(tr("home.hotkeys")));
    hotkeys.append(&hotkeys_label);
    let hk_switch = Switch::new();
    hk_switch.set_active(state.settings.borrow().hotkeys.hotkeys_enabled);
    hk_switch.set_valign(gtk4::Align::Center);
    hk_switch.update_property(&[gtk4::accessible::Property::Label(tr("home.hotkeys"))]);
    {
        let state = state.clone();
        hk_switch.connect_state_set(move |_, active| {
            state.settings.borrow_mut().hotkeys.hotkeys_enabled = active;
            super::app_settings::persist_prefs(state.clone())();
            glib::Propagation::Proceed
        });
    }
    hotkeys.append(&hk_switch);
    status.append(&hotkeys);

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
            // Either there is something to fix, or this is how to dictate.
            let works = matches!(key, "home.svc.on" | "home.paused" | "home.svc.resuming");
            match &binding {
                Some(binding) if matches!(key, "home.svc.on" | "home.svc.resuming") => {
                    let how = match binding.mode {
                        crate::settings::ActivationMode::Push => "home.shortcut.hold",
                        crate::settings::ActivationMode::Tap => "home.shortcut.toggle",
                        crate::settings::ActivationMode::Smart => "home.shortcut.smart",
                    };
                    title.set(tr(how), &binding.combo);
                    ready_label.set_text(tr(key));
                    ready_slot.set_visible(true);
                }
                _ => {
                    title.set(tr(key), "");
                    ready_slot.set_visible(false);
                }
            }
            shortcuts_slot.set_visible(works);
            for class in ["suggested-action", "text-link"] {
                setup.remove_css_class(class);
            }
            if works {
                setup.add_css_class("text-link");
            } else if key != "home.svc.off" {
                setup.add_css_class("suggested-action");
            }
            problem.set(key);
            setup.set_label(tr(match key {
                "home.svc.nomodel" => "home.viewmodels",
                "home.svc.noengine" => "home.viewengines",
                "home.svc.nopermission" | "home.svc.noshortcut" => "home.fixshortcut",
                _ => "home.setup",
            }));
            if key == "home.svc.on" {
                dot.add_css_class("ready");
            } else {
                dot.remove_css_class("ready");
            }
        }
    });
    refresh_banner();
    (refresh_banner, [title_row, status])
}

pub(crate) fn page(state: &Rc<AppState>, view: &HistoryViewState) -> libadwaita::BreakpointBin {
    let root = libadwaita::BreakpointBin::new();
    let panes = GtkBox::new(Orientation::Horizontal, 0);
    root.set_child(Some(&panes));

    // What scrolls: how to dictate, usage when it has no column, a gap the
    // search starts in, and the history.
    let content = GtkBox::new(Orientation::Vertical, 0);
    content.add_css_class("activity");
    let hero = GtkBox::new(Orientation::Vertical, 16);
    hero.add_css_class("activity-top");
    content.append(&hero);
    let (refresh_status, [title_row, status_row]) = status(&hero, state);
    let refresh_failed = failed_card(&hero, state);
    let usage_title = Label::new(Some(tr("insights.usage")));
    usage_title.add_css_class("section-title");
    let folded = gtk4::Expander::new(None);
    folded.set_widget_name("activity-usage");
    folded.set_label_widget(Some(&usage_title));
    folded.set_visible(false);
    hero.append(&folded);
    let gap = GtkBox::new(Orientation::Horizontal, 0);
    content.append(&gap);
    let list = GtkBox::new(Orientation::Vertical, 0);
    list.set_vexpand(true);
    list.set_margin_bottom(24);
    content.append(&list);

    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_widget_name("activity-scroll");
    // The history scroller is the scrollbar.
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::External);
    scrolled.set_hexpand(true);
    scrolled.set_child(Some(&content));

    let search = super::app_history::search_row(view);
    let history = History::new(state, view, &list, &search, &scrolled, &content);
    let scroller = history.scroller();
    super::app_history::connect_search(&search, &history);

    let main = GtkBox::new(Orientation::Horizontal, 0);
    main.append(&scrolled);
    main.append(&scroller.area);
    let stage = gtk4::Overlay::new();
    stage.set_hexpand(true);
    stage.set_child(Some(&main));
    stage.add_overlay(&search);
    stage.add_overlay(&scroller.bubble);
    // The search moves with the page until it gets to the top, and stays.
    stage.connect_get_child_position({
        let (search, gap, content) = (search.downgrade(), gap.downgrade(), content.downgrade());
        let stage = stage.downgrade();
        let adjustment = scrolled.vadjustment();
        move |_, child| {
            let search = search.upgrade()?;
            if *child != search {
                return None;
            }
            let place = gap.upgrade()?.compute_bounds(&content.upgrade()?)?;
            let y = (place.y() as f64 - adjustment.value()).max(0.0);
            let x = gap.upgrade()?.compute_bounds(&stage.upgrade()?)?.x();
            let width = place.width() as i32;
            let height = search.measure(Orientation::Vertical, width).1;
            Some(gtk4::gdk::Rectangle::new(x as i32, y as i32, width, height))
        }
    });
    scrolled.vadjustment().connect_value_changed({
        let stage = stage.downgrade();
        move |_| {
            if let Some(stage) = stage.upgrade() {
                stage.queue_allocate();
            }
        }
    });
    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    wheel.connect_scroll({
        let adjustment = scrolled.vadjustment();
        move |wheel, _, dy| {
            let step = match wheel.unit() {
                gtk4::gdk::ScrollUnit::Wheel => adjustment.page_size().powf(2.0 / 3.0),
                _ => 1.0,
            };
            adjustment.set_value(adjustment.value() + dy * step);
            glib::Propagation::Stop
        }
    });
    scroller.area.add_controller(wheel);
    panes.append(&stage);

    let (usage, mark_day) = super::app_insights::panel(state, {
        let history = Rc::downgrade(&history);
        Rc::new(move |day| {
            if let Some(history) = history.upgrade() {
                history.open_day(day);
            }
        })
    });
    history.connect_day(mark_day);
    let column = super::app::rail();
    // There is nothing to unfold before the first dictation.
    usage.connect_visible_notify(glib::clone!(
        #[weak]
        folded,
        #[weak]
        column,
        move |usage| folded.set_visible(usage.get_visible() && !column.get_visible())
    ));
    let rail = GtkBox::new(Orientation::Vertical, 0);
    rail.append(&usage);
    let privacy = Button::with_label(tr("home.privacy"));
    privacy.add_css_class("text-link");
    privacy.set_halign(gtk4::Align::Start);
    privacy.connect_clicked(|button| super::app::navigate(button, "settings", "Privacy & Data"));
    rail.append(&privacy);
    panes.append(&column);

    let arrange: Rc<dyn Fn(Room)> = Rc::new({
        let history = history.clone();
        let search = search.clone();
        let gap = gap.clone();
        move |room| {
            column.set_child(gtk4::Widget::NONE);
            folded.set_child(gtk4::Widget::NONE);
            if room == Room::Wide {
                column.set_child(Some(&rail));
            } else {
                folded.set_child(Some(&rail));
            }
            column.set_visible(room == Room::Wide);
            folded.set_visible(room != Room::Wide && usage.get_visible());
            let compact = room == Room::Compact;
            let direction = if compact {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            };
            hero.set_spacing(if compact { 8 } else { 16 });
            title_row.set_orientation(direction);
            title_row.set_spacing(if compact { 6 } else { 13 });
            status_row.set_orientation(direction);
            status_row.set_spacing(if compact { 6 } else { 20 });
            search.set_orientation(direction);
            search.set_spacing(if compact { 8 } else { 18 });
            history.scroller().area.set_width_request(if compact {
                super::app_scroller::WIDTH_COMPACT
            } else {
                super::app_scroller::WIDTH
            });
            history.set_compact(compact);
            gap.set_size_request(-1, search.measure(Orientation::Vertical, -1).1);
        }
    });
    super::app::connect_room(&root, arrange);
    // Only now is the text size of the search known.
    search.connect_map(glib::clone!(
        #[weak]
        gap,
        move |search| gap.set_size_request(-1, search.measure(Orientation::Vertical, -1).1)
    ));
    history.refresh();

    let state = state.clone();
    let seen = Cell::new((
        crate::store::data_gen(),
        crate::store::read_gen(&state.store),
        crate::dates::today(),
    ));
    let weak_root = root.downgrade();
    glib::timeout_add_local(Duration::from_millis(1500), move || {
        if weak_root.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        let token = (
            crate::store::data_gen(),
            crate::store::read_gen(&state.store),
            // At midnight, Today becomes Yesterday.
            crate::dates::today(),
        );
        refresh_status();
        refresh_failed();
        if seen.replace(token) != token {
            history.refresh();
        }
        glib::ControlFlow::Continue
    });
    root
}
