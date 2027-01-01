//! Settings directory and search. Only index static labels, never user values.
use crate::app::{self, AppState, find_named};
use crate::i18n::{tr, try_lookup};
use crate::settings::MicSelection;
use crate::textnorm::norm_string;
use gtk4::{Box as GtkBox, Label, Orientation, SearchEntry};
use libadwaita::prelude::*;
use std::rc::Rc;

struct Link {
    title: &'static str,
    subtitle: &'static str,
    icon: &'static str,
    section: &'static str,
    anchor: &'static str,
    terms: &'static str,
}

impl Link {
    fn row(&self) -> libadwaita::ActionRow {
        let row = app::destination(
            tr(self.title),
            tr(self.subtitle),
            self.icon,
            "settings",
            self.section,
        );
        let anchor = self.anchor;
        // destination() first selects the correct page. Reveal any nested
        // controls there, including previously folded advanced options.
        if !anchor.is_empty() {
            row.connect_activated(move |row| {
                if let Some(target) = row
                    .root()
                    .and_then(|root| find_named(root.upcast_ref(), anchor))
                {
                    super::open_section(&target);
                }
            });
        }
        row
    }

    fn keywords(&self) -> String {
        let mut words = String::new();
        for key in [self.title, self.subtitle]
            .into_iter()
            .chain(self.terms.split_whitespace())
        {
            if let Some((en, es)) = try_lookup(key) {
                words.push_str(en);
                words.push(' ');
                words.push_str(es);
            } else {
                words.push_str(key);
            }
            words.push(' ');
        }
        norm_string(&words)
    }
}

// One row per destination, with additional targets inside long pages when
// searching. Terms may be translation keys or common names for the feature.
const GROUPS: &[(&str, &[Link])] = &[
    (
        "settings.group.dictation",
        &[
            Link {
                title: "settings.hotkeys",
                subtitle: "settings.hotkeys.summary",
                icon: "input-keyboard-symbolic",
                section: "Hotkeys",
                anchor: "",
                terms: "hotkeys.add hotkeys.holdlong hotkeys.presstoggle hotkey keyboard teclado push to talk",
            },
            Link {
                title: "settings.audio",
                subtitle: "settings.audio.sub",
                icon: "audio-input-microphone-symbolic",
                section: "Audio",
                anchor: "",
                terms: "row.micinput row.micunlisted row.micwarm row.micextra latency latencia",
            },
            Link {
                title: "settings.clipboard",
                subtitle: "settings.clipboard.sub",
                icon: "edit-paste-symbolic",
                section: "Clipboard",
                anchor: "",
                terms: "row.autopaste row.keepclip row.hidehistory group.clipboard",
            },
            Link {
                title: "group.floating",
                subtitle: "settings.indicator.sub",
                icon: "media-record-symbolic",
                section: "Indicator",
                anchor: "",
                terms: "row.startpos row.animation row.bars row.height row.ornament row.idle pill overlay waveform floating flotante",
            },
        ],
    ),
    (
        "settings.group.app",
        &[
            Link {
                title: "settings.preferences",
                subtitle: "settings.preferences.sub",
                icon: "preferences-desktop-appearance-symbolic",
                section: "Preferences",
                anchor: "",
                terms: "row.theme opt.light opt.dark general",
            },
            Link {
                title: "settings.privacy",
                subtitle: "settings.privacy.summary",
                icon: "preferences-system-privacy-symbolic",
                section: "Privacy & Data",
                anchor: "",
                terms: "group.audioret row.keepaudio row.autodeleteaudio row.storedaudio retention retencion",
            },
        ],
    ),
];

