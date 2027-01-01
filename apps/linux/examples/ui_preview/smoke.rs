//! Exercise real GTK signals against the preview's disposable in-memory store.
use gtk4::prelude::*;
use libadwaita::prelude::*;
use mywhisper::{app::AppState, i18n::tr};
use std::rc::Rc;

fn descendants(root: &gtk4::Widget) -> Vec<gtk4::Widget> {
    let mut all = vec![root.clone()];
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        all.extend(descendants(&widget));
    }
    all
}

pub fn expand(window: &gtk4::ApplicationWindow, snippets: bool) {
    for widget in descendants(window.upcast_ref()) {
        if let Some(expander) = widget.downcast_ref::<gtk4::Expander>() {
            expander.set_expanded(true);
        }
    }
    if snippets {
        named::<gtk4::ToggleButton>(window.upcast_ref(), "snippets-tab").set_active(true);
    }
}

/// For buttons outside the page: menus and toasts. The newest one, because
/// an older toast can still be fading out.
fn button_in(root: &impl IsA<gtk4::Widget>, tag: &str) -> gtk4::Button {
    descendants(root.as_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
        .filter(|button| button.label().as_deref() == Some(tr(tag)))
        .last()
        .unwrap_or_else(|| panic!("missing button {tag}"))
}

fn button(root: &gtk4::Widget, tag: &str) -> gtk4::Button {
    let main: gtk4::Stack = named(root, "main-pages");
    let mut page = main.visible_child().unwrap();
    if let Some(section_stack) = match main.visible_child_name().as_deref() {
        Some("settings") => Some("settings-pages"),
        Some("providers") => Some("providers-pages"),
        _ => None,
    } {
        page = named::<gtk4::Stack>(&page, section_stack)
            .visible_child()
            .unwrap();
    }
    if main.visible_child_name().as_deref() == Some("dictionary") {
        let snippets: gtk4::ToggleButton = named(&page, "snippets-tab");
        page = named(
            &page,
            if snippets.is_active() {
                "snippets-pane"
            } else {
                "words-pane"
            },
        );
    }
    let button = descendants(&page)
        .into_iter()
        .find_map(|widget| {
            widget
                .downcast::<gtk4::Button>()
                .ok()
                .filter(|button| button.is_visible() && button.label().as_deref() == Some(tr(tag)))
        })
        .unwrap_or_else(|| panic!("Visible button missing: {tag}"));
    button.grab_focus();
    button
}

fn named<T: IsA<gtk4::Widget> + gtk4::glib::object::IsClass>(root: &gtk4::Widget, name: &str) -> T {
    descendants(root)
        .into_iter()
        .find(|widget| widget.widget_name() == name)
        .unwrap_or_else(|| panic!("no widget {name}"))
        .downcast::<T>()
        .ok()
        .unwrap()
}

/// Leaves a page through the Back button above its title.
fn back(root: &gtk4::Widget, stack: &str) {
    let page = named::<gtk4::Stack>(root, stack).visible_child().unwrap();
    named::<gtk4::Button>(&page, "page-back").emit_clicked();
}

fn prompt_editor(app: &gtk4::Application) -> gtk4::Window {
    app.windows()
        .into_iter()
        .find(|window| window.widget_name() == "cleanup-prompt-editor")
        .unwrap()
}

fn respond(window: &gtk4::ApplicationWindow, response: &str) {
    let host = window
        .clone()
        .downcast::<libadwaita::ApplicationWindow>()
        .unwrap();
    let dialog = host
        .visible_dialog()
        .unwrap()
        .downcast::<libadwaita::AlertDialog>()
        .unwrap();
    let buttons: Vec<_> = descendants(dialog.upcast_ref())
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
        .filter(|button| button.label().is_some())
        .collect();
    let target = buttons
        .iter()
        .find(|button| {
            if response == "cancel" {
                button.label().as_deref() == Some(tr("action.cancel"))
            } else {
                button.has_css_class("destructive-action")
            }
        })
        .unwrap();
    target.grab_focus();
    target.emit_clicked();
}

pub const RESET_TEST_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";

pub fn run_reset(
    app: &gtk4::Application,
    state: &Rc<AppState>,
    window: &gtk4::ApplicationWindow,
    scratch: tempfile::TempDir,
) {
    use std::time::{Duration, Instant};

    let app = app.clone();
    let state = state.clone();
    let window = window.clone();
    gtk4::glib::spawn_future_local(async move {
        let obstruction = scratch.path().join("models");
        std::fs::write(&obstruction, b"fixture obstruction").unwrap();
        let writer = rusqlite::Connection::open(&state.db_path).unwrap();
        writer
            .execute_batch(&format!(
                "PRAGMA key=\"x'{RESET_TEST_KEY}'\"; BEGIN IMMEDIATE"
            ))
            .unwrap();
        named::<gtk4::Stack>(window.upcast_ref(), "main-pages").set_visible_child_name("settings");
        named::<gtk4::Stack>(window.upcast_ref(), "settings-pages")
            .set_visible_child_name("Privacy & Data");
        named::<gtk4::Button>(window.upcast_ref(), "reset-all").emit_clicked();
        gtk4::glib::timeout_future(Duration::from_millis(50)).await;
        let start = Instant::now();
        respond(&window, "confirm");
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "reset blocked GTK"
        );
        gtk4::glib::timeout_future(Duration::from_millis(100)).await;
        assert!(!window.is_sensitive());
        writer.execute_batch("ROLLBACK").unwrap();
        drop(writer);

        let deadline = Instant::now() + Duration::from_secs(5);
        let recovery_window = loop {
            if let Some(next) = app
                .active_window()
                .and_downcast::<gtk4::ApplicationWindow>()
                && next != window
            {
                break next;
            }
            assert!(
                Instant::now() < deadline,
                "reset did not refresh the window"
            );
            gtk4::glib::timeout_future(Duration::from_millis(20)).await;
        };
        let recovery: gtk4::Button = named(recovery_window.upcast_ref(), "finish-reset");
        assert!(recovery.is_visible());
        assert!(
            named::<gtk4::Label>(recovery_window.upcast_ref(), "reset-incomplete").is_visible()
        );
        assert!(state.store.load_history(10, true).unwrap().is_empty());
        assert!(!state.store.load_settings().sync.enabled);
        state
            .store
            .add_history("new", "new", 1, 1, "preview")
            .unwrap();
        std::fs::remove_file(&obstruction).unwrap();
        recovery.emit_clicked();
        gtk4::glib::timeout_future(Duration::from_millis(50)).await;
        respond(&recovery_window, "confirm");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(next) = app.active_window()
                && next.upcast_ref::<gtk4::Window>() != recovery_window.upcast_ref::<gtk4::Window>()
            {
                assert!(named::<gtk4::Button>(next.upcast_ref(), "reset-all").is_visible());
                break;
            }
            assert!(Instant::now() < deadline, "reset retry did not finish");
            gtk4::glib::timeout_future(Duration::from_millis(20)).await;
        }
        assert!(obstruction.is_dir());
        assert_eq!(state.store.load_history(10, true).unwrap().len(), 1);
        eprintln!("reset smoke passed");
        app.quit();
    });
}

