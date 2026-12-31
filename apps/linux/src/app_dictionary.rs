//! Words bias supported engines; spoken snippets replace transcript phrases.
//! CRUD persists to versioned tables. Editing survives background refreshes.
use crate::app::{AppState, page_heading, toast, undo_toast};
use crate::i18n::{tr, trf};
use gtk4::prelude::*;
use gtk4::{Box as GtkBox, Button, Entry, Label, Orientation, TextView, ToggleButton, glib};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

fn clear_box(container: &GtkBox) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

fn hint(parent: &GtkBox, text: &str) {
    let label = Label::new(Some(text));
    label.add_css_class("dim");
    label.set_xalign(0.0);
    label.set_wrap(true);
    parent.append(&label);
}

fn field_label(parent: &GtkBox, text: &str) {
    let label = Label::new(Some(text));
    label.add_css_class("row-label");
    label.set_xalign(0.0);
    parent.append(&label);
}

fn action(text: &str, primary: bool) -> Button {
    let button = Button::with_label(text);
    button.set_valign(gtk4::Align::Center);
    if primary {
        button.add_css_class("suggested-action");
    }
    button
}

fn changed(state: &Rc<AppState>) {
    let mut settings = state.settings.borrow_mut();
    settings.dictionary.words = state.store.load_words().unwrap_or_default();
    settings.dictionary.snippets = state.store.load_snippets().unwrap_or_default();
    drop(settings);
    crate::net::sync_after_change(state.db_path.clone(), state.creds.clone());
}

type Fill = fn(&GtkBox, &Rc<AppState>);
type UndoDelete = Box<dyn Fn(&AppState) -> rusqlite::Result<()>>;

/// Take a row out of its list. A draft open in another row stays, and the
/// background refresh catches up when it is closed.
fn removed(card: &GtkBox, state: &Rc<AppState>, message: &str, fill: Fill, undo: UndoDelete) {
    let Some(list) = card.parent().and_downcast::<GtkBox>() else {
        return;
    };
    let refill = move |list: &GtkBox, state: &Rc<AppState>| {
        changed(state);
        if !editing(list) {
            fill(list, state);
        }
    };
    card.set_visible(false);
    refill(&list, state);
    let state = state.clone();
    undo_toast(&list.clone(), message, move || {
        if undo(&state).is_err() {
            crate::app::notify(tr("feedback.undofailed"));
            return;
        }
        refill(&list, &state);
    });
}

fn invalid(entry: &Entry, message: &str) {
    entry.add_css_class("error");
    entry.grab_focus();
    toast(entry, message);
}

fn labeled_entry(text: &str, label: &str) -> Entry {
    let entry = Entry::new();
    entry.set_text(text);
    entry.set_hexpand(true);
    entry.update_property(&[gtk4::accessible::Property::Label(label)]);
    entry.connect_changed(|entry| entry.remove_css_class("error"));
    entry
}

fn duplicate_word(state: &AppState, value: &str, original: Option<&str>) -> bool {
    // Spelling identity is accent-sensitive: "si"/"sí" and "papa"/"papá"
    // are distinct words. dict_key unifies only case and canonical
    // composed/decomposed spellings.
    let norm = crate::textnorm::dict_key(value);
    state
        .store
        .load_words()
        .unwrap_or_default()
        .iter()
        .any(|word| Some(word.as_str()) != original && crate::textnorm::dict_key(word) == norm)
}

fn duplicate_snippet(state: &AppState, value: &str, original: Option<&str>) -> bool {
    // Same fold as expansion matching: case- and accent-insensitive,
    // so "Óscar" and "oscar" count as the same trigger.
    let triggers: HashSet<_> = value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(crate::textnorm::norm_string)
        .collect();
    state
        .store
        .load_snippets()
        .unwrap_or_default()
        .iter()
        .any(|snippet| {
            Some(snippet.trigger.as_str()) != original
                && snippet
                    .triggers()
                    .iter()
                    .map(|trigger| crate::textnorm::norm_string(trigger))
                    .any(|trigger| triggers.contains(&trigger))
        })
}

/// The words of a dictation, once each, without the punctuation around them.
fn words_in(text: &str) -> Vec<&str> {
    let mut seen = HashSet::new();
    text.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && seen.insert(crate::textnorm::dict_key(word)))
        .collect()
}

