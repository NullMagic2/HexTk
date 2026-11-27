//! Module: hex_toolkit.tests.verify_hex.h05.actions
//! Purpose: Prove Entry, SpinButton and SearchEntry input actions from real XTEST keys on
//! Xvfb: typing and overwrite, typed move-cursor and delete-from-cursor requests, obscured
//! movement, clipboard copy, cut and paste through the X selection, Return activating the
//! containing window's default, numeric Enter on a SpinButton and search key bindings.
//! Created: 2026-11-18
//! Architecture: Each scenario opens the support Scene (gtk_init on Xvfb, one toplevel with a
//! vertical Box), focuses a widget and sends keys through xdotool; every wait is bounded.
//! Expected requests follow gtk_entry_class_init key bindings (Home is DISPLAY_LINE_ENDS -1,
//! Control+BackSpace is WORD_ENDS -1, Insert toggles overwrite).

use crate::hex_h05_support::{Log, Scene, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::{Entry, EntryClipboardOperation, EntryDeleteType, EntryMovementStep};
use hex_toolkit::search_entry::{SearchEntry, SearchEntryChangeReason};
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Instant;

const ENTRY_WIDTH: i32 = 240;

/// A Scene whose column holds the given widgets in order.
fn scene_with(widgets: &[OwnedWidget]) -> Scene {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    for widget in widgets {
        widget
            .widget_state()
            .set_size_request(ENTRY_WIDTH, -1)
            .unwrap();
        column.add(widget.clone()).unwrap();
    }
    Scene::open(&OwnedWidget::new(column))
}

fn step_name(step: EntryMovementStep) -> &'static str {
    match step {
        EntryMovementStep::LogicalPositions => "logical",
        EntryMovementStep::VisualPositions => "visual",
        EntryMovementStep::Words => "words",
        EntryMovementStep::DisplayLines => "display-lines",
        EntryMovementStep::DisplayLineEnds => "line-ends",
        EntryMovementStep::Paragraphs => "paragraphs",
        EntryMovementStep::ParagraphEnds => "paragraph-ends",
        EntryMovementStep::Pages => "pages",
        EntryMovementStep::BufferEnds => "buffer-ends",
        EntryMovementStep::HorizontalPages => "horizontal-pages",
    }
}

fn delete_name(kind: EntryDeleteType) -> &'static str {
    match kind {
        EntryDeleteType::Characters => "chars",
        EntryDeleteType::Words => "words",
        EntryDeleteType::WordEnds => "word-ends",
        EntryDeleteType::DisplayLines => "display-lines",
        EntryDeleteType::DisplayLineEnds => "line-ends",
        EntryDeleteType::Paragraphs => "paragraphs",
        EntryDeleteType::ParagraphEnds => "paragraph-ends",
        EntryDeleteType::Whitespace => "whitespace",
    }
}

fn endpoints(entry: &Entry) -> (usize, usize) {
    let bounds = entry.editable().get_selection_bounds();
    (bounds.anchor, bounds.cursor)
}

#[test]
fn typed_keys_insert_text_and_insert_toggles_overwrite_typing() {
    on_scenario_stack(|| {
        let entry = Entry::new("").unwrap();
        let scene = scene_with(&[OwnedWidget::new(entry.clone())]);
        scene.focus(&entry.widget());
        let log = Log::default();
        let sink = log.clone();
        entry.connect_toggle_overwrite(move |request| {
            sink.push(format!("toggle:{}", request.overwrite_mode));
            false
        });
        assert!(scene.type_until("hello", || entry.get_text().unwrap() == "hello"));
        assert_eq!(endpoints(&entry), (5, 5));
        assert!(scene.key_until("Home", || entry.editable().get_position() == 0));
        assert!(scene.key_until("Insert", || entry.overwrite_mode()));
        assert!(scene.type_until("J", || entry.get_text().unwrap() == "Jello"));
        assert_eq!(
            entry.editable().get_position(),
            1,
            "overwrite replaced one scalar"
        );
        assert!(scene.key_until("Insert", || !entry.overwrite_mode()));
        assert_eq!(log.take(), ["toggle:false", "toggle:true"]);
        assert!(scene.type_until("!", || entry.get_text().unwrap() == "J!ello"));
        assert!(scene.key_until("BackSpace", || entry.get_text().unwrap() == "Jello"));

        // The limit admits only the prefix that fits, from real typing too.
        entry.set_max_length(7).unwrap();
        assert!(scene.key_until("End", || entry.editable().get_position() == 5));
        assert!(scene.type_until("xyz", || entry.get_text().unwrap() == "Jelloxy"));
        scene.settle_for(crate::hex_h05_support::QUIET_PERIOD);
        assert_eq!(entry.get_text().unwrap(), "Jelloxy");
    });
}

