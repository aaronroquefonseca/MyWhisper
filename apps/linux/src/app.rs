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
@define-color app_bg #0d141b;
@define-color app_fg #eaf1f6;
@define-color app_muted #9aabb8;
@define-color app_card #17222c;
@define-color app_borders #22303c;
@define-color app_button #1b2833;
@define-color app_key #233340;
@define-color app_accent #5cd9ec;
@define-color app_accent_fg #07202a;
@define-color app_selection #1d3540;
@define-color app_entry_bg #17222c;
@define-color app_entry_border #2c3c49;
@define-color app_switch_off #61747f;
@define-color app_success #6fdc9a;
@define-color app_danger #ffa1aa;
@define-color app_heat #192530;
@define-color app_heat_1 #1f4450;
@define-color app_heat_2 #34889a;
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
    content.set_valign(gtk4::Align::Center);
    let image = gtk4::Image::from_icon_name(icon);
    image.set_halign(gtk4::Align::Center);
    content.append(&image);
    // Shown beside the icon on wide windows and below it in the bottom bar.
    let text = Label::new(Some(label));
    text.set_wrap(true);
    text.set_justify(gtk4::Justification::Center);
    text.set_visible(false);
    content.append(&text);
    b.set_child(Some(&content));
    b.set_tooltip_text(Some(label));
    b.update_property(&[gtk4::accessible::Property::Label(label)]);
    b.set_halign(gtk4::Align::Fill);
    b
}

