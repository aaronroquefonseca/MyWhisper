//! Settings page: sub-nav + sections.
//!
//! Controls persist immediately; advanced details expand on demand.

use gtk4::prelude::*;
use gtk4::{
    Box as GtkBox, Button, DropDown, Entry, EventControllerKey, Label, Orientation, SpinButton,
    Stack, StringList, Switch, TextView,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::app::{AppState, Room, apply_theme, log_theme_state};
use crate::clipboard::probe;
use crate::i18n::{tr, trf};
use crate::provider_test::valid_server_url;
use crate::settings::{CopyBackend, PasteBackend, PasteCombo, Theme};

// ---------------------------------------------------------------- helpers

fn report_download_delete_error(error: &std::io::Error) {
    eprintln!("[app] delete download: {error}");
    super::app::notify(tr(if error.kind() == std::io::ErrorKind::WouldBlock {
        "feedback.downloadbusy"
    } else {
        "feedback.deletefailed"
    }));
}

fn lock_download_cache(data_dir: &std::path::Path) -> Option<crate::stt::AssetLock> {
    crate::stt::try_lock_download_cache(data_dir)
        .inspect_err(report_download_delete_error)
        .ok()
}

fn connect_download_delete(button: &Button, remove: impl Fn() -> std::io::Result<()> + 'static) {
    super::app::connect_confirmed(
        button,
        tr("confirm.download.title"),
        tr("confirm.download.body"),
        tr("action.delete"),
        move |_| match remove() {
            Ok(()) => super::app::notify(tr("feedback.deleted")),
            Err(error) => report_download_delete_error(&error),
        },
    );
}

fn section_box(title: &str, subtitle: &str) -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 12);
    root.add_css_class("page");
    super::app::page_heading(&root, title, subtitle);
    root
}

/// A heading with a card of rows below it. Rows are separated by lines;
/// anything else in the card (notes, buttons) belongs to the row above.
fn group(title: &str) -> (GtkBox, GtkBox) {
    let card = GtkBox::new(Orientation::Vertical, 8);
    card.add_css_class("settings-group");
    let t = Label::new(Some(title));
    t.add_css_class("section-title");
    t.set_xalign(0.0);
    card.append(&t);
    let rows = GtkBox::new(Orientation::Vertical, 0);
    rows.add_css_class("card");
    rows.add_css_class("settings-rows");
    card.append(&rows);
    (card, rows)
}

/// Open a part of a page and move the focus there, which scrolls to it.
pub(crate) fn open_section(section: &gtk4::Widget) {
    if let Some(expander) = section.downcast_ref::<gtk4::Expander>() {
        expander.set_expanded(true);
        expander.grab_focus();
    } else {
        section.child_focus(gtk4::DirectionType::TabForward);
    }
}

fn append_collapsible(root: &GtkBox, card: &GtkBox, title: &str) -> gtk4::Expander {
    if let Some(heading) = card.first_child() {
        card.remove(&heading);
    }
    card.remove_css_class("settings-group");
    card.add_css_class("expanded-content");
    let expander = gtk4::Expander::new(Some(title));
    expander.add_css_class("settings-expander");
    expander.set_child(Some(card));
    root.append(&expander);
    expander
}

fn row(label: &str) -> (GtkBox, Label) {
    let b = GtkBox::new(Orientation::Horizontal, 12);
    b.add_css_class("setting-row");
    let l = Label::new(Some(label));
    l.set_wrap(true);
    l.set_max_width_chars(28);
    l.add_css_class("row-label");
    l.set_xalign(0.0);
    l.set_hexpand(true);
    b.append(&l);
    let accessible_label = l.clone();
    b.connect_map(move |row| {
        let mut child = row.first_child();
        while let Some(control) = child {
            if control.is::<Entry>()
                || control.is::<DropDown>()
                || control.is::<Switch>()
                || control.is::<SpinButton>()
            {
                control.update_property(&[gtk4::accessible::Property::Label(
                    &accessible_label.text(),
                )]);
                if let Some(entry) = control.downcast_ref::<Entry>() {
                    entry.set_width_chars(6);
                    // A field on its own takes the right half, so fields line up.
                    row.set_homogeneous(
                        row.last_child().as_ref() == Some(&control)
                            && row.first_child() == control.prev_sibling(),
                    );
                }
            }
            child = control.next_sibling();
        }
    });
    (b, l)
}

/// A list inside a card. Its entries are rows of that card, not cards of their own.
fn row_list() -> GtkBox {
    let list = GtkBox::new(Orientation::Vertical, 0);
    list.add_css_class("settings-rows");
    list
}

/// Buttons keep their own height next to a text of several lines.
fn center_controls(row: &GtkBox) {
    let mut control = row.first_child().and_then(|text| text.next_sibling());
    while let Some(widget) = control {
        widget.set_valign(gtk4::Align::Center);
        control = widget.next_sibling();
    }
}

/// Several controls at the end of a row. They stack instead of overflowing when
/// the window is narrow.
fn row_actions(row: &GtkBox, controls: &[&gtk4::Widget]) {
    let actions = gtk4::FlowBox::new();
    actions.add_css_class("row-actions");
    actions.set_selection_mode(gtk4::SelectionMode::None);
    actions.set_max_children_per_line(controls.len() as u32);
    actions.set_halign(gtk4::Align::End);
    actions.set_valign(gtk4::Align::Center);
    actions.set_column_spacing(6);
    actions.set_row_spacing(6);
    for control in controls {
        let slot = gtk4::FlowBoxChild::new();
        if let Some(button) = control.downcast_ref::<Button>()
            && let Some(label) = button.child().and_downcast::<Label>()
        {
            label.set_wrap(true);
            label.set_justify(gtk4::Justification::Center);
        }
        // The control takes the focus, not its slot.
        slot.set_focusable(false);
        slot.set_child(Some(*control));
        actions.append(&slot);
    }
    row.append(&actions);
}

fn spin_row(parent: &GtkBox, label: &str, value: f64, min: f64, max: f64, step: f64) {
    let (b, _) = row(label);
    let s = SpinButton::with_range(min, max, step);
    s.set_value(value);
    s.set_sensitive(false); // Enabled by the section that attaches persistence.
    spin_text_buttons(&s);
    b.append(&s);
    parent.append(&b);
}

/// GtkSpinButton arrows are icon-theme images and can render blank
/// when the active theme lacks them. Replace them with text labels:
/// first button is decrement, second is increment (GTK lays them out
/// − then +). `flat` keeps the native joined spinbutton look.
fn spin_text_buttons(spin: &SpinButton) {
    let mut first = true;
    let mut child = spin.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        if let Ok(btn) = c.downcast::<Button>() {
            // Single child is the icon image; drop it, keep text.
            btn.set_child(None::<&gtk4::Widget>);
            btn.set_label(if first { "−" } else { "+" });
            btn.add_css_class("flat");
            first = false;
        }
    }
}

fn delete_opts() -> [&'static str; 7] {
    [
        tr("opt.never"),
        tr("opt.older1"),
        tr("opt.older7"),
        tr("opt.older14"),
        tr("opt.older30"),
        tr("opt.older60"),
        tr("opt.older90"),
    ]
}

fn same_shortcut(left: &str, right: &str) -> bool {
    crate::hotkey::parse_combo(left)
        .zip(crate::hotkey::parse_combo(right))
        .is_some_and(|(a, b)| {
            (a.ctrl, a.alt, a.shift, a.super_, a.target)
                == (b.ctrl, b.alt, b.shift, b.super_, b.target)
        })
}

// ------------------------------------------------- provider test rows

/// One Test button with its inline result, used by every STT/LLM row
/// and both draft forms. Weak widget refs keep signal closures from
/// owning the row; `generation` discards a probe whose configuration
/// changed (or was reset) while it ran.
#[derive(Clone)]
struct TestRow {
    button: gtk4::glib::WeakRef<Button>,
    status: gtk4::glib::WeakRef<Label>,
    generation: Rc<Cell<u64>>,
}

impl TestRow {
    /// The status takes no space while it has nothing to say.
    fn new(a11y_label: &str) -> (Label, Button, Self) {
        let button = Button::with_label(tr("action.test"));
        button.set_valign(gtk4::Align::Center);
        button.update_property(&[gtk4::accessible::Property::Label(a11y_label)]);
        let status = Label::new(None);
        status.add_css_class("dim");
        status.set_xalign(0.0);
        status.set_wrap(true);
        status.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        status
            .bind_property("label", &status, "visible")
            .transform_to(|_, text: String| Some(!text.is_empty()))
            .sync_create()
            .build();
        let this = Self {
            button: button.downgrade(),
            status: status.downgrade(),
            generation: Rc::default(),
        };
        (status, button, this)
    }

    /// Configuration changed: forget any running or shown result and
    /// show why Test is unavailable, if it is.
    fn reset(&self, blocker: Option<crate::provider_test::Blocker>) {
        self.generation.set(self.generation.get() + 1);
        let (Some(button), Some(status)) = (self.button.upgrade(), self.status.upgrade()) else {
            return;
        };
        let reason = blocker.map(blocker_text);
        button.set_label(tr("action.test"));
        button.set_sensitive(reason.is_none());
        button.set_tooltip_text(reason);
        status.remove_css_class("cap-ok");
        status.remove_css_class("cap-no");
        status.set_text(reason.unwrap_or(""));
    }

    /// Run `probe` off the UI thread; paint its result only if the
    /// configuration is still the one it tested.
    fn start(&self, probe: impl FnOnce() -> crate::provider_test::TestResult + Send + 'static) {
        let (Some(button), Some(status)) = (self.button.upgrade(), self.status.upgrade()) else {
            return;
        };
        let generation = self.generation.get();
        button.set_sensitive(false);
        button.set_label(tr("provider_test.testing"));
        status.remove_css_class("cap-ok");
        status.remove_css_class("cap-no");
        status.set_text(tr("provider_test.testing"));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(probe());
        });
        let row = self.clone();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    return gtk4::glib::ControlFlow::Continue;
                }
                // The probe thread died: report it rather than spin.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    crate::provider_test::TestResult {
                        outcome: crate::provider_test::Outcome::Network,
                        latency_ms: 0,
                        model: String::new(),
                    }
                }
            };
            if row.generation.get() == generation {
                row.show(&result);
            }
            gtk4::glib::ControlFlow::Break
        });
    }

    fn show(&self, r: &crate::provider_test::TestResult) {
        let (Some(button), Some(status)) = (self.button.upgrade(), self.status.upgrade()) else {
            return;
        };
        let passed = r.outcome.passed();
        let ms = r.latency_ms.to_string();
        let detail = outcome_text(r);
        let text = if passed {
            trf("provider_test.pass", &[("ms", &ms), ("detail", &detail)])
        } else {
            trf("provider_test.fail", &[("ms", &ms), ("detail", &detail)])
        };
        button.set_label(tr("action.test"));
        button.set_sensitive(true);
        status.set_text(&text);
        status.add_css_class(if passed { "cap-ok" } else { "cap-no" });
    }
}

fn blocker_text(blocker: crate::provider_test::Blocker) -> &'static str {
    use crate::provider_test::Blocker;
    match blocker {
        Blocker::NeedUrl => tr("provider_test.need_url"),
        Blocker::BadUrl => tr("provider_test.bad_url"),
        Blocker::NeedModel => tr("provider_test.need_model"),
        Blocker::NeedKey => tr("provider_test.need_key"),
        Blocker::NeedsStreaming => tr("provider_test.needs_streaming"),
        Blocker::Unsupported => tr("provider_test.unsupported"),
        Blocker::LocalUnavailable => tr("provider_test.local_na"),
    }
}

fn outcome_text(r: &crate::provider_test::TestResult) -> String {
    use crate::provider_test::Outcome;
    let model = [("model", r.model.as_str())];
    match r.outcome {
        Outcome::Installed => trf("provider_test.installed", &model),
        Outcome::ModelAvailable => trf("provider_test.model_ok", &model),
        Outcome::KeyAccepted => trf("provider_test.key_ok", &model),
        Outcome::ServerAnswered => trf("provider_test.server_ok", &model),
        Outcome::Reachable => tr("provider_test.reachable").to_string(),
        Outcome::NotInstalled => trf("provider_test.not_installed", &model),
        Outcome::ModelMissing => trf("provider_test.model_missing", &model),
        Outcome::KeyRejected => tr("provider_test.key_rejected").to_string(),
        Outcome::Http(code) => trf("provider_test.http", &[("code", &code.to_string())]),
        Outcome::Redirected => tr("provider_test.redirected").to_string(),
        Outcome::Timeout => tr("provider_test.timeout").to_string(),
        Outcome::Unreachable => tr("provider_test.unreachable").to_string(),
        Outcome::Network => tr("provider_test.network").to_string(),
        Outcome::BadReply => tr("provider_test.bad_reply").to_string(),
        Outcome::Blocked(blocker) => blocker_text(blocker).to_string(),
    }
}

pub(crate) fn data_dir(state: &AppState) -> std::path::PathBuf {
    state
        .db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default()
}

const STT_CLOUD_PROVIDERS: [&str; 5] = ["OpenAI", "Groq", "Mistral", "Gemini", "Deepgram"];

/// Weak view of the remote STT form fields that define an entry.
/// Shared by Save, the draft Test, and credential binding; safe to
/// capture in the fields' own signal handlers.
#[derive(Clone)]
struct SttDraft {
    kind_dd: gtk4::glib::WeakRef<DropDown>,
    provider_dd: gtk4::glib::WeakRef<DropDown>,
    url_e: gtk4::glib::WeakRef<Entry>,
    model_e: gtk4::glib::WeakRef<Entry>,
    key_e: gtk4::glib::WeakRef<Entry>,
    sh_key_e: gtk4::glib::WeakRef<Entry>,
    stream_intent: Rc<RefCell<bool>>,
    /// Destination the key in the form was entered or saved for.
    bound: Rc<RefCell<Option<String>>>,
}

impl SttDraft {
    fn entry(&self) -> Option<crate::settings::SttChainEntry> {
        use crate::settings::SttEntryKind;
        let cloud = self.kind_dd.upgrade()?.selected() == 1;
        let provider = STT_CLOUD_PROVIDERS
            .get(self.provider_dd.upgrade()?.selected() as usize)
            .copied()
            .unwrap_or("OpenAI");
        let key_e = if cloud { &self.key_e } else { &self.sh_key_e };
        Some(crate::settings::SttChainEntry {
            id: String::new(),
            name: String::new(),
            kind: if cloud {
                SttEntryKind::Cloud
            } else {
                SttEntryKind::SelfHosted
            },
            enabled: true,
            provider: if cloud {
                provider.to_string()
            } else {
                String::new()
            },
            url: self.url_e.upgrade()?.text().trim().to_string(),
            model: self.model_e.upgrade()?.text().trim().to_string(),
            api_key: key_e.upgrade()?.text().to_string(),
            streaming: *self.stream_intent.borrow(),
        })
    }

    /// Current entry, after dropping a typed or saved key whose
    /// destination (vendor, or server origin and path) moved since.
    fn bound_entry(&self) -> Option<crate::settings::SttChainEntry> {
        let entry = self.entry()?;
        let dest = crate::provider_test::stt_destination(&entry);
        let has_key = [&self.key_e, &self.sh_key_e]
            .iter()
            .any(|k| k.upgrade().is_some_and(|k| !k.text().trim().is_empty()));
        if crate::provider_test::key_stays(&mut self.bound.borrow_mut(), dest, has_key) {
            return Some(entry);
        }
        for key in [&self.key_e, &self.sh_key_e] {
            if let Some(key) = key.upgrade() {
                key.set_text("");
            }
        }
        self.entry()
    }
}

/// LLM counterpart of [`SttDraft`].
#[derive(Clone)]
struct LmDraft {
    kind_dd: gtk4::glib::WeakRef<DropDown>,
    provider_dd: gtk4::glib::WeakRef<DropDown>,
    url_e: gtk4::glib::WeakRef<Entry>,
    ollama_model_e: gtk4::glib::WeakRef<Entry>,
    cloud_model_e: gtk4::glib::WeakRef<Entry>,
    key_e: gtk4::glib::WeakRef<Entry>,
    cloud_key_e: gtk4::glib::WeakRef<Entry>,
    bound: Rc<RefCell<Option<String>>>,
}

fn cloud_llm_at(index: u32) -> crate::settings::CloudLlm {
    use crate::settings::CloudLlm;
    match index {
        0 => CloudLlm::Groq,
        1 => CloudLlm::OpenRouter,
        3 => CloudLlm::Claude,
        4 => CloudLlm::Google,
        _ => CloudLlm::OpenAI,
    }
}

impl LmDraft {
    fn entry(&self) -> Option<crate::settings::LlmEntry> {
        use crate::settings::{LlmEntry, LlmKind};
        let kind = match self.kind_dd.upgrade()?.selected() {
            1 => LlmKind::Local,
            2 => LlmKind::Cloud,
            _ => LlmKind::Ollama,
        };
        let cloud = kind == LlmKind::Cloud;
        let model_e = if cloud {
            &self.cloud_model_e
        } else {
            &self.ollama_model_e
        };
        let key_e = if cloud {
            &self.cloud_key_e
        } else {
            &self.key_e
        };
        Some(LlmEntry {
            kind,
            provider: cloud_llm_at(self.provider_dd.upgrade()?.selected()),
            url: self.url_e.upgrade()?.text().trim().to_string(),
            model: model_e.upgrade()?.text().trim().to_string(),
            api_key: key_e.upgrade()?.text().to_string(),
            ..LlmEntry::ollama("", "")
        })
    }

    fn bound_entry(&self) -> Option<crate::settings::LlmEntry> {
        let entry = self.entry()?;
        let dest = crate::provider_test::llm_destination(&entry);
        let has_key = [&self.key_e, &self.cloud_key_e]
            .iter()
            .any(|k| k.upgrade().is_some_and(|k| !k.text().trim().is_empty()));
        if crate::provider_test::key_stays(&mut self.bound.borrow_mut(), dest, has_key) {
            return Some(entry);
        }
        for key in [&self.key_e, &self.cloud_key_e] {
            if let Some(key) = key.upgrade() {
                key.set_text("");
            }
        }
        self.entry()
    }
}

// ---------------------------------------------------------------- sections

/// Save settings without touching the hotkey listener (pill and
/// preference changes propagate to the service through the DB).
pub(crate) fn persist_prefs(state: Rc<AppState>) -> Rc<dyn Fn()> {
    Rc::new(move || {
        if state.reset_busy.get() {
            return;
        }
        let settings = state.settings.borrow();
        if let Err(e) = state.store.save_settings(&settings) {
            eprintln!("[app] prefs save failed: {e}");
            super::app::notify(tr("feedback.savefailed"));
        }
        // Retention windows may have shrunk: expire now, off the GTK thread.
        crate::retention::request();
    })
}

fn preferences_page(state: &Rc<AppState>, on_theme: &Rc<dyn Fn(Theme)>) -> GtkBox {
    let root = section_box(tr("settings.preferences"), tr("settings.preferences.sub"));
    let p = state.settings.borrow().preferences.clone();

    let (card, rows) = group(tr("group.appearance"));
    // The theme picker is wired: it writes the model and applies the
    // variant immediately. Other preferences persist through the same store.
    let (b, _) = row(tr("row.theme"));
    let theme_drop = DropDown::new(
        Some(StringList::new(&[
            tr("opt.system"),
            tr("opt.light"),
            tr("opt.dark"),
        ])),
        None::<gtk4::Expression>,
    );
    theme_drop.set_widget_name("theme-picker");
    theme_drop.set_selected(match p.theme {
        Theme::System => 0,
        Theme::Light => 1,
        Theme::Dark => 2,
    });
    {
        let on_theme = on_theme.clone();
        theme_drop.connect_selected_notify(move |d| {
            let theme = match d.selected() {
                1 => Theme::Light,
                2 => Theme::Dark,
                _ => Theme::System,
            };
            on_theme(theme);
        });
    }
    b.append(&theme_drop);
    rows.append(&b);
    root.append(&card);

    let (card, rows) = group(tr("group.sound"));
    {
        let (b, _) = row(tr("row.dictsounds"));
        let sw = Switch::new();
        sw.set_active(p.dictation_sounds);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().preferences.dictation_sounds = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    // Wired: the service watcher picks the preference up live.
    {
        let (b, _) = row(tr("row.pausemedia"));
        let sw = Switch::new();
        sw.set_active(p.pause_media_on_dictation);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state
                    .settings
                    .borrow_mut()
                    .preferences
                    .pause_media_on_dictation = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    root.append(&card);

    let (card, rows) = group(tr("group.language"));
    {
        let (b, _) = row(tr("row.uilang"));
        let lang_drop = DropDown::new(
            Some(StringList::new(&[tr("opt.system"), "English", "Español"])),
            None::<gtk4::Expression>,
        );
        lang_drop.set_widget_name("language-picker");
        lang_drop.set_selected(match p.ui_language.as_str() {
            "en" => 1,
            "es" => 2,
            _ => 0,
        });
        {
            let state = state.clone();
            lang_drop.connect_selected_notify(move |d| {
                let code = match d.selected() {
                    1 => "en",
                    2 => "es",
                    _ => "system",
                };
                state.settings.borrow_mut().preferences.ui_language = code.to_string();
                persist_prefs(state.clone())();
                crate::i18n::set_lang(crate::i18n::UiLang::parse(code));
                crate::i18n::rebuild_ui();
            });
        }
        b.append(&lang_drop);
        rows.append(&b);
    }
    root.append(&card);

    let (card, rows) = group(tr("group.microphone"));
    // One picker: System default / Built-in / each live source by
    // its server description (Bluetooth included; ALSA plugins and
    // monitors excluded). Picking a device stores Specific + its
    // server name. A stored-but-unlisted device (unplugged) still
    // shows as the current choice.
    {
        let sources = crate::mic::input_sources();
        let mut options: Vec<String> = vec![
            tr("opt.sysdefault").to_string(),
            tr("opt.builtin").to_string(),
        ];
        options.extend(sources.iter().map(|d| d.description.clone()));
        if !matches!(
            p.mic_selection,
            crate::settings::MicSelection::System | crate::settings::MicSelection::BuiltIn
        ) && !sources.iter().any(|d| d.name == p.mic_device_id)
        {
            options.push(tr("row.micunlisted").to_string() + &p.mic_device_id);
        }
        let (b, _) = row(tr("row.micinput"));
        let input_drop = DropDown::new(
            Some(StringList::new(
                &options.iter().map(String::as_str).collect::<Vec<_>>(),
            )),
            None::<gtk4::Expression>,
        );
        input_drop.set_selected(match p.mic_selection {
            crate::settings::MicSelection::System => 0,
            crate::settings::MicSelection::BuiltIn => 1,
            crate::settings::MicSelection::Specific => sources
                .iter()
                .position(|d| d.name == p.mic_device_id)
                .map(|i| (i + 2) as u32)
                .unwrap_or(options.len().saturating_sub(1) as u32),
        });
        {
            let state = state.clone();
            input_drop.connect_selected_notify(move |d| {
                {
                    let mut prefs = state.settings.borrow_mut();
                    match d.selected() {
                        0 => {
                            prefs.preferences.mic_selection = crate::settings::MicSelection::System;
                        }
                        1 => {
                            prefs.preferences.mic_selection =
                                crate::settings::MicSelection::BuiltIn;
                        }
                        n => {
                            prefs.preferences.mic_selection =
                                crate::settings::MicSelection::Specific;
                            if let Some(src) = sources.get((n as usize).saturating_sub(2)) {
                                prefs.preferences.mic_device_id = src.name.clone();
                            }
                        }
                    }
                }
                persist_prefs(state.clone())();
            });
        }
        b.append(&input_drop);
        rows.append(&b);
    }
    // Warm hold is already wired (persisted; the mic honors it on
    // every edge). Display-only combo becomes a live picker here.
    {
        let hold_opts = [
            tr("opt.off"),
            tr("opt.hold10s"),
            tr("opt.hold60s"),
            tr("opt.hold15m"),
        ];
        let (b, _) = row(tr("row.micwarm"));
        let warm_drop = DropDown::new(Some(StringList::new(&hold_opts)), None::<gtk4::Expression>);
        warm_drop.set_selected(match p.mic_warm_hold_secs {
            10 => 1,
            60 => 2,
            900 => 3,
            _ => 0,
        });
        {
            let state = state.clone();
            warm_drop.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.mic_warm_hold_secs = match d.selected() {
                    1 => 10,
                    2 => 60,
                    3 => 900,
                    _ => 0,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&warm_drop);
        rows.append(&b);
        let delay_opts = [
            tr("opt.off"),
            tr("opt.ms100"),
            tr("opt.ms250"),
            tr("opt.ms500"),
            tr("opt.ms1000"),
        ];
        let (b, _) = row(tr("row.micextra"));
        let delay_drop =
            DropDown::new(Some(StringList::new(&delay_opts)), None::<gtk4::Expression>);
        delay_drop.set_selected(match p.mic_release_delay_ms {
            100 => 1,
            250 => 2,
            500 => 3,
            1000 => 4,
            _ => 0,
        });
        {
            let state = state.clone();
            delay_drop.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.mic_release_delay_ms = match d.selected() {
                    1 => 100,
                    2 => 250,
                    3 => 500,
                    4 => 1000,
                    _ => 0,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&delay_drop);
        rows.append(&b);
    }
    root.append(&card);

    let (card, rows) = group(tr("group.floating"));
    {
        let (b, _) = row(tr("row.startpos"));
        let pos = DropDown::new(
            Some(StringList::new(&[
                tr("opt.bottomcenter"),
                tr("opt.bottomleft"),
                tr("opt.bottomright"),
            ])),
            None::<gtk4::Expression>,
        );
        pos.set_selected(match p.pill.position {
            crate::settings::FloatingPosition::BottomCenter => 0,
            crate::settings::FloatingPosition::BottomLeft => 1,
            crate::settings::FloatingPosition::BottomRight => 2,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            pos.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.position = match d.selected() {
                    1 => crate::settings::FloatingPosition::BottomLeft,
                    2 => crate::settings::FloatingPosition::BottomRight,
                    _ => crate::settings::FloatingPosition::BottomCenter,
                };
                persist();
            });
        }
        b.append(&pos);
        rows.append(&b);
    }

    {
        let (b, _) = row(tr("row.animation"));
        let mode = DropDown::new(
            Some(StringList::new(&[
                tr("opt.bloom"),
                tr("opt.tape"),
                tr("opt.history"),
            ])),
            None::<gtk4::Expression>,
        );
        mode.set_selected(match p.pill.viz_mode {
            crate::viz::VizMode::Bloom => 0,
            crate::viz::VizMode::Tape => 1,
            crate::viz::VizMode::History => 2,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            mode.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.viz_mode = match d.selected() {
                    1 => crate::viz::VizMode::Tape,
                    2 => crate::viz::VizMode::History,
                    _ => crate::viz::VizMode::Bloom,
                };
                persist();
            });
        }
        b.append(&mode);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.bars"));
        let bars = DropDown::new(
            Some(StringList::new(&["7", "11", "15", "21"])),
            None::<gtk4::Expression>,
        );
        bars.set_selected(match p.pill.bars {
            7 => 0,
            15 => 2,
            21 => 3,
            _ => 1,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            bars.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.bars = match d.selected() {
                    0 => 7,
                    2 => 15,
                    3 => 21,
                    _ => 11,
                };
                persist();
            });
        }
        b.append(&bars);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.height"));
        let heights = ["12", "14", "16", "18", "20", "24", "28", "32"];
        let height = DropDown::new(Some(StringList::new(&heights)), None::<gtk4::Expression>);
        let current = p.pill.lane_max as i32;
        height.set_selected(
            heights
                .iter()
                .position(|h| h.parse::<i32>().ok() == Some(current))
                .unwrap_or(3) as u32,
        );
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            height.connect_selected_notify(move |d| {
                let v: f64 = ["12", "14", "16", "18", "20", "24", "28", "32"]
                    [d.selected().min(7) as usize]
                    .parse()
                    .unwrap_or(18.0);
                state.settings.borrow_mut().preferences.pill.lane_max = v;
                persist();
            });
        }
        b.append(&height);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.theme"));
        let theme = DropDown::new(
            Some(StringList::new(&[
                tr("opt.white"),
                tr("opt.grey"),
                tr("opt.red"),
            ])),
            None::<gtk4::Expression>,
        );
        theme.set_selected(match p.pill.theme {
            crate::viz::VizTheme::White => 0,
            crate::viz::VizTheme::Grey => 1,
            crate::viz::VizTheme::Red => 2,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            theme.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.theme = match d.selected() {
                    1 => crate::viz::VizTheme::Grey,
                    2 => crate::viz::VizTheme::Red,
                    _ => crate::viz::VizTheme::White,
                };
                persist();
            });
        }
        b.append(&theme);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.ornament"));
        let orn = DropDown::new(
            Some(StringList::new(&[
                tr("opt.none"),
                tr("opt.mark"),
                tr("opt.mic"),
                tr("opt.dot"),
            ])),
            None::<gtk4::Expression>,
        );
        orn.set_selected(match p.pill.ornament {
            crate::viz::Ornament::None => 0,
            crate::viz::Ornament::Mark => 1,
            crate::viz::Ornament::Mic => 2,
            crate::viz::Ornament::Dot => 3,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            orn.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.ornament = match d.selected() {
                    1 => crate::viz::Ornament::Mark,
                    2 => crate::viz::Ornament::Mic,
                    3 => crate::viz::Ornament::Dot,
                    _ => crate::viz::Ornament::None,
                };
                persist();
            });
        }
        b.append(&orn);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.idle"));
        let idle = DropDown::new(
            Some(StringList::new(&[
                tr("opt.still"),
                tr("opt.silhouette"),
                tr("opt.calm"),
            ])),
            None::<gtk4::Expression>,
        );
        idle.set_selected(match p.pill.idle {
            crate::viz::IdleStyle::Still => 0,
            crate::viz::IdleStyle::Silhouette => 1,
            crate::viz::IdleStyle::Calm => 2,
        });
        {
            let state = state.clone();
            let persist = persist_prefs(state.clone());
            idle.connect_selected_notify(move |d| {
                state.settings.borrow_mut().preferences.pill.idle = match d.selected() {
                    1 => crate::viz::IdleStyle::Silhouette,
                    2 => crate::viz::IdleStyle::Calm,
                    _ => crate::viz::IdleStyle::Still,
                };
                persist();
            });
        }
        b.append(&idle);
        rows.append(&b);
    }
    append_collapsible(&root, &card, tr("group.floating"));

    root
}