#[test]
fn cursor_keys_emit_typed_move_requests_and_extend_or_collapse_selections() {
    on_scenario_stack(|| {
        let entry = Entry::new("one two three").unwrap();
        let scene = scene_with(&[OwnedWidget::new(entry.clone())]);
        scene.focus(&entry.widget());
        entry.editable().set_position(Some(13));
        let log = Log::default();
        let sink = log.clone();
        entry.connect_move_cursor(move |request| {
            sink.push(format!(
                "{}:{}{}",
                step_name(request.step),
                request.count,
                if request.extend_selection {
                    "+extend"
                } else {
                    ""
                }
            ));
            false
        });
        assert!(scene.key_until("ctrl+Left", || entry.editable().get_position() == 8));
        assert!(scene.key_until("ctrl+Left", || entry.editable().get_position() == 4));
        assert!(scene.key_until("shift+End", || endpoints(&entry) == (4, 13)));
        // A plain Left collapses the selection to its start edge.
        assert!(scene.key_until("Left", || endpoints(&entry) == (4, 4)));
        assert!(scene.key_until("shift+Home", || endpoints(&entry) == (4, 0)));
        assert!(scene.key_until("ctrl+End", || endpoints(&entry) == (13, 13)));
        assert_eq!(
            log.take(),
            [
                "words:-1",
                "words:-1",
                "line-ends:1+extend",
                "visual:-1",
                "line-ends:-1+extend",
                "buffer-ends:1"
            ]
        );

        // A handled request suppresses the default movement.
        let blocker = entry.connect_move_cursor(|request| request.step == EntryMovementStep::Words);
        scene.key("ctrl+Left");
        assert_eq!(entry.editable().get_position(), 13);
        assert!(entry.disconnect_move_cursor(blocker));
        // Read-only text still moves.
        entry.editable().set_editable(false);
        assert!(scene.key_until("Home", || entry.editable().get_position() == 0));
    });
}

#[test]
fn delete_keys_emit_typed_requests_and_remove_words_characters_or_the_selection() {
    on_scenario_stack(|| {
        let entry = Entry::new("alpha beta gamma").unwrap();
        let scene = scene_with(&[OwnedWidget::new(entry.clone())]);
        scene.focus(&entry.widget());
        entry.editable().set_position(Some(16));
        let log = Log::default();
        let sink = log.clone();
        entry.connect_delete_from_cursor(move |request| {
            sink.push(format!("{}:{}", delete_name(request.kind), request.count));
            false
        });
        assert!(
            scene.key_until("ctrl+BackSpace", || entry.get_text().unwrap()
                == "alpha beta ")
        );
        assert!(scene.key_until("Home", || entry.editable().get_position() == 0));
        assert!(scene.key_until("Delete", || entry.get_text().unwrap() == "lpha beta "));
        assert!(scene.key_until("ctrl+Delete", || entry.get_text().unwrap() == " beta "));
        // A selection wins over the requested kind and count.
        entry.editable().select_region(1, Some(5));
        assert!(scene.key_until("ctrl+Delete", || entry.get_text().unwrap() == "  "));
        assert_eq!(
            log.take(),
            ["word-ends:-1", "chars:1", "word-ends:1", "word-ends:1"]
        );

        // Read-only text refuses deletion; a handled hook suppresses the default entirely.
        entry.set_text("keep me").unwrap();
        entry.editable().set_position(Some(7));
        entry.editable().set_editable(false);
        scene.key("ctrl+BackSpace");
        assert_eq!(entry.get_text().unwrap(), "keep me");
        entry.editable().set_editable(true);
        let blocker = entry.connect_delete_from_cursor(|_| true);
        scene.key("ctrl+BackSpace");
        assert_eq!(entry.get_text().unwrap(), "keep me");
        assert!(entry.disconnect_delete_from_cursor(blocker));
        assert!(scene.key_until("ctrl+BackSpace", || entry.get_text().unwrap() == "keep "));
    });
}

