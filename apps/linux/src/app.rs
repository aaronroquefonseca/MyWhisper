//! Desktop navigation, theme, and shared GTK layout helpers.
//!
//! Pages share navigation, appearance, feedback, and confirmation helpers.
//! Controls persist to the store; the background service observes changes.

use crate::i18n::tr;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, Button, Label, Orientation, Stack};
use std::rc::Rc;
use std::sync::Once;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::settings::{AppSettings, HistoryEntry, Theme, UsageStats};

pub struct AppState {
    /// Interior mutability: pages render from here, and the (few)
    /// already-wired controls write back here.
    pub settings: std::cell::RefCell<AppSettings>,
    pub(crate) reset_busy: std::cell::Cell<bool>,
    pub history: Vec<HistoryEntry>,
    pub stats: UsageStats,
    pub store: Rc<crate::store::Store>,
    pub node_id: String,
    pub db_path: std::path::PathBuf,
    pub creds: crate::device::SyncCreds,
    /// Actually-bound sync port (0 = listener off). Set by main after bind.
    pub sync_port: std::cell::Cell<u16>,
    /// True when the background service holds the engine lock. The
    /// GUI is always frontend-only; this only drives status display.
    pub service_alive: std::cell::Cell<bool>,
    /// mDNS-discovered LAN peers, refreshed by the browser thread.
    pub discovered:
        std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, crate::net::Discovered>>>,
}

impl AppState {
    pub fn fresh() -> Rc<Self> {
        Rc::new(Self {
            settings: std::cell::RefCell::new(AppSettings::default()),
            reset_busy: std::cell::Cell::new(false),
            history: Vec::new(),
            stats: UsageStats::default(),
            store: Rc::new(crate::store::Store::open_memory().expect("in-memory store")),
            node_id: "local".to_string(),
            db_path: std::path::PathBuf::from(":memory:"),
            creds: crate::device::DeviceIdentity::ephemeral().creds(),
            sync_port: std::cell::Cell::new(0),
            service_alive: std::cell::Cell::new(false),
            discovered: Default::default(),
        })
    }

    /// Load persisted state; falls back to defaults table-by-table so
    /// a fresh or partial database still boots. Stats derive from the
    /// history table.
    pub fn load(
        store: &Rc<crate::store::Store>,
        node_id: &str,
        db_path: &std::path::Path,
        creds: crate::device::SyncCreds,
        discovered: std::sync::Arc<
            std::sync::Mutex<std::collections::HashMap<String, crate::net::Discovered>>,
        >,
    ) -> Rc<Self> {
        let mut settings = store.load_settings();
        // One-time hotkey migration (legacy single -> list); persist
        // so the old value can never resurface.
        if settings.hotkeys.migrate_legacy() {
            let _ = store.save_settings(&settings);
        }
        let history = store.load_history(200, false).unwrap_or_default();
        let mut stats = store.usage_stats().unwrap_or_default();
        stats.streak_days = streak(&store.active_days().unwrap_or_default());
        Rc::new(Self {
            settings: std::cell::RefCell::new(settings),
            reset_busy: std::cell::Cell::new(false),
            history,
            stats,
            store: store.clone(),
            node_id: node_id.to_string(),
            db_path: db_path.to_path_buf(),
            creds,
            sync_port: std::cell::Cell::new(0),
            service_alive: std::cell::Cell::new(false),
            discovered,
        })
    }
}

/// Epoch-day index for a local calendar date, including the offset at that date.
pub fn local_day(epoch_secs: i64) -> i64 {
    let offset = gtk4::glib::DateTime::from_unix_utc(epoch_secs)
        .ok()
        .and_then(|date| date.to_local().ok())
        .map(|date| date.utc_offset().as_seconds())
        .unwrap_or(0);
    (epoch_secs + offset).div_euclid(86_400)
}

/// Consecutive active days ending today (or yesterday when today is
/// still quiet), from descending epoch-day numbers.
fn streak(days_desc: &[i64]) -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let today = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| local_day(d.as_secs() as i64))
        .unwrap_or(0);
    let mut expected = today;
    if !days_desc.contains(&today) {
        expected = today - 1;
    }
    let mut run = 0u32;
    for d in days_desc {
        if *d == expected {
            run += 1;
            expected -= 1;
        } else if *d < expected {
            break;
        }
    }
    run
}

/// Streak straight from the store (for live insights refreshes).
pub fn streak_days(store: &crate::store::Store) -> u32 {
    streak(&store.active_days().unwrap_or_default())
}