/// Clipboard section (moved out of Preferences): auto-paste
/// master switch + whether the transcription stays in the clipboard.
/// Backend selection (which paste method) comes next; the toggles
/// below are already model + persistence wired via persist_prefs.
fn clipboard_page(state: &Rc<AppState>) -> GtkBox {
    let root = section_box(tr("settings.clipboard"), tr("settings.clipboard.sub"));
    let p = state.settings.borrow().preferences.clone();
    let (card, rows) = group(tr("group.clipboard"));
    {
        let (b, _) = row(tr("row.autopaste"));
        let sw = Switch::new();
        sw.set_active(p.auto_paste);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().preferences.auto_paste = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.keepclip"));
        let sw = Switch::new();
        sw.set_active(p.keep_transcription_in_clipboard);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state
                    .settings
                    .borrow_mut()
                    .preferences
                    .keep_transcription_in_clipboard = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.hidehistory"));
        let sw = Switch::new();
        sw.set_active(p.hide_from_history);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().preferences.hide_from_history = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    rows.append(&paste_test(state));
    root.append(&card);

    let (card, rows) = group(tr("group.pastetools"));
    let status = probe();
    let note = move |tool: &str| {
        let installed = match tool {
            "wl-copy" => status.wl_copy,
            "xclip" => status.xclip,
            "wtype" => status.wtype,
            "ydotool" => status.ydotool,
            "xdotool" => status.xdotool,
            _ => return tr("paste.auto.note").to_string(),
        };
        if !installed {
            trf("paste.missing", &[("tool", tool)])
        } else if tool == "ydotool" && !status.ydotoold_socket {
            tr("paste.needsservice").to_string()
        } else {
            String::new()
        }
    };
    {
        const TOOLS: [(CopyBackend, &str); 3] = [
            (CopyBackend::Auto, ""),
            (CopyBackend::WlCopy, "wl-copy"),
            (CopyBackend::Xclip, "xclip"),
        ];
        let state = state.clone();
        let current = TOOLS.iter().position(|tool| tool.0 == p.copy_backend);
        tool_row(
            &rows,
            tr("row.copybackend"),
            &TOOLS.map(|tool| tool.1),
            current.unwrap_or(0),
            note,
            move |index| {
                state.settings.borrow_mut().preferences.copy_backend = TOOLS[index].0;
                persist_prefs(state.clone())();
            },
        );
    }
    {
        const TOOLS: [(PasteBackend, &str); 4] = [
            (PasteBackend::Auto, ""),
            (PasteBackend::Wtype, "wtype"),
            (PasteBackend::Ydotool, "ydotool"),
            (PasteBackend::Xdotool, "xdotool"),
        ];
        let state = state.clone();
        let current = TOOLS.iter().position(|tool| tool.0 == p.paste_backend);
        tool_row(
            &rows,
            tr("row.pastebackend"),
            &TOOLS.map(|tool| tool.1),
            current.unwrap_or(0),
            note,
            move |index| {
                state.settings.borrow_mut().preferences.paste_backend = TOOLS[index].0;
                persist_prefs(state.clone())();
            },
        );
    }
    {
        let (b, _) = row(tr("row.pastecombo"));
        let dd = DropDown::new(
            Some(StringList::new(&["Ctrl+Shift+V", "Ctrl+V", "Shift+Insert"])),
            None::<gtk4::Expression>,
        );
        dd.set_selected(match p.paste_combo {
            PasteCombo::CtrlShiftV => 0,
            PasteCombo::CtrlV => 1,
            PasteCombo::ShiftInsert => 2,
        });
        dd.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            dd.connect_selected_notify(move |dd| {
                state.settings.borrow_mut().preferences.paste_combo = match dd.selected() {
                    1 => PasteCombo::CtrlV,
                    2 => PasteCombo::ShiftInsert,
                    _ => PasteCombo::CtrlShiftV,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&dd);
        rows.append(&b);
    }
    append_collapsible(&root, &card, tr("group.pastetools"));

    root
}

/// A menu of tools, "" being the automatic choice, with a line below when
/// there is something to say about the chosen one.
fn tool_row(
    rows: &GtkBox,
    label: &str,
    tools: &[&'static str],
    selected: usize,
    note: impl Fn(&str) -> String + 'static,
    choose: impl Fn(usize) + 'static,
) {
    let (b, _) = row(label);
    let tools = tools.to_vec();
    let names: Vec<_> = tools
        .iter()
        .map(|tool| {
            if tool.is_empty() {
                tr("paste.auto")
            } else {
                *tool
            }
        })
        .collect();
    let dd = DropDown::from_strings(&names);
    dd.set_selected(selected as u32);
    dd.set_valign(gtk4::Align::Center);
    b.append(&dd);
    rows.append(&b);
    let line = Label::new(None);
    line.add_css_class("page-subtitle");
    line.set_xalign(0.0);
    line.set_wrap(true);
    rows.append(&line);
    let describe = move |index: usize| {
        let text = note(tools[index]);
        line.set_visible(!text.is_empty());
        line.set_text(&text);
    };
    describe(selected);
    dd.connect_selected_notify(move |dd| {
        let index = dd.selected() as usize;
        describe(index);
        choose(index);
    });
}

/// Pastes a sentence into a field here with the tools dictation uses.
fn paste_test(state: &Rc<AppState>) -> GtkBox {
    let test = GtkBox::new(Orientation::Vertical, 8);
    test.add_css_class("setting-row");
    let top = GtkBox::new(Orientation::Horizontal, 8);
    let button = Button::with_label(tr("paste.test"));
    button.set_valign(gtk4::Align::Center);
    let field = Entry::new();
    field.set_widget_name("paste-test-field");
    field.set_hexpand(true);
    field.set_width_chars(6);
    field.set_placeholder_text(Some(tr("paste.test.field")));
    field.update_property(&[gtk4::accessible::Property::Label(tr("paste.test.field"))]);
    // The chord terminals and editors use; GTK fields only know Ctrl+V.
    let keys = EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let target = field.downgrade();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        use gtk4::gdk::ModifierType as M;
        if key.to_lower() != gtk4::gdk::Key::v
            || !modifiers.contains(M::CONTROL_MASK | M::SHIFT_MASK)
        {
            return gtk4::glib::Propagation::Proceed;
        }
        if let Some(text) = target.upgrade().and_then(|field| field.delegate()) {
            text.emit_by_name::<()>("paste-clipboard", &[]);
        }
        gtk4::glib::Propagation::Stop
    });
    field.add_controller(keys);
    top.append(&button);
    top.append(&field);
    test.append(&top);
    let result = Label::new(None);
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.set_visible(false);
    test.append(&result);
    let state = state.clone();
    button.connect_clicked(move |button| {
        field.set_text("");
        field.grab_focus();
        result.set_visible(false);
        button.set_sensitive(false);
        let sample = tr("paste.test.sample");
        let prefs = state.settings.borrow().preferences.clone();
        let done = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sender = done.clone();
        std::thread::spawn(move || {
            let outcome = crate::clipboard::test_paste(sample, &prefs);
            *sender.lock().unwrap() = Some(outcome);
        });
        let (button, field, result) = (button.downgrade(), field.clone(), result.clone());
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
            let Some(outcome) = done.lock().unwrap().take() else {
                return gtk4::glib::ControlFlow::Continue;
            };
            let arrived = field.text().contains(sample);
            let text = match outcome {
                Ok(()) if arrived => tr("paste.test.ok").to_string(),
                Ok(()) => tr("paste.test.none").to_string(),
                Err(reason) => trf("paste.test.failed", &[("reason", &reason)]),
            };
            result.set_text(&text);
            result.set_css_classes(&[if arrived { "cap-ok" } else { "cap-no" }]);
            result.set_visible(true);
            if let Some(button) = button.upgrade() {
                button.set_sensitive(true);
            }
            gtk4::glib::ControlFlow::Break
        });
    });
    test
}

/// Hotkeys section.
fn hotkeys_page(state: &Rc<AppState>) -> GtkBox {
    let root = section_box(tr("settings.hotkeys"), tr("settings.hotkeys.sub"));
    let persist: Rc<dyn Fn()> = {
        let state = state.clone();
        Rc::new(move || {
            let settings = state.settings.borrow();
            if let Err(e) = state.store.save_settings(&settings) {
                eprintln!("[app] hotkey save failed: {e}");
            }
        })
    };

    let (card, rows) = group(tr("group.dictation"));
    let list = GtkBox::new(Orientation::Vertical, 0);
    list.set_widget_name("shortcut-list");
    list.add_css_class("settings-rows");
    rows.append(&list);
    let shortcuts = Rc::new(ShortcutList {
        list: list.downgrade(),
        state: state.clone(),
        persist: persist.clone(),
        capture: Capture::new(state),
    });
    shortcuts.refill();
    shortcuts.listen(&root);

    let actions = GtkBox::new(Orientation::Horizontal, 8);
    actions.add_css_class("setting-row");
    let add = Button::with_label(tr("hotkeys.add"));
    {
        let shortcuts = shortcuts.clone();
        add.connect_clicked(move |button| shortcuts.record(button, None));
    }
    actions.append(&add);
    let reset = Button::with_label(tr("row.resettodefault"));
    reset.add_css_class("flat");
    {
        let shortcuts = shortcuts.clone();
        reset.connect_clicked(move |_| {
            shortcuts.change(|bindings| *bindings = crate::settings::default_dictation_hotkeys());
        });
    }
    actions.append(&reset);
    rows.append(&actions);
    root.append(&card);

    let (card, rows) = group(tr("group.advanced"));
    // Some keys never reach the window, because the desktop uses them.
    {
        let (b, _) = row(tr("hotkeys.type"));
        let entry = Entry::new();
        entry.set_widget_name("shortcut-entry");
        entry.update_property(&[gtk4::accessible::Property::Label(tr("hotkeys.type"))]);
        entry.set_placeholder_text(Some("Ctrl+Alt+D"));
        entry.connect_changed(|entry| entry.remove_css_class("error"));
        let add = Button::with_label(tr("action.add"));
        let commit: Rc<dyn Fn()> = Rc::new({
            let entry = entry.clone();
            move || {
                let combo = entry.text().trim().to_string();
                if let Err(problem) = shortcuts.save(None, combo) {
                    entry.add_css_class("error");
                    super::app::toast(&entry, tr(problem));
                    entry.grab_focus();
                    return;
                }
                entry.set_text("");
            }
        });
        let enter = commit.clone();
        entry.connect_activate(move |_| enter());
        add.connect_clicked(move |_| commit());
        b.append(&entry);
        b.append(&add);
        rows.append(&b);
    }
    {
        use crate::settings::HotkeyBackend;
        const SOURCES: [(HotkeyBackend, &str, &str); 5] = [
            (HotkeyBackend::Auto, "opt.hotkeyauto", "note.hotkeyauto"),
            (
                HotkeyBackend::Portal,
                "opt.hotkeyportal",
                "note.hotkeyportal",
            ),
            (HotkeyBackend::X11, "opt.hotkeyx11", "note.hotkeyx11"),
            (HotkeyBackend::Evdev, "opt.hotkeyevdev", "note.hotkeyevdev"),
            (
                HotkeyBackend::Command,
                "opt.hotkeycommand",
                "note.hotkeycommand",
            ),
        ];
        let (b, _) = row(tr("row.hotkeysource"));
        let dd = DropDown::from_strings(&SOURCES.map(|(_, label, _)| tr(label)));
        let current = state.settings.borrow().hotkeys.backend;
        let selected = SOURCES.iter().position(|source| source.0 == current);
        dd.set_selected(selected.unwrap_or(0) as u32);
        dd.set_valign(gtk4::Align::Center);
        let note = Label::new(None);
        note.add_css_class("page-subtitle");
        note.set_xalign(0.0);
        note.set_wrap(true);
        note.set_max_width_chars(80);
        let describe = {
            let note = note.clone();
            move |dd: &DropDown| note.set_text(tr(SOURCES[dd.selected() as usize].2))
        };
        describe(&dd);
        {
            let state = state.clone();
            let persist = persist.clone();
            dd.connect_selected_notify(move |dd| {
                state.settings.borrow_mut().hotkeys.backend = SOURCES[dd.selected() as usize].0;
                describe(dd);
                persist();
            });
        }
        b.append(&dd);
        rows.append(&b);
        rows.append(&note);
    }
    spin_row(
        &rows,
        tr("smart.label"),
        state.settings.borrow().hotkeys.smart_tap_ms as f64,
        20.0,
        1000.0,
        5.0,
    );
    // spin_row leaves the control insensitive (display-only helper);
    // enable it: this one is wired.
    if let Some(row_box) = rows.last_child() {
        let mut child = row_box.first_child();
        while let Some(c) = child {
            if let Ok(spin) = c.clone().downcast::<SpinButton>() {
                spin.set_sensitive(true);
                let state = state.clone();
                let persist = persist_prefs(state.clone());
                spin.connect_value_changed(move |s| {
                    state.settings.borrow_mut().hotkeys.smart_tap_ms = s.value() as u64;
                    persist();
                });
            }
            child = c.next_sibling();
        }
    }
    append_collapsible(&root, &card, tr("group.advanced"));

    root
}

/// Put `combo` in place of `old`, or add it (hold to talk) when there is
/// no `old`. The error is the i18n tag that says why not.
fn put_shortcut(
    bindings: &mut Vec<crate::settings::HotkeyBinding>,
    old: Option<&str>,
    combo: String,
) -> Result<(), &'static str> {
    if crate::hotkey::parse_combo(&combo).is_none() {
        return Err("hotkeys.invalidcombo");
    }
    let taken = bindings
        .iter()
        .any(|b| Some(b.combo.as_str()) != old && same_shortcut(&b.combo, &combo));
    if taken {
        return Err("hotkeys.duplicate");
    }
    match bindings.iter_mut().find(|b| Some(b.combo.as_str()) == old) {
        Some(binding) => binding.combo = combo,
        None => bindings.push(crate::settings::HotkeyBinding {
            combo,
            mode: crate::settings::ActivationMode::Push,
        }),
    }
    Ok(())
}

/// The shortcuts on the page: click one to press new keys for it.
struct ShortcutList {
    list: gtk4::glib::WeakRef<GtkBox>,
    state: Rc<AppState>,
    persist: Rc<dyn Fn()>,
    capture: Rc<Capture>,
}

impl ShortcutList {
    fn edit<T>(&self, edit: impl FnOnce(&mut Vec<crate::settings::HotkeyBinding>) -> T) -> T {
        let result = {
            let hotkeys = &mut self.state.settings.borrow_mut().hotkeys;
            // What is on screen, also when it came from the defaults.
            hotkeys.dictation_hotkeys = hotkeys.effective_hotkeys();
            edit(&mut hotkeys.dictation_hotkeys)
        };
        (self.persist)();
        result
    }

    fn change<T>(
        self: &Rc<Self>,
        edit: impl FnOnce(&mut Vec<crate::settings::HotkeyBinding>) -> T,
    ) -> T {
        let result = self.edit(edit);
        self.refill();
        result
    }

    fn save(self: &Rc<Self>, old: Option<&str>, combo: String) -> Result<(), &'static str> {
        self.change(|bindings| put_shortcut(bindings, old, combo))
    }

    fn record(self: &Rc<Self>, button: &Button, old: Option<String>) {
        self.capture.toggle(button, old);
    }

    fn captured(self: &Rc<Self>, combo: String) {
        let old = self.capture.replacing.take();
        self.capture.stop();
        if let Err(problem) = self.save(old.as_deref(), combo) {
            super::app::notify(tr(problem));
        }
    }

    fn refill(self: &Rc<Self>) {
        use crate::settings::ActivationMode;
        const MODES: [(ActivationMode, &str); 3] = [
            (ActivationMode::Push, "opt.hold"),
            (ActivationMode::Tap, "opt.toggle"),
            (ActivationMode::Smart, "opt.smart"),
        ];
        let Some(list) = self.list.upgrade() else {
            return;
        };
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        let bindings = self.state.settings.borrow().hotkeys.effective_hotkeys();
        let can_remove = bindings.len() > 1;
        for binding in bindings {
            let b = GtkBox::new(Orientation::Horizontal, 8);
            b.add_css_class("setting-row");
            let keys = Button::with_label(&binding.combo);
            keys.set_tooltip_text(Some(tr("hotkeys.change")));
            keys.set_hexpand(true);
            keys.set_halign(gtk4::Align::Start);
            keys.set_valign(gtk4::Align::Center);
            {
                let this = self.clone();
                let combo = binding.combo.clone();
                keys.connect_clicked(move |button| this.record(button, Some(combo.clone())));
            }
            b.append(&keys);
            let mode = DropDown::from_strings(&MODES.map(|(_, label)| tr(label)));
            mode.set_valign(gtk4::Align::Center);
            let selected = MODES.iter().position(|mode| mode.0 == binding.mode);
            mode.set_selected(selected.unwrap_or(0) as u32);
            {
                let this = self.clone();
                let combo = binding.combo.clone();
                mode.connect_selected_notify(move |mode| {
                    let mode = MODES[mode.selected() as usize].0;
                    this.edit(|bindings| {
                        if let Some(b) = bindings.iter_mut().find(|b| b.combo == combo) {
                            b.mode = mode;
                        }
                    });
                });
            }
            b.append(&mode);
            let remove = Button::with_label(tr("action.remove"));
            remove.set_valign(gtk4::Align::Center);
            remove.set_sensitive(can_remove);
            if !can_remove {
                remove.set_tooltip_text(Some(tr("hotkeys.keepone")));
            }
            {
                let this = self.clone();
                let combo = binding.combo.clone();
                remove.connect_clicked(move |_| {
                    this.change(|bindings| bindings.retain(|b| b.combo != combo));
                });
            }
            b.append(&remove);
            list.append(&b);
        }
    }

    /// Any key pressed while recording is swallowed: it never reaches a field.
    fn listen(self: &Rc<Self>, root: &GtkBox) {
        {
            let capture = self.capture.clone();
            root.connect_unmap(move |_| capture.stop());
        }
        let ctl = EventControllerKey::new();
        ctl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let this = self.clone();
            ctl.connect_key_pressed(move |_, key, keycode, mod_state| {
                this.key_pressed(key, keycode, mod_state)
            });
        }
        {
            let this = self.clone();
            ctl.connect_key_released(move |_, key, keycode, _| this.key_released(key, keycode));
        }
        root.add_controller(ctl);
    }

    fn key_pressed(
        self: &Rc<Self>,
        key: gtk4::gdk::Key,
        keycode: u32,
        mod_state: gtk4::gdk::ModifierType,
    ) -> gtk4::glib::Propagation {
        let cap = &self.capture;
        if !cap.capturing.get() {
            if cap.request.borrow().is_some() {
                if capture_token(key, keycode) == Some("Escape") {
                    cap.stop();
                }
                return gtk4::glib::Propagation::Stop;
            }
            return gtk4::glib::Propagation::Proceed;
        }
        // Seed from the event's own modifier state (covers
        // modifiers held before capture started).
        for (slot, on) in mods_from_state(mod_state).iter().enumerate() {
            if *on {
                cap.held.borrow_mut()[slot] = true;
                cap.pressed.borrow_mut()[slot] = true;
            }
        }
        if let Some(slot) = capture_modifier(key, keycode) {
            cap.held.borrow_mut()[slot] = true;
            cap.pressed.borrow_mut()[slot] = true;
            cap.live_label();
            return gtk4::glib::Propagation::Stop;
        }
        // Bare Escape (nothing held) cancels.
        let held = *cap.held.borrow();
        let token = capture_token(key, keycode);
        if token == Some("Escape") && !held.iter().any(|h| *h) {
            cap.stop();
            return gtk4::glib::Propagation::Stop;
        }
        eprintln!("[hotkey] capture saw keycode={keycode} token={token:?}");
        match token {
            Some(token) => self.captured(combo_string(&held, Some(token))),
            None => cap.set_label(tr("hotkeys.unsupported")),
        }
        gtk4::glib::Propagation::Stop
    }

    fn key_released(self: &Rc<Self>, key: gtk4::gdk::Key, keycode: u32) {
        let cap = &self.capture;
        if !cap.capturing.get() {
            return;
        }
        let Some(slot) = capture_modifier(key, keycode) else {
            return;
        };
        cap.held.borrow_mut()[slot] = false;
        // All modifiers released with no regular key seen:
        // finalize a modifier-only combo.
        let pressed = *cap.pressed.borrow();
        if !cap.held.borrow().iter().any(|h| *h) && pressed.iter().any(|h| *h) {
            self.captured(combo_string(&pressed, None));
        }
    }
}