/// Correct a word of a dictation and add it to the dictionary.
pub(crate) fn add_word_dialog(
    from: &impl IsA<gtk4::Widget>,
    state: &Rc<AppState>,
    text: &str,
    selected: &str,
) {
    use libadwaita::prelude::*;
    let dialog = libadwaita::AlertDialog::builder()
        .heading(tr("home.addword"))
        .body(tr("home.addword.help"))
        .build();
    dialog.add_responses(&[
        ("cancel", tr("action.cancel")),
        ("add", tr("dict.words.create")),
    ]);
    dialog.set_close_response("cancel");
    dialog.set_default_response(Some("add"));
    dialog.set_response_appearance("add", libadwaita::ResponseAppearance::Suggested);
    dialog.set_response_enabled("add", false);

    let content = GtkBox::new(Orientation::Vertical, 12);
    let entry = labeled_entry("", tr("dict.words.label"));
    entry.set_widget_name("history-word");
    entry.set_activates_default(true);
    let words = gtk4::FlowBox::new();
    words.set_selection_mode(gtk4::SelectionMode::None);
    words.set_max_children_per_line(20);
    words.set_column_spacing(4);
    words.set_row_spacing(4);
    for word in words_in(text) {
        let button = action(word, false);
        let entry = entry.clone();
        button.connect_clicked(move |button| {
            entry.set_text(&button.label().unwrap_or_default());
            entry.grab_focus();
        });
        words.append(&button);
    }
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(200);
    scroll.set_child(Some(&words));
    content.append(&scroll);
    content.append(&entry);
    let duplicate = Label::new(Some(tr("dict.duplicate")));
    duplicate.add_css_class("warn");
    duplicate.set_wrap(true);
    duplicate.set_xalign(0.0);
    duplicate.set_visible(false);
    content.append(&duplicate);
    dialog.set_extra_child(Some(&content));
    {
        let state = state.clone();
        let dialog = dialog.downgrade();
        entry.connect_changed(move |entry| {
            let Some(dialog) = dialog.upgrade() else {
                return;
            };
            let value = entry.text().trim().to_string();
            let known = duplicate_word(&state, &value, None);
            duplicate.set_visible(known);
            dialog.set_response_enabled("add", !value.is_empty() && !known);
        });
    }
    entry.set_text(selected.trim());
    {
        let state = state.clone();
        let from = from.as_ref().clone();
        let entry = entry.clone();
        dialog.connect_response(Some("add"), move |_, _| {
            let value = entry.text().trim().to_string();
            if state.store.upsert_word(&value, &state.node_id).is_err() {
                toast(&from, tr("feedback.savefailed"));
                return;
            }
            changed(&state);
            crate::app::notify(&trf("home.addword.done", &[("word", &value)]));
        });
    }
    dialog.present(Some(from));
    entry.grab_focus();
}