// Found by searching. Pages with their own place in the sidebar are not
// repeated in the directory.
const SHORTCUTS: &[Link] = &[
    Link {
        title: "providers.speech",
        subtitle: "settings.speech.sub",
        icon: "audio-x-generic-symbolic",
        section: "Speech to Text",
        anchor: "",
        terms: "nav.providers settings.stt stt",
    },
    Link {
        title: "settings.cleanup",
        subtitle: "settings.cleanup.summary",
        icon: "document-edit-symbolic",
        section: "Text Cleanup",
        anchor: "",
        terms: "settings.cleanup.sub grammar punctuation",
    },
    Link {
        title: "group.speechengine",
        subtitle: "settings.engine.sub",
        icon: "audio-card-symbolic",
        section: "Speech to Text",
        anchor: "speech-engines",
        terms: "speech engine motor de voz engine.autostart engine.keepwarm engine.old",
    },
    Link {
        title: "group.sharing",
        subtitle: "share.enable.about",
        icon: "network-server-symbolic",
        section: "Speech to Text",
        anchor: "sharing",
        terms: "devices dispositivos share.enable share.who share.port share.password share.at_once share.address sharing server servidor network red",
    },
    Link {
        title: "nav.devices",
        subtitle: "sync.subtitle",
        icon: "preferences-system-devices-symbolic",
        section: "Devices",
        anchor: "",
        terms: "sync.svc.switch sync.svc.advertise sync.add.title sync.nearby.title sync.requests.title pair emparejar",
    },
    Link {
        title: "row.hotkeysource",
        subtitle: "settings.hotkeys",
        icon: "input-keyboard-symbolic",
        section: "Hotkeys",
        anchor: "shortcut-options",
        terms: "hotkeys.type group.advanced evdev portal x11 wayland",
    },
    Link {
        title: "group.sound",
        subtitle: "settings.audio",
        icon: "audio-volume-high-symbolic",
        section: "Audio",
        anchor: "dictation-sound",
        terms: "row.dictsounds row.pausemedia music musica",
    },
    Link {
        title: "group.pastetools",
        subtitle: "settings.clipboard",
        icon: "edit-paste-symbolic",
        section: "Clipboard",
        anchor: "paste-tools",
        terms: "row.copybackend row.pastebackend row.pastecombo backend wtype xdotool",
    },
    Link {
        title: "row.uilang",
        subtitle: "settings.preferences",
        icon: "preferences-desktop-locale-symbolic",
        section: "Preferences",
        anchor: "language-picker",
        terms: "app ui",
    },
    Link {
        title: "engine.device",
        subtitle: "providers.speech",
        icon: "audio-card-symbolic",
        section: "Speech to Text",
        anchor: "speech-device",
        terms: "gpu cpu cuda vulkan vram",
    },
    Link {
        title: "row.sttlang",
        subtitle: "providers.speech",
        icon: "preferences-desktop-locale-symbolic",
        section: "Speech to Text",
        anchor: "transcription-language-picker",
        terms: "stt.language.detect",
    },
    Link {
        title: "stt.models.title",
        subtitle: "providers.speech",
        icon: "audio-x-generic-symbolic",
        section: "Speech to Text",
        anchor: "speech-models",
        terms: "action.download whisper turbo parakeet nemotron oruk nvidia cohere qwen whistle",
    },
    Link {
        title: "providers.capture",
        subtitle: "providers.speech",
        icon: "audio-input-microphone-symbolic",
        section: "Speech to Text",
        anchor: "speech-capture",
        terms: "row.vad row.vadthreshold vad",
    },
    Link {
        title: "row.livepreview",
        subtitle: "providers.speech",
        icon: "media-record-symbolic",
        section: "Speech to Text",
        anchor: "live-preview",
        terms: "live text streaming",
    },
    Link {
        title: "row.specenable",
        subtitle: "group.spec",
        icon: "audio-x-generic-symbolic",
        section: "Speech to Text",
        anchor: "early-transcription",
        terms: "row.specupdate row.specoverlap speculative passes especulativas",
    },
    Link {
        title: "stt.remote.add",
        subtitle: "providers.speech",
        icon: "network-server-symbolic",
        section: "Speech to Text",
        anchor: "remote-engine-form",
        terms: "row.provider row.apikey row.serverurl row.streaming streaming websocket cloud nube",
    },
    Link {
        title: "action.editprompt",
        subtitle: "settings.cleanup",
        icon: "document-edit-symbolic",
        section: "Text Cleanup",
        anchor: "edit-prompt",
        terms: "row.customprompt row.resettodefault",
    },
    Link {
        title: "settings.lm",
        subtitle: "settings.cleanup",
        icon: "accessories-text-editor-symbolic",
        section: "Language Models",
        anchor: "",
        terms: "group.lmmodels cleaner.pack cleaner.models llm gemma",
    },
    Link {
        title: "group.lmadd",
        subtitle: "settings.lm",
        icon: "list-add-symbolic",
        section: "Language Models",
        anchor: "add-language-model",
        terms: "row.lmtype row.name row.ollamaurl row.ollamamodel row.keepalive row.thinking row.numctx row.apikey cloud nube llm",
    },
    Link {
        title: "group.transcripts",
        subtitle: "settings.privacy",
        icon: "view-list-symbolic",
        section: "Privacy & Data",
        anchor: "transcripts",
        terms: "row.keephistory row.autodelete row.storedtranscripts row.savediscarded history retention retencion",
    },
    Link {
        title: "sync.device.title",
        subtitle: "nav.devices",
        icon: "network-workgroup-symbolic",
        section: "Devices",
        anchor: "sync-identity",
        terms: "sync.device.name sync.device.id sync.device.port",
    },
    Link {
        title: "group.modelcache",
        subtitle: "settings.privacy",
        icon: "folder-symbolic",
        section: "Privacy & Data",
        anchor: "model-cache",
        terms: "row.cachepath row.cacheactions action.clearcache",
    },
    Link {
        title: "row.resetall",
        subtitle: "settings.privacy",
        icon: "edit-clear-all-symbolic",
        section: "Privacy & Data",
        anchor: "reset-data",
        terms: "group.danger reset",
    },
];