// ---------------------------------------------------------------------------
// Press-to-record combo capture
// ---------------------------------------------------------------------------
//
// Click a shortcut, press the desired keys: the next non-modifier press
// finalizes (e.g. F13, Ctrl+Alt+D). Pressing only modifiers and
// releasing finalizes a modifier-only combo. Esc with nothing held
// cancels.

/// Canonical modifier slot: 0 Ctrl, 1 Alt, 2 Shift, 3 Super.
fn capture_modifier(key: gtk4::gdk::Key, keycode: u32) -> Option<usize> {
    if let Some(code) = keycode.checked_sub(8) {
        return u16::try_from(code)
            .ok()
            .and_then(crate::hotkey::modifier_slot_for_evdev_code);
    }
    use gtk4::gdk::Key as K;
    if key == K::Control_L || key == K::Control_R {
        Some(0)
    } else if key == K::Alt_L || key == K::Alt_R {
        Some(1)
    } else if key == K::Shift_L || key == K::Shift_R {
        Some(2)
    } else if key == K::Super_L
        || key == K::Super_R
        || key == K::Meta_L
        || key == K::Meta_R
        || key == K::Hyper_L
    {
        Some(3)
    } else {
        None
    }
}

/// Use the physical key when GTK supplied one. Keyvals are a fallback
/// only for events without a hardware keycode.
fn capture_token(key: gtk4::gdk::Key, keycode: u32) -> Option<&'static str> {
    match keycode.checked_sub(8) {
        Some(code) => u16::try_from(code)
            .ok()
            .and_then(crate::hotkey::token_for_evdev_code),
        None => crate::hotkey::canonical_key_token(key.name()?.as_str()),
    }
}

/// Canonical combo string from modifier slots + optional key.
fn combo_string(mods: &[bool; 4], key: Option<&str>) -> String {
    let mut parts = Vec::new();
    if mods[0] {
        parts.push("Ctrl");
    }
    if mods[1] {
        parts.push("Alt");
    }
    if mods[2] {
        parts.push("Shift");
    }
    if mods[3] {
        parts.push("Super");
    }
    if let Some(k) = key {
        parts.push(k);
    }
    parts.join("+")
}

fn mods_from_state(state: gtk4::gdk::ModifierType) -> [bool; 4] {
    use gtk4::gdk::ModifierType as M;
    [
        state.contains(M::CONTROL_MASK),
        state.contains(M::ALT_MASK),
        state.contains(M::SHIFT_MASK),
        state.contains(M::SUPER_MASK) || state.contains(M::META_MASK),
    ]
}

struct Capture {
    capturing: Cell<bool>,
    /// Modifier slots currently held and ever pressed during this capture.
    held: RefCell<[bool; 4]>,
    pressed: RefCell<[bool; 4]>,
    /// The button that was clicked, and what it said before.
    button: RefCell<Option<(gtk4::glib::WeakRef<Button>, String)>>,
    /// The shortcut the new keys take the place of.
    replacing: RefCell<Option<String>>,
    data_dir: Option<std::path::PathBuf>,
    request: RefCell<Option<crate::hotkey::CaptureRequest>>,
}

impl Capture {
    fn new(state: &AppState) -> Rc<Self> {
        Rc::new(Self {
            capturing: Cell::new(false),
            held: RefCell::new([false; 4]),
            pressed: RefCell::new([false; 4]),
            button: Default::default(),
            replacing: Default::default(),
            data_dir: state
                .db_path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .map(std::path::Path::to_path_buf),
            request: RefCell::new(None),
        })
    }

    /// Start listening for `button`, or stop when it was already listening.
    fn toggle(self: &Rc<Self>, button: &Button, replacing: Option<String>) {
        let same = self
            .button
            .borrow()
            .as_ref()
            .is_some_and(|(old, _)| old.upgrade().as_ref() == Some(button));
        self.stop();
        if same {
            return;
        }
        let label = button.label().unwrap_or_default().to_string();
        self.button.replace(Some((button.downgrade(), label)));
        self.replacing.replace(replacing);
        self.begin();
    }

    fn set_label(&self, text: &str) {
        if let Some((button, _)) = self.button.borrow().as_ref()
            && let Some(button) = button.upgrade()
        {
            button.set_label(text);
        }
    }

    fn stop(&self) {
        self.capturing.set(false);
        self.held.replace([false; 4]);
        self.pressed.replace([false; 4]);
        self.request.borrow_mut().take();
        self.replacing.borrow_mut().take();
        if let Some((button, label)) = self.button.take()
            && let Some(button) = button.upgrade()
        {
            button.set_label(&label);
        }
    }

    fn ready(&self) {
        self.capturing.set(true);
        self.live_label();
    }

    fn begin(self: &Rc<Self>) {
        let result = (|| -> std::io::Result<_> {
            let dir = self.data_dir.as_deref().ok_or_else(|| {
                std::io::Error::other("shortcut capture data directory is unavailable")
            })?;
            let request = crate::hotkey::CaptureRequest::begin(dir)?;
            let waiting = request.service_running()?;
            Ok((request, waiting))
        })();
        let (request, waiting) = match result {
            Ok(state) => state,
            Err(error) => {
                eprintln!("[hotkey] capture suspend: {error}");
                self.stop();
                super::app::notify(tr("hotkeys.suspendfailed"));
                return;
            }
        };
        let nonce = request.nonce();
        self.request.replace(Some(request));
        if !waiting {
            self.ready();
            return;
        }

        self.set_label(tr("hotkeys.suspending"));
        let capture = Rc::downgrade(self);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
            use gtk4::glib::ControlFlow;
            let Some(capture) = capture.upgrade() else {
                return ControlFlow::Break;
            };
            let acknowledged = match capture.request.borrow().as_ref() {
                Some(request) if request.nonce() == nonce => request.acknowledged(),
                _ => return ControlFlow::Break,
            };
            if acknowledged {
                capture.ready();
                return ControlFlow::Break;
            }
            if std::time::Instant::now() >= deadline {
                capture.stop();
                super::app::notify(tr("hotkeys.suspendfailed"));
                return ControlFlow::Break;
            }
            ControlFlow::Continue
        });
    }

    fn live_label(&self) {
        let shown = combo_string(&self.held.borrow(), None);
        let keys = if shown.is_empty() {
            tr("hotkeys.presskeys").to_string()
        } else {
            shown
        };
        self.set_label(&crate::i18n::trf("hotkeys.recording", &[("keys", &keys)]));
    }
}

/// The Providers page's refresh, set once every widget exists.
type RefreshHolder = Rc<std::cell::RefCell<Option<Rc<dyn Fn()>>>>;

/// Registry model list for the active local engine: name, size,
/// install state, download/delete/select actions. Rebuilt when the
/// signature (selection, install set, download phases) moves;
/// progress bars update in place every tick via tooltip-keyed rows.
/// `vendor` is the tab on screen; only Use changes what dictation runs.
fn fill_stt_models(
    container: &GtkBox,
    state: &Rc<AppState>,
    vendor: crate::settings::LocalSttProvider,
    refresh_holder: &RefreshHolder,
) {
    use crate::settings::LocalSttProvider;
    use crate::stt;
    let settings = state.settings.borrow();
    let vendor_entries: Vec<&stt::ModelEntry> = stt::models_for_vendor(vendor);
    let vendor_in_use = settings.stt.local_provider == vendor;
    let Some(data_dir) = state.db_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let selected = match vendor {
        LocalSttProvider::Nvidia => settings.stt.parakeet_model.clone(),
        LocalSttProvider::OpenAi => settings.stt.whisper_model.clone(),
        LocalSttProvider::Bark => settings.stt.bark_model.clone(),
        LocalSttProvider::Qwen => settings.stt.qwen_model.clone(),
        LocalSttProvider::Oruk => "orukeet-v0.1.0".to_string(),
        LocalSttProvider::Cohere => "cohere-transcribe-03-2026".to_string(),
        LocalSttProvider::Whistle => "whistle-v1".to_string(),
    };
    drop(settings);
    // Owned copy: the poll closure below borrows nothing across ticks.
    let entries: Vec<stt::ModelEntry> = vendor_entries.into_iter().cloned().collect();

    let compact = container.has_css_class("stacked");
    let mut sig = format!("sel={selected}:{vendor_in_use}:{compact}|");
    for m in &entries {
        let phase = match stt::download_state(m.id) {
            Some(d) => format!("{:?}", d.phase),
            None => "-".to_string(),
        };
        sig.push_str(&format!(
            "{}:{}:{}:{};",
            m.id,
            stt::is_installed(&data_dir, m),
            stt::has_incomplete(&data_dir, m.id),
            phase
        ));
    }
    let current_sig = container
        .first_child()
        .and_then(|c| c.tooltip_text().map(|t| t.to_string()));
    if current_sig.as_deref() == Some(sig.as_str()) {
        update_stt_progress(container);
        return;
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let marker = GtkBox::new(Orientation::Horizontal, 0);
    marker.set_tooltip_text(Some(&sig));
    marker.set_visible(false);
    container.append(&marker);

    // What the model can't do is a trait, not an error.
    let ability = |m: &stt::ModelEntry| match stt::capabilities(m) {
        (true, true) => tr("stt.models.full"),
        (true, false) => tr("stt.models.nodict"),
        (false, true) => tr("stt.models.nostream"),
        (false, false) => tr("stt.models.neither"),
    };
    let dim = |text: &str| {
        let label = Label::new(Some(text));
        label.add_css_class("dim");
        label.set_xalign(0.0);
        label.set_wrap(true);
        label
    };
    // Said once when it is the same for all of them.
    let shared = entries.windows(2).all(|m| ability(&m[0]) == ability(&m[1]));
    if shared && let Some(m) = entries.first() {
        container.append(&dim(ability(m)));
    }
    let sizes = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    let ends = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);

    for m in &entries {
        let card = GtkBox::new(Orientation::Horizontal, 16);
        card.add_css_class("setting-row");
        // The name ties the row to its model for progress updates.
        card.set_widget_name(m.id);
        let info = GtkBox::new(Orientation::Vertical, 2);
        info.set_hexpand(true);
        let title = format!("{}{}", m.name, if m.recommended { " ★" } else { "" });
        let name = Label::new(Some(&title));
        name.add_css_class("row-label");
        name.set_xalign(0.0);
        name.set_wrap(true);
        let description = crate::i18n::backend_text(m.description);
        if compact {
            info.append(&name);
            info.append(&dim(&format!("{description} · {}", m.size_label)));
        } else {
            name.set_width_request(170);
            name.set_max_width_chars(20);
            card.append(&name);
            info.set_valign(gtk4::Align::Center);
            info.append(&dim(description));
        }
        if !shared {
            info.append(&dim(ability(m)));
        }
        // CC BY 4.0 attribution: source + revision, license, the
        // converter's modification note and the warranty disclaimer.
        if let Some(pack) = stt::bark_pack(m.id) {
            let link = |url: String, text: &str| {
                format!(
                    "<a href=\"{}\">{}</a>",
                    gtk4::glib::markup_escape_text(&url),
                    gtk4::glib::markup_escape_text(text)
                )
            };
            let source = link(
                format!(
                    "https://huggingface.co/{}/tree/{}",
                    pack.source_repo, pack.source_revision
                ),
                &format!("{}@{}", pack.source_repo, &pack.source_revision[..7]),
            );
            let converter = link(
                format!(
                    "https://huggingface.co/{}/tree/{}",
                    pack.repo, pack.revision
                ),
                &format!("{}@{}", pack.repo, &pack.revision[..7]),
            );
            let license = link(
                "https://creativecommons.org/licenses/by/4.0/".to_string(),
                "CC BY 4.0",
            );
            let attribution = Label::new(None);
            attribution.set_markup(&crate::i18n::trf(
                "stt.bark.attribution",
                &[
                    ("source", &source),
                    ("converter", &converter),
                    ("license", &license),
                ],
            ));
            attribution.add_css_class("dim");
            attribution.set_xalign(0.0);
            attribution.set_wrap(true);
            info.append(&attribution);
        }
        card.append(&info);
        if !compact {
            let size = dim(m.size_label);
            sizes.add_widget(&size);
            card.append(&size);
        }
        let end = GtkBox::new(Orientation::Horizontal, 16);
        end.add_css_class("link-buttons");
        ends.add_widget(&end);
        card.append(&end);

        if let Some(dl) = stt::download_state(m.id) {
            let col = GtkBox::new(Orientation::Vertical, 4);
            match &dl.phase {
                stt::DlPhase::Failed(e) => {
                    fill_failed_download(&col, state, m.id, e, stt::start_download);
                }
                _ => {
                    let bar = gtk4::ProgressBar::new();
                    set_bar_state(&bar, &dl);
                    col.append(&bar);
                    let cancel = Button::with_label(tr("action.cancel"));
                    {
                        let id = m.id;
                        cancel.connect_clicked(move |_| stt::cancel_download(id));
                    }
                    col.append(&cancel);
                }
            }
            end.append(&col);
        } else if stt::is_installed(&data_dir, m) {
            if vendor_in_use && selected == m.id {
                let using = Label::new(Some(&format!("✓ {}", tr("action.using"))));
                using.add_css_class("cap-ok");
                end.append(&using);
            } else {
                let use_btn = Button::with_label(tr("action.use"));
                {
                    let state = state.clone();
                    let id = m.id.to_string();
                    let refresh_holder = refresh_holder.clone();
                    use_btn.connect_clicked(move |_| {
                        {
                            let mut s = state.settings.borrow_mut();
                            s.stt.local_provider = vendor;
                            match vendor {
                                LocalSttProvider::Nvidia => {
                                    s.stt.parakeet_model = id.clone();
                                }
                                LocalSttProvider::Qwen => {
                                    s.stt.qwen_model = id.clone();
                                }
                                LocalSttProvider::Bark => {
                                    s.stt.bark_model = id.clone();
                                }
                                LocalSttProvider::OpenAi => {
                                    s.stt.whisper_model = id.clone();
                                }
                                // One model each: the vendor says it all.
                                LocalSttProvider::Oruk
                                | LocalSttProvider::Cohere
                                | LocalSttProvider::Whistle => {}
                            }
                        }
                        persist_prefs(state.clone())();
                        // The language list follows the model in use.
                        if let Some(refresh) = refresh_holder.borrow().as_ref() {
                            refresh();
                        }
                    });
                }
                end.append(&use_btn);
            }
            end.append(&model_delete_button(state, m.id));
        } else {
            let dl_btn = Button::with_label(tr("action.download"));
            {
                let state = state.clone();
                let id = m.id;
                dl_btn.connect_clicked(move |_| {
                    let data_dir = state
                        .db_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    stt::start_download(data_dir, id);
                });
            }
            end.append(&dl_btn);
            append_remove_incomplete(&end, state, m.id);
        }
        // As wide as the widest, with the buttons at the end.
        end.set_hexpand(false);
        if let Some(first) = end.first_child() {
            first.set_hexpand(true);
            first.set_halign(gtk4::Align::End);
        }
        center_controls(&card);
        container.append(&card);
    }
}

/// A failed download: what went wrong, Retry, and a way out that removes
/// the unfinished files.
fn fill_failed_download(
    col: &GtkBox,
    state: &Rc<AppState>,
    id: &'static str,
    error: &str,
    start: impl Fn(std::path::PathBuf, &'static str) + 'static,
) {
    let message = Label::new(Some(&trf("stt.dl.failed", &[("err", error)])));
    message.add_css_class("dim");
    message.set_wrap(true);
    message.set_max_width_chars(60);
    col.append(&message);
    let Some(data_dir) = state.db_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let retry = Button::with_label(tr("action.retry"));
    let label = if crate::stt::has_incomplete(&data_dir, id) {
        "stt.dl.discard"
    } else {
        "overlay.dismiss"
    };
    let discard = discard_button(state, id, label);
    retry.connect_clicked(move |_| start(data_dir.clone(), id));
    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    buttons.append(&retry);
    buttons.append(&discard);
    col.append(&buttons);
}

/// Unfinished files from an earlier run of the app can be removed too.
fn append_remove_incomplete(row: &GtkBox, state: &Rc<AppState>, id: &'static str) {
    if let Some(data_dir) = state.db_path.parent()
        && crate::stt::has_incomplete(data_dir, id)
    {
        row.append(&discard_button(state, id, "stt.dl.discard"));
    }
}

fn discard_button(state: &Rc<AppState>, id: &'static str, label: &str) -> Button {
    let button = Button::with_label(tr(label));
    let state = state.clone();
    button.connect_clicked(move |_| {
        if let Some(data_dir) = state.db_path.parent()
            && let Err(error) = crate::stt::discard_incomplete(data_dir, id)
        {
            report_download_delete_error(&error);
        }
    });
    button
}

/// Delete (with confirmation) an installed model.
fn model_delete_button(state: &Rc<AppState>, id: &'static str) -> Button {
    let del = Button::with_label(tr("action.delete"));
    let state = state.clone();
    connect_download_delete(&del, move || {
        if let Some(data_dir) = state.db_path.parent()
            && let Some(entry) = crate::stt::find_model(id)
        {
            return crate::stt::delete_model(data_dir, entry);
        }
        Ok(())
    });
    del
}

fn set_bar_state(bar: &gtk4::ProgressBar, dl: &crate::stt::DlSnapshot) {
    use crate::stt::DlPhase;
    let frac = dl
        .total
        .filter(|t| *t > 0)
        .map(|t| (dl.received as f64 / t as f64).min(1.0))
        .unwrap_or(0.0);
    bar.set_fraction(frac);
    bar.set_show_text(true);
    let label = match dl.phase {
        DlPhase::Installing => tr("action.installing").to_string(),
        _ => match dl.total {
            Some(t) => format!("{} / {} MB", dl.received / 1_000_000, t / 1_000_000),
            None => format!("{} MB", dl.received / 1_000_000),
        },
    };
    bar.set_text(Some(&label));
}

/// Refresh visible progress bars from live download states.
fn update_stt_progress(container: &GtkBox) {
    use crate::stt;
    let mut child = container.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        let Ok(card) = c.downcast::<GtkBox>() else {
            continue;
        };
        let Some(dl) = stt::download_state(&card.widget_name()) else {
            continue;
        };
        let mut inner = card.first_child();
        while let Some(w) = inner {
            inner = w.next_sibling();
            if let Ok(col) = w.clone().downcast::<GtkBox>() {
                let mut leaf = col.first_child();
                while let Some(l) = leaf {
                    leaf = l.next_sibling();
                    if let Ok(bar) = l.downcast::<gtk4::ProgressBar>() {
                        set_bar_state(&bar, &dl);
                    }
                }
            }
        }
    }
}