fn word_card(state: &Rc<AppState>, card: &GtkBox, word: &str, editing: bool) {
    clear_box(card);
    if editing {
        card.add_css_class("editing");
        card.remove_css_class("link-buttons");
    } else {
        card.remove_css_class("editing");
        card.add_css_class("link-buttons");
    }
    if !editing {
        let label = Label::new(Some(word));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_wrap(true);
        label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        label.set_selectable(true);
        card.append(&label);
        let edit = action(tr("action.edit"), false);
        {
            let state = state.clone();
            let card = card.clone();
            let word = word.to_string();
            edit.connect_clicked(move |_| word_card(&state, &card, &word, true));
        }
        card.append(&edit);
        let delete = action(tr("action.delete"), false);
        delete.add_css_class("destructive-action");
        {
            let state = state.clone();
            let card = card.clone();
            let word = word.to_string();
            delete.connect_clicked(move |button| {
                if state.store.delete_word(&word, &state.node_id).is_err() {
                    toast(button, tr("feedback.deletefailed"));
                    return;
                }
                let message = trf("dict.word.deleted", &[("word", &word)]);
                let word = word.clone();
                removed(
                    &card,
                    &state,
                    &message,
                    fill_words,
                    Box::new(move |state| state.store.upsert_word(&word, &state.node_id)),
                );
            });
        }
        card.append(&delete);
    } else {
        let entry = labeled_entry(word, tr("dict.words.label"));
        card.append(&entry);
        let save = action(tr("action.save"), true);
        let commit: Rc<dyn Fn()> = Rc::new({
            let state = state.clone();
            let card = card.clone();
            let entry = entry.clone();
            let original = word.to_string();
            move || {
                let value = entry.text().trim().to_string();
                if value.is_empty() {
                    invalid(&entry, tr("dict.required"));
                    return;
                }
                if duplicate_word(&state, &value, Some(&original)) {
                    invalid(&entry, tr("dict.duplicate"));
                    return;
                }
                if value != original {
                    // Save the replacement first so a failed save never loses the original.
                    if state
                        .store
                        .upsert_word(&value, &state.node_id)
                        .and_then(|_| state.store.delete_word(&original, &state.node_id))
                        .is_err()
                    {
                        toast(&entry, tr("feedback.savefailed"));
                        return;
                    }
                    changed(&state);
                }
                toast(&entry, tr("feedback.saved"));
                word_card(&state, &card, &value, false);
            }
        });
        let enter = commit.clone();
        entry.connect_activate(move |_| enter());
        save.connect_clicked(move |_| commit());
        card.append(&save);
        let cancel = action(tr("action.cancel"), false);
        {
            let state = state.clone();
            let card = card.clone();
            let word = word.to_string();
            cancel.connect_clicked(move |_| word_card(&state, &card, &word, false));
        }
        card.append(&cancel);
        entry.grab_focus();
    }
}

const ROWS: &[&str] = &["card", "settings-rows"];

fn fill_words(list: &GtkBox, state: &Rc<AppState>) {
    clear_box(list);
    let words = state.store.load_words().unwrap_or_default();
    list.set_css_classes(if words.is_empty() { &[] } else { ROWS });
    if words.is_empty() {
        hint(list, tr("dict.words.empty"));
    }
    for word in words {
        let card = GtkBox::new(Orientation::Horizontal, 8);
        card.add_css_class("setting-row");
        word_card(state, &card, &word, false);
        list.append(&card);
    }
}

fn words_tab(state: &Rc<AppState>) -> (GtkBox, GtkBox) {
    let root = GtkBox::new(Orientation::Vertical, 12);
    hint(&root, tr("dict.words.hint"));
    let row = GtkBox::new(Orientation::Horizontal, 8);
    let entry = labeled_entry("", tr("dict.words.label"));
    entry.set_widget_name("new-word");
    entry.set_placeholder_text(Some(tr("dict.words.add")));
    row.append(&entry);
    let add = action(tr("dict.words.create"), true);
    row.append(&add);
    root.append(&row);
    let list = GtkBox::new(Orientation::Vertical, 0);
    root.append(&list);
    fill_words(&list, state);
    let commit: Rc<dyn Fn()> = Rc::new({
        let state = state.clone();
        let list = list.clone();
        let entry = entry.clone();
        move || {
            let value = entry.text().trim().to_string();
            if value.is_empty() {
                invalid(&entry, tr("dict.required"));
                return;
            }
            if duplicate_word(&state, &value, None) {
                invalid(&entry, tr("dict.duplicate"));
                return;
            }
            if state.store.upsert_word(&value, &state.node_id).is_err() {
                toast(&entry, tr("feedback.savefailed"));
                return;
            }
            entry.set_text("");
            changed(&state);
            fill_words(&list, &state);
            toast(&entry, tr("feedback.saved"));
            entry.grab_focus();
        }
    });
    let enter = commit.clone();
    entry.connect_activate(move |_| enter());
    add.connect_clicked(move |_| commit());
    (root, list)
}

fn snippet_text(view: &TextView) -> String {
    let buffer = view.buffer();
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), false)
        .to_string()
}

fn text_field(text: &str) -> TextView {
    let view = TextView::new();
    view.buffer().set_text(text);
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    view.set_size_request(-1, 90);
    view.update_property(&[gtk4::accessible::Property::Label(tr(
        "dict.snippets.expansion",
    ))]);
    view
}