/// Return the supporting copy so a page can hide it at smaller sizes.
pub fn page_heading(parent: &GtkBox, title: &str, subtitle: &str) -> Label {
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
    subtitle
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
    icon: &str,
    page: &'static str,
    section: &'static str,
) -> libadwaita::ActionRow {
    use libadwaita::prelude::*;
    let row = libadwaita::ActionRow::new();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(summary);
    row.set_activatable(true);
    let prefix = gtk4::Image::from_icon_name(icon);
    prefix.add_css_class("destination-icon");
    row.add_prefix(&prefix);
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
    destination(
        tr("nav.devices"),
        tr("devices.subtitle"),
        "preferences-system-devices-symbolic",
        "sync",
        "",
    )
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

/// Limit line length in standalone forms and history entries.
pub const COLUMN_WIDTH: i32 = 1000;

/// Width-capped content column at the start of the page. Returns the inner
/// column to fill.
pub fn page_column(outer: &GtkBox) -> GtkBox {
    let col = GtkBox::new(Orientation::Vertical, 18);
    col.set_vexpand(true);
    col.set_hexpand(true);
    outer.append(&start_clamp(&col));
    col
}

/// Like `AdwClamp`, but what is left over goes after the child instead of
/// on both sides.
pub fn start_clamp(child: &impl IsA<gtk4::Widget>) -> GtkBox {
    let clamp = GtkBox::new(Orientation::Vertical, 0);
    clamp.set_layout_manager(Some(gtk4::glib::Object::new::<StartClamp>()));
    clamp.set_hexpand(true);
    clamp.append(child);
    clamp
}

glib::wrapper! {
    pub struct StartClamp(ObjectSubclass<start_clamp::StartClamp>)
        @extends gtk4::LayoutManager;
}

mod start_clamp {
    use super::COLUMN_WIDTH;
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct StartClamp;

    #[glib::object_subclass]
    impl ObjectSubclass for StartClamp {
        const NAME: &'static str = "MyWhisperStartClamp";
        type Type = super::StartClamp;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for StartClamp {}

    impl LayoutManagerImpl for StartClamp {
        fn request_mode(&self, _: &gtk4::Widget) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            widget: &gtk4::Widget,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = widget.first_child() else {
                return (0, 0, -1, -1);
            };
            let (min, natural) = if orientation == gtk4::Orientation::Vertical {
                let (min, natural, ..) = child.measure(orientation, for_size.min(COLUMN_WIDTH));
                (min, natural)
            } else {
                let (min, natural, ..) = child.measure(orientation, -1);
                (min, natural.min(COLUMN_WIDTH).max(min))
            };
            (min, natural, -1, -1)
        }

        fn allocate(&self, widget: &gtk4::Widget, width: i32, height: i32, baseline: i32) {
            if let Some(child) = widget.first_child() {
                child.allocate(width.min(COLUMN_WIDTH), height, baseline, None);
            }
        }
    }
}

/// The column on the right of Activity and Providers.
pub fn rail() -> gtk4::ScrolledWindow {
    let rail = gtk4::ScrolledWindow::new();
    rail.add_css_class("rail");
    rail.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    rail.set_size_request(RAIL_WIDTH, -1);
    rail.set_hexpand(false);
    rail
}

const RAIL_WIDTH: i32 = 354;

/// How much fits beside the content of a page.
#[derive(Clone, Copy, PartialEq)]
pub enum Room {
    /// The column on the right.
    Wide,
    /// That column goes in the page.
    Folded,
    /// Rows stack too.
    Compact,
}

/// A pair of independently usable columns in Dictionary and Settings.
/// Measure the page itself, since navigation takes a different share at each size.
pub(crate) fn paired_page(
    content: &impl IsA<gtk4::Widget>,
) -> (libadwaita::BreakpointBin, libadwaita::Breakpoint) {
    use libadwaita::prelude::BreakpointBinExt;
    let page = libadwaita::BreakpointBin::new();
    page.set_size_request(340, 160);
    page.set_child(Some(content));
    let split = libadwaita::Breakpoint::new(
        libadwaita::BreakpointCondition::parse("min-width: 1000sp").unwrap(),
    );
    page.add_breakpoint(split.clone());
    (page, split)
}

pub(crate) fn stack_or_pair(split: &libadwaita::Breakpoint, spacing: i32) -> GtkBox {
    let pair = GtkBox::new(Orientation::Vertical, spacing);
    split.add_setter(
        &pair,
        "orientation",
        Some(&Orientation::Horizontal.to_value()),
    );
    split.add_setter(&pair, "homogeneous", Some(&true.to_value()));
    split.add_setter(&pair, "spacing", Some(&32i32.to_value()));
    pair
}

/// Run `arrange` now and whenever the room of a page changes.
pub fn connect_room(root: &libadwaita::BreakpointBin, arrange: Rc<dyn Fn(Room)>) {
    use libadwaita::prelude::BreakpointBinExt;
    root.set_size_request(340, 160);
    arrange(Room::Wide);
    for (width, room) in [(1060, Room::Folded), (700, Room::Compact)] {
        let narrow = libadwaita::Breakpoint::new(
            libadwaita::BreakpointCondition::parse(&format!("max-width: {width}sp")).unwrap(),
        );
        let apply = arrange.clone();
        narrow.connect_apply(move |_| apply(room));
        let unapply = arrange.clone();
        narrow.connect_unapply(move |_| unapply(Room::Wide));
        root.add_breakpoint(narrow);
    }
}

/// An item of a ⋮ menu. It closes the menu and runs `action`.
pub fn menu_item(
    popover: &gtk4::Popover,
    items: &GtkBox,
    label: &str,
    action: impl Fn() + 'static,
) -> Button {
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
}

/// Pango markup for a text where `**` surrounds what is bold.
pub fn bold_markup(text: &str) -> String {
    let mut markup = String::new();
    for (n, part) in text.split("**").enumerate() {
        let part = glib::markup_escape_text(part);
        if n % 2 == 1 {
            markup.push_str(&format!("<b>{part}</b>"));
        } else {
            markup.push_str(&format!("<span alpha=\"72%\">{part}</span>"));
        }
    }
    markup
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
    activity: crate::app_history::HistoryViewState,
) -> ApplicationWindow {
    use libadwaita::prelude::*;

    load_app_css();
    let window = libadwaita::ApplicationWindow::new(app);
    manage_window_focus(&window);
    window.add_css_class("mywhisper-app");
    window.set_title(Some(tr("app.name")));
    window.set_default_size(1280, 800);
    window.set_size_request(396, 440);

    let root = GtkBox::new(Orientation::Horizontal, 0);
    root.set_vexpand(true);
    let sidebar = GtkBox::new(Orientation::Vertical, 6);
    sidebar.add_css_class("sidebar");
    sidebar.set_size_request(84, -1);
    root.append(&sidebar);

    // Embed the installed app mark so source builds show it too.
    let bytes =
        gtk4::glib::Bytes::from_static(include_bytes!("../../../assets/icons/symbolic.svg"));
    let mark = gtk4::Svg::new();
    mark.set_features(mark.features() | gtk4::SvgFeatures::TRADITIONAL_SYMBOLIC);
    mark.load_from_bytes(&bytes);
    let logo = gtk4::Image::from_paintable(Some(&mark));
    logo.set_pixel_size(44);
    logo.add_css_class("sidebar-brand");
    // Nav icons start after a 1px border and 18px padding. The 44px
    // waveform extends 11px past the 22px icons on each side.
    let brand = GtkBox::new(Orientation::Horizontal, 3);
    brand.set_halign(gtk4::Align::Center);
    brand.append(&logo);
    let name = Label::new(Some(tr("app.name")));
    name.add_css_class("wordmark");
    name.set_visible(false);
    brand.append(&name);
    sidebar.append(&brand);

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

    let nav = GtkBox::new(Orientation::Vertical, 8);
    nav.set_halign(gtk4::Align::Center);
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

    // Keep room for the journal and calendar before expanding the navigation.
    let wide = libadwaita::Breakpoint::new(
        libadwaita::BreakpointCondition::parse("min-width: 1400sp").unwrap(),
    );
    wide.add_setter(&sidebar, "width-request", Some(&236i32.to_value()));
    wide.add_setter(&brand, "halign", Some(&gtk4::Align::Start.to_value()));
    wide.add_setter(&brand, "margin-start", Some(&8i32.to_value()));
    wide.add_setter(&name, "visible", Some(&true.to_value()));
    wide.add_setter(&nav, "halign", Some(&gtk4::Align::Fill.to_value()));
    wide.connect_apply(glib::clone!(
        #[weak]
        root,
        move |_| root.add_css_class("wide")
    ));
    wide.connect_unapply(glib::clone!(
        #[weak]
        root,
        move |_| root.remove_css_class("wide")
    ));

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
    compact.add_setter(&brand, "visible", Some(&false.to_value()));
    compact.add_setter(&nav, "hexpand", Some(&true.to_value()));
    compact.add_setter(&nav, "homogeneous", Some(&true.to_value()));
    compact.add_setter(&nav, "halign", Some(&gtk4::Align::Fill.to_value()));
    for (button, _) in &buttons {
        let content = button.child().unwrap();
        let label = content.last_child().unwrap();
        wide.add_setter(
            &content,
            "orientation",
            Some(&Orientation::Horizontal.to_value()),
        );
        wide.add_setter(&content, "spacing", Some(&14i32.to_value()));
        wide.add_setter(&label, "visible", Some(&true.to_value()));
        compact.add_setter(&label, "visible", Some(&true.to_value()));
    }
    compact.connect_apply(gtk4::glib::clone!(
        #[weak]
        root,
        #[weak]
        sidebar,
        #[weak]
        stack,
        move |_| {
            root.add_css_class("compact");
            root.reorder_child_after(&sidebar, Some(&stack));
        }
    ));
    compact.connect_unapply(gtk4::glib::clone!(
        #[weak]
        root,
        #[weak]
        sidebar,
        move |_| {
            root.remove_css_class("compact");
            root.reorder_child_after(&sidebar, gtk4::Widget::NONE);
        }
    ));
    window.add_breakpoint(wide);
    window.add_breakpoint(compact);

    let feedback = libadwaita::ToastOverlay::new();
    FEEDBACK.with(|slot| *slot.borrow_mut() = feedback.downgrade());
    let layout = GtkBox::new(Orientation::Vertical, 0);
    let header = libadwaita::HeaderBar::new();
    // Every page starts with its own title.
    header.set_title_widget(Some(&GtkBox::new(Orientation::Horizontal, 0)));
    let back = Button::from_icon_name("go-previous-symbolic");
    back.add_css_class("flat");
    back.set_widget_name("nav-back");
    back.set_tooltip_text(Some(tr("nav.back")));
    back.update_property(&[gtk4::accessible::Property::Label(tr("nav.back"))]);
    header.pack_start(&back);
    layout.append(&header);
    // Bound the entire workspace so the timeline, page controls and side
    // columns stay together even on ultrawide displays.
    let workspace = libadwaita::Clamp::new();
    workspace.set_maximum_size(1680);
    workspace.set_tightening_threshold(1500);
    workspace.set_child(Some(&root));
    layout.append(&workspace);
    feedback.set_child(Some(&layout));
    window.set_content(Some(&feedback));

    // Devices is shared by Dictionary and Settings, so Back returns to
    // the originating root without recreating its controls.
    let last_root = Rc::new(std::cell::Cell::new(match initial_page {
        "dictionary" => "dictionary",
        "sync" | "devices" => "settings",
        _ => "home",
    }));
    // A settings result can open either a provider tab or its nested model
    // manager. Back retraces that path without discarding the search.
    #[derive(Clone, Copy, PartialEq)]
    enum ProviderOrigin {
        Sidebar,
        Settings,
        DirectModelSearch,
    }
    let provider_origin = Rc::new(std::cell::Cell::new(ProviderOrigin::Sidebar));
    let settings = subpages(&stack, "settings").expect("settings stack");
    let providers = subpages(&stack, "providers").expect("providers stack");
    let update_navigation = Rc::new({
        let back = back.downgrade();
        let stack = stack.downgrade();
        let settings = settings.downgrade();
        let providers = providers.downgrade();
        let last_root = last_root.clone();
        let provider_origin = provider_origin.clone();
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
            let previous = last_root.replace(selected);
            let models = providers.visible_child_name().as_deref() == Some("Language Models");
            if selected != "providers" {
                provider_origin.set(ProviderOrigin::Sidebar);
            } else if previous == "settings"
                && settings.visible_child_name().as_deref() == Some("overview")
            {
                provider_origin.set(if models {
                    ProviderOrigin::DirectModelSearch
                } else {
                    ProviderOrigin::Settings
                });
            } else if !models && provider_origin.get() == ProviderOrigin::DirectModelSearch {
                provider_origin.set(ProviderOrigin::Settings);
            }
            back.set_visible(match page.as_deref() {
                Some("sync") => true,
                Some("settings") => settings.visible_child_name().as_deref() != Some("overview"),
                Some("providers") => models || provider_origin.get() != ProviderOrigin::Sidebar,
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
        let providers = providers.downgrade();
        back.connect_clicked(move |button| {
            let Some(stack) = stack.upgrade() else { return };
            match stack.visible_child_name().as_deref() {
                Some("sync") => stack.set_visible_child_name(last_root.get()),
                Some("settings") => navigate(button, "settings", ""),
                Some("providers") => {
                    let models = providers.upgrade().and_then(|p| p.visible_child_name());
                    if models.as_deref() == Some("Language Models")
                        && provider_origin.get() != ProviderOrigin::DirectModelSearch
                    {
                        navigate(button, "providers", "Text Cleanup");
                    } else {
                        navigate(button, "settings", "");
                    }
                }
                _ => {}
            }
        });
    }
    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(|controller, key, _, mods| {
        if key == gtk4::gdk::Key::comma
            && mods & gtk4::accelerator_get_default_mod_mask()
                == gtk4::gdk::ModifierType::CONTROL_MASK
            && let Some(root) = controller.widget()
            && let Some(search) =
                find_named(&root, "settings-search").and_downcast::<gtk4::SearchEntry>()
        {
            navigate(&root, "settings", "");
            search.grab_focus();
            search.select_region(0, -1);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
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
                find_named(window, "snippets-tab").and_downcast::<gtk4::ToggleButton>()
            };
            if let (Some(old), Some(new)) = (
                dictionary_tab(window.upcast_ref()),
                dictionary_tab(fresh.upcast_ref()),
            ) {
                new.set_active(old.is_active());
            }
            fresh.set_default_size(window.width(), window.height());
            fresh.present();
            window.close();
        }));
    }
    window.upcast()
}