/// GPU pack list: backend binaries with download/progress/delete.
/// Manual management only: detection merely recommends.
/// Sherpa server pack list (parakeet/orukeet/cohere vendors).
/// No backend choice: offline vs online server is picked by the model
/// runtime automatically. Otherwise same machinery as whisper packs.
fn fill_sherpa_packs(container: &GtkBox, state: &Rc<AppState>) {
    use crate::stt;
    let Some(data_dir) = state.db_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let mut sig = String::new();
    for pack in stt::SHERPA_PACKS {
        let phase = match stt::download_state(pack.id) {
            Some(d) => format!("{:?}", d.phase),
            None => "-".to_string(),
        };
        sig.push_str(&format!(
            "{}:{}:{}:{};",
            pack.id,
            stt::sherpa_installed(&data_dir, pack),
            stt::has_incomplete(&data_dir, pack.id),
            phase
        ));
    }
    let current_sig = container
        .first_child()
        .and_then(|c| c.tooltip_text().map(|t| t.to_string()));
    if current_sig.as_deref() == Some(sig.as_str()) {
        update_gpu_progress(container);
        return;
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let marker = GtkBox::new(Orientation::Horizontal, 0);
    marker.set_tooltip_text(Some(&sig));
    marker.set_visible(false);
    container.append(&marker);

    for pack in stt::SHERPA_PACKS {
        let card = GtkBox::new(Orientation::Horizontal, 12);
        card.add_css_class("setting-row");
        card.set_widget_name(pack.id);
        let info = GtkBox::new(Orientation::Vertical, 2);
        info.set_hexpand(true);
        let name = Label::new(Some(crate::i18n::backend_text(pack.name)));
        name.add_css_class("row-label");
        name.set_xalign(0.0);
        info.append(&name);
        let sub = Label::new(Some(&format!(
            "{} · {}",
            crate::i18n::backend_text(pack.description),
            pack.size_label
        )));
        sub.add_css_class("dim");
        sub.set_xalign(0.0);
        sub.set_wrap(true);
        info.append(&sub);
        card.append(&info);

        if let Some(dl) = stt::download_state(pack.id) {
            let col = GtkBox::new(Orientation::Vertical, 4);
            match &dl.phase {
                stt::DlPhase::Failed(e) => {
                    fill_failed_download(&col, state, pack.id, e, stt::start_sherpa_download);
                }
                _ => {
                    let bar = gtk4::ProgressBar::new();
                    set_bar_state(&bar, &dl);
                    col.append(&bar);
                    let cancel = Button::with_label(tr("action.cancel"));
                    {
                        let id = pack.id;
                        cancel.connect_clicked(move |_| stt::cancel_download(id));
                    }
                    col.append(&cancel);
                }
            }
            card.append(&col);
        } else if stt::sherpa_installed(&data_dir, pack) {
            let installed = Label::new(Some(tr("stt.sherpa.installed")));
            installed.add_css_class("dim");
            installed.set_valign(gtk4::Align::Center);
            card.append(&installed);
            let del = Button::with_label(tr("action.delete"));
            {
                let state = state.clone();
                let id = pack.id;
                connect_download_delete(&del, move || {
                    if let Some(data_dir) = state.db_path.parent()
                        && let Some(pack) = stt::SHERPA_PACKS.iter().find(|p| p.id == id)
                    {
                        return stt::delete_sherpa_pack(data_dir, pack);
                    }
                    Ok(())
                });
            }
            card.append(&del);
        } else {
            let dl_btn = Button::with_label(tr("action.download"));
            {
                let state = state.clone();
                let id = pack.id;
                dl_btn.connect_clicked(move |_| {
                    let data_dir = state
                        .db_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    stt::start_sherpa_download(data_dir, id);
                });
            }
            card.append(&dl_btn);
            append_remove_incomplete(&card, state, pack.id);
        }
        center_controls(&card);
        container.append(&card);
    }
}

/// Qwen runtime pack list (self-contained Python 3.12 envs, one per
/// backend). Same machinery as the other packs: provision progress
/// in place (Cancel distinct from failure), Retry after cancel or
/// failure, Delete/Remove when present. Incomplete installs never
/// show as installed; the vLLM card names the GPU prerequisite.
fn fill_qwen_packs(container: &GtkBox, state: &Rc<AppState>) {
    use crate::stt;
    let Some(data_dir) = state.db_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let mut sig = String::new();
    for pack in stt::QWEN_PACKS {
        let phase = match stt::download_state(pack.id) {
            Some(d) => format!("{:?}", d.phase),
            None => "-".to_string(),
        };
        sig.push_str(&format!(
            "{}:{}:{}:{};",
            pack.id,
            stt::qwen_installed(&data_dir, pack),
            stt::has_incomplete(&data_dir, pack.id),
            phase
        ));
    }
    let current_sig = container
        .first_child()
        .and_then(|c| c.tooltip_text().map(|t| t.to_string()));
    if current_sig.as_deref() == Some(sig.as_str()) {
        update_gpu_progress(container);
        return;
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let marker = GtkBox::new(Orientation::Horizontal, 0);
    marker.set_tooltip_text(Some(&sig));
    marker.set_visible(false);
    container.append(&marker);

    for pack in stt::QWEN_PACKS {
        let card = GtkBox::new(Orientation::Horizontal, 12);
        card.add_css_class("setting-row");
        card.set_widget_name(pack.id);
        let info = GtkBox::new(Orientation::Vertical, 2);
        info.set_hexpand(true);
        let name = Label::new(Some(crate::i18n::backend_text(pack.name)));
        name.add_css_class("row-label");
        name.set_xalign(0.0);
        info.append(&name);
        let sub = Label::new(Some(&format!(
            "{} · {}",
            crate::i18n::backend_text(pack.description),
            pack.size_label
        )));
        sub.add_css_class("dim");
        sub.set_xalign(0.0);
        sub.set_wrap(true);
        info.append(&sub);
        // Per-backend capability truth (transformers = offline only).
        let caps = Label::new(Some(crate::qwen_runtime::capabilities_line(
            pack.backend == stt::QwenRuntime::Vllm,
        )));
        caps.add_css_class("dim");
        caps.set_xalign(0.0);
        caps.set_wrap(true);
        info.append(&caps);
        card.append(&info);

        if let Some(dl) = stt::download_state(pack.id) {
            let col = GtkBox::new(Orientation::Vertical, 4);
            match &dl.phase {
                stt::DlPhase::Failed(e) => {
                    fill_failed_download(&col, state, pack.id, e, stt::start_qwen_runtime_download);
                }
                _ => {
                    let bar = gtk4::ProgressBar::new();
                    set_bar_state(&bar, &dl);
                    col.append(&bar);
                    let cancel = Button::with_label(tr("action.cancel"));
                    {
                        let id = pack.id;
                        cancel.connect_clicked(move |_| stt::cancel_download(id));
                    }
                    col.append(&cancel);
                }
            }
            card.append(&col);
        } else if stt::qwen_installed(&data_dir, pack) {
            let installed = Label::new(Some(tr("stt.qwen.installed")));
            installed.add_css_class("dim");
            installed.set_valign(gtk4::Align::Center);
            card.append(&installed);
            let del = Button::with_label(tr("action.delete"));
            {
                let state = state.clone();
                let id = pack.id;
                connect_download_delete(&del, move || {
                    if let Some(data_dir) = state.db_path.parent()
                        && let Some(pack) = stt::QWEN_PACKS.iter().find(|p| p.id == id)
                    {
                        return stt::delete_qwen_runtime(data_dir, pack);
                    }
                    Ok(())
                });
            }
            card.append(&del);
        } else {
            let dl_btn = Button::with_label(tr("action.download"));
            {
                let state = state.clone();
                let id = pack.id;
                dl_btn.connect_clicked(move |_| {
                    let data_dir = state
                        .db_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    stt::start_qwen_runtime_download(data_dir, id);
                });
            }
            card.append(&dl_btn);
            append_remove_incomplete(&card, state, pack.id);
        }
        center_controls(&card);
        container.append(&card);
    }
}

fn fill_gpu_packs(container: &GtkBox, state: &Rc<AppState>) {
    use crate::stt;
    let Some(data_dir) = state.db_path.parent().map(|p| p.to_path_buf()) else {
        return;
    };
    // Rebuild signature: installed set + download phases.
    let mut sig = String::new();
    for pack in stt::GPU_PACKS {
        let phase = match stt::download_state(pack.id) {
            Some(d) => format!("{:?}", d.phase),
            None => "-".to_string(),
        };
        sig.push_str(&format!(
            "{}:{}:{}:{};",
            pack.id,
            stt::gpu_installed(&data_dir, pack),
            stt::has_incomplete(&data_dir, pack.id),
            phase
        ));
    }
    let current_sig = container
        .first_child()
        .and_then(|c| c.tooltip_text().map(|t| t.to_string()));
    if current_sig.as_deref() == Some(sig.as_str()) {
        update_gpu_progress(container);
        return;
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let marker = GtkBox::new(Orientation::Horizontal, 0);
    marker.set_tooltip_text(Some(&sig));
    marker.set_visible(false);
    container.append(&marker);

    for pack in stt::GPU_PACKS {
        let card = GtkBox::new(Orientation::Horizontal, 12);
        card.add_css_class("setting-row");
        card.set_widget_name(pack.id);
        let info = GtkBox::new(Orientation::Vertical, 2);
        info.set_hexpand(true);
        let name = Label::new(Some(crate::i18n::backend_text(pack.name)));
        name.add_css_class("row-label");
        name.set_xalign(0.0);
        info.append(&name);
        // Single selection method: the backend dropdown above. Rows
        // only show install state + Download/Delete.
        let installed = stt::gpu_installed(&data_dir, pack);
        let sub = Label::new(Some(&format!(
            "{} · {}{}",
            crate::i18n::backend_text(pack.description),
            pack.size_label,
            if installed {
                format!(" · {}", tr("stt.sherpa.installed"))
            } else {
                String::new()
            }
        )));
        sub.add_css_class("dim");
        sub.set_xalign(0.0);
        sub.set_wrap(true);
        info.append(&sub);
        card.append(&info);

        if let Some(dl) = stt::download_state(pack.id) {
            let col = GtkBox::new(Orientation::Vertical, 4);
            match &dl.phase {
                stt::DlPhase::Failed(e) => {
                    fill_failed_download(&col, state, pack.id, e, stt::start_gpu_download);
                }
                _ => {
                    let bar = gtk4::ProgressBar::new();
                    set_bar_state(&bar, &dl);
                    col.append(&bar);
                    let cancel = Button::with_label(tr("action.cancel"));
                    {
                        let id = pack.id;
                        cancel.connect_clicked(move |_| stt::cancel_download(id));
                    }
                    col.append(&cancel);
                }
            }
            card.append(&col);
        } else if installed {
            let del = Button::with_label(tr("action.delete"));
            {
                let state = state.clone();
                let id = pack.id;
                connect_download_delete(&del, move || {
                    if let Some(data_dir) = state.db_path.parent()
                        && let Some(pack) = stt::GPU_PACKS.iter().find(|p| p.id == id)
                    {
                        return stt::delete_gpu_pack(data_dir, pack);
                    }
                    Ok(())
                });
            }
            card.append(&del);
        } else {
            let dl_btn = Button::with_label(tr("action.download"));
            {
                let state = state.clone();
                let id = pack.id;
                dl_btn.connect_clicked(move |_| {
                    let data_dir = state
                        .db_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    stt::start_gpu_download(data_dir, id);
                });
            }
            card.append(&dl_btn);
            append_remove_incomplete(&card, state, pack.id);
        }
        center_controls(&card);
        container.append(&card);
    }
}

/// Needle engine action cell: progress while downloading, Delete
/// when installed, Download otherwise. Rebuilt on the same 500 ms
/// cadence as the pack lists so progress just appears.
fn refresh_needle_action(container: &GtkBox, state: &Rc<AppState>) {
    use crate::stt;
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let data_dir = state
        .db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    if let Some(dl) = stt::download_state(stt::NEEDLE_ENGINE_ID) {
        let col = GtkBox::new(Orientation::Vertical, 4);
        match &dl.phase {
            stt::DlPhase::Failed(e) => {
                fill_failed_download(&col, state, stt::NEEDLE_ENGINE_ID, e, |dir, _| {
                    stt::start_needle_download(dir)
                });
            }
            _ => {
                let bar = gtk4::ProgressBar::new();
                set_bar_state(&bar, &dl);
                col.append(&bar);
                let cancel = Button::with_label(tr("action.cancel"));
                cancel.connect_clicked(move |_| stt::cancel_download(stt::NEEDLE_ENGINE_ID));
                col.append(&cancel);
            }
        }
        container.append(&col);
    } else if stt::needle_installed(&data_dir) {
        let del = Button::with_label(tr("action.delete"));
        {
            let state = state.clone();
            connect_download_delete(&del, move || {
                if let Some(data_dir) = state.db_path.parent() {
                    return stt::delete_needle_pack(data_dir);
                }
                Ok(())
            });
        }
        container.append(&del);
    } else {
        let dl_btn = Button::with_label(tr("action.download"));
        {
            let state = state.clone();
            dl_btn.connect_clicked(move |_| {
                let data_dir = state
                    .db_path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_default();
                stt::start_needle_download(data_dir);
            });
        }
        container.append(&dl_btn);
        append_remove_incomplete(container, state, stt::NEEDLE_ENGINE_ID);
    }
}

/// Refresh visible GPU progress bars from live download states.
fn update_gpu_progress(container: &GtkBox) {
    use crate::stt;
    let mut child = container.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        let Ok(card) = c.downcast::<GtkBox>() else {
            continue;
        };
        let Some(dl) = stt::download_state(&card.widget_name()) else {
            continue;
        };
        let mut inner = card.first_child();
        while let Some(w) = inner {
            inner = w.next_sibling();
            if let Ok(col) = w.clone().downcast::<GtkBox>() {
                let mut leaf = col.first_child();
                while let Some(l) = leaf {
                    leaf = l.next_sibling();
                    if let Ok(bar) = l.downcast::<gtk4::ProgressBar>() {
                        set_bar_state(&bar, &dl);
                    }
                }
            }
        }
    }
}

/// Transcription language options for the currently selected
/// model: "auto" + family list (whisper: full upstream list;
/// parakeet: per-model list), except Cohere which has no
/// auto-detect and offers its 14 codes only.
/// Language list follows the local configuration, plus whether the
/// dropdown locks (single-language model: greyed out, fixed).
/// Whisper and Whistle take a language (auto supported). Sherpa
/// servers take none, so auto on a multilingual sherpa model means
/// "model decides" (mechanically identical to any selection, but
/// the user's working choice); single-language ones lock. Cohere
/// requires an explicit language.
struct SttLang {
    opts: Vec<String>,
    locked: bool,
}

impl SttLang {
    fn select_saved(&mut self, saved: &str) -> u32 {
        if self.locked {
            return 0;
        }
        if let Some(index) = self.opts.iter().position(|option| option == saved) {
            return index as u32;
        }
        if saved.is_empty() || saved.contains('\0') {
            return gtk4::INVALID_LIST_POSITION;
        }
        // Remote chain entries share this choice even when the local model
        // does not offer it. Keep it selectable until the user changes it.
        self.opts.push(saved.to_string());
        (self.opts.len() - 1) as u32
    }
}

fn stt_lang(state: &Rc<AppState>) -> SttLang {
    use crate::settings::LocalSttProvider;
    use crate::stt;
    let s = state.settings.borrow();
    // Language follows the local configuration (remotes take raw
    // codes; the dropdown keeps the local lists).
    let model_id: &str = match s.stt.local_provider {
        LocalSttProvider::OpenAi => {
            let mut v = vec!["auto".to_string()];
            v.extend(stt::WHISPER_LANGS.iter().map(|l| l.to_string()));
            return SttLang {
                opts: v,
                locked: false,
            };
        }
        LocalSttProvider::Nvidia => &s.stt.parakeet_model,
        LocalSttProvider::Bark => &s.stt.bark_model,
        LocalSttProvider::Qwen => &s.stt.qwen_model,
        LocalSttProvider::Oruk => "orukeet-v0.1.0",
        LocalSttProvider::Cohere => "cohere-transcribe-03-2026",
        LocalSttProvider::Whistle => {
            let mut v = vec!["auto".to_string()];
            v.extend(stt::WHISTLE_LANGS.iter().map(|l| l.to_string()));
            return SttLang {
                opts: v,
                locked: false,
            };
        }
    };
    let langs: Vec<String> = stt::model_languages(model_id)
        .iter()
        .map(|l| l.to_string())
        .collect();
    if langs.len() == 1 {
        return SttLang {
            opts: langs,
            locked: true,
        };
    }
    let mut v = Vec::new();
    if s.stt.local_provider != LocalSttProvider::Cohere {
        v.push("auto".to_string());
    }
    v.extend(langs);
    SttLang {
        opts: v,
        locked: false,
    }
}

/// Shared handles of the STT remote form (mirrors LmForm).
#[derive(Clone)]
struct SttForm {
    expander: gtk4::Expander,
    name_e: Entry,
    url_e: Entry,
    model_e: Entry,
    key_e: Entry,
    stream_sw: Switch,
    stream_intent: Rc<RefCell<bool>>,
    sh_key_e: Entry,
    provider_dd: DropDown,
    kind_dd: DropDown,
    add_btn: Button,
    cancel_btn: Button,
    editing: Rc<RefCell<Option<String>>>,
    /// Destination of the key prefilled by Edit (see [`SttDraft`]).
    bound: Rc<RefCell<Option<String>>>,
}

/// The model on-device speech uses, if it is downloaded.
fn local_model(state: &AppState) -> Option<&'static crate::stt::ModelEntry> {
    let id = crate::provider_test::local_model_id(&state.settings.borrow().stt);
    crate::stt::find_model(&id).filter(|model| crate::stt::is_installed(&data_dir(state), model))
}

fn local_model_line(state: &AppState) -> String {
    match local_model(state) {
        Some(model) => trf("stt.local.using", &[("model", model.name)]),
        None => tr("home.svc.nomodel").to_string(),
    }
}

/// What runs the model on this computer, when there is a choice.
fn local_engine(stt: &crate::settings::SttSettings) -> Option<&'static str> {
    use crate::settings::*;
    Some(match stt.local_provider {
        LocalSttProvider::OpenAi => match stt.gpu_backend {
            GpuBackendSetting::Cpu => "CPU",
            GpuBackendSetting::Cuda => "CUDA",
            GpuBackendSetting::Vulkan => "Vulkan",
        },
        LocalSttProvider::Oruk | LocalSttProvider::Nvidia | LocalSttProvider::Bark => {
            match stt.sherpa_backend {
                SherpaBackendSetting::Cpu => "CPU",
                SherpaBackendSetting::Cuda => "CUDA",
            }
        }
        LocalSttProvider::Qwen => match stt.qwen_backend {
            QwenBackendSetting::Transformers => "Transformers",
            QwenBackendSetting::Vllm => "vLLM",
        },
        LocalSttProvider::Whistle => "Needle",
        LocalSttProvider::Cohere => return None,
    })
}

const CHAIN_NUMBER_WIDTH: i32 = 26;

/// Which one is tried first, second…
fn chain_number(pos: usize) -> Label {
    let number = Label::new(Some(&(pos + 1).to_string()));
    number.add_css_class("chain-number");
    number.set_xalign(0.0);
    number.set_width_request(CHAIN_NUMBER_WIDTH);
    number
}

fn dim_when_off(row: &GtkBox, switch: &Switch) {
    let row = row.downgrade();
    let update = move |switch: &Switch| {
        if let Some(row) = row.upgrade() {
            if switch.is_active() {
                row.remove_css_class("off");
            } else {
                row.add_css_class("off");
            }
        }
    };
    update(switch);
    switch.connect_active_notify(update);
}

/// STT chain list. Local rows toggle only (configuration lives in
/// the pills/models below); remote rows edit/remove/move.
fn fill_stt_chain(list: &GtkBox, state: &Rc<AppState>, form: &SttForm, add_local: &Button) {
    use crate::settings::SttEntryKind;
    // Single local option: button hides while one exists.
    add_local.set_visible(
        !state
            .settings
            .borrow()
            .stt
            .entries
            .iter()
            .any(|e| matches!(e.kind, SttEntryKind::Local)),
    );
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let entries = state.settings.borrow().stt.entries.clone();
    if entries.is_empty() {
        let l = Label::new(Some(tr("lm.list.empty")));
        l.add_css_class("dim");
        l.set_xalign(0.0);
        l.set_wrap(true);
        list.append(&l);
        return;
    }
    let compact = list.has_css_class("stacked");
    for (pos, entry) in entries.iter().enumerate() {
        let card = GtkBox::new(Orientation::Vertical, 6);
        card.add_css_class("setting-row");
        let header = GtkBox::new(Orientation::Horizontal, 16);
        card.append(&header);
        header.append(&chain_number(pos));
        let info = GtkBox::new(Orientation::Vertical, 2);
        info.set_hexpand(true);
        let name = Label::new(Some(&entry.name));
        name.add_css_class("row-label");
        name.set_xalign(0.0);
        name.set_wrap(true);
        name.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        info.append(&name);
        let summary = if matches!(entry.kind, SttEntryKind::Local) {
            local_model_line(state)
        } else {
            entry.summary()
        };
        let sub = Label::new(Some(&summary));
        sub.add_css_class("dim");
        sub.set_xalign(0.0);
        sub.set_wrap(true);
        sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        info.append(&sub);
        header.append(&info);
        let sw = Switch::new();
        sw.set_active(entry.enabled);
        dim_when_off(&card, &sw);
        sw.update_property(&[gtk4::accessible::Property::Label(&entry.name)]);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            let id = entry.id.clone();
            sw.connect_state_set(move |_, active| {
                if let Some(e) = state
                    .settings
                    .borrow_mut()
                    .stt
                    .entries
                    .iter_mut()
                    .find(|e| e.id == id)
                {
                    e.enabled = active;
                }
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        let actions = GtkBox::new(Orientation::Horizontal, 6);
        actions.add_css_class("link-buttons");
        if compact {
            actions.set_margin_start(CHAIN_NUMBER_WIDTH + 16);
            card.append(&actions);
        } else {
            header.append(&actions);
        }
        header.append(&sw);
        let (test_status, test_btn, test_row) =
            TestRow::new(&format!("{} — {}", tr("action.test"), entry.name));
        actions.append(&test_btn);
        for (label, delta) in [("↑", -1isize), ("↓", 1isize)] {
            let btn = Button::with_label(label);
            btn.set_tooltip_text(Some(tr(if delta < 0 {
                "action.moveup"
            } else {
                "action.movedown"
            })));
            btn.update_property(&[gtk4::accessible::Property::Label(tr(if delta < 0 {
                "action.moveup"
            } else {
                "action.movedown"
            }))]);
            btn.set_sensitive(if delta < 0 {
                pos > 0
            } else {
                pos + 1 < entries.len()
            });
            btn.set_valign(gtk4::Align::Center);
            // A single entry has nothing to reorder; hide instead of showing dead buttons.
            btn.set_visible(entries.len() > 1);
            {
                let state = state.clone();
                let list = list.clone();
                let form = form.clone();
                let alb = add_local.clone();
                btn.connect_clicked(move |_| {
                    let mut st = state.settings.borrow_mut();
                    let entries = &mut st.stt.entries;
                    let other = pos as isize + delta;
                    if other >= 0 && (other as usize) < entries.len() && (other as usize) != pos {
                        entries.swap(pos, other as usize);
                    }
                    drop(st);
                    persist_prefs(state.clone())();
                    fill_stt_chain(&list, &state, &form, &alb);
                });
            }
            actions.append(&btn);
        }
        let menu = gtk4::Popover::new();
        let items = GtkBox::new(Orientation::Vertical, 2);
        // Edit only for remotes (local config lives below).
        if !matches!(entry.kind, SttEntryKind::Local) {
            {
                let state = state.clone();
                let form = form.clone();
                let id = entry.id.clone();
                super::app::menu_item(&menu, &items, tr("action.edit"), move || {
                    let entry = state
                        .settings
                        .borrow()
                        .stt
                        .entries
                        .iter()
                        .find(|e| e.id == id)
                        .cloned();
                    let Some(e) = entry else {
                        return;
                    };
                    // Unbind first: the refills below must not clear keys.
                    *form.bound.borrow_mut() = None;
                    form.expander.set_expanded(true);
                    form.name_e.grab_focus();
                    form.name_e.set_text(&e.name);
                    form.url_e.set_text(&e.url);
                    form.model_e.set_text(&e.model);
                    *form.stream_intent.borrow_mut() = e.streaming;
                    {
                        let ws = crate::transcribe::is_ws_url(e.url.trim_start());
                        form.stream_sw.set_sensitive(ws);
                        form.stream_sw.set_active(e.streaming && ws);
                    }
                    form.provider_dd.set_selected(
                        STT_CLOUD_PROVIDERS
                            .iter()
                            .position(|p| *p == e.provider)
                            .unwrap_or(0) as u32,
                    );
                    form.kind_dd.set_selected(match e.kind {
                        SttEntryKind::Cloud => 1,
                        _ => 0,
                    });
                    // Keys last: they bind to the destination filled above.
                    // The key only fills the field of its own kind.
                    let cloud = matches!(e.kind, SttEntryKind::Cloud);
                    form.key_e.set_text(if cloud { &e.api_key } else { "" });
                    form.sh_key_e.set_text(if cloud { "" } else { &e.api_key });
                    form.add_btn.set_label(tr("action.save"));
                    form.cancel_btn.set_visible(true);
                    *form.editing.borrow_mut() = Some(id.clone());
                    // From here on, a vendor or server change drops the key.
                    *form.bound.borrow_mut() = Some(crate::provider_test::stt_destination(&e));
                });
            }
        }
        // The last one stays: without engines nothing can be dictated.
        if entries.len() > 1 {
            let state = state.clone();
            let list = list.clone();
            let form = form.clone();
            let alb = add_local.clone();
            let id = entry.id.clone();
            let remove = move || {
                state
                    .settings
                    .borrow_mut()
                    .stt
                    .entries
                    .retain(|e| e.id != id);
                persist_prefs(state.clone())();
                fill_stt_chain(&list, &state, &form, &alb);
            };
            let from = card.downgrade();
            let remove = Rc::new(remove);
            super::app::menu_item(&menu, &items, tr("action.remove"), move || {
                let Some(from) = from.upgrade() else { return };
                let remove = remove.clone();
                super::app::confirm(
                    &from,
                    tr("confirm.engine.title"),
                    tr("confirm.engine.body"),
                    tr("action.remove"),
                    move || remove(),
                );
            })
            .add_css_class("destructive-action");
        }
        if items.first_child().is_some() {
            menu.set_child(Some(&items));
            let more = gtk4::MenuButton::new();
            more.set_icon_name("view-more-symbolic");
            more.set_popover(Some(&menu));
            let label = format!("{} — {}", tr("home.more"), entry.name);
            more.set_tooltip_text(Some(tr("home.more")));
            more.update_property(&[gtk4::accessible::Property::Label(&label)]);
            more.set_valign(gtk4::Align::Center);
            actions.append(&more);
        }
        // Every entry is tested through dictation's routing. Local
        // entries read the live local configuration at click time.
        test_row.reset(crate::provider_test::stt_blocker(entry));
        // Local configuration the shown/running result belongs to.
        let seen = Rc::new(RefCell::new(crate::provider_test::local_config(
            &state.settings.borrow().stt,
        )));
        if matches!(entry.kind, SttEntryKind::Local) {
            // The local configuration lives in the pills, model list and
            // runtime pickers below: any change there drops a shown or
            // running result. Polled like the model list; ends with the row.
            // The poll also keeps the name of the model in use current.
            let state = state.clone();
            let row = test_row.clone();
            let sub = sub.downgrade();
            let seen = seen.clone();
            gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                let Some(sub) = sub.upgrade() else {
                    return gtk4::glib::ControlFlow::Break;
                };
                sub.set_text(&local_model_line(&state));
                let now = crate::provider_test::local_config(&state.settings.borrow().stt);
                if now != *seen.borrow() {
                    *seen.borrow_mut() = now;
                    row.reset(None);
                }
                gtk4::glib::ControlFlow::Continue
            });
        }
        {
            let state = state.clone();
            let entry = entry.clone();
            test_btn.connect_clicked(move |_| {
                let settings = state.settings.borrow().stt.clone();
                // A test started after a change belongs to the new config,
                // so the next poll must not drop its result.
                *seen.borrow_mut() = crate::provider_test::local_config(&settings);
                let data_dir = data_dir(&state);
                let entry = entry.clone();
                test_row
                    .start(move || crate::provider_test::probe_stt(&entry, &settings, &data_dir));
            });
        }
        test_status.set_margin_start(CHAIN_NUMBER_WIDTH + 16);
        card.append(&test_status);
        list.append(&card);
    }
}

/// Servers row liveness: status text + Stop iff one runs, else
/// Cold start (greyed out without an enabled local option). Called
/// from the page refresh and from a 2 s poll (the service owns the
/// servers, the GUI only reads the pidfile).
fn refresh_server_widgets(state: &Rc<AppState>, status: &Label, stop: &Button, cold: &Button) {
    let s = state.settings.borrow();
    let local_on = s
        .stt
        .entries
        .iter()
        .any(|e| matches!(e.kind, crate::settings::SttEntryKind::Local) && e.enabled);
    let data_dir = state
        .db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let running = {
        let net = crate::transcribe::server_net(&s.stt);
        crate::transcribe::server_status(&data_dir, &net)
    };
    if running.is_empty() {
        status.set_text(tr("server.none"));
    } else {
        let names: Vec<String> = running
            .iter()
            .map(|(n, managed)| {
                if *managed {
                    n.clone()
                } else {
                    format!("{n} ({})", tr("server.external"))
                }
            })
            .collect();
        status.set_text(&format!("{}: {}", tr("server.running"), names.join(", ")));
    }
    // Stop only kills what we supervise (never a foreign process);
    // Cold start hides while anything answers (ensure would just
    // reuse it anyway).
    let any_managed = running.iter().any(|(_, managed)| *managed);
    stop.set_visible(any_managed);
    cold.set_visible(running.is_empty());
    cold.set_sensitive(local_on && state.service_alive.get());
    stop.set_sensitive(state.service_alive.get());
    cold.set_tooltip_text(if local_on {
        None
    } else {
        Some(tr("coldstart.tip.disabled"))
    });
}