fn snippet_card(
    state: &Rc<AppState>,
    card: &GtkBox,
    trigger: &str,
    replacement: &str,
    editing: bool,
) {
    clear_box(card);
    if editing {
        card.add_css_class("editing");
        card.remove_css_class("link-buttons");
    } else {
        card.remove_css_class("editing");
        card.add_css_class("link-buttons");
    }
    if !editing {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let label = Label::new(Some(trigger));
        label.add_css_class("row-label");
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_wrap(true);
        label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        row.append(&label);
        let edit = action(tr("action.edit"), false);
        {
            let state = state.clone();
            let card = card.clone();
            let trigger = trigger.to_string();
            let replacement = replacement.to_string();
            edit.connect_clicked(move |_| {
                snippet_card(&state, &card, &trigger, &replacement, true)
            });
        }
        row.append(&edit);
        let delete = action(tr("action.delete"), false);
        delete.add_css_class("destructive-action");
        {
            let state = state.clone();
            let card = card.clone();
            let trigger = trigger.to_string();
            let replacement = replacement.to_string();
            delete.connect_clicked(move |button| {
                if state
                    .store
                    .delete_snippet(&trigger, &state.node_id)
                    .is_err()
                {
                    toast(button, tr("feedback.deletefailed"));
                    return;
                }
                let (trigger, replacement) = (trigger.clone(), replacement.clone());
                removed(
                    &card,
                    &state,
                    tr("dict.snippet.deleted"),
                    fill_snippets,
                    Box::new(move |state| {
                        state
                            .store
                            .upsert_snippet(&trigger, &replacement, &state.node_id)
                    }),
                );
            });
        }
        row.append(&delete);
        card.append(&row);
        let body = Label::new(Some(replacement));
        body.set_xalign(0.0);
        body.set_wrap(true);
        body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        body.set_selectable(true);
        body.add_css_class("dim");
        card.append(&body);
    } else {
        field_label(card, tr("dict.snippets.label"));
        let input = labeled_entry(trigger, tr("dict.snippets.label"));
        card.append(&input);
        field_label(card, tr("dict.snippets.expansion"));
        let expansion = text_field(replacement);
        card.append(&expansion);
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.set_halign(gtk4::Align::End);
        let cancel = action(tr("action.cancel"), false);
        {
            let state = state.clone();
            let card = card.clone();
            let trigger = trigger.to_string();
            let replacement = replacement.to_string();
            cancel.connect_clicked(move |_| {
                snippet_card(&state, &card, &trigger, &replacement, false)
            });
        }
        row.append(&cancel);
        let save = action(tr("action.save"), true);
        {
            let state = state.clone();
            let card = card.clone();
            let original = trigger.to_string();
            let input = input.clone();
            save.connect_clicked(move |button| {
                let trigger = input.text().trim().to_string();
                let replacement = snippet_text(&expansion).trim().to_string();
                if trigger.split(',').all(|part| part.trim().is_empty()) || replacement.is_empty() {
                    invalid(&input, tr("dict.snippets.required"));
                    return;
                }
                if duplicate_snippet(&state, &trigger, Some(&original)) {
                    invalid(&input, tr("dict.duplicate"));
                    return;
                }
                let result = state
                    .store
                    .upsert_snippet(&trigger, &replacement, &state.node_id)
                    .and_then(|_| {
                        if trigger != original {
                            state.store.delete_snippet(&original, &state.node_id)
                        } else {
                            Ok(())
                        }
                    });
                if result.is_err() {
                    toast(button, tr("feedback.savefailed"));
                    return;
                }
                toast(button, tr("feedback.saved"));
                changed(&state);
                snippet_card(&state, &card, &trigger, &replacement, false);
            });
        }
        row.append(&save);
        card.append(&row);
        input.grab_focus();
    }
}

fn fill_snippets(list: &GtkBox, state: &Rc<AppState>) {
    clear_box(list);
    let snippets = state.store.load_snippets().unwrap_or_default();
    list.set_css_classes(if snippets.is_empty() { &[] } else { ROWS });
    if snippets.is_empty() {
        hint(list, tr("dict.snippets.empty"));
    }
    for snippet in snippets {
        let card = GtkBox::new(Orientation::Vertical, 4);
        card.add_css_class("setting-row");
        snippet_card(state, &card, &snippet.trigger, &snippet.replacement, false);
        list.append(&card);
    }
}