#[test]
fn obscured_entries_move_by_scalars_and_words_jump_to_buffer_ends() {
    on_scenario_stack(|| {
        let entry = Entry::new("pass word").unwrap();
        entry.set_visibility(false);
        let scene = scene_with(&[OwnedWidget::new(entry.clone())]);
        scene.focus(&entry.widget());
        entry.editable().set_position(Some(7));
        assert!(scene.key_until("ctrl+Left", || entry.editable().get_position() == 0));
        assert!(scene.key_until("ctrl+Right", || entry.editable().get_position() == 9));
        assert!(scene.key_until("Left", || entry.editable().get_position() == 8));
        // Word deletion in an obscured entry removes everything before the cursor.
        assert!(scene.key_until("ctrl+BackSpace", || entry.get_text().unwrap() == "d"));
        assert_eq!(entry.display_text(), entry.get_invisible_char().to_string());
    });
}

#[test]
fn clipboard_keys_copy_cut_and_paste_through_the_x_selection() {
    on_scenario_stack(|| {
        let source = Entry::new("copy this part").unwrap();
        let target = Entry::new("[]").unwrap();
        let secret = Entry::new("hidden").unwrap();
        secret.set_visibility(false);
        let scene = scene_with(&[
            OwnedWidget::new(source.clone()),
            OwnedWidget::new(target.clone()),
            OwnedWidget::new(secret.clone()),
        ]);
        let log = Log::default();
        let sink = log.clone();
        source.connect_copy_clipboard(move |request| {
            sink.push(format!(
                "copy-request:{:?}",
                request.display.selected_text()
            ));
            false
        });
        let sink = log.clone();
        source.connect_clipboard_completed(move |completion| {
            let operation = match completion.operation {
                EntryClipboardOperation::Copy => "copy",
                EntryClipboardOperation::Cut => "cut",
                _ => "paste",
            };
            sink.push(format!(
                "completed:{operation}:{}",
                completion.result.is_ok()
            ));
        });
        scene.focus(&source.widget());
        source.editable().select_region(5, Some(9));
        assert!(scene.key_until("ctrl+c", || log.contains("completed:copy:true")));
        assert_eq!(
            log.take(),
            ["copy-request:Some(\"this\")", "completed:copy:true"]
        );
        assert_eq!(
            source.get_text().unwrap(),
            "copy this part",
            "copy keeps the text"
        );

        scene.focus(&target.widget());
        target.editable().set_position(Some(1));
        assert!(scene.key_until("ctrl+v", || target.get_text().unwrap() == "[this]"));
        assert_eq!(target.editable().get_position(), 5);

        // Cut copies the selection, then deletes it.
        scene.focus(&source.widget());
        source.editable().select_region(4, Some(9));
        assert!(scene.key_until("ctrl+x", || source.get_text().unwrap() == "copy part"));
        scene.focus(&target.widget());
        target.editable().select_region(0, Some(6));
        let pasted = scene.key_until("ctrl+v", || target.get_text().unwrap() == " this");
        assert!(
            pasted,
            "target {:?} log {:?}",
            target.get_text(),
            log.names()
        );

        // An obscured entry never exports cleartext: the clipboard keeps " this".
        scene.focus(&secret.widget());
        secret.editable().select_region(0, Some(6));
        scene.key("ctrl+c");
        scene.key("ctrl+x");
        assert_eq!(
            secret.get_text().unwrap(),
            "hidden",
            "an obscured cut deletes nothing"
        );
        scene.focus(&target.widget());
        target.editable().set_position(Some(5));
        assert!(scene.key_until("ctrl+v", || target.get_text().unwrap() == " this this"));
    });
}