fn results(query: &str) -> Vec<&'static Link> {
    let query = norm_string(query.trim());
    if query.is_empty() {
        return Vec::new();
    }
    let mut links: Vec<_> = GROUPS
        .iter()
        .flat_map(|(_, links)| *links)
        .chain(SHORTCUTS)
        .filter(|link| {
            let keywords = link.keywords();
            query.split_whitespace().all(|word| keywords.contains(word))
        })
        .collect();
    links.sort_by_cached_key(|link| {
        let (en, es) = try_lookup(link.title).unwrap();
        let titles = [norm_string(en), norm_string(es)];
        let exact = titles.contains(&query);
        let title_match = titles
            .iter()
            .any(|title| query.split_whitespace().all(|word| title.contains(word)));
        // An exact control label ("Clipboard") outranks a partial match
        // inside a nested option ("Clipboard tool").
        let control_match = link.terms.split_whitespace().any(|key| {
            try_lookup(key)
                .is_some_and(|(en, es)| norm_string(en) == query || norm_string(es) == query)
        });
        (!exact, !control_match, !title_match, link.anchor.is_empty())
    });
    links
}

/// The current choice, for the two settings dictation depends on.
fn current(state: &AppState, section: &str) -> Option<String> {
    let settings = state.settings.borrow();
    match section {
        "Hotkeys" => {
            let bindings = settings.hotkeys.effective_hotkeys();
            let combos: Vec<_> = bindings.iter().map(|b| b.combo.as_str()).collect();
            (!combos.is_empty()).then(|| combos.join(", "))
        }
        "Audio" => Some(match settings.preferences.mic_selection {
            MicSelection::System => tr("opt.sysdefault").to_string(),
            MicSelection::BuiltIn => tr("opt.builtin").to_string(),
            MicSelection::Specific => {
                let id = &settings.preferences.mic_device_id;
                crate::mic::input_sources()
                    .into_iter()
                    .find(|source| source.name == *id)
                    .map_or_else(
                        || tr("row.micunlisted").to_string() + id,
                        |source| source.description,
                    )
            }
        }),
        _ => None,
    }
}