fn snippets_tab(state: &Rc<AppState>) -> (GtkBox, GtkBox) {
    let root = GtkBox::new(Orientation::Vertical, 12);
    hint(&root, tr("dict.snippets.hint"));
    let form = GtkBox::new(Orientation::Vertical, 10);
    form.add_css_class("card");
    field_label(&form, tr("dict.snippets.label"));
    let trigger = labeled_entry("", tr("dict.snippets.label"));
    trigger.set_widget_name("snippet-trigger");
    trigger.set_placeholder_text(Some(tr("dict.snippets.trigger")));
    form.append(&trigger);
    field_label(&form, tr("dict.snippets.expansion"));
    let expansion = text_field("");
    expansion.set_widget_name("snippet-expansion");
    form.append(&expansion);
    let create = action(tr("dict.snippets.create"), true);
    create.set_halign(gtk4::Align::End);
    form.append(&create);
    root.append(&form);
    let list = GtkBox::new(Orientation::Vertical, 0);
    root.append(&list);
    fill_snippets(&list, state);
    {
        let state = state.clone();
        let list = list.clone();
        create.connect_clicked(move |button| {
            let value = trigger.text().trim().to_string();
            let replacement = snippet_text(&expansion).trim().to_string();
            if value.split(',').all(|part| part.trim().is_empty()) || replacement.is_empty() {
                invalid(&trigger, tr("dict.snippets.required"));
                return;
            }
            if duplicate_snippet(&state, &value, None) {
                invalid(&trigger, tr("dict.duplicate"));
                return;
            }
            if state
                .store
                .upsert_snippet(&value, &replacement, &state.node_id)
                .is_err()
            {
                toast(button, tr("feedback.savefailed"));
                return;
            }
            trigger.set_text("");
            expansion.buffer().set_text("");
            changed(&state);
            fill_snippets(&list, &state);
            toast(button, tr("feedback.saved"));
            trigger.grab_focus();
        });
    }
    (root, list)
}

fn editing(list: &GtkBox) -> bool {
    let mut child = list.first_child();
    while let Some(card) = child {
        if card.has_css_class("editing") {
            return true;
        }
        child = card.next_sibling();
    }
    false
}

