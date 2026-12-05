//! Module: hex_toolkit.tests.verify_hex.c4.headerbars
//! Purpose: Prove HeaderBar packing, reorder, nullable text and spacing boundaries and the
//! committed-change callbacks under reentrant mutation, self-disconnection and destroy.
//! Created: 2026-11-30
//! Architecture: Local HeaderBar bodies driven through public setters; typed HeaderBarChange
//! observers record delivery. Reorder positions follow the GTK 3.24.52 probe
//! V/probes/hex4-c/hbprops.c (-1 and too-large positions move a child to the end).

use crate::hex_h06b_support::Log;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::header_bar::{
    HeaderBar, HeaderBarChangeKind, HeaderBarChildId, HeaderBarError, HeaderBarPack,
};
use hex_toolkit::layout::MAX_PIXEL_COUNT;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

fn owned(text: &str) -> OwnedWidget {
    OwnedWidget::new(Label::new(text))
}

/// Side bodies as (label text, pack) in list order.
fn sides(bar: &HeaderBar) -> Vec<(String, HeaderBarPack)> {
    bar.snapshot()
        .children
        .iter()
        .map(|child| {
            (
                child
                    .body
                    .object
                    .downcast_ref::<Label>()
                    .map(Label::label)
                    .unwrap_or_default(),
                child.pack,
            )
        })
        .collect()
}

#[test]
fn header_bar_packing_text_and_spacing_boundaries_follow_gtk_and_end_at_destroy() {
    use HeaderBarPack::{End, Start};
    let bar = HeaderBar::new().unwrap();
    let a = bar.pack_start(&owned("a")).unwrap();
    let b = bar.pack_start(&owned("b")).unwrap();
    let c = bar.pack_end(&owned("c")).unwrap();
    let names = |bar: &HeaderBar| -> Vec<(String, HeaderBarPack)> { sides(bar) };
    let row = |items: &[(&str, HeaderBarPack)]| -> Vec<(String, HeaderBarPack)> {
        items.iter().map(|(n, p)| ((*n).to_owned(), *p)).collect()
    };
    // GTK 3.24.52 (hbprops probe): -1 moves to the end, 0 to the front, 99 clamps to the end.
    bar.reorder_child(a, -1).unwrap();
    assert_eq!(names(&bar), row(&[("b", Start), ("c", End), ("a", Start)]));
    bar.reorder_child(a, 0).unwrap();
    assert_eq!(names(&bar), row(&[("a", Start), ("b", Start), ("c", End)]));
    bar.reorder_child(c, 99).unwrap();
    assert_eq!(names(&bar), row(&[("a", Start), ("b", Start), ("c", End)]));
    bar.set_child_pack(b, End).unwrap();
    assert_eq!(names(&bar), row(&[("a", Start), ("b", End), ("c", End)]));

    // Unknown or removed IDs, duplicate and foreign bodies refuse without change.
    let removed = bar.remove(b).unwrap();
    assert_eq!(removed.downcast_ref::<Label>().unwrap().label(), "b");
    assert!(removed.widget_state().container_parent().is_none());
    assert!(matches!(
        bar.reorder_child(b, 0),
        Err(HeaderBarError::MissingChild)
    ));
    assert!(matches!(
        bar.set_child_pack(b, Start),
        Err(HeaderBarError::MissingChild)
    ));
    assert!(matches!(bar.remove(b), Err(HeaderBarError::MissingChild)));
    let existing = bar.snapshot().children[0].body.object.clone();
    assert!(bar.pack_start(&existing).is_err());
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let foreign = owned("foreign");
    column.pack_start(foreign.clone(), false, false, 0).unwrap();
    assert!(bar.pack_end(&foreign).is_err());
    assert_eq!(names(&bar), row(&[("a", Start), ("c", End)]));

    // Nullable text keeps None, empty and NUL-free literal text apart; spacing is bounded.
    bar.set_title(Some("")).unwrap();
    assert_eq!(bar.title().as_deref(), Some(""));
    bar.set_title(None).unwrap();
    assert_eq!(bar.title(), None);
    bar.set_subtitle(Some("sub")).unwrap();
    assert_eq!(bar.subtitle().as_deref(), Some("sub"));
    assert!(matches!(
        bar.set_spacing(MAX_PIXEL_COUNT + 1),
        Err(HeaderBarError::ArithmeticOverflow)
    ));
    bar.set_spacing(0).unwrap();
    assert_eq!(bar.spacing(), 0);
    bar.set_spacing(MAX_PIXEL_COUNT).unwrap();
    assert_eq!(bar.spacing(), MAX_PIXEL_COUNT);

    // Destroy releases and destroys the side bodies; later setters refuse or keep state.
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let sink = kinds.clone();
    bar.connect_changed(move |change| sink.borrow_mut().push(change.kind));
    let side = bar.snapshot().children[0].body.widget.clone();
    bar.widget().destroy();
    assert!(side.is_destroyed());
    assert!(bar.snapshot().children.is_empty());
    // Destroy detaches each body (Removed in list order), then reports Destroyed once.
    assert_eq!(
        *kinds.borrow(),
        [
            HeaderBarChangeKind::Removed(a),
            HeaderBarChangeKind::Removed(c),
            HeaderBarChangeKind::Destroyed
        ]
    );
    assert!(bar.set_title(Some("late")).is_err());
    assert!(bar.pack_start(&owned("late")).is_err());
    assert!(bar.reorder_child(a, 0).is_err());
    bar.set_show_close_button(true);
    assert!(
        !bar.show_close_button(),
        "a destroyed bar keeps its controls policy"
    );
    assert_eq!(kinds.borrow().len(), 3, "nothing after Destroyed");
    let _ = (c, removed);
}