/// A server of your own needs neither a model nor an engine.
pub fn seed_ready(state: &AppState) {
    use mywhisper::settings::{SttChainEntry, SttEntryKind};
    state.settings.borrow_mut().stt.entries.push(SttChainEntry {
        id: "own-server".to_string(),
        name: "Home server".to_string(),
        kind: SttEntryKind::SelfHosted,
        enabled: true,
        provider: String::new(),
        url: "http://192.0.2.20:8080".to_string(),
        model: String::new(),
        api_key: String::new(),
        streaming: false,
    });
}

pub fn seed_transcription_language(state: &AppState) {
    use mywhisper::settings::{LocalSttProvider, SttChainEntry, SttEntryKind};
    let mut settings = state.settings.borrow_mut();
    settings.stt.local_provider = LocalSttProvider::Whistle;
    settings.stt.language = "ja".to_string();
    settings.stt.entries.insert(
        0,
        SttChainEntry {
            id: "remote-speech-smoke".to_string(),
            name: "Remote speech fixture".to_string(),
            kind: SttEntryKind::SelfHosted,
            enabled: true,
            provider: String::new(),
            url: "http://127.0.0.1:9".to_string(),
            model: String::new(),
            api_key: String::new(),
            streaming: false,
        },
    );
}

/// Move through a long history (`--history 400`) the ways a person can.
pub fn run_history(
    app: &gtk4::Application,
    state: &Rc<AppState>,
    window: &gtk4::ApplicationWindow,
) {
    fn controller<T: IsA<gtk4::EventController> + IsA<gtk4::glib::Object>>(
        widget: &impl IsA<gtk4::Widget>,
    ) -> T {
        widget
            .observe_controllers()
            .iter::<gtk4::glib::Object>()
            .find_map(|controller| controller.unwrap().downcast::<T>().ok())
            .unwrap()
    }
    let wait = |ms| gtk4::glib::timeout_future(std::time::Duration::from_millis(ms));
    let app = app.clone();
    let state = state.clone();
    let root: gtk4::Widget = window.clone().upcast();
    gtk4::glib::spawn_future_local(async move {
        wait(600).await;
        let scroll: gtk4::ScrolledWindow = named(&root, "activity-scroll");
        let search: gtk4::SearchEntry = named(&root, "activity-search");
        let scroller: gtk4::Widget = named(&root, "history-scroller");
        let page = scroll.vadjustment();
        // In a narrow window the names are above the entries, and scroll away.
        let beside = root.width() > 800;
        let end = || page.upper() - page.page_size();
        let press = |key: gtk4::gdk::Key| {
            controller::<gtk4::EventControllerKey>(&scroller).emit_by_name::<bool>(
                "key-pressed",
                &[
                    &gtk4::glib::translate::IntoGlib::into_glib(key),
                    &0u32,
                    &gtk4::gdk::ModifierType::empty(),
                ],
            );
        };
        let with_class = |class: &str| {
            descendants(&root)
                .into_iter()
                .filter(|widget| widget.has_css_class(class))
                .collect::<Vec<_>>()
        };
        // How far below the search a day of the list is.
        let below_search = |day: &gtk4::Widget| {
            let covered = search.parent().unwrap().compute_bounds(&scroll).unwrap();
            day.compute_bounds(&scroll).unwrap().y() - covered.y() - covered.height()
        };
        let days = with_class("history-day");
        assert!(days.len() > 250, "{} days", days.len());
        let built = || with_class("history-entry").len();
        assert!(built() < 100, "{} rows built at the start", built());

        press(gtk4::gdk::Key::End);
        wait(200).await;
        assert!((page.value() - end()).abs() < 2.0, "End goes to the end");
        let last = days.last().unwrap();
        assert!(last.compute_bounds(&scroll).unwrap().y() < scroll.height() as f32);
        assert!(built() < 200, "{} rows built at the end", built());
        press(gtk4::gdk::Key::Home);
        wait(200).await;
        assert_eq!(page.value(), 0.0);
        press(gtk4::gdk::Key::Down);
        wait(200).await;
        assert!(
            below_search(&days[1]).abs() < 2.0,
            "Down goes to the next day"
        );

        // A search shows only what it finds; a day of the calendar ends it.
        search.set_text("dentist");
        search.emit_by_name::<()>("search-changed", &[]);
        wait(200).await;
        let found = with_class("history-day").len();
        assert!(found > 0 && found < days.len());
        let cell = with_class("heat-2")
            .into_iter()
            .find(|cell| cell.tooltip_text().is_some())
            .unwrap();
        let calendar: gtk4::Widget = named(&root, "activity-calendar");
        let place = cell.compute_bounds(&calendar).unwrap();
        controller::<gtk4::GestureClick>(&calendar).emit_by_name::<()>(
            "released",
            &[&1i32, &(place.x() as f64 + 4.0), &(place.y() as f64 + 4.0)],
        );
        wait(200).await;
        assert_eq!(search.text(), "");
        assert!(cell.has_css_class("current"), "the calendar shows the day");
        let opened = with_class("opened").pop().expect("day of the calendar");
        let day = opened.parent().unwrap();
        assert!(below_search(&day).abs() < 2.0, "{}", below_search(&day));

        // What comes in meanwhile neither moves the list nor closes a menu.
        let more = descendants(&day)
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk4::MenuButton>().ok())
            .unwrap();
        more.popup();
        wait(200).await;
        state
            .store
            .add_history("new one", "New one", 2, 1, "preview")
            .unwrap();
        wait(1800).await;
        assert!(more.popover().unwrap().is_visible());
        assert!(below_search(&day).abs() < 2.0, "{}", below_search(&day));
        more.popdown();

        // Scrolling builds more rows without a jump.
        for _ in 0..60 {
            let entry = with_class("history-entry")
                .into_iter()
                .find(|row| row.compute_bounds(&scroll).unwrap().y() > 200.0)
                .unwrap();
            let before = entry.compute_bounds(&scroll).unwrap().y();
            page.set_value(page.value() - 97.0);
            wait(60).await;
            let moved = entry.compute_bounds(&scroll).unwrap().y() - before;
            assert!((moved - 97.0).abs() < 2.0, "moved {moved}");
            // The name of the day that is being read stays below the search.
            let reading = with_class("history-day").into_iter().find(|day| {
                below_search(day) < 0.0 && below_search(day) + day.height() as f32 > 120.0
            });
            if let Some(name) = reading
                .and_then(|day| day.first_child())
                .and_then(|heading| heading.first_child())
            {
                assert!(!beside || below_search(&name) > 0.0, "the name is hidden");
            }
        }

        // The arrow keys of the calendar go to a day too.
        assert!(calendar.grab_focus() && calendar.has_focus());
        let calendar_key = |key: gtk4::gdk::Key| {
            controller::<gtk4::EventControllerKey>(&calendar).emit_by_name::<bool>(
                "key-pressed",
                &[
                    &gtk4::glib::translate::IntoGlib::into_glib(key),
                    &0u32,
                    &gtk4::gdk::ModifierType::empty(),
                ],
            )
        };
        calendar_key(gtk4::gdk::Key::End);
        calendar_key(gtk4::gdk::Key::Left);
        calendar_key(gtk4::gdk::Key::Down);
        // The first days of the made-up history always have dictations.
        for _ in 0..3 {
            calendar_key(gtk4::gdk::Key::Down);
        }
        let cursor = with_class("cursor").pop().unwrap();
        assert_eq!(with_class("cursor").len(), 1);
        assert!(!cursor.has_css_class("current"));
        calendar_key(gtk4::gdk::Key::Return);
        wait(200).await;
        assert!(cursor.has_css_class("current"), "Enter opens the day");

        // The day at the top of the list, and how much of it has passed.
        let reading = || {
            with_class("history-day")
                .into_iter()
                .find(|day| below_search(day) + day.height() as f32 > 1.0)
                .map(|day| {
                    let name = day.first_child().unwrap();
                    let name = descendants(&name)
                        .into_iter()
                        .filter_map(|widget| widget.downcast::<gtk4::Label>().ok())
                        .map(|label| label.text().to_string())
                        .collect::<Vec<_>>()
                        .join(" ");
                    (name, -below_search(&day) / day.height() as f32)
                })
                .unwrap()
        };
        let near = |what: &str, before: &(String, f32)| {
            let after = reading();
            assert!(
                after.0 == before.0 && (after.1 - before.1).abs() < 0.15,
                "{what}: {before:?} became {after:?}"
            );
        };

        // Another search starts with its newest result, also from far down.
        press(gtk4::gdk::Key::End);
        wait(200).await;
        search.set_text("the");
        search.emit_by_name::<()>("search-changed", &[]);
        wait(200).await;
        let first = with_class("history-day").remove(0);
        assert!(end() > 1000.0, "too few results to tell");
        assert!(below_search(&first).abs() < 2.0, "{}", below_search(&first));
        search.set_text("");
        search.emit_by_name::<()>("search-changed", &[]);
        wait(200).await;

        // Canceled recordings and another width keep the day being read.
        press(gtk4::gdk::Key::End);
        wait(200).await;
        page.set_value(page.value() / 2.0);
        wait(200).await;
        let before = reading();
        let canceled: gtk4::CheckButton = named(&root, "activity-discarded");
        for active in [true, false] {
            canceled.set_active(active);
            wait(200).await;
            near("canceled recordings", &before);
        }
        // Also with the focus in an entry that is made again.
        let entry = with_class("history-text")
            .into_iter()
            .find(|text| text.compute_bounds(&scroll).unwrap().y() > 200.0)
            .unwrap();
        entry.grab_focus();
        wait(200).await;
        let before = reading();
        let window = root.clone().downcast::<gtk4::ApplicationWindow>().unwrap();
        let size = (root.width(), root.height());
        for width in [900, 420, size.0] {
            window.set_default_size(width, size.1);
            wait(700).await;
            assert!((root.width() - width).abs() < 40, "{} wide", root.width());
            near(&format!("{width} wide"), &before);
        }

        // Deleting far down, and undo, leave what is being read in place.
        let entries = |day: &gtk4::Widget| {
            descendants(day)
                .into_iter()
                .filter(|widget| widget.has_css_class("history-entry"))
                .collect::<Vec<_>>()
        };
        let at_top = || {
            with_class("history-day")
                .into_iter()
                .enumerate()
                .find(|(_, day)| below_search(day) + day.height() as f32 > 1.0)
                .unwrap()
        };
        while entries(&at_top().1).len() < 5 {
            press(gtk4::gdk::Key::Down);
            wait(100).await;
        }
        // One entry of the day has gone by.
        let height = entries(&at_top().1)[0].height();
        page.set_value(page.value() + below_search(&at_top().1) as f64 + height as f64 + 4.0);
        wait(200).await;
        let (n, day) = at_top();
        let count = entries(&day).len();
        let place = || below_search(&entries(&with_class("history-day")[n])[1]);
        let before = place();
        let more = descendants(&entries(&day)[2])
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk4::MenuButton>().ok())
            .unwrap();
        more.popup();
        wait(200).await;
        button_in(&more, "action.delete").emit_clicked();
        wait(500).await;
        assert_eq!(entries(&with_class("history-day")[n]).len(), count - 1);
        assert!(
            (place() - before).abs() < 2.0,
            "delete: {before} {}",
            place()
        );
        button_in(&root, "action.undo").emit_clicked();
        wait(500).await;
        assert_eq!(entries(&with_class("history-day")[n]).len(), count);
        assert!((place() - before).abs() < 2.0, "undo: {before} {}", place());

        // A day without dictations leaves the search as it is.
        search.set_text("dentist");
        search.emit_by_name::<()>("search-changed", &[]);
        wait(200).await;
        let empty = with_class("heat")
            .into_iter()
            .find(|cell| {
                cell.is_ancestor(&calendar)
                    && !["heat-1", "heat-2", "heat-3"]
                        .iter()
                        .any(|level| cell.has_css_class(level))
            })
            .unwrap();
        let place = empty.compute_bounds(&calendar).unwrap();
        controller::<gtk4::GestureClick>(&calendar).emit_by_name::<()>(
            "released",
            &[&1i32, &(place.x() as f64 + 4.0), &(place.y() as f64 + 4.0)],
        );
        wait(200).await;
        assert_eq!(search.text(), "dentist");

        // The bar of a model download moves.
        named::<gtk4::Stack>(&root, "main-pages").set_visible_child_name("providers");
        wait(300).await;
        let models: gtk4::Widget = named(&root, "speech-models");
        let model = descendants(&models)
            .into_iter()
            .map(|widget| widget.widget_name())
            .find(|name| mywhisper::stt::find_model(name).is_some())
            .expect("a model");
        for received in [10_000_000, 60_000_000] {
            mywhisper::stt::preview_download(&model, received, 100_000_000);
            wait(1800).await;
            let bar = descendants(&models)
                .into_iter()
                .find_map(|widget| widget.downcast::<gtk4::ProgressBar>().ok())
                .expect("a progress bar");
            assert_eq!(bar.fraction(), received as f64 / 1e8);
        }
        println!("History smoke passed: scroller, search, calendar, rows, resize, download.");
        app.quit();
    });
}