pub fn page(state: &Rc<AppState>) -> libadwaita::BreakpointBin {
    let col = GtkBox::new(Orientation::Vertical, 18);
    col.add_css_class("page");
    let (root, split) = super::app::paired_page(&col);

    let header = super::app::stack_or_pair(&split, 12);
    let subtitle = page_heading(&header, tr("dict.title"), tr("dict.subtitle"));
    subtitle.set_visible(false);
    split.add_setter(&subtitle, "visible", Some(&true.to_value()));
    let devices = super::app::destination_list();
    let sync = super::app::devices_destination();
    sync.set_property("subtitle", "");
    split.add_setter(&sync, "subtitle", Some(&tr("devices.subtitle").to_value()));
    devices.append(&sync);
    header.append(&devices);
    col.append(&header);

    // Keep both editors in place. In a narrow window show just the one
    // selected by the tabs, following focus when the columns fold together.
    let tabs = GtkBox::new(Orientation::Horizontal, 22);
    tabs.add_css_class("dictionary-tabs");
    split.add_setter(&tabs, "visible", Some(&false.to_value()));
    col.append(&tabs);
    let columns = GtkBox::new(Orientation::Horizontal, 32);
    columns.set_homogeneous(true);
    columns.set_vexpand(true);
    col.append(&columns);
    let (words_root, words_list) = words_tab(state);
    let (snippets_root, snippets_list) = snippets_tab(state);
    let words = ToggleButton::with_label(tr("dict.tab.words"));
    let snippets = ToggleButton::with_label(tr("dict.tab.snippets"));
    snippets.set_widget_name("snippets-tab");
    snippets.set_group(Some(&words));
    words.set_active(true);
    for (tab, editor, name) in [
        (words, words_root, "words-pane"),
        (snippets, snippets_root, "snippets-pane"),
    ] {
        tabs.append(&tab);
        let pane = GtkBox::new(Orientation::Vertical, 12);
        pane.set_widget_name(name);
        let heading = Label::new(tab.label().as_deref());
        heading.add_css_class("section-title");
        heading.set_xalign(0.0);
        tabs.bind_property("visible", &heading, "visible")
            .invert_boolean()
            .sync_create()
            .build();
        pane.append(&heading);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&editor));
        pane.append(&scroll);
        columns.append(&pane);
        gtk4::ClosureExpression::new::<bool>(
            [
                tab.property_expression("active"),
                tabs.property_expression("visible"),
            ],
            glib::closure_local!(|_: GtkBox, selected: bool, tabbed: bool| selected || !tabbed),
        )
        .bind(&pane, "visible", Some(&pane));
        let focus = gtk4::EventControllerFocus::new();
        let selected = tab.downgrade();
        focus.connect_enter(move |_| {
            if let Some(tab) = selected.upgrade() {
                tab.set_active(true);
            }
        });
        pane.add_controller(focus);
    }
    {
        let state = state.clone();
        let seen = Cell::new((
            crate::store::data_gen(),
            crate::store::read_gen(&state.store),
        ));
        let weak_root = root.downgrade();
        gtk4::glib::timeout_add_local(Duration::from_millis(1000), move || {
            if weak_root.upgrade().is_none() {
                return gtk4::glib::ControlFlow::Break;
            }
            let token = (
                crate::store::data_gen(),
                crate::store::read_gen(&state.store),
            );
            if seen.get() != token && !editing(&words_list) && !editing(&snippets_list) {
                seen.set(token);
                let mut settings = state.settings.borrow_mut();
                settings.dictionary.words = state.store.load_words().unwrap_or_default();
                settings.dictionary.snippets = state.store.load_snippets().unwrap_or_default();
                drop(settings);
                fill_words(&words_list, &state);
                fill_snippets(&snippets_list, &state);
            }
            gtk4::glib::ControlFlow::Continue
        });
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dictation_offers_each_word_once_without_punctuation() {
        assert_eq!(
            words_in("«Hola», dijo O'Brien. ¿Hola? It's v2.0 - ok!"),
            ["Hola", "dijo", "O'Brien", "It's", "v2.0", "ok"]
        );
    }

    #[test]
    fn duplicate_validation_respects_aliases_case_and_the_edited_record() {
        let state = AppState::fresh();
        state.store.upsert_word("MyWhisper", "test").unwrap();
        assert!(duplicate_word(&state, "mywhisper", None));
        assert!(!duplicate_word(&state, "MYWHISPER", Some("MyWhisper")));
        state
            .store
            .upsert_snippet("signature, my sign off", "First line\nSecond line", "test")
            .unwrap();
        assert!(duplicate_snippet(&state, "other phrase, MY SIGN OFF", None));
        assert!(!duplicate_snippet(&state, "new phrase", None));
        // Accent-folded triggers count as the same snippet.
        state
            .store
            .upsert_snippet("acción", "ACTION", "test")
            .unwrap();
        assert!(duplicate_snippet(&state, "ACCION", None));
        assert!(duplicate_snippet(&state, "Acción", None));
        // ...but spelling words keep accent distinctions.
        state.store.upsert_word("camión", "test").unwrap();
        assert!(duplicate_word(&state, "CAMIÓN", None));
        assert!(!duplicate_word(&state, "camion", None));
        state.store.upsert_word("si", "test").unwrap();
        assert!(!duplicate_word(&state, "sí", None));
        state.store.upsert_word("papa", "test").unwrap();
        assert!(!duplicate_word(&state, "papá", None));
        // Canonically equivalent spellings share one word entry no
        // matter how they were typed or pasted.
        state.store.upsert_word("cafe\u{301}", "test").unwrap();
        assert!(duplicate_word(&state, "café", None));
        assert!(duplicate_word(&state, "CAFÉ", None));
        state.store.upsert_word("I\u{307}mza", "test").unwrap();
        assert!(duplicate_word(&state, "imza", None));
        assert!(duplicate_word(&state, "İMZA", None));
        assert!(!duplicate_snippet(
            &state,
            "SIGNATURE",
            Some("signature, my sign off")
        ));
    }
}