/// Self-owned palette. The app renders identically on every
/// desktop: light values live here, dark values in DARK_CSS. The
/// system is only ever read as a dark/light signal, never as styling.
const CSS: &str = include_str!("app.css");

/// Dark palette override. Loaded as a separate provider above the
/// base one when dark mode is active; only redefines colors.
const DARK_CSS: &str = r#"
@define-color app_bg #121416;
@define-color app_fg #e7e9ec;
@define-color app_muted #bac1c8;
@define-color app_card #1b1e21;
@define-color app_borders #343b42;
@define-color app_sidebar #1b1e21;
@define-color app_accent #afc5ff;
@define-color app_accent_fg #14274e;
@define-color app_selection #293853;
@define-color app_entry_bg #171a1d;
@define-color app_switch_off #7b858f;
@define-color app_entry_border #424b53;
@define-color app_success #83d6a0;
@define-color app_danger #ffa1aa;
"#;

/// Above USER priority on purpose: desktops like Noctalia inject
/// their own palette through the user stylesheet, and this app owns
/// its theme by design (works the same everywhere).
const PALETTE_PRIORITY: u32 = 900;

/// Apply the appearance preference through libadwaita's style
/// manager -- the supported mechanism on GTK 4.20+ (the classic
/// `prefer-dark` Settings property is deprecated and ignored under
/// some desktop theme configurations).
///
/// `System` follows the desktop color-scheme portal; Light and Dark
/// force the variant. Call after the display is open (e.g. in
/// `activate`); re-call when the preference changes.
/// 0 = follow system, 1 = light, 2 = dark.
static THEME_MODE: AtomicU8 = AtomicU8::new(0);
static WATCH_ONCE: Once = Once::new();

std::thread_local! {
    /// Dark palette provider. Thread-local because `CssProvider` is
    /// neither `Send` nor `Sync`; every theme call runs on the GTK
    /// main thread anyway.
    static DARK_PROVIDER: std::cell::RefCell<Option<gtk4::CssProvider>> =
        const { std::cell::RefCell::new(None) };
}

fn with_dark_provider(f: impl FnOnce(&gtk4::CssProvider)) {
    DARK_PROVIDER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let provider = gtk4::CssProvider::new();
            provider.load_from_string(DARK_CSS);
            *slot = Some(provider);
        }
        f(slot.as_ref().expect("just initialized"));
    });
}

/// (Re)apply the dark palette overlay according to the current mode.
/// Called on every theme change and whenever the system sensor flips
/// while in System mode.
fn refresh_palette() {
    let mode = THEME_MODE.load(Ordering::SeqCst);
    let dark = match mode {
        1 => false,
        2 => true,
        _ => libadwaita::StyleManager::default().is_dark(),
    };
    if let Some(display) = gtk4::gdk::Display::default() {
        with_dark_provider(|provider| {
            gtk4::style_context_remove_provider_for_display(&display, provider);
            if dark {
                gtk4::style_context_add_provider_for_display(
                    &display,
                    provider,
                    PALETTE_PRIORITY + 10,
                );
            }
        });
    }
    eprintln!("[app] palette -> {}", if dark { "dark" } else { "light" });
}

fn ensure_dark_watcher() {
    WATCH_ONCE.call_once(|| {
        libadwaita::StyleManager::default().connect_dark_notify(|_| {
            if THEME_MODE.load(Ordering::SeqCst) == 0 {
                refresh_palette();
            }
        });
    });
}

pub fn apply_theme(theme: Theme) {
    THEME_MODE.store(
        match theme {
            Theme::System => 0,
            Theme::Light => 1,
            Theme::Dark => 2,
        },
        Ordering::SeqCst,
    );
    ensure_dark_watcher();
    refresh_palette();
    // Keep native widget details in sync; our own palette carries
    // every surface we draw.
    libadwaita::StyleManager::default().set_color_scheme(match theme {
        Theme::System => libadwaita::ColorScheme::Default,
        Theme::Light => libadwaita::ColorScheme::ForceLight,
        Theme::Dark => libadwaita::ColorScheme::ForceDark,
    });
}

/// One-line theme diagnostics for the log: effective dark state,
/// system support flag, requested scheme, and resolved theme name.
#[allow(deprecated)]
pub fn log_theme_state() {
    let sm = libadwaita::StyleManager::default();
    let theme_name = gtk4::Settings::default()
        .and_then(|s| s.gtk_theme_name())
        .unwrap_or_default();
    eprintln!(
        "[app] theme state: dark={} system-supports-color-schemes={} scheme={:?} theme-name={}",
        sm.is_dark(),
        sm.system_supports_color_schemes(),
        sm.color_scheme(),
        theme_name,
    );
}