/// The speech page: engines and models, and beside them the language and
/// what runs on this computer.
fn stt_page(state: &Rc<AppState>) -> libadwaita::BreakpointBin {
    let root = GtkBox::new(Orientation::Vertical, 12);
    root.add_css_class("page");
    root.add_css_class("provider-page");

    // ---- Engine: whisper / parakeet / cloud / self-hosted ----
    // Section visibility refreshes on engine change; the holder is
    // filled after all cards exist (handler below runs later).
    let refresh_holder: RefreshHolder = Rc::new(std::cell::RefCell::new(None));
    // ---- Engines chain: one local option at most (toggle) plus
    // ordered remote options (self-hosted / cloud). First enabled
    // entry wins, failures fall through.
    let (card, rows) = group("");
    // The title of the page says what this is.
    if let Some(heading) = card.first_child() {
        card.remove(&heading);
    }
    card.remove_css_class("settings-group");
    let note = Label::new(Some(tr("stt.chain.note")));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.add_css_class("dim");
    rows.append(&note);
    let chain_list = row_list();
    chain_list.add_css_class("chain");
    rows.append(&chain_list);
    // Add row: local button (iff absent) + remote form.
    let add_local_btn = Button::with_label(tr("stt.local.add"));
    rows.append(&add_local_btn);
    let remote_expander = gtk4::Expander::new(Some(tr("stt.remote.add")));
    remote_expander.set_widget_name("remote-engine-form");
    remote_expander.add_css_class("add-expander");
    let remote_rows = GtkBox::new(Orientation::Vertical, 12);
    remote_rows.set_margin_top(12);
    remote_expander.set_child(Some(&remote_rows));
    rows.append(&remote_expander);
    // Remote form: kind picker + provider/url/model/key + Add/Save.
    let kind_dd = DropDown::new(
        Some(StringList::new(&[
            tr("opt.selfhostedserver"),
            tr("opt.cloud"),
        ])),
        None::<gtk4::Expression>,
    );
    kind_dd.set_valign(gtk4::Align::Center);
    {
        let (b, _) = row(tr("row.lmtype"));
        b.append(&kind_dd);
        remote_rows.append(&b);
    }
    let name_e = Entry::new();
    let url_e = Entry::new();
    let model_e = Entry::new();
    let key_e = Entry::new();
    let sh_key_e = Entry::new();
    let stream_sw = Switch::new();
    // Streaming intent (user's choice) vs display: the toggle shows
    // intent && ws-url, so http(s) reads off. Guard silences the
    // handler on programmatic flips.
    let stream_intent = Rc::new(RefCell::new(true));
    let stream_guard = Rc::new(RefCell::new(false));
    let provider_dd = DropDown::new(
        Some(StringList::new(&[
            "OpenAI", "Groq", "Mistral", "Gemini", "Deepgram",
        ])),
        None::<gtk4::Expression>,
    );
    for e in [&name_e, &url_e, &model_e, &key_e, &sh_key_e] {
        e.set_hexpand(true);
    }
    key_e.set_visibility(false);
    url_e.set_text("http://localhost:8000");
    url_e.connect_changed(|entry| entry.remove_css_class("error"));
    {
        let (b, _) = row(tr("row.name"));
        b.append(&name_e);
        remote_rows.append(&b);
    }
    let cloud_box = GtkBox::new(Orientation::Vertical, 8);
    {
        let (b, _) = row(tr("row.provider"));
        b.append(&provider_dd);
        cloud_box.append(&b);
        let (b, _) = row(tr("row.model"));
        b.append(&model_e);
        cloud_box.append(&b);
        let (b, _) = row(tr("row.apikey"));
        b.append(&key_e);
        cloud_box.append(&b);
    }
    remote_rows.append(&cloud_box);
    let url_box = GtkBox::new(Orientation::Vertical, 8);
    {
        let (b, _) = row(tr("row.serverurl"));
        b.append(&url_e);
        url_box.append(&b);
        let (b, _) = row(tr("row.apikey"));
        b.append(&sh_key_e);
        sh_key_e.set_visibility(false);
        url_box.append(&b);
        {
            let note = Label::new(Some(tr("stt.selfhost.key.note")));
            note.add_css_class("dim");
            note.set_xalign(0.0);
            note.set_wrap(true);
            url_box.append(&note);
        }
        let (b, _) = row(tr("row.streaming"));
        b.append(&stream_sw);
        stream_sw.set_valign(gtk4::Align::Center);
        stream_sw.set_active(true);
        url_box.append(&b);
        {
            let note = Label::new(Some(tr("stt.selfhost.stream.note")));
            note.add_css_class("dim");
            note.set_xalign(0.0);
            note.set_wrap(true);
            url_box.append(&note);
        }
    }
    remote_rows.append(&url_box);
    // Draft Test above Add/Save: verify before committing.
    let (stt_draft_status, stt_draft_btn, stt_draft_row) =
        TestRow::new(tr("action.test.draft.stt"));
    remote_rows.append(&stt_draft_status);
    let add_btn = Button::with_label(tr("stt.remote.add"));
    add_btn.add_css_class("suggested-action");
    let cancel_btn = Button::with_label(tr("action.cancel"));
    cancel_btn.set_visible(false);
    {
        let brow = GtkBox::new(Orientation::Horizontal, 8);
        brow.set_halign(gtk4::Align::End);
        brow.append(&stt_draft_btn);
        brow.append(&cancel_btn);
        brow.append(&add_btn);
        remote_rows.append(&brow);
    }
    root.append(&card);

    let form = SttForm {
        expander: remote_expander.clone(),
        name_e: name_e.clone(),
        url_e: url_e.clone(),
        model_e: model_e.clone(),
        key_e: key_e.clone(),
        stream_sw: stream_sw.clone(),
        stream_intent: stream_intent.clone(),
        sh_key_e: sh_key_e.clone(),
        provider_dd: provider_dd.clone(),
        kind_dd: kind_dd.clone(),
        add_btn: add_btn.clone(),
        cancel_btn: cancel_btn.clone(),
        editing: Rc::new(RefCell::new(None)),
        bound: Rc::new(RefCell::new(None)),
    };
    let draft = SttDraft {
        kind_dd: kind_dd.downgrade(),
        provider_dd: provider_dd.downgrade(),
        url_e: url_e.downgrade(),
        model_e: model_e.downgrade(),
        key_e: key_e.downgrade(),
        sh_key_e: sh_key_e.downgrade(),
        stream_intent: stream_intent.clone(),
        bound: form.bound.clone(),
    };
    fill_stt_chain(&chain_list, state, &form, &add_local_btn);
    {
        // Local option (at most one): appends + refills with form.
        let state = state.clone();
        let list = chain_list.clone();
        let form = form.clone();
        let alb0 = add_local_btn.clone();
        let alb0b = alb0.clone();
        alb0.connect_clicked(move |_| {
            {
                let mut lm = state.settings.borrow_mut();
                if !lm
                    .stt
                    .entries
                    .iter()
                    .any(|e| matches!(e.kind, crate::settings::SttEntryKind::Local))
                {
                    lm.stt.entries.push(crate::settings::SttChainEntry {
                        id: "stt-local".to_string(),
                        name: "Local".to_string(),
                        kind: crate::settings::SttEntryKind::Local,
                        enabled: true,
                        provider: String::new(),
                        url: String::new(),
                        model: String::new(),
                        api_key: String::new(),
                        streaming: true,
                    });
                }
            }
            persist_prefs(state.clone())();
            fill_stt_chain(&list, &state, &form, &alb0b);
        });
    }
    {
        let cbx = cloud_box.clone();
        let ubx = url_box.clone();
        kind_dd.connect_selected_notify(move |d| {
            cbx.set_visible(d.selected() == 1);
            ubx.set_visible(d.selected() == 0);
        });
        cloud_box.set_visible(false);
    }
    {
        // Streaming toggle only applies to ws:// URLs (sherpa
        // protocol). http(s) always uses request/response, so the
        // toggle reads off there while intent is remembered.
        let sw = stream_sw.clone();
        let intent = stream_intent.clone();
        let guard = stream_guard.clone();
        let intent2 = intent.clone();
        let guard2 = guard.clone();
        let sync = move |url: &str| {
            let ws = crate::transcribe::is_ws_url(url.trim_start());
            sw.set_sensitive(ws);
            *guard.borrow_mut() = true;
            sw.set_active(*intent.borrow() && ws);
            *guard.borrow_mut() = false;
        };
        sync(&url_e.text());
        url_e.connect_changed(move |e| sync(&e.text()));
        stream_sw.connect_state_set(move |_, active| {
            if !*guard2.borrow() {
                *intent2.borrow_mut() = active;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    {
        // Cancel: drop the edit, reset the form.
        let form = form.clone();
        let cb = form.cancel_btn.clone();
        cb.connect_clicked(move |_| {
            *form.editing.borrow_mut() = None;
            *form.bound.borrow_mut() = None;
            form.add_btn.set_label(tr("stt.remote.add"));
            form.cancel_btn.set_visible(false);
            form.name_e.set_text("");
            form.key_e.set_text("");
            form.sh_key_e.set_text("");
            *form.stream_intent.borrow_mut() = true;
            form.stream_sw.set_active(false);
            form.url_e.set_text("http://localhost:8000");
            form.model_e.set_text("");
            form.provider_dd.set_selected(0);
            form.kind_dd.set_selected(0);
        });
    }
    {
        let state = state.clone();
        let list = chain_list.clone();
        let ab = form.add_btn.clone();
        let ab_inner = ab.clone();
        let cb = form.cancel_btn.clone();
        let form = form.clone();
        let alb1 = add_local_btn.clone();
        let draft = draft.clone();
        ab.connect_clicked(move |_| {
            let Some(mut entry) = draft.bound_entry() else {
                return;
            };
            let cloud = form.kind_dd.selected() == 1;
            if cloud && (entry.model.is_empty() || entry.api_key.trim().is_empty()) {
                super::app::toast(&form.add_btn, tr("stt.required"));
                return;
            }
            if !cloud && !valid_server_url(&entry.url, true) {
                form.url_e.add_css_class("error");
                super::app::toast(&form.add_btn, tr("form.badurl"));
                return;
            }
            entry.name = form.name_e.text().to_string();
            if entry.name.trim().is_empty() {
                entry.name = if cloud {
                    format!("{} ({})", entry.provider, entry.model)
                } else {
                    format!("Self-hosted ({})", entry.model)
                };
            }
            {
                let mut st = state.settings.borrow_mut();
                if let Some(id) = form.editing.borrow().as_ref() {
                    if let Some(e) = st.stt.entries.iter_mut().find(|e| &e.id == id) {
                        entry.id = e.id.clone();
                        entry.enabled = e.enabled;
                        *e = entry;
                    }
                } else {
                    entry.id = format!(
                        "stt-{}-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0),
                        st.stt.entries.len()
                    );
                    st.stt.entries.push(entry);
                }
            }
            *form.editing.borrow_mut() = None;
            *form.bound.borrow_mut() = None;
            ab_inner.set_label(tr("stt.remote.add"));
            cb.set_visible(false);
            form.name_e.set_text("");
            form.key_e.set_text("");
            form.sh_key_e.set_text("");
            *form.stream_intent.borrow_mut() = true;
            form.stream_sw.set_active(false);
            persist_prefs(state.clone())();
            fill_stt_chain(&list, &state, &form, &alb1);
            super::app::toast(&ab_inner, tr("feedback.saved"));
        });
    }
    {
        // Draft Test: any change to a field that defines the entry
        // (name is cosmetic) drops the result, even mid-probe, and
        // re-gates the button.
        let refresh: Rc<dyn Fn()> = Rc::new({
            let draft = draft.clone();
            let row = stt_draft_row.clone();
            move || {
                if let Some(entry) = draft.bound_entry() {
                    row.reset(crate::provider_test::stt_blocker(&entry));
                }
            }
        });
        {
            let state = state.clone();
            let draft = draft.clone();
            stt_draft_btn.connect_clicked(move |_| {
                let Some(entry) = draft.bound_entry() else {
                    return;
                };
                let settings = state.settings.borrow().stt.clone();
                let data_dir = data_dir(&state);
                stt_draft_row
                    .start(move || crate::provider_test::probe_stt(&entry, &settings, &data_dir));
            });
        }
        for entry in [&url_e, &model_e, &key_e, &sh_key_e] {
            let refresh = refresh.clone();
            entry.connect_changed(move |_| refresh());
        }
        for dd in [&kind_dd, &provider_dd] {
            let refresh = refresh.clone();
            dd.connect_selected_notify(move |_| refresh());
        }
        {
            let refresh = refresh.clone();
            stream_sw.connect_active_notify(move |_| refresh());
        }
        refresh();
    }

    // ---- Registry model list with download/delete/select ----
    // Vendor pill tabs on top (Oruk / OpenAI / NVIDIA / Qwen /
    // Cohere / Whistle): the three strongest local engines sit
    // together, mirroring OpenWhispr's local provider picker.
    // The tabs only choose which models are listed.
    let shown_vendor = Rc::new(std::cell::Cell::new(
        state.settings.borrow().stt.local_provider,
    ));
    let (local_models, rows) = group(tr("stt.models.title"));
    local_models.set_widget_name("speech-models");
    let models_heading = GtkBox::new(Orientation::Horizontal, 16);
    if let Some(title) = local_models.first_child() {
        local_models.remove(&title);
        models_heading.append(&title);
    }
    local_models.prepend(&models_heading);
    let makers: Rc<RefCell<Vec<(crate::settings::LocalSttProvider, gtk4::ToggleButton)>>> =
        Default::default();
    let maker_tabs = gtk4::FlowBox::new();
    {
        let pill_row = &maker_tabs;
        pill_row.add_css_class("maker-tabs");
        pill_row.set_max_children_per_line(7);
        pill_row.set_selection_mode(gtk4::SelectionMode::None);
        // Columns of different widths make GTK measure buttons too narrow.
        pill_row.set_homogeneous(true);
        pill_row.set_hexpand(true);
        pill_row.set_column_spacing(0);
        pill_row.set_row_spacing(0);
        models_heading.append(pill_row);
        {
            use crate::settings::LocalSttProvider as Vendor;
            let vendors = [
                (Vendor::Oruk, "Oruk"),
                (Vendor::OpenAi, "OpenAI"),
                (Vendor::Nvidia, "NVIDIA"),
                (Vendor::Qwen, "Qwen"),
                (Vendor::Bark, "Bark"),
                (Vendor::Cohere, "Cohere"),
                (Vendor::Whistle, "Whistle"),
            ];
            let current = shown_vendor.get();
            let mut first: Option<gtk4::ToggleButton> = None;
            for (vendor, name) in vendors {
                let pill = gtk4::ToggleButton::with_label(name);
                if let Some(ref f) = first {
                    pill.set_group(Some(f));
                } else {
                    first = Some(pill.clone());
                }
                pill.set_active(vendor == current);
                {
                    let shown_vendor = shown_vendor.clone();
                    let refresh_holder = refresh_holder.clone();
                    pill.connect_toggled(move |p| {
                        if !p.is_active() {
                            return;
                        }
                        shown_vendor.set(vendor);
                        // Lists the models and engines of this vendor.
                        if let Some(r) = refresh_holder.borrow().as_ref() {
                            r();
                        }
                    });
                }
                // The button takes the focus, not its slot.
                let slot = gtk4::FlowBoxChild::new();
                slot.set_focusable(false);
                slot.set_child(Some(&pill));
                pill_row.append(&slot);
                makers.borrow_mut().push((vendor, pill));
            }
        }
    }
    let list = row_list();
    rows.append(&list);
    root.append(&local_models);
    let fill_models: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let list = list.clone();
        let shown_vendor = shown_vendor.clone();
        let refresh_holder = std::rc::Rc::downgrade(&refresh_holder);
        move || {
            if let Some(refresh_holder) = refresh_holder.upgrade() {
                fill_stt_models(&list, &state, shown_vendor.get(), &refresh_holder);
            }
        }
    });
    fill_models();
    {
        let fill_models = fill_models.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            fill_models();
            gtk4::glib::ControlFlow::Continue
        });
    }

    // ---- Runtimes: whisper packs (+ backend picker) for the OpenAI
    // vendor, Sherpa packs for Oruk / NVIDIA / Bark, Needle for
    // Whistle, and a managed Python runtime for Qwen.
    let (card, _rows) = group(tr("stt.gpu.title"));
    let whisper_box = GtkBox::new(Orientation::Vertical, 8);
    _rows.append(&whisper_box);
    let sherpa_box = GtkBox::new(Orientation::Vertical, 8);
    _rows.append(&sherpa_box);
    // Whistle brings its own engine: one binary, downloaded like a
    // pack (sha-verified), not a server runtime.
    let needle_box = GtkBox::new(Orientation::Vertical, 8);
    _rows.append(&needle_box);
    let needle_action = GtkBox::new(Orientation::Horizontal, 12);
    {
        let (b, _) = row(tr("stt.needle.engine"));
        b.append(&needle_action);
        needle_box.append(&b);
    }
    refresh_needle_action(&needle_action, state);
    let rows = whisper_box.clone();
    {
        let (b, _) = row(tr("stt.gpu.backend"));
        let backend = DropDown::new(
            Some(StringList::new(&[
                tr("stt.gpu.cpu"),
                tr("stt.gpu.cuda"),
                tr("stt.gpu.vulkan"),
            ])),
            None::<gtk4::Expression>,
        );
        {
            use crate::settings::GpuBackendSetting;
            let sel = match state.settings.borrow().stt.gpu_backend {
                GpuBackendSetting::Cpu => 0,
                GpuBackendSetting::Cuda => 1,
                GpuBackendSetting::Vulkan => 2,
            };
            backend.set_selected(sel);
        }
        {
            let state = state.clone();
            backend.connect_selected_notify(move |d| {
                use crate::settings::GpuBackendSetting;
                {
                    let mut s = state.settings.borrow_mut();
                    s.stt.gpu_backend = match d.selected() {
                        1 => GpuBackendSetting::Cuda,
                        2 => GpuBackendSetting::Vulkan,
                        _ => GpuBackendSetting::Cpu,
                    };
                }
                persist_prefs(state.clone())();
            });
        }
        b.append(&backend);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("stt.gpu.recommend"));
        let det = crate::stt::detect_gpu();
        let detail = trf(
            "stt.gpu.detected",
            &[
                ("gpu", det.nvidia_gpu.as_deref().unwrap_or(tr("opt.none"))),
                (
                    "vulkan",
                    tr(if det.vulkan_tools {
                        "opt.yes"
                    } else {
                        "opt.no"
                    }),
                ),
            ],
        );
        let advice = crate::i18n::backend_text(crate::stt::gpu_recommendation(&det));
        let l = Label::new(Some(&format!("{advice}\n{detail}")));
        l.add_css_class("dim");
        l.set_xalign(0.0);
        l.set_wrap(true);
        b.append(&l);
        rows.append(&b);
    }
    let gpu_list = row_list();
    rows.append(&gpu_list);
    {
        // Sherpa runtime backend: CPU everywhere, CUDA where the box
        // has it. Manual choice, never auto-switched.
        let (b, _) = row(tr("stt.sherpa.backend"));
        let backend = DropDown::new(
            Some(StringList::new(&[
                tr("stt.sherpa.cpu"),
                tr("stt.sherpa.cuda"),
            ])),
            None::<gtk4::Expression>,
        );
        {
            use crate::settings::SherpaBackendSetting;
            backend.set_selected(match state.settings.borrow().stt.sherpa_backend {
                SherpaBackendSetting::Cpu => 0,
                SherpaBackendSetting::Cuda => 1,
            });
        }
        {
            let state = state.clone();
            backend.connect_selected_notify(move |d| {
                use crate::settings::SherpaBackendSetting;
                state.settings.borrow_mut().stt.sherpa_backend = match d.selected() {
                    1 => SherpaBackendSetting::Cuda,
                    _ => SherpaBackendSetting::Cpu,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&backend);
        sherpa_box.append(&b);
    }
    let sherpa_list = row_list();
    sherpa_box.append(&sherpa_list);
    // Qwen brings a Python sidecar, not a native server: one managed
    // Python 3.12 env per backend (transformers / vLLM), provisioned
    // like a pack.
    let qwen_box = GtkBox::new(Orientation::Vertical, 8);
    _rows.append(&qwen_box);
    {
        // Qwen runtime backend: transformers decodes offline on CPU
        // or GPU; vLLM needs an NVIDIA GPU and adds live streaming.
        // Manual choice, never auto-switched.
        let (b, _) = row(tr("stt.qwen.backend"));
        let backend = DropDown::new(
            Some(StringList::new(&[
                tr("stt.qwen.transformers"),
                tr("stt.qwen.vllm"),
            ])),
            None::<gtk4::Expression>,
        );
        {
            use crate::settings::QwenBackendSetting;
            backend.set_selected(match state.settings.borrow().stt.qwen_backend {
                QwenBackendSetting::Transformers => 0,
                QwenBackendSetting::Vllm => 1,
            });
        }
        {
            let state = state.clone();
            backend.connect_selected_notify(move |d| {
                use crate::settings::QwenBackendSetting;
                state.settings.borrow_mut().stt.qwen_backend = match d.selected() {
                    1 => QwenBackendSetting::Vllm,
                    _ => QwenBackendSetting::Transformers,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&backend);
        qwen_box.append(&b);
    }
    {
        // vLLM GPU footprint preset (vLLM only; transformers ignores
        // it): vLLM preallocates its whole share eagerly, so the
        // preset picks how much VRAM the streaming server may hold.
        // Changing it respawns the server via the server key.
        // Compact fits the 0.6B model only.
        let (b, _) = row(tr("stt.qwen.vram"));
        let vram = DropDown::new(
            Some(StringList::new(&[
                tr("stt.qwen.vram.compact"),
                tr("stt.qwen.vram.balanced"),
                tr("stt.qwen.vram.large"),
            ])),
            None::<gtk4::Expression>,
        );
        {
            use crate::settings::QwenVramSetting;
            vram.set_selected(match state.settings.borrow().stt.qwen_vram {
                QwenVramSetting::Compact => 0,
                QwenVramSetting::Balanced => 1,
                QwenVramSetting::Large => 2,
            });
        }
        {
            let state = state.clone();
            vram.connect_selected_notify(move |d| {
                use crate::settings::QwenVramSetting;
                state.settings.borrow_mut().stt.qwen_vram = match d.selected() {
                    0 => QwenVramSetting::Compact,
                    2 => QwenVramSetting::Large,
                    _ => QwenVramSetting::Balanced,
                };
                persist_prefs(state.clone())();
            });
        }
        b.append(&vram);
        qwen_box.append(&b);
    }
    let qwen_list = row_list();
    qwen_box.append(&qwen_list);
    let gpu_card = append_collapsible(&root, &card, tr("stt.gpu.title"));
    gpu_card.set_widget_name("speech-engines");
    fill_gpu_packs(&gpu_list, state);
    {
        let state = state.clone();
        let gpu_list = gpu_list.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            fill_gpu_packs(&gpu_list, &state);
            gtk4::glib::ControlFlow::Continue
        });
    }
    fill_sherpa_packs(&sherpa_list, state);
    {
        let state = state.clone();
        let sherpa_list = sherpa_list.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            fill_sherpa_packs(&sherpa_list, &state);
            gtk4::glib::ControlFlow::Continue
        });
    }
    fill_qwen_packs(&qwen_list, state);
    {
        let state = state.clone();
        let qwen_list = qwen_list.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            fill_qwen_packs(&qwen_list, &state);
            gtk4::glib::ControlFlow::Continue
        });
    }
    {
        let state = state.clone();
        let needle_action = needle_action.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            refresh_needle_action(&needle_action, &state);
            gtk4::glib::ControlFlow::Continue
        });
    }
    // ---- Beside the page: language and what runs here ----
    let rail = GtkBox::new(Orientation::Vertical, 0);
    // Language options follow the selected model: whisper reads the
    // full upstream list, sherpa models their own list, Cohere has
    // no auto-detect so it offers its 14 codes only. Rebuilt on every
    // visibility refresh (selection changes swap the list).
    let lang_slot = GtkBox::new(Orientation::Vertical, 0);
    let lang_note = Label::new(None);
    lang_note.add_css_class("dim");
    lang_note.set_xalign(0.0);
    lang_note.set_wrap(true);
    rail.append(&super::app_insights::rail_section(
        tr("row.language"),
        &[lang_slot.upcast_ref(), lang_note.upcast_ref()],
    ));
    let refresh_lang: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        move || {
            while let Some(child) = lang_slot.first_child() {
                lang_slot.remove(&child);
            }
            let mut lang = stt_lang(&state);
            let selected = lang.select_saved(&state.settings.borrow().stt.language);
            let opts = lang.opts;
            use gtk4::glib::{self, closure};
            let name = gtk4::ClosureExpression::new::<String>(
                &[] as &[gtk4::Expression],
                closure!(|code: gtk4::StringObject| {
                    match code.string().as_str() {
                        "auto" => tr("stt.language.detect").to_string(),
                        code => code.to_string(),
                    }
                }),
            );
            let lang_drop = DropDown::new(
                Some(StringList::new(
                    &opts.iter().map(String::as_str).collect::<Vec<_>>(),
                )),
                Some(name),
            );
            lang_drop.set_widget_name("transcription-language-picker");
            lang_drop.update_property(&[gtk4::accessible::Property::Label(tr("row.language"))]);
            lang_drop.set_selected(selected);
            lang_drop.set_sensitive(!lang.locked);
            let explain = {
                let lang_note = lang_note.clone();
                move |code: Option<&str>| {
                    let note = match code {
                        _ if lang.locked => tr("stt.lang.locked.tip"),
                        Some("auto") => tr("stt.language.auto"),
                        _ => "",
                    };
                    lang_note.set_text(note);
                    lang_note.set_visible(!note.is_empty());
                }
            };
            explain(opts.get(selected as usize).map(String::as_str));
            if !lang.locked {
                let state = state.clone();
                lang_drop.connect_selected_notify(move |d| {
                    let Some(code) = opts.get(d.selected() as usize) else {
                        return;
                    };
                    explain(Some(code));
                    state.settings.borrow_mut().stt.language.clone_from(code);
                    persist_prefs(state.clone())();
                });
            }
            lang_slot.append(&lang_drop);
        }
    });
    let running = super::app_insights::rail_text();
    let change_engine = Button::with_label(tr("stt.changeengine"));
    change_engine.add_css_class("text-link");
    change_engine.set_halign(gtk4::Align::Start);
    let here = super::app_insights::rail_section(
        tr("stt.thiscomputer"),
        &[running.upcast_ref(), change_engine.upcast_ref()],
    );
    rail.append(&here);
    change_engine.connect_clicked({
        let state = state.clone();
        let gpu_card = gpu_card.clone();
        move |_| {
            let vendor = state.settings.borrow().stt.local_provider;
            if let Some((_, maker)) = makers.borrow().iter().find(|(maker, _)| *maker == vendor) {
                maker.set_active(true);
            }
            open_section(gpu_card.upcast_ref());
        }
    });
    let refresh_here: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let change_engine = change_engine.clone();
        move || {
            let local = local_model(&state);
            let engine = local_engine(&state.settings.borrow().stt);
            change_engine.set_visible(engine.is_some());
            running.set_markup(&super::app::bold_markup(&match (local, engine) {
                (None, _) => tr("home.svc.nomodel").to_string(),
                (Some(model), None) => format!("**{}**", model.name),
                (Some(model), Some(engine)) => trf(
                    "stt.runningon",
                    &[("model", model.name), ("engine", engine)],
                ),
            }));
        }
    });
    {
        let refresh_here = refresh_here.clone();
        let weak_root = root.downgrade();
        // A download ends or another model is chosen.
        gtk4::glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            refresh_here();
            gtk4::glib::ControlFlow::Continue
        });
    }

    // ---- Voice activity (wired except live preview) ----
    let (card, rows) = group(tr("providers.capture"));
    {
        let (b, _) = row(tr("row.vad"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().stt.vad_enabled);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().stt.vad_enabled = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    spin_row(
        &rows,
        tr("row.vadthreshold"),
        state.settings.borrow().stt.vad_threshold as f64,
        0.0,
        1.0,
        0.05,
    );
    // spin_row leaves the control insensitive (display-only helper);
    // enable it: this one is wired.
    if let Some(row_box) = rows.last_child() {
        let mut child = row_box.first_child();
        while let Some(c) = child {
            if let Ok(spin) = c.clone().downcast::<SpinButton>() {
                spin.set_sensitive(true);
                let state = state.clone();
                spin.connect_value_changed(move |s| {
                    state.settings.borrow_mut().stt.vad_threshold = s.value() as f32;
                    persist_prefs(state.clone())();
                });
            }
            child = c.next_sibling();
        }
    }
    {
        let (b, _) = row(tr("row.livepreview"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().stt.live_preview);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().stt.live_preview = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    // Streaming-only: file-based engines have nothing to preview.
    {
        let note = Label::new(Some(tr("stt.live.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        rows.append(&note);
    }
    root.insert_child_after(&card, Some(&local_models));

    // ---- Servers: autostart, keep-warm, status, stop/cold-start ----
    // Only one local server runs at a time (one local
    // configuration): ensuring one stops any other. Autostart warms
    // it at service boot (only when a local option is enabled);
    // otherwise the first press records instantly while the server
    // spins up and the buffer catches up. Keep-warm stops idle
    // servers ("" = forever). Buttons reach the service through
    // one-shot DB commands (the GUI never owns the servers).
    let (card, rows) = group(tr("group.sttservers"));
    {
        let note = Label::new(Some(tr("servers.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        rows.append(&note);
    }
    {
        let (b, _) = row(tr("row.autostartserver"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().stt.auto_start_server);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().stt.auto_start_server = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    {
        let warm_opts = [tr("opt.forever"), "1m", "5m", "15m", "30m", "1h"];
        const WARM_VALUES: &[&str] = &["", "1m", "5m", "15m", "30m", "1h"];
        let (b, _) = row(tr("row.keepwarm"));
        let dd = DropDown::new(Some(StringList::new(&warm_opts)), None::<gtk4::Expression>);
        dd.set_selected(
            WARM_VALUES
                .iter()
                .position(|v| *v == state.settings.borrow().stt.keep_warm.as_str())
                .unwrap_or(0) as u32,
        );
        dd.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            dd.connect_selected_notify(move |d| {
                state.settings.borrow_mut().stt.keep_warm = WARM_VALUES
                    .get(d.selected() as usize)
                    .unwrap_or(&"")
                    .to_string();
                persist_prefs(state.clone())();
            });
        }
        b.append(&dd);
        rows.append(&b);
    }
    let (srv_status, srv_stop, srv_cold) = {
        let (b, _) = row(tr("row.serverstatus"));
        let status = Label::new(None);
        status.set_xalign(0.0);
        status.set_wrap(true);
        b.append(&status);
        let stop = Button::with_label(tr("action.stop"));
        {
            let state = state.clone();
            stop.connect_clicked(move |_| {
                let data_dir = state
                    .db_path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_default();
                // Best effort locally (no-op in the GUI process) +
                // the command the service actually obeys.
                crate::transcribe::drop_servers(&data_dir);
                super::app::notify(tr(if state.store.set_server_cmd("stop").is_ok() {
                    "server.requested"
                } else {
                    "feedback.savefailed"
                }));
            });
        }
        let cold = Button::with_label(tr("action.coldstart"));
        {
            let state = state.clone();
            cold.connect_clicked(move |_| {
                super::app::notify(tr(if state.store.set_server_cmd("start").is_ok() {
                    "server.requested"
                } else {
                    "feedback.savefailed"
                }));
            });
        }
        row_actions(&b, &[stop.upcast_ref(), cold.upcast_ref()]);
        rows.append(&b);
        (status, stop, cold)
    };
    // ---- Network subsection: one port + LAN exposure ----
    // One server runs at a time, so one port suffices: empty =
    // each engine's default, set = that port for whichever runs.
    {
        let t = Label::new(Some(tr("section.network")));
        t.add_css_class("section-title");
        t.set_xalign(0.0);
        t.set_margin_top(12);
        rows.append(&t);
    }
    {
        let note = Label::new(Some(tr("servers.net.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        rows.append(&note);
    }
    {
        let (b, _) = row(tr("row.netport"));
        let e = Entry::new();
        e.set_text(&state.settings.borrow().stt.server_port);
        e.set_placeholder_text(Some(tr("net.port.empty")));
        e.set_tooltip_text(Some(tr("net.port.tip")));
        e.set_hexpand(true);
        e.set_max_width_chars(8);
        {
            let state = state.clone();
            e.connect_changed(move |e| {
                // Digits only; anything else falls back to
                // default at resolve time anyway.
                let clean: String = e.text().chars().filter(|c| c.is_ascii_digit()).collect();
                if clean != e.text() {
                    e.set_text(&clean);
                    return;
                }
                state.settings.borrow_mut().stt.server_port = clean;
                persist_prefs(state.clone())();
            });
        }
        b.append(&e);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.lanexpose"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().stt.lan_expose);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().stt.lan_expose = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
        let note = Label::new(Some(tr("row.lanexpose.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        rows.append(&note);
    }
    append_collapsible(&root, &card, tr("group.sttservers"));
    {
        // Live status: the service owns the servers, so poll the
        // pidfile (cheap) and flip Stop/Cold-start on our own.
        let state = state.clone();
        let srv_status = srv_status.clone();
        let srv_stop = srv_stop.clone();
        let srv_cold = srv_cold.clone();
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            refresh_server_widgets(&state, &srv_status, &srv_stop, &srv_cold);
            gtk4::glib::ControlFlow::Continue
        });
    }

    // ---- Speculative streaming (whisper only, opt-in) ----
    // Background passes + local agreement while held, tail decode on
    // release. Only the whisper engine consumes this (sherpa-online
    // streams natively, everything else is after-release).
    let (card, rows) = group(tr("group.spec"));
    {
        let note = Label::new(Some(tr("spec.note")));
        note.add_css_class("warn");
        note.set_xalign(0.0);
        note.set_wrap(true);
        rows.append(&note);
    }
    {
        let (b, _) = row(tr("row.specenable"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().stt.spec_enabled);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().stt.spec_enabled = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    spin_row(
        &rows,
        tr("row.specupdate"),
        state.settings.borrow().stt.spec_update_secs as f64,
        0.5,
        5.0,
        0.5,
    );
    spin_row(
        &rows,
        tr("row.specoverlap"),
        state.settings.borrow().stt.spec_overlap_secs as f64,
        0.0,
        2.0,
        0.25,
    );
    // spin_row controls are display-only; wire both to settings.
    // The VAD spin above is already sensitive+wired: skip it.
    {
        let mut wired = 0;
        let mut child = rows.first_child();
        while let Some(row_box) = child {
            let mut c = row_box.first_child();
            while let Some(w) = c {
                if let Ok(spin) = w.clone().downcast::<SpinButton>()
                    && !spin.is_sensitive()
                {
                    spin.set_sensitive(true);
                    let state = state.clone();
                    let is_update = wired == 0;
                    spin.connect_value_changed(move |s| {
                        if is_update {
                            state.settings.borrow_mut().stt.spec_update_secs = s.value() as f32;
                        } else {
                            state.settings.borrow_mut().stt.spec_overlap_secs = s.value() as f32;
                        }
                        persist_prefs(state.clone())();
                    });
                    wired += 1;
                }
                c = w.next_sibling();
            }
            child = row_box.next_sibling();
        }
    }
    append_collapsible(&root, &card, tr("group.spec"));

    // ---- Local-config visibility ----
    // Runtimes/models/language always show: they configure the local
    // option; the chain above decides what actually runs.
    let refresh: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let fill_models = fill_models.clone();
        let gpu_card = gpu_card.clone();
        let whisper_box = whisper_box.clone();
        let sherpa_box = sherpa_box.clone();
        let needle_box = needle_box.clone();
        let qwen_box = qwen_box.clone();
        let srv_status = srv_status.clone();
        let srv_stop = srv_stop.clone();
        let srv_cold = srv_cold.clone();
        move || {
            {
                use crate::settings::LocalSttProvider;
                let vendor = shown_vendor.get();
                let whisper = matches!(vendor, LocalSttProvider::OpenAi);
                let sherpa = matches!(
                    vendor,
                    LocalSttProvider::Nvidia | LocalSttProvider::Oruk | LocalSttProvider::Bark
                );
                let whistle = matches!(vendor, LocalSttProvider::Whistle);
                let qwen = matches!(vendor, LocalSttProvider::Qwen);
                whisper_box.set_visible(whisper);
                sherpa_box.set_visible(sherpa);
                needle_box.set_visible(whistle);
                qwen_box.set_visible(qwen);
                // No empty cards: runtimes show only when one of the
                // engine boxes applies.
                gpu_card.set_visible(whisper || sherpa || whistle || qwen);
                // Servers: status + Stop iff one runs, else Cold start
                // (greyed out without an enabled local option).
                refresh_server_widgets(&state, &srv_status, &srv_stop, &srv_cold);
            }
            refresh_lang();
            refresh_here();
            fill_models();
        }
    });
    refresh();
    refresh_holder.borrow_mut().replace(refresh);

    let panes = GtkBox::new(Orientation::Horizontal, 0);
    panes.append(&scrolled_section(&root));
    let column = super::app::rail();
    panes.append(&column);
    let page = libadwaita::BreakpointBin::new();
    libadwaita::prelude::BreakpointBinExt::set_child(&page, Some(&panes));
    let state = state.clone();
    super::app::connect_room(
        &page,
        Rc::new(move |room| {
            if let Some(parent) = rail.parent().and_downcast::<GtkBox>() {
                parent.remove(&rail);
            }
            column.set_child(gtk4::Widget::NONE);
            if room == Room::Wide {
                column.set_child(Some(&rail));
            } else {
                root.insert_child_after(&rail, Some(&local_models));
            }
            column.set_visible(room == Room::Wide);
            let compact = room == Room::Compact;
            models_heading.set_orientation(if compact {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            });
            maker_tabs.set_halign(if compact {
                gtk4::Align::Fill
            } else {
                gtk4::Align::End
            });
            for list in [&chain_list, &list] {
                if compact {
                    list.add_css_class("stacked");
                } else {
                    list.remove_css_class("stacked");
                }
            }
            fill_stt_chain(&chain_list, &state, &form, &add_local_btn);
            fill_models();
        }),
    );
    page
}

/// Ollama keep-alive options, parallel to KEEP_ALIVE_VALUES.
fn keep_alive_labels() -> [&'static str; 9] {
    [
        tr("lm.residency.default"),
        tr("lm.residency.forever"),
        tr("lm.residency.unload"),
        "5m",
        "15m",
        "30m",
        "2h",
        "5h",
        "24h",
    ]
}
const KEEP_ALIVE_VALUES: &[&str] = &["", "-1", "0", "5m", "15m", "30m", "2h", "5h", "24h"];
/// Ollama context window options, parallel to NUM_CTX_VALUES.
/// Small prompts need little context; lower reserves less memory.
fn num_ctx_labels() -> [&'static str; 6] {
    [
        tr("opt.thinkingdefault"),
        "512",
        "1024",
        "2048",
        "4096",
        "8192",
    ]
}
const NUM_CTX_VALUES: &[Option<u32>] = &[
    None,
    Some(512),
    Some(1024),
    Some(2048),
    Some(4096),
    Some(8192),
];

/// Shared handles of the add/edit form, so list rows can refill it.
#[derive(Clone)]
struct LmForm {
    expander: gtk4::Expander,
    name_e: Entry,
    url_e: Entry,
    ollama_model_e: Entry,
    cloud_model_e: Entry,
    key_e: Entry,
    cloud_key_e: Entry,
    provider_dd: DropDown,
    kind_dd: DropDown,
    keepalive_dd: DropDown,
    thinking_dd: DropDown,
    cloud_thinking_dd: DropDown,
    numctx_dd: DropDown,
    add_btn: Button,
    cancel_btn: Button,
    editing: Rc<RefCell<Option<String>>>,
    /// Destination of the key prefilled by Edit (see [`LmDraft`]).
    bound: Rc<RefCell<Option<String>>>,
}

fn lm_model_row(entry: &crate::settings::LlmEntry) -> GtkBox {
    let card = GtkBox::new(Orientation::Horizontal, 8);
    card.add_css_class("setting-row");
    let info = GtkBox::new(Orientation::Vertical, 2);
    info.set_hexpand(true);
    let name = Label::new(Some(&entry.name));
    name.add_css_class("row-label");
    name.set_xalign(0.0);
    name.set_wrap(true);
    name.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    info.append(&name);
    let sub = Label::new(Some(&entry.summary()));
    sub.add_css_class("dim");
    sub.set_xalign(0.0);
    sub.set_wrap(true);
    sub.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    info.append(&sub);
    card.append(&info);
    card
}

/// Cleanup selection and fallback order use the existing persisted entries.
fn fill_cleanup_chain(list: &GtkBox, state: &Rc<AppState>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let entries = state.settings.borrow().language_models.entries.clone();
    if entries.is_empty() {
        let note = Label::new(Some(tr("cleanup.models.empty")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        list.append(&note);
    }
    for (pos, entry) in entries.iter().enumerate() {
        let card = lm_model_row(entry);
        card.set_spacing(16);
        card.prepend(&chain_number(pos));
        let actions = GtkBox::new(Orientation::Horizontal, 6);
        actions.add_css_class("link-buttons");
        card.append(&actions);
        // Enabled toggle.
        let sw = Switch::new();
        sw.set_active(entry.enabled);
        sw.update_property(&[gtk4::accessible::Property::Label(&format!(
            "{}: {}",
            tr("row.cleanup"),
            entry.name
        ))]);
        sw.set_tooltip_text(Some(tr("lm.usecleanup")));
        sw.set_valign(gtk4::Align::Center);
        dim_when_off(&card, &sw);
        {
            let state = state.clone();
            let id = entry.id.clone();
            sw.connect_state_set(move |_, active| {
                if let Some(e) = state
                    .settings
                    .borrow_mut()
                    .language_models
                    .entries
                    .iter_mut()
                    .find(|e| e.id == id)
                {
                    e.enabled = active;
                }
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        card.append(&sw);
        // Move up / down (priority order).
        for (label, delta) in [("↑", -1isize), ("↓", 1isize)] {
            let btn = Button::with_label(label);
            btn.set_tooltip_text(Some(tr(if delta < 0 {
                "action.moveup"
            } else {
                "action.movedown"
            })));
            btn.update_property(&[gtk4::accessible::Property::Label(tr(if delta < 0 {
                "action.moveup"
            } else {
                "action.movedown"
            }))]);
            btn.set_sensitive(if delta < 0 {
                pos > 0
            } else {
                pos + 1 < entries.len()
            });
            btn.set_valign(gtk4::Align::Center);
            // A single entry has nothing to reorder; hide instead of showing dead buttons.
            btn.set_visible(entries.len() > 1);
            {
                let state = state.clone();
                let list = list.clone();
                btn.connect_clicked(move |_| {
                    let mut lm = state.settings.borrow_mut();
                    let entries = &mut lm.language_models.entries;
                    let other = pos as isize + delta;
                    if other >= 0 && (other as usize) < entries.len() && (other as usize) != pos {
                        entries.swap(pos, other as usize);
                    }
                    drop(lm);
                    persist_prefs(state.clone())();
                    fill_cleanup_chain(&list, &state);
                });
            }
            actions.append(&btn);
        }
        list.append(&card);
    }
}

/// Model connections are managed independently of their cleanup selection.
fn fill_lm_models(list: &GtkBox, state: &Rc<AppState>, form: &LmForm) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let entries = state.settings.borrow().language_models.entries.clone();
    if entries.is_empty() {
        let l = Label::new(Some(tr("lm.list.empty")));
        l.add_css_class("dim");
        l.set_xalign(0.0);
        l.set_wrap(true);
        list.append(&l);
        return;
    }
    for entry in &entries {
        let line = lm_model_row(entry);
        line.remove_css_class("setting-row");
        let row = GtkBox::new(Orientation::Vertical, 8);
        row.add_css_class("setting-row");
        row.append(&line);
        let actions = GtkBox::new(Orientation::Horizontal, 6);
        actions.add_css_class("link-buttons");
        actions.add_css_class("under-text");
        row.append(&actions);
        let (test_status, test_btn, test_row) =
            TestRow::new(&format!("{} — {}", tr("action.test"), entry.name));
        actions.append(&test_btn);
        // (refills below use the outer form handle)
        let edit = Button::with_label(tr("action.edit"));
        edit.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            let form = form.clone();
            let id = entry.id.clone();
            edit.connect_clicked(move |_| {
                let entry = state
                    .settings
                    .borrow()
                    .language_models
                    .entries
                    .iter()
                    .find(|e| e.id == id)
                    .cloned();
                let Some(e) = entry else {
                    return;
                };
                // Unbind first: the refills below must not clear keys.
                *form.bound.borrow_mut() = None;
                form.expander.set_expanded(true);
                form.name_e.grab_focus();
                form.name_e.set_text(&e.name);
                form.url_e.set_text(&e.url);
                form.ollama_model_e.set_text(&e.model);
                let tsel = match e.thinking {
                    Some(true) => 1,
                    Some(false) => 2,
                    None => 0,
                };
                form.thinking_dd.set_selected(tsel);
                form.cloud_thinking_dd.set_selected(tsel);
                form.numctx_dd.set_selected(
                    NUM_CTX_VALUES
                        .iter()
                        .position(|v| *v == e.num_ctx)
                        .unwrap_or(0) as u32,
                );
                form.keepalive_dd.set_selected(
                    KEEP_ALIVE_VALUES
                        .iter()
                        .position(|v| *v == e.keep_alive.trim())
                        .unwrap_or(0) as u32,
                );
                form.provider_dd.set_selected(match e.provider {
                    crate::settings::CloudLlm::Groq => 0,
                    crate::settings::CloudLlm::OpenRouter => 1,
                    crate::settings::CloudLlm::Claude => 3,
                    crate::settings::CloudLlm::Google => 4,
                    _ => 2,
                });
                // After the provider: its change handler resets the model.
                form.cloud_model_e.set_text(&e.model);
                form.kind_dd.set_selected(match e.kind {
                    crate::settings::LlmKind::Local => 1,
                    crate::settings::LlmKind::Cloud => 2,
                    _ => 0,
                });
                // Keys last: they bind to the destination filled above.
                // The key only fills the field of its own kind.
                let cloud = e.kind == crate::settings::LlmKind::Cloud;
                form.key_e.set_text(if cloud { "" } else { &e.api_key });
                form.cloud_key_e
                    .set_text(if cloud { &e.api_key } else { "" });
                form.add_btn.set_label(tr("action.save"));
                form.cancel_btn.set_visible(true);
                *form.editing.borrow_mut() = Some(id.clone());
                // From here on, a provider or server change drops the key.
                *form.bound.borrow_mut() = Some(crate::provider_test::llm_destination(&e));
            });
        }
        actions.append(&edit);
        // Remove.
        let del = Button::with_label(tr("action.remove"));
        del.set_visible(entries.len() > 1);
        del.set_tooltip_text(Some(tr("engine.keepone")));
        del.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            let list = list.clone();
            let form = form.clone();
            let id = entry.id.clone();
            super::app::connect_confirmed(
                &del,
                tr("confirm.engine.title"),
                tr("confirm.engine.body"),
                tr("action.remove"),
                move |_| {
                    {
                        let mut lm = state.settings.borrow_mut();
                        lm.language_models.entries.retain(|e| e.id != id);
                    }
                    persist_prefs(state.clone())();
                    fill_lm_models(&list, &state, &form);
                },
            );
        }
        actions.append(&del);
        test_row.reset(crate::provider_test::llm_blocker(entry));
        {
            let entry = entry.clone();
            test_btn.connect_clicked(move |_| {
                let entry = entry.clone();
                test_row.start(move || crate::provider_test::probe_llm(&entry));
            });
        }
        row.append(&test_status);
        list.append(&row);
    }
}

fn language_models_page(state: &Rc<AppState>) -> GtkBox {
    use crate::settings::{CloudLlm, LlmEntry, LlmKind};
    let root = section_box(tr("settings.lm"), tr("settings.lm.sub"));

    // Add card: pick a type to configure, fill the form, Add.
    let (card, rows) = group(tr("group.lmadd"));
    let kind_dd = DropDown::new(
        Some(StringList::new(&[
            tr("opt.ollama"),
            tr("opt.localmodel.unavailable"),
            tr("opt.cloud"),
        ])),
        None::<gtk4::Expression>,
    );
    kind_dd.set_valign(gtk4::Align::Center);
    {
        let (b, _) = row(tr("row.lmtype"));
        b.append(&kind_dd);
        rows.append(&b);
    }
    // Shared form handles (single-parent rule: name/model rows live
    // in `rows`, kind extras in their boxes).
    let name_e = Entry::new();
    name_e.set_widget_name("lm-name");
    let ollama_model_e = Entry::new();
    ollama_model_e.set_widget_name("lm-ollama-model");
    let cloud_model_e = Entry::new();
    let url_e = Entry::new();
    let key_e = Entry::new();
    let cloud_key_e = Entry::new();
    let provider_dd = DropDown::new(
        Some(StringList::new(&[
            "Groq",
            "OpenRouter",
            "OpenAI",
            "Claude",
            "Google",
        ])),
        None::<gtk4::Expression>,
    );
    for e in [
        &name_e,
        &ollama_model_e,
        &cloud_model_e,
        &url_e,
        &key_e,
        &cloud_key_e,
    ] {
        e.set_hexpand(true);
    }
    key_e.set_visibility(false);
    let draft = LmDraft {
        kind_dd: kind_dd.downgrade(),
        provider_dd: provider_dd.downgrade(),
        url_e: url_e.downgrade(),
        ollama_model_e: ollama_model_e.downgrade(),
        cloud_model_e: cloud_model_e.downgrade(),
        key_e: key_e.downgrade(),
        cloud_key_e: cloud_key_e.downgrade(),
        bound: Rc::new(RefCell::new(None)),
    };
    cloud_key_e.set_visibility(false);
    url_e.set_text("http://127.0.0.1:11434");
    ollama_model_e.set_text("gemma4:e4b");
    cloud_model_e.set_text(CloudLlm::OpenAI.default_model());
    {
        let (b, _) = row(tr("row.name"));
        b.append(&name_e);
        rows.append(&b);
    }
    // Form boxes per kind, only one visible.
    let ollama_box = GtkBox::new(Orientation::Vertical, 8);
    let cloud_box = GtkBox::new(Orientation::Vertical, 8);
    let local_box = GtkBox::new(Orientation::Vertical, 8);
    let keepalive_dd = DropDown::new(
        Some(StringList::new(&keep_alive_labels())),
        None::<gtk4::Expression>,
    );
    keepalive_dd.set_valign(gtk4::Align::Center);
    // Tri-state: Default (omit, model decides) / On / Off.
    let thinking_opts = || {
        let dd = DropDown::new(
            Some(StringList::new(&[
                tr("opt.thinkingdefault"),
                tr("opt.thinkingon"),
                tr("opt.thinkingoff"),
            ])),
            None::<gtk4::Expression>,
        );
        dd.set_valign(gtk4::Align::Center);
        dd
    };
    let thinking_dd = thinking_opts();
    let cloud_thinking_dd = thinking_opts();
    let numctx_dd = DropDown::new(
        Some(StringList::new(&num_ctx_labels())),
        None::<gtk4::Expression>,
    );
    numctx_dd.set_valign(gtk4::Align::Center);
    {
        let (b, _) = row(tr("row.ollamaurl"));
        b.append(&url_e);
        ollama_box.append(&b);
        let (b, _) = row(tr("row.ollamamodel"));
        b.append(&ollama_model_e);
        ollama_box.append(&b);
        // Optional bearer token (reverse-proxy setups); reuses the
        // entry's api_key field, empty = none.
        let (b, _) = row(tr("row.apikey"));
        b.append(&key_e);
        ollama_box.append(&b);
        let note = Label::new(Some(tr("lm.apikey.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        ollama_box.append(&note);
    }
    {
        let (b, _) = row(tr("row.apikey"));
        b.append(&cloud_key_e);
        cloud_box.append(&b);
        // Thinking (Claude extended thinking, Gemini dynamic
        // budget, Ollama think; other providers ignore it).
        {
            let (b, _) = row(tr("row.thinking"));
            b.append(&cloud_thinking_dd);
            cloud_box.append(&b);
        }
    }
    {
        let (b, _) = row(tr("row.keepalive"));
        let update_btn = Button::with_label(tr("action.updatenow"));
        row_actions(&b, &[keepalive_dd.upcast_ref(), update_btn.upcast_ref()]);
        ollama_box.append(&b);
        {
            let (b, _) = row(tr("row.thinking"));
            b.append(&thinking_dd);
            ollama_box.append(&b);
        }
        {
            let (b, _) = row(tr("row.numctx"));
            b.append(&numctx_dd);
            ollama_box.append(&b);
        }
        {
            let keepalive_dd = keepalive_dd.clone();
            let draft = draft.clone();
            update_btn.connect_clicked(move |button| {
                // Drops a token whose server moved since it was entered.
                let Some(entry) = draft.bound_entry() else {
                    return;
                };
                let url = entry.url;
                let model = entry.model;
                let token = entry.api_key.trim().to_string();
                if !valid_server_url(&url, false) || model.is_empty() {
                    super::app::toast(button, tr("lm.required"));
                    return;
                }
                let keep = KEEP_ALIVE_VALUES
                    .get(keepalive_dd.selected() as usize)
                    .copied()
                    .unwrap_or("");
                let result = std::sync::Arc::new(std::sync::Mutex::new(None));
                let sender = result.clone();
                button.set_sensitive(false);
                button.set_label(tr("lm.applying"));
                // Empty messages load/unload the model without generating a reply.
                std::thread::spawn(move || {
                    let mut body =
                        serde_json::json!({"model": model, "stream": false, "messages": []});
                    if !keep.is_empty() {
                        body["keep_alive"] = match keep {
                            "-1" => serde_json::Value::from(-1),
                            "0" => serde_json::Value::from(0),
                            _ => serde_json::Value::String(keep.to_string()),
                        };
                    }
                    let success = reqwest::blocking::Client::builder()
                        .timeout(std::time::Duration::from_secs(60))
                        .build()
                        .and_then(|client| {
                            let mut request = client
                                .post(format!("{}/api/chat", url.trim_end_matches('/')))
                                .header("Content-Type", "application/json")
                                .body(body.to_string());
                            if !token.is_empty() {
                                request = request.bearer_auth(token);
                            }
                            request
                                .send()
                                .and_then(|response| response.error_for_status())
                        })
                        .is_ok();
                    *sender.lock().unwrap() = Some(success);
                });
                let button = button.clone();
                gtk4::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
                    if let Some(success) = result.lock().unwrap().take() {
                        button.set_sensitive(true);
                        button.set_label(tr("action.updatenow"));
                        super::app::toast(
                            &button,
                            tr(if success {
                                "lm.applied"
                            } else {
                                "lm.applyfailed"
                            }),
                        );
                        gtk4::glib::ControlFlow::Break
                    } else {
                        gtk4::glib::ControlFlow::Continue
                    }
                });
            });
        }
    }
    {
        let (b, _) = row(tr("row.provider"));
        b.append(&provider_dd);
        cloud_box.append(&b);
    }
    {
        // Local has no fields: self-managed engines aren't
        // implemented yet. Text only, Add stays greyed.
        let note = Label::new(Some(tr("lm.local.note")));
        note.add_css_class("dim");
        note.set_xalign(0.0);
        note.set_wrap(true);
        local_box.append(&note);
    }
    {
        let (b, _) = row(tr("row.model"));
        b.append(&cloud_model_e);
        cloud_box.append(&b);
    }
    rows.append(&ollama_box);
    rows.append(&cloud_box);
    rows.append(&local_box);
    cloud_box.set_visible(false);
    local_box.set_visible(false);
    // Draft Test above Add/Save: verify before committing.
    let (lm_draft_status, lm_draft_btn, lm_draft_row) = TestRow::new(tr("action.test.draft.lm"));
    rows.append(&lm_draft_status);
    // Show the form for the picked kind.
    let add_btn = Button::with_label(tr("action.add"));
    add_btn.add_css_class("suggested-action");
    let cancel_btn = Button::with_label(tr("action.cancel"));
    cancel_btn.set_visible(false); // only while editing
    {
        let brow = GtkBox::new(Orientation::Horizontal, 8);
        brow.set_halign(gtk4::Align::End);
        brow.append(&lm_draft_btn);
        brow.append(&cancel_btn);
        brow.append(&add_btn);
        rows.append(&brow);
    }
    let form_expander = append_collapsible(&root, &card, tr("group.lmadd"));
    {
        let ollama_box = ollama_box.clone();
        let cloud_box = cloud_box.clone();
        let local_box = local_box.clone();
        let add_btn = add_btn.clone();
        kind_dd.connect_selected_notify(move |d| {
            ollama_box.set_visible(d.selected() == 0);
            cloud_box.set_visible(d.selected() == 2);
            local_box.set_visible(d.selected() == 1);
            // Local can't be added yet: text only.
            add_btn.set_sensitive(d.selected() != 1);
        });
    }
    {
        let me = cloud_model_e.clone();
        provider_dd.connect_selected_notify(move |d| {
            let provider = match d.selected() {
                0 => CloudLlm::Groq,
                1 => CloudLlm::OpenRouter,
                3 => CloudLlm::Claude,
                4 => CloudLlm::Google,
                _ => CloudLlm::OpenAI,
            };
            me.set_text(provider.default_model());
        });
        provider_dd.set_selected(2); // OpenAI default
        cloud_model_e.set_text(CloudLlm::OpenAI.default_model());
    }
    let (card, model_rows) = group(tr("group.lmmodels"));
    let list = row_list();
    model_rows.append(&list);
    let cleanup_link = Button::with_label(tr("action.cleanupsettings"));
    cleanup_link.add_css_class("text-link");
    cleanup_link.set_halign(gtk4::Align::Start);
    cleanup_link.connect_clicked(|button| {
        super::app::navigate(button, "providers", "Text Cleanup");
    });
    model_rows.append(&cleanup_link);
    root.insert_child_after(&card, root.first_child().as_ref());

    // Form bundle shared with the list rows (Edit refills it).
    let form = LmForm {
        expander: form_expander.clone(),
        name_e: name_e.clone(),
        url_e: url_e.clone(),
        ollama_model_e: ollama_model_e.clone(),
        cloud_model_e: cloud_model_e.clone(),
        key_e: key_e.clone(),
        cloud_key_e: cloud_key_e.clone(),
        provider_dd: provider_dd.clone(),
        kind_dd: kind_dd.clone(),
        keepalive_dd: keepalive_dd.clone(),
        thinking_dd: thinking_dd.clone(),
        cloud_thinking_dd: cloud_thinking_dd.clone(),
        numctx_dd: numctx_dd.clone(),
        add_btn: add_btn.clone(),
        cancel_btn: cancel_btn.clone(),
        editing: Rc::new(RefCell::new(None)),
        bound: draft.bound.clone(),
    };
    fill_lm_models(&list, state, &form);
    // Re-entering this page reflects cleanup priority changes without losing form drafts.
    {
        let state = state.clone();
        let form = form.clone();
        list.connect_map(move |list| fill_lm_models(list, &state, &form));
    }
    // Cancel: drop the edit, reset the form to add-mode defaults.
    {
        let form = form.clone();
        let cb = form.cancel_btn.clone();
        cb.connect_clicked(move |_| {
            *form.editing.borrow_mut() = None;
            *form.bound.borrow_mut() = None;
            form.add_btn.set_label(tr("action.add"));
            form.cancel_btn.set_visible(false);
            form.name_e.set_text("");
            form.key_e.set_text("");
            form.cloud_key_e.set_text("");
            form.thinking_dd.set_selected(0);
            form.cloud_thinking_dd.set_selected(0);
            form.numctx_dd.set_selected(0);
            form.url_e.set_text("http://127.0.0.1:11434");
            form.ollama_model_e.set_text("gemma4:e4b");
            form.keepalive_dd.set_selected(0);
            form.provider_dd.set_selected(2);
            form.cloud_model_e
                .set_text(CloudLlm::OpenAI.default_model());
            form.kind_dd.set_selected(0);
        });
    }
    {
        let state = state.clone();
        let list = list.clone();
        let kind_dd = form.kind_dd.clone();
        let provider_dd = form.provider_dd.clone();
        let ollama_model_e = form.ollama_model_e.clone();
        let cloud_model_e = form.cloud_model_e.clone();
        let name_e = form.name_e.clone();
        let url_e = form.url_e.clone();
        let key_e = form.key_e.clone();
        let cloud_key_e = form.cloud_key_e.clone();
        let thinking_dd = form.thinking_dd.clone();
        let cloud_thinking_dd = form.cloud_thinking_dd.clone();
        let numctx_dd = form.numctx_dd.clone();
        let add_btn = form.add_btn.clone();
        let editing = form.editing.clone();
        let ab = add_btn.clone();
        let cb = form.cancel_btn.clone();
        let draft = draft.clone();
        add_btn.connect_clicked(move |_| {
            // Drops a saved key whose destination changed.
            if draft.bound_entry().is_none() {
                return;
            }
            let kind = match kind_dd.selected() {
                1 => LlmKind::Local,
                2 => LlmKind::Cloud,
                _ => LlmKind::Ollama,
            };
            let provider = match provider_dd.selected() {
                0 => CloudLlm::Groq,
                1 => CloudLlm::OpenRouter,
                3 => CloudLlm::Claude,
                4 => CloudLlm::Google,
                _ => CloudLlm::OpenAI,
            };
            let model = if kind == LlmKind::Local {
                // No fields for local yet: nothing to configure.
                String::new()
            } else if kind == LlmKind::Cloud {
                cloud_model_e.text().to_string()
            } else {
                ollama_model_e.text().to_string()
            };
            if kind == LlmKind::Local
                || model.trim().is_empty()
                || (kind == LlmKind::Cloud && cloud_key_e.text().trim().is_empty())
                || (kind == LlmKind::Ollama && !valid_server_url(&url_e.text(), false))
            {
                super::app::toast(&ab, tr("lm.required"));
                return;
            }
            let keep_alive = KEEP_ALIVE_VALUES
                .get(form.keepalive_dd.selected() as usize)
                .copied()
                .unwrap_or("")
                .to_string();
            let mut entry = LlmEntry {
                id: String::new(),
                name: name_e.text().to_string(),
                kind,
                enabled: true,
                url: url_e.text().to_string(),
                model,
                provider,
                api_key: if kind == LlmKind::Cloud {
                    cloud_key_e.text().to_string()
                } else {
                    // Ollama bearer token (optional, empty = none).
                    key_e.text().to_string()
                },
                keep_alive,
                num_ctx: NUM_CTX_VALUES
                    .get(numctx_dd.selected() as usize)
                    .copied()
                    .flatten(),
                thinking: match if kind == LlmKind::Cloud {
                    cloud_thinking_dd.selected()
                } else {
                    thinking_dd.selected()
                } {
                    1 => Some(true),
                    2 => Some(false),
                    _ => None,
                },
            };
            if entry.name.trim().is_empty() {
                entry.name = match kind {
                    LlmKind::Ollama => format!("Ollama ({})", entry.model),
                    LlmKind::Local => "Local engine".to_string(),
                    LlmKind::Cloud => {
                        format!("{} ({})", entry.provider.name(), entry.model)
                    }
                };
            }
            {
                let mut lm = state.settings.borrow_mut();
                if let Some(id) = editing.borrow().as_ref() {
                    // Save: keep id/enabled/position.
                    if let Some(e) = lm.language_models.entries.iter_mut().find(|e| &e.id == id) {
                        entry.id = e.id.clone();
                        entry.enabled = e.enabled;
                        *e = entry;
                    }
                } else {
                    entry.id = format!(
                        "lm-{}-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0),
                        lm.language_models.entries.len()
                    );
                    lm.language_models.entries.push(entry);
                }
            }
            *editing.borrow_mut() = None;
            *form.bound.borrow_mut() = None;
            ab.set_label(tr("action.add"));
            cb.set_visible(false);
            name_e.set_text("");
            key_e.set_text("");
            cloud_key_e.set_text("");
            persist_prefs(state.clone())();
            fill_lm_models(&list, &state, &form);
            super::app::toast(&ab, tr("feedback.saved"));
        });
    }
    {
        // Draft Test: any change to a field that defines the entry
        // drops the result, even mid-probe, and re-gates the button.
        let refresh: Rc<dyn Fn()> = Rc::new({
            let draft = draft.clone();
            let row = lm_draft_row.clone();
            move || {
                if let Some(entry) = draft.bound_entry() {
                    row.reset(crate::provider_test::llm_blocker(&entry));
                }
            }
        });
        {
            let draft = draft.clone();
            lm_draft_btn.connect_clicked(move |_| {
                if let Some(entry) = draft.bound_entry() {
                    lm_draft_row.start(move || crate::provider_test::probe_llm(&entry));
                }
            });
        }
        for entry in [
            &url_e,
            &ollama_model_e,
            &cloud_model_e,
            &key_e,
            &cloud_key_e,
        ] {
            let refresh = refresh.clone();
            entry.connect_changed(move |_| refresh());
        }
        for dd in [&kind_dd, &provider_dd] {
            let refresh = refresh.clone();
            dd.connect_selected_notify(move |_| refresh());
        }
        refresh();
    }

    root
}

fn update_prompt_summary(state: &Rc<AppState>, status: &Label, preview: &Label) {
    let settings = state.settings.borrow();
    let stored = &settings.language_models.cleanup_prompt;
    let is_default = stored.trim().is_empty()
        || stored.trim() == crate::transcribe::DEFAULT_CLEANUP_PROMPT.trim();
    status.set_text(tr(if is_default {
        "prompt.default"
    } else {
        "prompt.custom"
    }));
    preview.set_text(&if is_default {
        tr("prompt.default.summary").to_string()
    } else {
        stored
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(240)
            .collect()
    });
}

/// Editing uses a private draft; only Save updates the persisted prompt.
fn open_prompt_editor(from: &Button, state: &Rc<AppState>, status: &Label, preview: &Label) {
    use libadwaita::prelude::*;
    let Some(parent) = from
        .root()
        .and_then(|root| root.downcast::<gtk4::Window>().ok())
    else {
        return;
    };
    let editor = libadwaita::Window::new();
    editor.set_widget_name("cleanup-prompt-editor");
    editor.add_css_class("mywhisper-app");
    editor.set_title(Some(tr("prompt.edit.title")));
    editor.set_application(parent.application().as_ref());
    editor.set_transient_for(Some(&parent));
    editor.set_destroy_with_parent(true);
    editor.set_modal(true);
    editor.set_default_size(
        (parent.width() - 48).clamp(480, 880),
        (parent.height() - 48).clamp(360, 800),
    );
    let layout = GtkBox::new(Orientation::Vertical, 0);
    let header = libadwaita::HeaderBar::new();
    header.set_show_start_title_buttons(false);
    header.set_show_end_title_buttons(false);
    header.set_title_widget(Some(&Label::new(Some(tr("prompt.edit.title")))));
    let cancel = Button::with_label(tr("action.cancel"));
    cancel.set_widget_name("prompt-editor-cancel");
    let weak_editor = editor.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(editor) = weak_editor.upgrade() {
            editor.close();
        }
    });
    header.pack_start(&cancel);
    let save = Button::with_label(tr("action.save"));
    save.set_widget_name("prompt-editor-save");
    save.add_css_class("suggested-action");
    save.set_sensitive(false);
    header.pack_end(&save);
    layout.append(&header);

    let content = GtkBox::new(Orientation::Vertical, 16);
    content.set_margin_top(20);
    content.set_margin_bottom(20);
    content.set_margin_start(20);
    content.set_margin_end(20);
    content.set_vexpand(true);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    let text = TextView::new();
    text.set_widget_name("expanded-cleanup-prompt");
    text.update_property(&[gtk4::accessible::Property::Label(tr("row.customprompt"))]);
    text.set_wrap_mode(gtk4::WrapMode::WordChar);
    text.set_pixels_above_lines(3);
    text.set_pixels_below_lines(3);
    text.set_pixels_inside_wrap(2);
    let stored = state
        .settings
        .borrow()
        .language_models
        .cleanup_prompt
        .clone();
    let initial = crate::transcribe::effective_prompt(&stored).to_string();
    let buffer = text.buffer();
    buffer.set_text(&initial);
    buffer.set_enable_undo(true);
    scroll.set_child(Some(&text));
    content.append(&scroll);
    let error = Label::new(None);
    error.add_css_class("warn");
    error.set_wrap(true);
    error.set_xalign(0.0);
    error.set_visible(false);
    content.append(&error);
    let actions = GtkBox::new(Orientation::Horizontal, 12);
    let use_default = Button::with_label(tr("action.usedefault"));
    use_default.set_widget_name("prompt-editor-default");
    use_default.set_visible(initial != crate::transcribe::DEFAULT_CLEANUP_PROMPT);
    let draft = buffer.clone();
    use_default.connect_clicked(move |_| draft.set_text(crate::transcribe::DEFAULT_CLEANUP_PROMPT));
    actions.append(&use_default);
    let full_screen = Button::with_label(tr("action.fullscreen"));
    full_screen.set_widget_name("prompt-editor-fullscreen");
    full_screen.set_hexpand(true);
    full_screen.set_halign(gtk4::Align::End);
    let weak_editor = editor.downgrade();
    full_screen.connect_clicked(move |_| {
        if let Some(editor) = weak_editor.upgrade() {
            if editor.is_fullscreen() {
                editor.unfullscreen();
            } else {
                editor.fullscreen();
            }
        }
    });
    let weak_button = full_screen.downgrade();
    editor.connect_fullscreened_notify(move |editor| {
        if let Some(button) = weak_button.upgrade() {
            button.set_label(tr(if editor.is_fullscreen() {
                "action.exitfullscreen"
            } else {
                "action.fullscreen"
            }));
        }
    });
    actions.append(&full_screen);
    content.append(&actions);
    let clamp = libadwaita::Clamp::new();
    clamp.set_maximum_size(super::app::COLUMN_WIDTH);
    clamp.set_tightening_threshold(super::app::COLUMN_WIDTH);
    clamp.set_vexpand(true);
    clamp.set_child(Some(&content));
    layout.append(&clamp);
    editor.set_content(Some(&layout));
    let weak_save = save.downgrade();
    let weak_default = use_default.downgrade();
    buffer.connect_changed(move |buffer| {
        let draft = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        if let Some(save) = weak_save.upgrade() {
            save.set_sensitive(draft != initial);
        }
        if let Some(default) = weak_default.upgrade() {
            default.set_visible(draft != crate::transcribe::DEFAULT_CLEANUP_PROMPT);
        }
    });
    {
        let state = state.clone();
        let status = status.clone();
        let preview = preview.clone();
        let weak_editor = editor.downgrade();
        save.connect_clicked(move |_| {
            let mut settings = state.settings.borrow().clone();
            settings.language_models.cleanup_prompt = buffer
                .text(&buffer.start_iter(), &buffer.end_iter(), false)
                .to_string();
            match state.store.save_settings(&settings) {
                Ok(()) => {
                    *state.settings.borrow_mut() = settings;
                    update_prompt_summary(&state, &status, &preview);
                    if let Some(editor) = weak_editor.upgrade() {
                        editor.close();
                    }
                }
                Err(failure) => {
                    eprintln!("[app] prompt save failed: {failure}");
                    error.set_text(tr("feedback.savefailed"));
                    error.set_visible(true);
                }
            }
        });
    }
    let keys = EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak_editor = editor.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk4::gdk::Key::Escape {
            if let Some(editor) = weak_editor.upgrade() {
                editor.close();
            }
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    editor.add_controller(keys);
    editor.present();
    text.grab_focus();
}

fn text_cleanup_page(state: &Rc<AppState>) -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 12);
    root.add_css_class("page");
    root.add_css_class("provider-page");
    let (card, rows) = group("");
    // The tab above and the first row already say "Text cleanup".
    if let Some(heading) = card.first_child() {
        card.remove(&heading);
    }
    {
        let description = Label::new(Some(tr("settings.cleanup.sub")));
        description.set_xalign(0.0);
        description.set_wrap(true);
        description.add_css_class("dim");
        // Master switch for post-processing (wired): on = chain runs.
        let (b, _) = row(tr("row.cleanup"));
        let sw = Switch::new();
        sw.set_widget_name("cleanup-enabled");
        sw.update_property(&[gtk4::accessible::Property::Label(tr("row.cleanup"))]);
        sw.set_active(state.settings.borrow().language_models.cleanup_enabled);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().language_models.cleanup_enabled = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        let untested = Label::new(Some(tr("cleanup.needstest")));
        untested.set_xalign(0.0);
        untested.set_wrap(true);
        untested.add_css_class("dim");
        sw.bind_property("active", &untested, "visible")
            .sync_create()
            .invert_boolean()
            .build();
        rows.append(&b);
        rows.append(&description);
        rows.append(&untested);
        let instructions = GtkBox::new(Orientation::Horizontal, 16);
        let info = GtkBox::new(Orientation::Vertical, 4);
        info.set_hexpand(true);
        let status = Label::new(None);
        status.set_widget_name("cleanup-prompt-status");
        status.set_xalign(0.0);
        status.add_css_class("row-label");
        let preview = Label::new(None);
        preview.set_widget_name("cleanup-prompt-preview");
        preview.set_xalign(0.0);
        preview.set_wrap(true);
        preview.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        preview.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        preview.set_lines(2);
        preview.set_max_width_chars(48);
        preview.add_css_class("dim");
        update_prompt_summary(state, &status, &preview);
        info.append(&status);
        info.append(&preview);
        instructions.append(&info);
        let edit = Button::with_label(tr("action.editprompt"));
        edit.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            edit.connect_clicked(move |button| {
                open_prompt_editor(button, &state, &status, &preview)
            });
        }
        instructions.append(&edit);
        rows.append(&instructions);
    }
    root.append(&card);

    let (card, rows) = group(tr("group.lmchain"));
    let note = Label::new(Some(tr("cleanup.priority.note")));
    note.add_css_class("dim");
    note.set_xalign(0.0);
    note.set_wrap(true);
    rows.append(&note);
    let list = row_list();
    list.set_widget_name("cleanup-models");
    rows.append(&list);
    fill_cleanup_chain(&list, state);
    {
        let state = state.clone();
        // Models added, edited or removed on the other page are immediately available here.
        list.connect_map(move |list| fill_cleanup_chain(list, &state));
    }
    let manage = Button::with_label(tr("action.managelm"));
    manage.add_css_class("text-link");
    manage.set_halign(gtk4::Align::Start);
    manage.connect_clicked(|button| {
        super::app::navigate(button, "providers", "Language Models");
    });
    rows.append(&manage);
    root.append(&card);

    root
}

fn privacy_page(state: &Rc<AppState>) -> GtkBox {
    let root = section_box(tr("settings.privacy"), tr("settings.privacy.sub"));

    let (card, rows) = group(tr("group.audioret"));
    // No Never here by design (clips grow fast). Default 30 days.
    const AUDIO_DAYS: &[u32] = &[1, 7, 14, 30, 60, 90];
    let audio_dd: Rc<RefCell<Option<DropDown>>> = Rc::new(RefCell::new(None));
    {
        let (b, _) = row(tr("row.keepaudio"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().privacy.keep_audio_recordings);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            let audio_dd = audio_dd.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().privacy.keep_audio_recordings = active;
                persist_prefs(state.clone())();
                // Clear stays enabled: recordings may predate the toggle.
                if let Some(dd) = audio_dd.borrow().as_ref() {
                    dd.set_sensitive(active);
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.autodeleteaudio"));
        let dd = DropDown::new(
            Some(StringList::new(&[
                tr("opt.older1"),
                tr("opt.older7"),
                tr("opt.older14"),
                tr("opt.older30"),
                tr("opt.older60"),
                tr("opt.older90"),
            ])),
            None::<gtk4::Expression>,
        );
        dd.set_selected(
            AUDIO_DAYS
                .iter()
                .position(|d| *d == state.settings.borrow().privacy.audio_retention_days)
                .unwrap_or(3) as u32,
        );
        dd.set_valign(gtk4::Align::Center);
        dd.set_sensitive(state.settings.borrow().privacy.keep_audio_recordings);
        {
            let state = state.clone();
            dd.connect_selected_notify(move |d| {
                state.settings.borrow_mut().privacy.audio_retention_days =
                    AUDIO_DAYS.get(d.selected() as usize).copied().unwrap_or(30);
                persist_prefs(state.clone())();
            });
        }
        {
            let mut slot = audio_dd.borrow_mut();
            *slot = Some(dd.clone());
        }
        b.append(&dd);
        rows.append(&b);
    }
    {
        let (b, _) = row(tr("row.storedaudio"));
        let open = Button::with_label(tr("action.openfolder"));
        {
            let state = state.clone();
            open.connect_clicked(move |_| {
                let data_dir = state
                    .db_path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_default();
                let dir = crate::audio::audio_vault_dir(&data_dir);
                let _ = crate::private_fs::directory(&dir);
                if let Err(e) = std::process::Command::new("xdg-open")
                    .arg(&dir)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    eprintln!("[privacy] open folder: {e}");
                }
            });
        }
        let clear = Button::with_label(tr("action.clearallaudio"));
        {
            let state = state.clone();
            super::app::connect_confirmed(
                &clear,
                tr("confirm.audio.title"),
                tr("confirm.audio.body"),
                tr("action.clearallaudio"),
                move |_| {
                    let data_dir = state
                        .db_path
                        .parent()
                        .map(|p| p.to_path_buf())
                        .unwrap_or_default();
                    let n = crate::audio::clear_audio(&data_dir);
                    crate::failed_audio::delete_all();
                    eprintln!("[privacy] cleared {n} audio files");
                    super::app::notify(tr("feedback.cleared"));
                },
            );
        }
        row_actions(&b, &[open.upcast_ref(), clear.upcast_ref()]);
        rows.append(&b);
    }
    root.append(&card);

    let (card, rows) = group(tr("group.transcripts"));
    // Auto-delete is meaningless without history: greyed out while
    // the toggle below is off.
    let autodelete_dd: Rc<RefCell<Option<DropDown>>> = Rc::new(RefCell::new(None));
    // Keep dictation history (wired): when off, dictations still
    // paste, they just aren't stored.
    {
        let (b, _) = row(tr("row.keephistory"));
        let sw = Switch::new();
        sw.set_active(state.settings.borrow().privacy.history_enabled);
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            let autodelete_dd = autodelete_dd.clone();
            sw.connect_state_set(move |_, active| {
                state.settings.borrow_mut().privacy.history_enabled = active;
                persist_prefs(state.clone())();
                if let Some(dd) = autodelete_dd.borrow().as_ref() {
                    dd.set_sensitive(active);
                }
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    // Auto-delete transcripts after N days, 0 = keep forever (wired).
    {
        const RETENTION_DAYS: &[u32] = &[0, 1, 7, 14, 30, 60, 90];
        let (b, _) = row(tr("row.autodelete"));
        let dd = DropDown::new(
            Some(StringList::new(&delete_opts())),
            None::<gtk4::Expression>,
        );
        dd.set_selected(
            RETENTION_DAYS
                .iter()
                .position(|d| *d == state.settings.borrow().privacy.transcript_auto_delete_days)
                .unwrap_or(0) as u32,
        );
        dd.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            dd.connect_selected_notify(move |d| {
                state
                    .settings
                    .borrow_mut()
                    .privacy
                    .transcript_auto_delete_days = RETENTION_DAYS
                    .get(d.selected() as usize)
                    .copied()
                    .unwrap_or(0);
                persist_prefs(state.clone())();
            });
        }
        dd.set_sensitive(state.settings.borrow().privacy.history_enabled);
        {
            let mut slot = autodelete_dd.borrow_mut();
            *slot = Some(dd.clone());
        }
        b.append(&dd);
        rows.append(&b);
    }
    // Clear-all (tombstones survive for sync safety).
    {
        let (b, _) = row(tr("row.storedtranscripts"));
        let clear = Button::with_label(tr("action.clearalltranscripts"));
        {
            let state = state.clone();
            super::app::connect_confirmed(
                &clear,
                tr("confirm.history.title"),
                tr("confirm.history.body"),
                tr("action.clearalltranscripts"),
                move |_| match state.store.clear_history() {
                    Ok(n) => {
                        eprintln!("[privacy] cleared {n} transcripts");
                        super::app::notify(tr("feedback.cleared"));
                        crate::net::sync_after_change(state.db_path.clone(), state.creds.clone());
                    }
                    Err(e) => {
                        eprintln!("[privacy] clear transcripts: {e}");
                        super::app::notify(tr("feedback.deletefailed"));
                    }
                },
            );
        }
        b.append(&clear);
        rows.append(&b);
    }
    // Keep midway-cancelled dictations as discarded rows (wired).
    {
        let (b, _) = row(tr("row.savediscarded"));
        let sw = Switch::new();
        sw.set_active(
            state
                .settings
                .borrow()
                .privacy
                .save_discarded_transcriptions,
        );
        sw.set_valign(gtk4::Align::Center);
        {
            let state = state.clone();
            sw.connect_state_set(move |_, active| {
                state
                    .settings
                    .borrow_mut()
                    .privacy
                    .save_discarded_transcriptions = active;
                persist_prefs(state.clone())();
                gtk4::glib::Propagation::Proceed
            });
        }
        b.append(&sw);
        rows.append(&b);
    }
    root.append(&card);

    root
}

fn start_reset(button: &Button, state: Rc<AppState>, cleanup_only: bool) {
    let Some(window) = button
        .root()
        .and_then(|root| root.downcast::<gtk4::Window>().ok())
    else {
        return;
    };
    if state.reset_busy.replace(true) {
        return;
    }
    let hold = window.application().map(|app| app.hold());
    window.set_sensitive(false);
    let previous_label = button.label();
    button.set_label(tr("feedback.reset_running"));
    let button = button.downgrade();
    let window = window.downgrade();
    let db = state.db_path.clone();
    gtk4::glib::spawn_future_local(async move {
        let _hold = hold;
        let mut outcome =
            gtk4::gio::spawn_blocking(move || crate::reset::run(&db, cleanup_only)).await;
        if let Ok(Ok(result)) = &mut outcome
            && let Some(fresh) = result.settings.take()
        {
            *state.settings.borrow_mut() = fresh;
            crate::i18n::set_lang(crate::i18n::UiLang::System);
            apply_theme(crate::settings::Theme::System);
        }
        state.reset_busy.set(false);
        if let Some(window) = window.upgrade() {
            window.set_sensitive(true);
        }
        if let Some(button) = button.upgrade() {
            button.set_label(previous_label.as_deref().unwrap_or_default());
        }
        match outcome {
            Ok(Ok(result)) => {
                if window.upgrade().is_some_and(|window| window.is_visible()) {
                    crate::i18n::rebuild_ui();
                    super::app::notify(tr(if result.incomplete {
                        "feedback.reset_incomplete"
                    } else {
                        "feedback.cleared"
                    }));
                }
            }
            Ok(Err(crate::reset::Failure::Cache(error))) => report_download_delete_error(&error),
            Ok(Err(crate::reset::Failure::Database(error))) => {
                eprintln!("[system] reset db: {error}");
                super::app::notify(tr("feedback.deletefailed"));
            }
            Err(_) => super::app::notify(tr("feedback.deletefailed")),
        }
    });
}

fn system_page(state: &Rc<AppState>) -> GtkBox {
    let root = section_box(tr("settings.system"), tr("settings.system.sub"));

    let (card, rows) = group(tr("group.version"));
    let (b, _) = row(tr("row.appversion"));
    let v = Label::new(Some(crate::APP_VERSION));
    v.add_css_class("dim");
    b.append(&v);
    rows.append(&b);
    // Update status, consistent with the Home notice: state from the
    // startup `gh` check (tri-state), manual re-check on demand.
    {
        use crate::update::UpdateState;
        fn update_text() -> String {
            match crate::update::update_state() {
                UpdateState::Newer(v) => trf("sys.update.new", &[("version", &v)]),
                UpdateState::Current => {
                    trf("sys.update.current", &[("version", crate::APP_VERSION)])
                }
                UpdateState::Unknown => tr("sys.update.unknown").to_string(),
            }
        }
        let (b, title) = row(tr("row.appupdate"));
        let status = Label::new(Some(update_text().as_str()));
        status.add_css_class("dim");
        status.set_xalign(0.0);
        status.set_wrap(true);
        // Under the title: three columns do not fit a narrow window.
        let text = GtkBox::new(Orientation::Vertical, 2);
        text.set_hexpand(true);
        b.remove(&title);
        text.append(&title);
        text.append(&status);
        b.append(&text);
        let get = super::app::update_button();
        get.set_visible(crate::update::available_update().is_some());
        let check = Button::with_label(tr("action.check"));
        {
            let status = status.clone();
            let get = get.clone();
            // Poll the background check; give up as failed after ~12 s.
            check.connect_clicked(move |_| {
                crate::update::check_for_updates();
                status.set_text(tr("sys.update.checking"));
                let status = status.clone();
                let get = get.clone();
                let tries = std::rc::Rc::new(std::cell::Cell::new(0));
                gtk4::glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                    tries.set(tries.get() + 1);
                    match crate::update::update_state() {
                        UpdateState::Unknown if tries.get() < 12 => {
                            gtk4::glib::ControlFlow::Continue
                        }
                        UpdateState::Unknown => {
                            status.set_text(tr("sys.update.failed"));
                            gtk4::glib::ControlFlow::Break
                        }
                        _ => {
                            status.set_text(update_text().as_str());
                            get.set_visible(crate::update::available_update().is_some());
                            gtk4::glib::ControlFlow::Break
                        }
                    }
                });
            });
        }
        get.set_halign(gtk4::Align::Start);
        text.append(&get);
        check.set_valign(gtk4::Align::Center);
        b.append(&check);
        rows.append(&b);
    }
    root.append(&card);

    // The cache lives here, not configured: models + runtimes under
    // the data dir. Display + actions only.
    let data_dir = state
        .db_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_default();
    let (card, rows) = group(tr("group.modelcache"));
    {
        let (b, _) = row(tr("row.cachepath"));
        let v = Label::new(Some(data_dir.to_string_lossy().as_ref()));
        v.add_css_class("dim");
        v.set_xalign(0.0);
        v.set_wrap(true);
        v.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        v.set_max_width_chars(48);
        v.set_hexpand(true);
        b.append(&v);
        rows.append(&b);
    }
    let (b, _) = row(tr("row.cacheactions"));
    let open = Button::with_label(tr("action.openfolder"));
    {
        let data_dir = data_dir.clone();
        open.connect_clicked(move |_| {
            let _ = std::fs::create_dir_all(&data_dir);
            if let Err(e) = std::process::Command::new("xdg-open")
                .arg(&data_dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                eprintln!("[system] open cache: {e}");
            }
        });
    }
    let clear = Button::with_label(tr("action.clearcache"));
    {
        let state = state.clone();
        let data_dir = data_dir.clone();
        super::app::connect_confirmed(
            &clear,
            tr("confirm.cache.title"),
            tr("confirm.cache.body"),
            tr("action.clearcache"),
            move |_| {
                let Some(_cache) = lock_download_cache(&data_dir) else {
                    return;
                };
                // Downloads only (models + runtimes): settings, history
                // and identity survive. Next dictation reports exactly
                // what to re-download.
                let mut gone = 0;
                let mut failed = false;
                for sub in ["models", "bin"] {
                    let dir = data_dir.join(sub);
                    if dir.exists() {
                        match std::fs::remove_dir_all(&dir).and(std::fs::create_dir_all(&dir)) {
                            Ok(()) => gone += 1,
                            Err(e) => {
                                failed = true;
                                eprintln!("[system] clear {sub}: {e}");
                            }
                        }
                    }
                }
                eprintln!("[system] cache cleared ({gone}/2 dirs)");
                super::app::notify(tr(if failed {
                    "feedback.deletefailed"
                } else {
                    "feedback.cleared"
                }));
                let _ = state;
            },
        );
    }
    row_actions(&b, &[open.upcast_ref(), clear.upcast_ref()]);
    rows.append(&b);
    root.append(&card);

    let (card, rows) = group(tr("group.danger"));
    let (b, _) = row(tr("row.resetall"));
    let reset = Button::with_label(tr("action.resetdots"));
    reset.set_widget_name("reset-all");
    let recovery = Button::with_label(tr("action.finish_reset"));
    recovery.set_widget_name("finish-reset");
    let pending = state
        .store
        .pending_reset_dirs()
        .is_ok_and(|dirs| !dirs.is_empty());
    reset.set_visible(!pending);
    recovery.set_visible(pending);
    for (button, cleanup_only, title, body, label) in [
        (
            &reset,
            false,
            "confirm.reset.title",
            "confirm.reset.body",
            "action.resetdots",
        ),
        (
            &recovery,
            true,
            "confirm.finish_reset.title",
            "confirm.finish_reset.body",
            "action.finish_reset",
        ),
    ] {
        let state = state.clone();
        super::app::connect_confirmed(button, tr(title), tr(body), tr(label), move |button| {
            start_reset(button, state.clone(), cleanup_only)
        });
    }
    b.append(&reset);
    b.append(&recovery);
    rows.append(&b);
    if pending {
        let notice = Label::new(Some(tr("feedback.reset_incomplete")));
        notice.set_widget_name("reset-incomplete");
        notice.set_wrap(true);
        notice.set_xalign(0.0);
        rows.append(&notice);
    }
    root.append(&card);

    root
}

// ---------------------------------------------------------------- page

fn scrolled_section(content: &GtkBox) -> gtk4::ScrolledWindow {
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scrolled.set_child(Some(&super::app::start_clamp(content)));
    scrolled.set_vexpand(true);
    scrolled
}

pub fn providers_page(state: &Rc<AppState>) -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 0);
    let header_slot = GtkBox::new(Orientation::Vertical, 0);
    header_slot.set_vexpand(false);
    header_slot.add_css_class("provider-header");

    let stack = Stack::new();
    stack.set_widget_name("providers-pages");
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_vexpand(true);
    stack.add_named(&stt_page(state), Some("Speech to Text"));
    for (id, widget) in [
        ("Text Cleanup", text_cleanup_page(state)),
        ("Language Models", language_models_page(state)),
    ] {
        stack.add_named(&scrolled_section(&widget), Some(id));
    }

    // The titles of the two pages are the tabs.
    let tabs = GtkBox::new(Orientation::Horizontal, 20);
    tabs.add_css_class("provider-tabs");
    tabs.set_halign(gtk4::Align::Start);
    let speech = gtk4::ToggleButton::with_label(tr("providers.speech"));
    let cleanup = gtk4::ToggleButton::with_label(tr("settings.cleanup"));
    speech.set_group(Some(&cleanup));
    speech.set_active(true);
    for (tab, section) in [(&speech, "Speech to Text"), (&cleanup, "Text Cleanup")] {
        if let Some(label) = tab.child().and_downcast::<Label>() {
            label.set_wrap(true);
            label.set_xalign(0.0);
            label.add_css_class("page-title");
        }
        tab.connect_clicked(move |tab| super::app::navigate(tab, "providers", section));
        tabs.append(tab);
    }
    let header = header_slot.downgrade();
    stack.connect_visible_child_name_notify(move |stack| {
        // The models page has its own title, and Back.
        if let Some(header) = header.upgrade() {
            header.set_visible(stack.visible_child_name().as_deref() != Some("Language Models"));
        }
        if stack.visible_child_name().as_deref() == Some("Speech to Text") {
            speech.set_active(true);
        } else {
            cleanup.set_active(true);
        }
    });
    header_slot.append(&tabs);
    root.append(&header_slot);
    root.append(&stack);
    root
}

pub fn page(state: &Rc<AppState>) -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 0);
    let stack = Stack::new();
    stack.set_widget_name("settings-pages");
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_vexpand(true);
    root.append(&stack);

    let overview = section_box(tr("settings.title"), "");
    for (title, links, devices) in [
        (
            tr("settings.group.dictation"),
            &[
                (
                    tr("settings.hotkeys"),
                    tr("settings.hotkeys.summary"),
                    "Hotkeys",
                ),
                (
                    tr("settings.clipboard"),
                    tr("settings.clipboard.sub"),
                    "Clipboard",
                ),
            ][..],
            false,
        ),
        (
            tr("settings.group.data"),
            &[(
                tr("settings.privacy"),
                tr("settings.privacy.sub"),
                "Privacy & Data",
            )][..],
            true,
        ),
        (
            tr("settings.group.app"),
            &[
                (
                    tr("settings.preferences"),
                    tr("settings.preferences.sub"),
                    "Preferences",
                ),
                (tr("settings.system"), tr("settings.system.sub"), "System"),
            ][..],
            false,
        ),
    ] {
        let group = GtkBox::new(Orientation::Vertical, 8);
        group.add_css_class("settings-group");
        let label = Label::new(Some(title));
        label.add_css_class("section-title");
        label.set_xalign(0.0);
        group.append(&label);
        let list = super::app::destination_list();
        for &(label, summary, section) in links {
            list.append(&super::app::destination(
                label, summary, "settings", section,
            ));
        }
        if devices {
            list.append(&super::app::devices_destination());
        }
        group.append(&list);
        overview.append(&group);
    }
    stack.add_named(&scrolled_section(&overview), Some("overview"));

    let on_theme: Rc<dyn Fn(Theme)> = Rc::new({
        let state = state.clone();
        move |theme: Theme| {
            state.settings.borrow_mut().preferences.theme = theme;
            persist_prefs(state.clone())();
            apply_theme(theme);
            log_theme_state();
            eprintln!("[app] theme -> {theme:?}");
        }
    });
    for (id, widget) in [
        ("Preferences", preferences_page(state, &on_theme)),
        ("Hotkeys", hotkeys_page(state)),
        ("Clipboard", clipboard_page(state)),
        ("Privacy & Data", privacy_page(state)),
        ("System", system_page(state)),
    ] {
        stack.add_named(&scrolled_section(&widget), Some(id));
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_replaced_in_place_and_keeps_its_behavior() {
        use crate::settings::{ActivationMode, HotkeyBinding};
        let mut bindings = vec![
            HotkeyBinding {
                combo: "Ctrl+Super".into(),
                mode: ActivationMode::Smart,
            },
            HotkeyBinding {
                combo: "F13".into(),
                mode: ActivationMode::Tap,
            },
        ];
        put_shortcut(&mut bindings, Some("Ctrl+Super"), "Ctrl+Alt+D".into()).unwrap();
        assert_eq!(bindings[0].combo, "Ctrl+Alt+D");
        assert_eq!(bindings[0].mode, ActivationMode::Smart);
        // Pressing the same keys again is not a duplicate of itself.
        put_shortcut(&mut bindings, Some("F13"), "F13".into()).unwrap();
        assert_eq!(
            put_shortcut(&mut bindings, None, "Alt+Ctrl+D".into()),
            Err("hotkeys.duplicate")
        );
        assert_eq!(
            put_shortcut(&mut bindings, None, "nonsense".into()),
            Err("hotkeys.invalidcombo")
        );
        assert_eq!(bindings.len(), 2);
        put_shortcut(&mut bindings, None, "F14".into()).unwrap();
        assert_eq!(bindings[2].mode, ActivationMode::Push);
    }

    #[test]
    fn stored_transcription_language_is_preserved_across_model_lists() {
        let mut en_only = SttLang {
            opts: vec!["en".to_string()],
            locked: true,
        };
        assert_eq!(en_only.select_saved("es"), 0);
        assert_eq!(en_only.opts, ["en"]);
        let mut open = SttLang {
            opts: ["auto", "en", "es"].map(String::from).to_vec(),
            locked: false,
        };
        assert_eq!(open.select_saved("es"), 2);
        assert_eq!(open.select_saved("ja"), 3);
        assert_eq!(open.select_saved("ja"), 3);
        assert_eq!(open.select_saved("bad\0code"), gtk4::INVALID_LIST_POSITION);
        assert_eq!(open.opts, ["auto", "en", "es", "ja"]);
    }

    #[test]
    fn shortcut_conflicts_use_parsed_keys_instead_of_spelling() {
        assert!(same_shortcut("ctrl+alt+d", "Alt+Control+D"));
        assert!(same_shortcut("Super+Ctrl", "Control+Super"));
        assert!(same_shortcut("Ctrl+Minus", "Control+-"));
        assert!(!same_shortcut("F13", "F14"));
        assert!(!same_shortcut("", ""));
        assert!(!same_shortcut("Ctrl+D", "Ctrl+Shift+D"));
    }

    #[test]
    fn provider_urls_require_a_host_and_supported_transport() {
        assert!(valid_server_url("http://localhost:11434", false));
        assert!(valid_server_url("https://speech.example.com/api", false));
        assert!(valid_server_url("wss://speech.example.com", true));
        assert!(!valid_server_url("wss://speech.example.com", false));
        for value in [
            "",
            "localhost:11434",
            "file:///tmp/model",
            "https://",
            "ftp://host",
        ] {
            assert!(!valid_server_url(value, true), "{value}");
        }
    }

    #[test]
    fn capture_maps_keys_to_combo_tokens() {
        use gtk4::gdk::Key as K;
        assert_eq!(capture_modifier(K::Control_L, 0), Some(0));
        assert_eq!(capture_modifier(K::Super_R, 0), Some(3));
        assert_eq!(capture_modifier(K::F13, 0), None);
        assert_eq!(capture_token(K::F13, 0), Some("F13"));
        assert_eq!(capture_token(K::space, 0), Some("Space"));
        assert_eq!(capture_token(K::Return, 0), Some("Enter"));
        assert_eq!(capture_token(K::d, 0), Some("D"));
        assert_eq!(capture_token(K::Shift_L, 0), None);
        // Use the physical key even when its symbol differs by layout.
        assert_eq!(capture_token(K::z, 38), Some("A"));
        assert_eq!(capture_token(K::z, 54), Some("C"));
        assert_eq!(capture_modifier(K::z, 62), Some(2));
        assert_eq!(capture_modifier(K::ISO_Level3_Shift, 108), Some(1));
        assert_eq!(capture_token(K::a, u32::MAX), None);
        assert_eq!(capture_token(K::a, 8), None);
        // Every emitted token must survive the listener parser.
        for token in ["F13", "Space", "Enter", "D", "Escape", "Tab"] {
            let combo = combo_string(&[true, false, true, false], Some(token));
            assert!(
                crate::hotkey::parse_combo(&combo).is_some(),
                "roundtrip failed for {combo}"
            );
        }
        // Modifier-only combo is valid (matches OpenWhispr support).
        assert!(
            crate::hotkey::parse_combo(&combo_string(&[true, false, false, true], None)).is_some()
        );
    }
}