#[test]
fn return_activates_the_bound_button_or_the_window_default_after_entry_handlers() {
    on_scenario_stack(|| {
        let entry = Entry::new("go").unwrap();
        let default = Button::new("Default");
        let bound = Button::new("Bound");
        let scene = scene_with(&[
            OwnedWidget::new(entry.clone()),
            OwnedWidget::new(default.clone()),
            OwnedWidget::new(bound.clone()),
        ]);
        default.widget().set_can_default(true).unwrap();
        assert!(default.widget().grab_default().unwrap() || default.widget().has_default());
        scene.focus(&entry.widget());
        let log = Log::default();
        let sink = log.clone();
        entry.connect_activate(move |_| sink.push("entry"));
        let sink = log.clone();
        default
            .connect_clicked(move |_| sink.push("default"))
            .unwrap();
        let sink = log.clone();
        bound.connect_clicked(move |_| sink.push("bound")).unwrap();

        // activates-default off: Return only activates the entry.
        assert!(scene.key_until("Return", || log.contains("entry")));
        scene.settle_for(crate::hex_h05_support::QUIET_PERIOD);
        assert_eq!(log.take(), ["entry"]);
        entry.set_activates_default(true);
        assert!(scene.key_until("Return", || log.contains("default")));
        assert_eq!(log.take(), ["entry", "default"]);
        // An explicit bound Button overrides the window default and never falls back.
        entry.bind_default_button(Some(&bound)).unwrap();
        assert!(scene.key_until("Return", || log.contains("bound")));
        scene.settle_for(crate::hex_h05_support::QUIET_PERIOD);
        assert_eq!(log.take(), ["entry", "bound"]);
        entry.bind_default_button(None).unwrap();
        assert_eq!(entry.get_text().unwrap(), "go", "Return inserts nothing");
    });
}

#[test]
fn spin_enter_commits_the_typed_number_before_entry_activation() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
        let spin = SpinButton::new(Some(adjustment), 1.0, 0).unwrap();
        let scene = scene_with(&[OwnedWidget::new(spin.clone())]);
        scene.focus(&spin.widget());
        let log = Log::default();
        let sink = log.clone();
        spin.connect_value_changed(move |snapshot| {
            sink.push(format!("value:{}", snapshot.adjustment.value));
        });
        // activate is RUN_LAST: ordinary handlers precede the class update, after handlers
        // follow it (gtk_spin_button_activate updates, then chains to the Entry class).
        let sink = log.clone();
        let observed = spin.clone();
        spin.entry().connect_activate(move |_| {
            sink.push(format!("activate:{}", observed.value()));
        });
        let sink = log.clone();
        let observed = spin.clone();
        spin.entry().connect_activate_after(move |_| {
            sink.push(format!("after:{}", observed.value()));
        });
        spin.entry().editable().select_region(0, None);
        assert!(scene.type_until("42", || spin.entry().get_text().unwrap() == "42"));
        assert_eq!(spin.value(), 0.0, "typing alone does not commit");
        assert!(scene.key_until("Return", || log.len() == 3));
        assert_eq!(log.take(), ["activate:0", "value:42", "after:42"]);
        // Out-of-range text clamps to the adjustment on Enter.
        spin.entry().editable().select_region(0, None);
        assert!(scene.type_until("250", || spin.entry().get_text().unwrap() == "250"));
        assert!(scene.key_until("Return", || spin.value() == 100.0));
        assert_eq!(spin.entry().get_text().unwrap(), "100");
    });
}

#[test]
fn search_entry_keys_debounce_on_the_runtime_timer_and_bind_match_and_stop() {
    on_scenario_stack(|| {
        let search = SearchEntry::new(|| 0).unwrap();
        let scene = scene_with(&[OwnedWidget::new(search.clone())]);
        scene.focus(&search.widget());
        let log = Log::default();
        let sink = log.clone();
        search.connect_search_changed(move |reason| {
            sink.push(match reason {
                SearchEntryChangeReason::EmptyText => "changed:empty",
                SearchEntryChangeReason::Deadline(_) => "changed:deadline",
            });
        });
        let sink = log.clone();
        search.connect_next_match(move |_| sink.push("next"));
        let sink = log.clone();
        search.connect_previous_match(move |_| sink.push("previous"));
        let sink = log.clone();
        search.connect_stop_search(move |_| sink.push("stop"));

        let typed = Instant::now();
        assert!(scene.type_until("find", || log.contains("changed:deadline")));
        assert!(
            typed.elapsed().as_millis() >= 150,
            "the 150 ms debounce runs on the runtime timer"
        );
        assert_eq!(
            log.take(),
            ["changed:deadline"],
            "one notification for the burst"
        );
        assert!(scene.key_until("ctrl+g", || log.contains("next")));
        assert!(scene.key_until("ctrl+shift+g", || log.contains("previous")));
        assert!(scene.key_until("Escape", || log.contains("stop")));
        assert_eq!(log.take(), ["next", "previous", "stop"]);
        assert_eq!(
            search.entry().get_text().unwrap(),
            "find",
            "stop does not clear"
        );
        search.entry().set_text("").unwrap();
        assert_eq!(log.take(), ["changed:empty"]);
    });
}