fn directory(state: &Rc<AppState>, split: &libadwaita::Breakpoint) -> GtkBox {
    let groups = GtkBox::new(Orientation::Vertical, 24);
    for &(key, links) in GROUPS {
        let group = GtkBox::new(Orientation::Vertical, 8);
        let title = Label::new(Some(tr(key)));
        title.add_css_class("section-title");
        title.set_xalign(0.0);
        group.append(&title);
        for links in links.chunks(2) {
            let pair = app::stack_or_pair(split, 8);
            for link in links {
                let row = link.row();
                row.set_vexpand(true);
                let (state, section) = (state.clone(), link.section);
                row.connect_map(move |row| {
                    if let Some(value) = current(&state, section) {
                        row.set_subtitle(&value);
                    }
                });
                let list = app::destination_list();
                list.set_vexpand(false);
                list.append(&row);
                pair.append(&list);
            }
            group.append(&pair);
        }
        groups.append(&group);
    }
    let version = Label::new(Some(&format!("MyWhisper {}", crate::APP_VERSION)));
    version.add_css_class("dim");
    version.set_xalign(0.0);
    version.set_selectable(true);
    groups.append(&version);
    groups
}

pub(super) fn page(state: &Rc<AppState>) -> libadwaita::BreakpointBin {
    let root = super::section_box(tr("settings.title"), "");
    root.add_css_class("part-scrolls");
    let (page, split) = app::paired_page(&root);
    let search = SearchEntry::new();
    search.set_placeholder_text(Some(tr("settings.search")));
    search.set_widget_name("settings-search");
    search.set_tooltip_text(Some(&format!("{}  (Ctrl+,)", tr("settings.search"))));
    search.set_margin_end(app::SCROLL_GUTTER);
    root.append(&search);

    let body = GtkBox::new(Orientation::Vertical, 0);
    let groups = directory(state, &split);
    let matches = app::destination_list();
    matches.add_css_class("search-results");
    matches.set_visible(false);
    let empty = Label::new(Some(tr("settings.noresults")));
    empty.add_css_class("dim");
    empty.set_visible(false);
    body.append(&groups);
    body.append(&matches);
    body.append(&empty);
    body.set_margin_end(app::SCROLL_GUTTER);
    let scroll = super::scrolled_section(&body);
    root.append(&scroll);
    let first = matches.downgrade();
    search.connect_activate(move |_| {
        if let Some(row) = first
            .upgrade()
            .and_then(|list| list.row_at_index(0))
            .and_downcast::<libadwaita::ActionRow>()
        {
            libadwaita::prelude::ActionRowExt::activate(&row);
        }
    });
    search.connect_stop_search(|entry| entry.set_text(""));
    search.connect_changed(move |entry| {
        let query = entry.text();
        matches.remove_all();
        let searching = !query.trim().is_empty();
        groups.set_visible(!searching);
        if searching {
            for link in results(&query) {
                matches.append(&link.row());
            }
        }
        let found = matches.first_child().is_some();
        matches.set_visible(found);
        empty.set_visible(searching && !found);
        scroll.vadjustment().set_value(0.0);
    });
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_index_uses_known_labels() {
        for (group, _) in GROUPS {
            assert!(try_lookup(group).is_some(), "{group}");
        }
        for link in GROUPS.iter().flat_map(|(_, links)| *links).chain(SHORTCUTS) {
            for key in [link.title, link.subtitle].into_iter().chain(
                link.terms
                    .split_whitespace()
                    .filter(|word| word.contains('.')),
            ) {
                assert!(try_lookup(key).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn search_accepts_both_languages_and_technical_terms() {
        for (query, title) in [
            ("  MICROFONO ", "settings.audio"),
            ("Idioma de transcripción", "row.sttlang"),
            ("interface language", "row.uilang"),
            ("sharing password", "group.sharing"),
            ("contrasena", "group.sharing"),
            ("gpu", "engine.device"),
            ("Ollama", "group.lmadd"),
            ("live preview", "row.livepreview"),
            ("preview live", "row.livepreview"),
            ("clipboard", "settings.clipboard"),
            ("history retention", "group.transcripts"),
            ("speculative", "row.specenable"),
        ] {
            assert_eq!(
                results(query).first().map(|link| link.title),
                Some(title),
                "{query}"
            );
        }
        assert!(results("  ").is_empty());
        assert!(results("unknownsetting").is_empty());
    }
}