#[test]
fn header_bar_callbacks_follow_commits_and_survive_reentrant_mutation_and_destroy() {
    let bar = HeaderBar::new().unwrap();
    let log = Log::default();
    let weak = bar.downgrade();
    let sink = log.clone();
    // A title change sets the subtitle from inside the callback; the nested commit is
    // delivered too and the outer state already holds the title.
    bar.connect_changed(move |change| {
        let Some(bar) = weak.upgrade() else {
            return;
        };
        sink.push(format!(
            "{:?} title={:?} subtitle={:?}",
            change.kind,
            bar.title().as_deref().map(str::to_owned),
            bar.subtitle().as_deref().map(str::to_owned)
        ));
        if change.kind == HeaderBarChangeKind::Title && bar.subtitle().is_none() {
            bar.set_subtitle(Some("nested")).unwrap();
        }
    });
    bar.set_title(Some("outer")).unwrap();
    let entries = log.take();
    assert_eq!(
        entries,
        [
            "Title title=Some(\"outer\") subtitle=None",
            "Subtitle title=Some(\"outer\") subtitle=Some(\"nested\")"
        ]
    );

    // A callback removing the child it was told about: the addition and removal both commit.
    let ids: Rc<RefCell<Vec<HeaderBarChildId>>> = Rc::default();
    let weak = bar.downgrade();
    let seen = ids.clone();
    let remover = bar.connect_changed(move |change| {
        if let HeaderBarChangeKind::Added(id) = change.kind {
            seen.borrow_mut().push(id);
            if let Some(bar) = weak.upgrade() {
                let _ = bar.remove(id);
            }
        }
    });
    let body = owned("transient");
    let id = bar.pack_start(&body).unwrap();
    assert_eq!(*ids.borrow(), [id]);
    assert!(bar.snapshot().children.is_empty());
    assert!(body.widget_state().container_parent().is_none());
    assert!(bar.disconnect_changed(remover));
    assert!(
        !bar.disconnect_changed(remover),
        "second disconnect is false"
    );
    log.take();

    // A self-disconnecting callback runs once.
    let once = Rc::new(RefCell::new(0));
    let handler = Rc::new(RefCell::new(None));
    let weak = bar.downgrade();
    let (count, slot) = (once.clone(), handler.clone());
    *handler.borrow_mut() = Some(bar.connect_changed(move |_| {
        *count.borrow_mut() += 1;
        if let (Some(bar), Some(id)) = (weak.upgrade(), *slot.borrow()) {
            bar.disconnect_changed(id);
        }
    }));
    bar.set_spacing(3).unwrap();
    bar.set_spacing(4).unwrap();
    assert_eq!(*once.borrow(), 1);
    log.take();

    // A callback destroying the bar during a change: no panic, Destroyed follows, then silence.
    let weak = bar.downgrade();
    bar.connect_changed(move |change| {
        if change.kind == HeaderBarChangeKind::Spacing {
            if let Some(bar) = weak.upgrade() {
                bar.widget().destroy();
            }
        }
    });
    let side = owned("side");
    bar.pack_start(&side).unwrap();
    log.take();
    bar.set_spacing(9).unwrap();
    assert!(bar.widget().is_destroyed());
    assert!(side.widget_state().is_destroyed());
    let entries = log.take();
    assert!(entries[0].starts_with("Spacing"), "{entries:?}");
    assert!(
        entries.iter().any(|e| e.starts_with("Destroyed")),
        "{entries:?}"
    );
    assert!(bar.set_subtitle(Some("late")).is_err());
    assert!(log.take().is_empty());
}