pub fn load_app_css() {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(&display, &provider, PALETTE_PRIORITY);
    }
}

fn nav_button(label: &str, icon: &str) -> Button {
    let b = Button::new();
    let content = GtkBox::new(Orientation::Vertical, 3);
    let image = gtk4::Image::from_icon_name(icon);
    image.set_halign(gtk4::Align::Center);
    content.append(&image);
    let text = Label::new(Some(label));
    text.set_wrap(true);
    text.set_justify(gtk4::Justification::Center);
    content.append(&text);
    b.set_child(Some(&content));
    b.set_halign(gtk4::Align::Fill);
    b
}

/// Consistent left-aligned page heading and supporting copy.
pub fn page_heading(parent: &GtkBox, title: &str, subtitle: &str) {
    let header = GtkBox::new(Orientation::Vertical, 6);
    let title = Label::new(Some(title));
    title.add_css_class("page-title");
    title.set_xalign(0.0);
    title.set_wrap(true);
    let subtitle = Label::new(Some(subtitle));
    subtitle.add_css_class("page-subtitle");
    subtitle.set_xalign(0.0);
    subtitle.set_wrap(true);
    header.append(&title);
    if !subtitle.text().is_empty() {
        header.append(&subtitle);
    }
    parent.append(&header);
}

pub(crate) fn find_named(widget: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    if widget.widget_name() == name {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_named(&current, name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn subpages(main: &Stack, page: &str) -> Option<Stack> {
    find_named(&main.child_by_name(page)?, &format!("{page}-pages"))?
        .downcast()
        .ok()
}

fn provider_section(section: &str) -> bool {
    matches!(
        section,
        "Speech to Text" | "Text Cleanup" | "Language Models"
    )
}

/// Route current destinations and the original launch flags to the same widgets.
/// An empty section keeps the current inner tab when returning to Providers.
pub fn navigate(from: &impl IsA<gtk4::Widget>, page: &str, section: &str) {
    let Some(root) = from.root().map(|root| root.upcast::<gtk4::Widget>()) else {
        return;
    };
    let Some(main) = find_named(&root, "main-pages").and_downcast::<Stack>() else {
        return;
    };
    let page = match page {
        "settings" if provider_section(section) => "providers",
        "settings" if section == "Devices" => "sync",
        "providers" | "settings" | "dictionary" | "sync" => page,
        "devices" => "sync",
        _ => "home",
    };
    if let Some(stack) = subpages(&main, page) {
        if stack.child_by_name(section).is_some() {
            stack.set_visible_child_name(section);
        } else if page == "settings" {
            stack.set_visible_child_name("overview");
        }
    }
    main.set_visible_child_name(page);
}

/// A labeled destination inside a settings or data group.
pub fn destination(
    title: &str,
    summary: &str,
    page: &'static str,
    section: &'static str,
) -> libadwaita::ActionRow {
    use libadwaita::prelude::*;
    let row = libadwaita::ActionRow::builder()
        .title(title)
        .subtitle(summary)
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_suffix(&gtk4::Image::from_icon_name("go-next-symbolic"));
    row.connect_activated(move |row| navigate(row, page, section));
    row
}

pub fn destination_list() -> gtk4::ListBox {
    let list = gtk4::ListBox::new();
    list.add_css_class("boxed-list");
    list.add_css_class("destinations");
    list.set_selection_mode(gtk4::SelectionMode::None);
    list
}

pub fn devices_destination() -> libadwaita::ActionRow {
    destination(tr("nav.devices"), tr("devices.subtitle"), "sync", "")
}

/// Brief feedback stays attached to the window where the action occurred.
pub fn toast(from: &impl IsA<gtk4::Widget>, message: &str) {
    show_toast(from, libadwaita::Toast::new(message));
}

/// Says what was deleted and offers it back for a few seconds.
pub fn undo_toast(
    from: &impl IsA<gtk4::Widget>,
    message: &str,
    undo: impl Fn() + 'static,
) -> libadwaita::Toast {
    let toast = libadwaita::Toast::new(message);
    toast.set_use_markup(false);
    toast.set_button_label(Some(tr("action.undo")));
    // Not behind older messages: it has to be there right after deleting.
    toast.set_priority(libadwaita::ToastPriority::High);
    toast.connect_button_clicked(move |_| undo());
    show_toast(from, toast.clone());
    toast
}

fn show_toast(from: &impl IsA<gtk4::Widget>, toast: libadwaita::Toast) {
    use libadwaita::prelude::*;
    if let Some(overlay) = from
        .as_ref()
        .ancestor(libadwaita::ToastOverlay::static_type())
        .and_downcast::<libadwaita::ToastOverlay>()
    {
        overlay.add_toast(toast);
    }
}

/// Native modal confirmation: Escape and the default response cancel.
/// A callback runs only for an explicit destructive response.
pub fn confirm(
    from: &impl IsA<gtk4::Widget>,
    title: &str,
    body: &str,
    action: &str,
    on_confirm: impl Fn() + 'static,
) {
    use libadwaita::prelude::*;
    let dialog = libadwaita::AlertDialog::builder()
        .heading(title)
        .body(body)
        .build();
    dialog.add_responses(&[("cancel", tr("action.cancel")), ("confirm", action)]);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("cancel"));
    dialog.set_response_appearance("confirm", libadwaita::ResponseAppearance::Destructive);
    dialog.connect_response(Some("confirm"), move |_, _| on_confirm());
    dialog.present(Some(from));
}

pub fn connect_confirmed(
    button: &Button,
    title: &'static str,
    body: &'static str,
    action: &'static str,
    callback: impl Fn(&Button) + 'static,
) {
    button.add_css_class("destructive-action");
    let callback = Rc::new(callback);
    button.connect_clicked(move |button| {
        let callback = callback.clone();
        let target = button.clone();
        confirm(button, title, body, action, move || callback(&target));
    });
}

std::thread_local! {
    static FEEDBACK: std::cell::RefCell<gtk4::glib::WeakRef<libadwaita::ToastOverlay>> = Default::default();
}

pub fn notify(message: &str) {
    FEEDBACK.with(|slot| {
        if let Some(overlay) = slot.borrow().upgrade() {
            overlay.add_toast(libadwaita::Toast::new(message));
        }
    });
}

/// Opens the page of the newest release.
pub fn update_button() -> Button {
    let button = Button::with_label(tr("home.update.open"));
    button.set_valign(gtk4::Align::Center);
    button.connect_clicked(|button| {
        let window = button.root().and_downcast::<gtk4::Window>();
        gtk4::UriLauncher::new(crate::update::DOWNLOAD_URL).launch(
            window.as_ref(),
            gtk4::gio::Cancellable::NONE,
            |result| {
                if let Err(e) = result {
                    eprintln!("[update] open release page: {e}");
                }
            },
        );
    });
    button
}

/// Every page is this wide at most, page padding included, so nothing
/// moves sideways when you switch pages.
pub const COLUMN_WIDTH: i32 = 760;

/// Centered, width-capped content column: the reference look on wide
/// windows (title included). An `AdwClamp` caps the width but shrinks
/// on narrow windows instead of forcing a phantom horizontal
/// scrollbar. Returns the inner column to fill.
pub fn centered_column(outer: &GtkBox, width: i32) -> GtkBox {
    let clamp = libadwaita::Clamp::new();
    clamp.set_maximum_size(width);
    // Same number: the default eases in, which gives each page its own width.
    clamp.set_tightening_threshold(width);
    clamp.set_hexpand(true);
    outer.append(&clamp);
    let col = GtkBox::new(Orientation::Vertical, 18);
    col.set_vexpand(true);
    col.set_hexpand(true);
    clamp.set_child(Some(&col));
    col
}

/// Retain focus owners through reentrant GTK dispatch and release afterward.
pub fn manage_window_focus(window: &impl IsA<gtk4::Window>) {
    crate::focus::install(window);
}

/// Build the main window. The original `home`, `insights`, and `sync`
/// route names remain accepted by desktop launchers.
pub fn build_app_window(
    app: &Application,
    state: &Rc<AppState>,
    initial_page: &str,
    initial_section: &str,
) -> ApplicationWindow {
    build_window(
        app,
        state,
        initial_page,
        initial_section,
        Default::default(),
    )
}

fn build_window(
    app: &Application,
    state: &Rc<AppState>,
    initial_page: &str,
    initial_section: &str,
    activity: crate::app_home::HistoryViewState,
) -> ApplicationWindow {
    use libadwaita::prelude::*;

    load_app_css();
    let window = libadwaita::ApplicationWindow::new(app);
    manage_window_focus(&window);
    window.add_css_class("mywhisper-app");
    window.set_title(Some(tr("app.name")));
    window.set_default_size(1120, 760);
    window.set_size_request(396, 440);

    let root = GtkBox::new(Orientation::Horizontal, 0);
    root.set_vexpand(true);
    let sidebar = GtkBox::new(Orientation::Vertical, 6);
    sidebar.add_css_class("sidebar");
    sidebar.set_size_request(112, -1);
    root.append(&sidebar);

    // Embed the installed app mark so source builds show it too.
    let bytes =
        gtk4::glib::Bytes::from_static(include_bytes!("../../../assets/icons/symbolic.svg"));
    let mark = gtk4::Svg::new();
    mark.set_features(mark.features() | gtk4::SvgFeatures::TRADITIONAL_SYMBOLIC);
    mark.load_from_bytes(&bytes);
    let logo = gtk4::Image::from_paintable(Some(&mark));
    logo.set_pixel_size(30);
    logo.add_css_class("sidebar-brand");
    sidebar.append(&logo);

    let stack = Stack::new();
    stack.set_widget_name("main-pages");
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.add_named(&crate::app_home::page(state, &activity), Some("home"));
    stack.add_named(
        &crate::app_settings::providers_page(state),
        Some("providers"),
    );
    stack.add_named(&crate::app_dictionary::page(state), Some("dictionary"));
    stack.add_named(&crate::app_sync::page(state), Some("sync"));
    stack.add_named(&crate::app_settings::page(state), Some("settings"));
    root.append(&stack);

    let nav = GtkBox::new(Orientation::Vertical, 6);
    let mut buttons = Vec::new();
    for (id, label, icon) in [
        ("home", tr("nav.insights"), "view-list-symbolic"),
        (
            "providers",
            tr("nav.providers"),
            "audio-input-microphone-symbolic",
        ),
        (
            "dictionary",
            tr("nav.dictionary"),
            "accessories-dictionary-symbolic",
        ),
        (
            "settings",
            tr("nav.settings"),
            "preferences-system-symbolic",
        ),
    ] {
        let button = nav_button(label, icon);
        button.set_widget_name(&format!("nav-{id}"));
        let pages = stack.downgrade();
        button.connect_clicked(move |button| {
            if id == "home"
                && let Some(pages) = pages.upgrade()
                && pages.visible_child_name().as_deref() == Some("home")
                && let Some(scroll) = find_named(pages.upcast_ref(), "activity-scroll")
                    .and_downcast::<gtk4::ScrolledWindow>()
            {
                scroll.vadjustment().set_value(0.0);
            }
            navigate(button, id, "");
        });
        nav.append(&button);
        buttons.push((button, id));
    }
    sidebar.append(&nav);

    let compact = libadwaita::Breakpoint::new(
        libadwaita::BreakpointCondition::parse("max-width: 660sp").unwrap(),
    );
    compact.add_setter(
        &nav,
        "orientation",
        Some(&Orientation::Horizontal.to_value()),
    );
    compact.add_setter(
        &root,
        "orientation",
        Some(&Orientation::Vertical.to_value()),
    );
    compact.add_setter(
        &sidebar,
        "orientation",
        Some(&Orientation::Horizontal.to_value()),
    );
    compact.add_setter(&sidebar, "width-request", Some(&(-1i32).to_value()));
    compact.add_setter(&logo, "visible", Some(&false.to_value()));
    compact.add_setter(&nav, "hexpand", Some(&true.to_value()));
    compact.add_setter(&nav, "homogeneous", Some(&true.to_value()));
    compact.connect_apply(gtk4::glib::clone!(
        #[weak]
        root,
        #[weak]
        sidebar,
        #[weak]
        stack,
        move |_| root.reorder_child_after(&sidebar, Some(&stack))
    ));
    compact.connect_unapply(gtk4::glib::clone!(
        #[weak]
        root,
        #[weak]
        sidebar,
        move |_| root.reorder_child_after(&sidebar, gtk4::Widget::NONE)
    ));
    window.add_breakpoint(compact);

    let feedback = libadwaita::ToastOverlay::new();
    FEEDBACK.with(|slot| *slot.borrow_mut() = feedback.downgrade());
    let layout = GtkBox::new(Orientation::Vertical, 0);
    let header = libadwaita::HeaderBar::new();
    header.set_title_widget(Some(&Label::new(Some(tr("app.name")))));
    let back = Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("flat");
    back.set_widget_name("nav-back");
    back.set_tooltip_text(Some(tr("nav.back")));
    back.update_property(&[gtk4::accessible::Property::Label(tr("nav.back"))]);
    header.pack_start(&back);
    layout.append(&header);
    layout.append(&root);
    feedback.set_child(Some(&layout));
    window.set_content(Some(&feedback));

    // Devices is shared by Dictionary and Settings, so Back returns to
    // the originating root without recreating its controls.
    let last_root = Rc::new(std::cell::Cell::new(if initial_page == "dictionary" {
        "dictionary"
    } else {
        "settings"
    }));
    let settings = subpages(&stack, "settings").expect("settings stack");
    let providers = subpages(&stack, "providers").expect("providers stack");
    let update_navigation = Rc::new({
        let back = back.downgrade();
        let stack = stack.downgrade();
        let settings = settings.downgrade();
        let providers = providers.downgrade();
        let last_root = last_root.clone();
        let buttons: Vec<_> = buttons
            .into_iter()
            .map(|(button, id)| (button.downgrade(), id))
            .collect();
        move || {
            let (Some(back), Some(stack), Some(settings), Some(providers)) = (
                back.upgrade(),
                stack.upgrade(),
                settings.upgrade(),
                providers.upgrade(),
            ) else {
                return;
            };
            let page = stack.visible_child_name();
            let selected = if page.as_deref() == Some("sync") {
                last_root.get()
            } else {
                buttons
                    .iter()
                    .find(|(_, id)| Some(*id) == page.as_deref())
                    .map_or("home", |(_, id)| *id)
            };
            last_root.set(selected);
            back.set_visible(match page.as_deref() {
                Some("sync") => true,
                Some("settings") => settings.visible_child_name().as_deref() != Some("overview"),
                Some("providers") => {
                    providers.visible_child_name().as_deref() == Some("Language Models")
                }
                _ => false,
            });
            for (button, id) in &buttons {
                if let Some(button) = button.upgrade() {
                    if *id == selected {
                        button.add_css_class("active");
                    } else {
                        button.remove_css_class("active");
                    }
                }
            }
        }
    });
    for pages in [&stack, &settings, &providers] {
        let update = update_navigation.clone();
        pages.connect_visible_child_name_notify(move |_| update());
    }
    {
        let stack = stack.downgrade();
        back.connect_clicked(move |button| {
            let Some(stack) = stack.upgrade() else { return };
            match stack.visible_child_name().as_deref() {
                Some("sync") => stack.set_visible_child_name(last_root.get()),
                Some("settings") => navigate(button, "settings", ""),
                Some("providers") => navigate(button, "providers", "Text Cleanup"),
                _ => {}
            }
        });
    }
    navigate(&window, initial_page, initial_section);
    update_navigation();

    {
        let app = app.clone();
        let window = window.downgrade();
        let state = state.clone();
        let stack = stack.downgrade();
        crate::i18n::set_rebuild_hook(Rc::new(move || {
            let (Some(window), Some(stack)) = (window.upgrade(), stack.upgrade()) else {
                return;
            };
            let page = stack.visible_child_name().unwrap_or_else(|| "home".into());
            let setting = subpages(&stack, "settings").and_then(|pages| pages.visible_child_name());
            let provider =
                subpages(&stack, "providers").and_then(|pages| pages.visible_child_name());
            let section = match page.as_str() {
                "settings" => setting.as_deref(),
                "providers" => provider.as_deref(),
                _ => None,
            };
            let fresh = build_window(&app, &state, &page, section.unwrap_or(""), activity.clone());
            if let Some(main) = find_named(fresh.upcast_ref(), "main-pages").and_downcast::<Stack>()
            {
                for (page, selection) in [("settings", setting), ("providers", provider)] {
                    if let Some(section) = selection
                        && let Some(pages) = subpages(&main, page)
                    {
                        pages.set_visible_child_name(&section);
                    }
                }
            }
            let dictionary_tab = |window: &gtk4::Widget| {
                find_named(window, "dictionary-tabs").and_downcast::<gtk4::Notebook>()
            };
            if let (Some(old), Some(new)) = (
                dictionary_tab(window.upcast_ref()),
                dictionary_tab(fresh.upcast_ref()),
            ) {
                new.set_current_page(old.current_page());
            }
            fresh.set_default_size(window.width(), window.height());
            fresh.present();
            window.close();
        }));
    }
    window.upcast()
}