pub fn run(app: &gtk4::Application, state: &Rc<AppState>, window: &gtk4::ApplicationWindow) {
    let app = app.clone();
    let state = state.clone();
    let window = window.clone();
    let root: gtk4::Widget = window.clone().upcast();
    let mut step = 0;
    let original_words = state.store.load_words().unwrap().len();
    let original_history = state.store.load_history(200, true).unwrap().len();
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
        eprintln!("[ui-smoke] step {step}");
        let main: gtk4::Stack = named(&root, "main-pages");
        match step {
            0 => main.set_visible_child_name("dictionary"),
            1 => {
                let entry: gtk4::Entry = named(&root, "new-word");
                entry.set_text("");
                button(&root, "dict.words.create").emit_clicked();
                assert!(entry.has_css_class("error"));
                entry.set_text("PreviewTerm");
                entry.emit_activate();
                assert_eq!(state.store.load_words().unwrap().len(), original_words + 1);
                entry.set_text("previewterm");
                button(&root, "dict.words.create").emit_clicked();
                assert!(entry.has_css_class("error"));
                assert_eq!(state.store.load_words().unwrap().len(), original_words + 1);
                button(&root, "action.edit").emit_clicked();
            }
            2 => {
                let draft = descendants(&root)
                    .into_iter()
                    .find_map(|widget| {
                        widget
                            .downcast::<gtk4::Entry>()
                            .ok()
                            .filter(|entry| entry.is_mapped() && entry.widget_name() != "new-word")
                    })
                    .unwrap();
                draft.set_text("UnsavedDraft");
                // A write triggers the background refresh while this draft is open.
                state
                    .store
                    .upsert_word("RemoteTerm", "other-device")
                    .unwrap();
            }
            // GTK caps default sizes under Xvfb. Force the wide sidebar before
            // folding to the bottom bar with the same draft still open.
            3 => window.set_size_request(1850, 800),
            4 => {
                let words: gtk4::Widget = named(&root, "words-pane");
                let snippets: gtk4::Widget = named(&root, "snippets-pane");
                assert!(words.is_mapped() && snippets.is_mapped());
                assert!(
                    snippets.compute_bounds(&root).unwrap().x()
                        > words.compute_bounds(&root).unwrap().x()
                );
                let logo = descendants(&root)
                    .into_iter()
                    .find(|widget| widget.has_css_class("sidebar-brand"))
                    .unwrap();
                let nav = named::<gtk4::Button>(&root, "nav-home").child().unwrap();
                let bounds = |w: &gtk4::Widget| w.compute_bounds(&root).unwrap();
                let center = |w: &gtk4::Widget| bounds(w).x() + bounds(w).width() / 2.0;
                assert!((center(&logo) - center(&nav.first_child().unwrap())).abs() <= 1.0);
                assert!(
                    (bounds(&logo.next_sibling().unwrap()).x()
                        - bounds(&nav.last_child().unwrap()).x())
                    .abs()
                        <= 1.0
                );
                assert!(root.width() > 1800, "wide window: {}", root.width());
                assert!(main.width() < 1470, "bounded workspace: {}", main.width());
                // The scrollbar needs room beside the words, not over them.
                let add = button(&root, "dict.words.create");
                let scroll = add.ancestor(gtk4::ScrolledWindow::static_type()).unwrap();
                let right = add.compute_bounds(&scroll).unwrap();
                assert!(right.x() + right.width() + 12.0 <= scroll.width() as f32);
                assert!(!named::<gtk4::ToggleButton>(&root, "snippets-tab").is_mapped());
                window.set_size_request(396, 440);
                window.set_default_size(420, 700);
            }
            5 => {
                // The labels of the bottom bar set how narrow a window can be.
                let nav = named::<gtk4::Button>(&root, "nav-home").parent().unwrap();
                let bar = nav.parent().unwrap();
                let needs = bar.measure(gtk4::Orientation::Horizontal, -1).0;
                assert!(needs <= 410, "the bottom bar needs {needs}px");
                assert!(named::<gtk4::Widget>(&root, "words-pane").is_mapped());
                assert!(!named::<gtk4::Widget>(&root, "snippets-pane").is_mapped());
                assert!(named::<gtk4::ToggleButton>(&root, "snippets-tab").is_mapped());
            }
            6 => {
                assert!(
                    descendants(&root).iter().any(|widget| {
                        widget
                            .downcast_ref::<gtk4::Entry>()
                            .is_some_and(|entry| entry.text() == "UnsavedDraft")
                    }),
                    "Background refresh erased the edit"
                );
                button(&root, "action.cancel").emit_clicked();
                assert!(
                    !state
                        .store
                        .load_words()
                        .unwrap()
                        .contains(&"UnsavedDraft".into())
                );
            }
            7 => {
                let words = state.store.load_words().unwrap();
                button(&root, "action.delete").emit_clicked();
                assert_eq!(state.store.load_words().unwrap().len(), words.len() - 1);
                button_in(&root, "action.undo").emit_clicked();
                assert_eq!(state.store.load_words().unwrap(), words);
            }
            8 => button(&root, "action.delete").emit_clicked(),
            9 => assert_eq!(state.store.load_words().unwrap().len(), original_words + 1),
            10 => {
                named::<gtk4::ToggleButton>(&root, "snippets-tab").set_active(true);
            }
            11 => {
                assert!(!named::<gtk4::Widget>(&root, "words-pane").is_mapped());
                assert!(named::<gtk4::Widget>(&root, "snippets-pane").is_mapped());
                window.set_default_size(1280, 800);
                let trigger: gtk4::Entry = named(&root, "snippet-trigger");
                let text: gtk4::TextView = named(&root, "snippet-expansion");
                trigger.set_text("test signature, test sign off");
                text.buffer().set_text("Line one\nLine two");
                button(&root, "dict.snippets.create").emit_clicked();
                let saved = state.store.load_snippets().unwrap();
                assert!(
                    saved
                        .iter()
                        .any(|snippet| snippet.replacement == "Line one\nLine two")
                );
                trigger.set_text("TEST SIGN OFF");
                text.buffer().set_text("Duplicate");
                button(&root, "dict.snippets.create").emit_clicked();
                assert!(trigger.has_css_class("error"));
                assert_eq!(state.store.load_snippets().unwrap().len(), saved.len());
                button(&root, "action.edit").emit_clicked();
                let edit = descendants(&main.visible_child().unwrap())
                    .into_iter()
                    .find_map(|widget| {
                        widget.downcast::<gtk4::TextView>().ok().filter(|view| {
                            view.is_visible() && view.widget_name() != "snippet-expansion"
                        })
                    })
                    .unwrap();
                edit.buffer().set_text("Edited line one\nEdited line two");
                button(&root, "action.save").emit_clicked();
                assert!(
                    state
                        .store
                        .load_snippets()
                        .unwrap()
                        .iter()
                        .any(|snippet| snippet.replacement == "Edited line one\nEdited line two")
                );
                main.set_visible_child_name("home");
            }
            12 => {
                let search = named::<gtk4::SearchEntry>(&root, "activity-search");
                named::<gtk4::CheckButton>(&root, "activity-discarded").set_active(true);
                assert!(descendants(&root).iter().any(|widget| {
                    widget.downcast_ref::<gtk4::Label>().is_some_and(|label| {
                        label.is_mapped() && label.text().contains(tr("home.discarded"))
                    })
                }));
                search.set_text("um so for the standup");
                search.emit_by_name::<()>("search-changed", &[]);
                let more = descendants(&root)
                    .into_iter()
                    .find_map(|widget| {
                        widget.downcast::<gtk4::MenuButton>().ok().filter(|more| {
                            more.is_mapped()
                                && more.tooltip_text().as_deref() == Some(tr("home.more"))
                        })
                    })
                    .expect("raw-only search match");
                let dictations = || state.store.load_history(100, false).unwrap();
                let before = dictations();
                let vault =
                    mywhisper::audio::audio_vault_dir(state.db_path.parent().expect("data folder"));
                std::fs::create_dir_all(&vault).unwrap();
                for entry in &before {
                    std::fs::write(
                        vault.join(format!("{}.wav", entry.uuid)),
                        entry.uuid.as_bytes(),
                    )
                    .unwrap();
                }
                let recorded = |entries: &[mywhisper::settings::HistoryEntry]| {
                    entries
                        .iter()
                        .filter(|e| vault.join(format!("{}.wav", e.uuid)).exists())
                        .count()
                };
                more.popup();
                button_in(&more.popover().expect("menu"), "home.delete").emit_clicked();
                assert_eq!(dictations().len(), before.len() - 1);
                assert_eq!(recorded(&before), before.len() - 1);
                button_in(&root, "action.undo").emit_clicked();
                let texts = |entries: &[mywhisper::settings::HistoryEntry]| {
                    let mut texts: Vec<_> = entries.iter().map(|e| e.text.clone()).collect();
                    texts.sort();
                    texts
                };
                assert_eq!(texts(&dictations()), texts(&before));
                assert_eq!(recorded(&dictations()), before.len());
                // The list was built again, so this is another button.
                let more = descendants(&root)
                    .into_iter()
                    .find_map(|widget| widget.downcast::<gtk4::MenuButton>().ok())
                    .expect("restored dictation");
                more.popup();
                button_in(&more.popover().expect("menu"), "home.viewraw").emit_clicked();
                assert!(button(&root, "home.copyraw").is_visible());
                search.set_text("no dictation matches this query");
            }
            13 => {
                assert!(descendants(&root).iter().any(|widget| {
                    widget.downcast_ref::<gtk4::Label>().is_some_and(|label| {
                        label.is_mapped() && label.text() == tr("home.noresults")
                    })
                }));
                button(&root, "home.setup").emit_clicked();
                assert_eq!(main.visible_child_name().as_deref(), Some("providers"));
                let settings: gtk4::Stack = named(&root, "providers-pages");
                assert_eq!(
                    settings.visible_child_name().as_deref(),
                    Some("Speech to Text")
                );
                assert_eq!(state.settings.borrow().stt.language, "ja");
                assert_eq!(state.store.load_settings().stt.language, "ja");
                let picker: gtk4::DropDown = named(&root, "transcription-language-picker");
                let selected = picker.selected_item().and_downcast::<gtk4::StringObject>();
                assert_eq!(selected.unwrap().string(), "ja");
                picker.set_selected(0);
                assert_eq!(state.store.load_settings().stt.language, "auto");
                let arrow = |label: &str| {
                    descendants(&settings.visible_child().unwrap())
                        .into_iter()
                        .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
                        .find(|button| {
                            button.label().as_deref() == Some(label) && button.is_sensitive()
                        })
                        .unwrap()
                };
                let first = || state.store.load_settings().stt.entries[0].id.clone();
                arrow("↓").emit_clicked();
                assert_ne!(first(), "remote-speech-smoke");
                arrow("↑").emit_clicked();
                assert_eq!(first(), "remote-speech-smoke");
                let more = descendants(&settings.visible_child().unwrap())
                    .into_iter()
                    .find_map(|widget| widget.downcast::<gtk4::MenuButton>().ok())
                    .unwrap();
                button_in(&more.popover().unwrap(), "action.edit").emit_clicked();
                let form: gtk4::Expander = named(&root, "remote-engine-form");
                assert!(form.is_expanded());
                button(&root, "action.cancel").emit_clicked();
                settings.set_visible_child_name("Language Models");
            }
            14 => {
                // A model of ours is there from the start, to be downloaded.
                let own: gtk4::Box = named(&root, "own-cleanup-models");
                let models = mywhisper::stt::CLEANUP_MODELS;
                for model in models {
                    named::<gtk4::Box>(own.upcast_ref(), model.id);
                }
                let entries = state.store.load_settings().language_models.entries;
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].model, models[0].id);
            }
            15 => {
                // With only Ollama set up, our own models are recommended.
                let ollama = mywhisper::settings::LlmEntry::ollama("http://localhost", "m");
                let ours = std::mem::replace(
                    &mut state.settings.borrow_mut().language_models.entries,
                    vec![ollama],
                );
                back(&root, "providers-pages");
                let chain = named::<gtk4::Box>(&root, "cleanup-models");
                assert!(button_in(&chain, "action.test").is_sensitive());
                let tip = named::<gtk4::Box>(&root, "own-cleanup-tip");
                button_in(&tip, "cleanup.own.choose").emit_clicked();
                assert_eq!(
                    named::<gtk4::Stack>(&root, "providers-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("Language Models")
                );
                state.settings.borrow_mut().language_models.entries = ours;
                back(&root, "providers-pages");
                assert!(
                    descendants(&root)
                        .iter()
                        .all(|widget| widget.widget_name() != "own-cleanup-tip")
                );
            }
            16 => {
                assert_eq!(
                    named::<gtk4::Stack>(&root, "providers-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("Text Cleanup")
                );
                named::<gtk4::Switch>(&root, "cleanup-enabled").set_active(false);
                assert!(!state.store.load_settings().language_models.cleanup_enabled);
                assert_eq!(
                    named::<gtk4::Label>(&root, "cleanup-prompt-status").text(),
                    tr("prompt.default")
                );
                button(&root, "action.editprompt").emit_clicked();
            }
            17 => {
                let editor = prompt_editor(&app);
                let text: gtk4::TextView = named(editor.upcast_ref(), "expanded-cleanup-prompt");
                let save: gtk4::Button = named(editor.upcast_ref(), "prompt-editor-save");
                assert!(!save.is_sensitive());
                assert!(editor.is_resizable());
                text.buffer()
                    .set_text(&"Keep the speaker’s meaning. Fix punctuation.\n".repeat(100));
                assert!(save.is_sensitive());
                assert!(
                    state
                        .store
                        .load_settings()
                        .language_models
                        .cleanup_prompt
                        .is_empty()
                );
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-default").emit_clicked();
                assert!(!save.is_sensitive());
                assert!(
                    state
                        .store
                        .load_settings()
                        .language_models
                        .cleanup_prompt
                        .is_empty()
                );
                text.buffer().set_text("This edit must be canceled.");
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-cancel").emit_clicked();
            }
            18 => {
                assert!(
                    !app.windows()
                        .iter()
                        .any(|window| window.widget_name() == "cleanup-prompt-editor")
                );
                assert!(
                    state
                        .store
                        .load_settings()
                        .language_models
                        .cleanup_prompt
                        .is_empty()
                );
                assert_eq!(
                    named::<gtk4::Label>(&root, "cleanup-prompt-status").text(),
                    tr("prompt.default")
                );
                button(&root, "action.editprompt").emit_clicked();
            }
            19 => {
                let editor = prompt_editor(&app);
                let text: gtk4::TextView = named(editor.upcast_ref(), "expanded-cleanup-prompt");
                text.buffer()
                    .set_text(&"Keep the speaker’s meaning. Fix punctuation.\n".repeat(100));
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-save").emit_clicked();
            }
            20 => {
                assert_eq!(
                    state.store.load_settings().language_models.cleanup_prompt,
                    "Keep the speaker’s meaning. Fix punctuation.\n".repeat(100)
                );
                assert_eq!(
                    named::<gtk4::Label>(&root, "cleanup-prompt-status").text(),
                    tr("prompt.custom")
                );
                let preview: gtk4::Label = named(&root, "cleanup-prompt-preview");
                assert!(preview.text().chars().count() <= 240);
                button(&root, "action.editprompt").emit_clicked();
            }
            21 => {
                let editor = prompt_editor(&app);
                let text: gtk4::TextView = named(editor.upcast_ref(), "expanded-cleanup-prompt");
                let buffer = text.buffer();
                assert_eq!(
                    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
                    "Keep the speaker’s meaning. Fix punctuation.\n".repeat(100)
                );
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-default").emit_clicked();
                editor.close();
                assert_eq!(
                    state.store.load_settings().language_models.cleanup_prompt,
                    "Keep the speaker’s meaning. Fix punctuation.\n".repeat(100)
                );
                button(&root, "action.editprompt").emit_clicked();
            }
            22 => {
                let editor = prompt_editor(&app);
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-default").emit_clicked();
                named::<gtk4::Button>(editor.upcast_ref(), "prompt-editor-save").emit_clicked();
            }
            23 => {
                assert_eq!(
                    state.store.load_settings().language_models.cleanup_prompt,
                    mywhisper::transcribe::DEFAULT_CLEANUP_PROMPT
                );
                assert_eq!(
                    named::<gtk4::Label>(&root, "cleanup-prompt-status").text(),
                    tr("prompt.default")
                );
                named::<gtk4::Switch>(&root, "cleanup-enabled").set_active(true);
                assert!(state.store.load_settings().language_models.cleanup_enabled);
                button(&root, "action.managelm").emit_clicked();
            }
            24 => {
                let settings: gtk4::Stack = named(&root, "providers-pages");
                assert_eq!(
                    settings.visible_child_name().as_deref(),
                    Some("Language Models")
                );
                let page = settings.visible_child().unwrap();
                assert!(
                    !descendants(&page)
                        .iter()
                        .any(|widget| widget.is::<gtk4::Switch>() || widget.is::<gtk4::TextView>())
                );
                for widget in descendants(&page) {
                    if let Some(expander) = widget.downcast_ref::<gtk4::Expander>() {
                        expander.set_expanded(true);
                    }
                }
                named::<gtk4::Entry>(&root, "lm-name").set_text("Cleanup fallback");
                named::<gtk4::Entry>(&root, "lm-ollama-model").set_text("cleanup-smoke");
                button(&root, "action.add").emit_clicked();
                assert_eq!(state.store.load_settings().language_models.entries.len(), 2);
                back(&root, "providers-pages");
            }
            25 => {
                let list: gtk4::Box = named(&root, "cleanup-models");
                let switches: Vec<_> = descendants(list.upcast_ref())
                    .into_iter()
                    .filter_map(|widget| widget.downcast::<gtk4::Switch>().ok())
                    .collect();
                assert_eq!(switches.len(), 2);
                switches[0].set_active(false);
                let down = descendants(list.upcast_ref())
                    .into_iter()
                    .find_map(|widget| {
                        widget.downcast::<gtk4::Button>().ok().filter(|button| {
                            button.label().as_deref() == Some("↓") && button.is_sensitive()
                        })
                    })
                    .unwrap();
                down.emit_clicked();
                let saved = state.store.load_settings();
                assert_eq!(saved.language_models.entries[0].model, "cleanup-smoke");
                assert_eq!(saved.language_models.chain().len(), 1);
                assert!(!saved.language_models.entries[1].enabled);
                button(&root, "action.managelm").emit_clicked();
            }
            26 => {
                button(&root, "action.edit").emit_clicked();
                button(&root, "action.cancel").emit_clicked();
                button(&root, "action.edit").emit_clicked();
                assert_eq!(
                    named::<gtk4::Entry>(&root, "lm-name").text(),
                    "Cleanup fallback"
                );
                named::<gtk4::Entry>(&root, "lm-ollama-model").set_text("cleanup-smoke-edited");
                button(&root, "action.save").emit_clicked();
                back(&root, "providers-pages");
            }
            27 => {
                let list: gtk4::Box = named(&root, "cleanup-models");
                assert!(descendants(list.upcast_ref()).iter().any(|widget| {
                    widget
                        .downcast_ref::<gtk4::Label>()
                        .is_some_and(|label| label.text().contains("cleanup-smoke-edited"))
                }));
                let saved = state.store.load_settings();
                assert_eq!(
                    saved.language_models.chain()[0].model,
                    "cleanup-smoke-edited"
                );
                assert!(!saved.language_models.entries[1].enabled);
                button(&root, "action.managelm").emit_clicked();
            }
            28 => button(&root, "action.remove").emit_clicked(),
            29 => {
                respond(&window, "confirm");
                back(&root, "providers-pages");
            }
            30 => {
                let list: gtk4::Box = named(&root, "cleanup-models");
                assert_eq!(
                    descendants(list.upcast_ref())
                        .iter()
                        .filter(|widget| widget.is::<gtk4::Switch>())
                        .count(),
                    1
                );
                assert!(
                    state
                        .store
                        .load_settings()
                        .language_models
                        .chain()
                        .is_empty()
                );
                mywhisper::app::navigate(&root, "settings", "Privacy & Data");
            }
            31 => button(&root, "action.clearalltranscripts").emit_clicked(),
            32 => {
                respond(&window, "cancel");
                assert_eq!(
                    state.store.load_history(200, true).unwrap().len(),
                    original_history
                );
            }
            33 => button(&root, "action.clearalltranscripts").emit_clicked(),
            34 => {
                respond(&window, "confirm");
                assert!(state.store.load_history(200, true).unwrap().is_empty());
                named::<gtk4::Stack>(&root, "settings-pages").set_visible_child_name("Preferences");
            }
            35 => {
                let theme: gtk4::DropDown = named(&root, "theme-picker");
                theme.set_selected(2);
                assert_eq!(
                    state.store.load_settings().preferences.theme,
                    mywhisper::settings::Theme::Dark
                );
                theme.set_selected(1);
                assert_eq!(
                    state.store.load_settings().preferences.theme,
                    mywhisper::settings::Theme::Light
                );
                let language: gtk4::DropDown = named(&root, "language-picker");
                language.set_selected(if mywhisper::i18n::lang() == mywhisper::i18n::UiLang::Es {
                    1
                } else {
                    2
                });
            }
            36 => {
                let fresh = app.active_window().unwrap();
                assert_ne!(fresh, window);
                assert_eq!(
                    named::<gtk4::Stack>(fresh.upcast_ref(), "main-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("settings")
                );
                assert_eq!(
                    named::<gtk4::Stack>(fresh.upcast_ref(), "settings-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("Preferences")
                );
                let root = fresh.upcast_ref::<gtk4::Widget>();
                assert_eq!(
                    named::<gtk4::SearchEntry>(root, "activity-search").text(),
                    "no dictation matches this query"
                );
                assert!(named::<gtk4::CheckButton>(root, "activity-discarded").is_active());
                assert_eq!(
                    named::<gtk4::Stack>(root, "providers-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("Text Cleanup")
                );
                mywhisper::app::navigate(root, "settings", "Speech to Text");
                assert_eq!(
                    named::<gtk4::Stack>(root, "main-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("providers")
                );
                assert_eq!(
                    named::<gtk4::Stack>(root, "providers-pages")
                        .visible_child_name()
                        .as_deref(),
                    Some("Speech to Text")
                );
                let main = named::<gtk4::Stack>(root, "main-pages");
                named::<gtk4::Button>(root, "nav-sync").emit_clicked();
                assert_eq!(main.visible_child_name().as_deref(), Some("sync"));
                assert!(named::<gtk4::Button>(root, "nav-sync").has_css_class("active"));
                let search = named::<gtk4::SearchEntry>(root, "settings-search");
                for (query, page, stack, section, expander) in [
                    ("microfono", "settings", "settings-pages", "Audio", None),
                    ("indicador", "settings", "settings-pages", "Indicator", None),
                    (
                        "Ollama",
                        "providers",
                        "providers-pages",
                        "Language Models",
                        Some("add-language-model"),
                    ),
                    (
                        "contrasena",
                        "providers",
                        "providers-pages",
                        "Speech to Text",
                        Some("sharing"),
                    ),
                ] {
                    search.set_text(query);
                    search.emit_activate();
                    assert_eq!(main.visible_child_name().as_deref(), Some(page));
                    assert_eq!(
                        named::<gtk4::Stack>(root, stack)
                            .visible_child_name()
                            .as_deref(),
                        Some(section)
                    );
                    if let Some(target) = expander {
                        assert!(named::<gtk4::Expander>(root, target).is_expanded());
                    }
                    // Back leads to the same search; Providers has its own tab.
                    if page == "settings" {
                        back(root, stack);
                    } else {
                        named::<gtk4::Button>(root, "nav-settings").emit_clicked();
                    }
                    assert_eq!(main.visible_child_name().as_deref(), Some("settings"));
                    assert_eq!(
                        named::<gtk4::Stack>(root, "settings-pages")
                            .visible_child_name()
                            .as_deref(),
                        Some("overview")
                    );
                    assert_eq!(search.text(), query);
                }
                search.set_text("unknownsetting");
                search.emit_activate();
                assert_eq!(main.visible_child_name().as_deref(), Some("settings"));
                search.set_text("contrasena");
                search.emit_activate();
            }
            37 => {
                // The match sits far down the page, so it must scroll into view.
                let fresh = app.active_window().unwrap();
                let sharing = named::<gtk4::Expander>(fresh.upcast_ref(), "sharing");
                let viewport = sharing
                    .ancestor(gtk4::Viewport::static_type())
                    .and_downcast::<gtk4::Viewport>()
                    .unwrap();
                let top = f64::from(sharing.compute_bounds(&viewport).unwrap().y());
                assert!(viewport.vadjustment().unwrap().value() > 0.0);
                assert!(
                    (0.0..viewport.height() as f64).contains(&top),
                    "sharing at {top}"
                );
                println!(
                    "Native UI smoke passed: sidebar alignment, bilingual settings search, validation, dictionary resize and draft retention, delete cancel/confirm, multiline snippet creation/editing, alias conflicts, search and original text, discarded entries, Devices, Back, deep links, separate model/cleanup settings, cleanup persistence, prompt draft cancel/close, explicit save, summary refresh, default restoration, model add/edit/remove, priority and selection across pages, bulk history clear, theme persistence, language rebuild."
                );
                app.quit();
                return gtk4::glib::ControlFlow::Break;
            }
            _ => unreachable!(),
        }
        step += 1;
        gtk4::glib::ControlFlow::Continue
    });
}
