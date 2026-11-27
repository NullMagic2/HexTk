//! Module: hex_toolkit.tests.verify_gtk.r01.dnd_members
//! Purpose: Sweep the GtkWidget drag site members through every lifecycle phase: image and uri
//! target additions with and without a site, track motion, drag_highlight twice, source icons
//! without a source site and drag_dest_find_target against a real drag of text targets.
//! Created: 2026-11-25
//! Architecture: A mapped source drags text targets for the whole sweep; a fresh base widget is
//! placed in each phase and the members run in the probe's order. Rows are compared with
//! probes/dnd_members.out from V/probes/gtk2-r01/dnd_members.c; destroyed rows are named.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::IconFactories;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags, SharedTargetList};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetDragDefaults, WidgetState, WidgetStateFlags, drag_cancel};
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dnd_members.out");
const KEY_FIELDS: usize = 2;
const ORIGIN: i32 = 5;
const BUTTON: u32 = 1;
const ICON_SIDE: u32 = 4;
const GRAB_SETTLE: Duration = Duration::from_millis(300);
const PNG: &str = "image/png";
/// Terminal destroy: a destroyed widget refuses site writes, and its find_target errs, where
/// GTK still sets the site, adds targets, tracks and finds (both still highlight it).
const DESTROYED_ROWS: [(&str, &str); 6] = [
    ("dest set empty", "null"),
    ("dest uri", "null"),
    ("track motion", "false"),
    ("find_target uri list", "none"),
    ("find_target text", "none"),
    ("find_target image list", "none"),
];

fn size(list: Option<SharedTargetList>) -> String {
    match list {
        None => "null",
        Some(list) if list.to_table().is_empty() => "empty",
        Some(_) => "some",
    }
    .to_owned()
}

fn copy() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Copy])
}

#[test]
fn drag_site_members_need_their_site_and_find_targets_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let source = WidgetState::new();
        let _source_placed = scene.place(&OwnedWidget::new(source.clone()), Phase::Mapped);
        let text = SharedTargetList::new(&[]);
        text.add_text_targets(0, None).unwrap();
        let context = wait(
            &scene,
            source.drag_begin_with_coordinates(Some(&text), copy(), BUTTON, None, ORIGIN, ORIGIN),
        )
        .expect("a drag from a mapped source");
        let images = SharedTargetList::new(&[SelectionTargetEntry::new(
            PNG,
            SelectionTargetFlags::default(),
            0,
        )
        .unwrap()]);
        let factories = IconFactories::new();
        let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
        let pixels = Arc::new(ImagePixels::new(
            CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT).unwrap(),
            RgbProfile::Srgb,
        ));
        let mut sweep = Sweep::new("drag site members");
        for phase in Phase::WITH_OWNER_DROP {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let found = |list: Option<&SharedTargetList>| match widget
                .drag_dest_find_target(&context, list)
            {
                Ok(Some(entry)) => entry.target.name().to_owned(),
                Ok(None) | Err(_) => "none".to_owned(),
            };
            let mut rows = Vec::new();
            let _ = widget.drag_dest_add_image_targets();
            rows.push((
                "dest image no site",
                size(widget.drag_dest_get_target_list()),
            ));
            let _ = widget.drag_dest_add_uri_targets();
            rows.push(("dest uri no site", size(widget.drag_dest_get_target_list())));
            let _ = widget.drag_source_add_image_targets();
            rows.push((
                "source image no site",
                size(widget.drag_source_get_target_list()),
            ));
            let _ = widget.drag_source_add_uri_targets();
            rows.push((
                "source uri no site",
                size(widget.drag_source_get_target_list()),
            ));
            let _ = widget.drag_dest_set_track_motion(true);
            rows.push((
                "track motion no site",
                widget.drag_dest_get_track_motion().to_string(),
            ));
            let _ = widget.drag_source_set_icon_name("text-x-generic", None);
            rows.push((
                "source icon name no site",
                size(widget.drag_source_get_target_list()),
            ));
            let _ = widget.drag_source_set_icon_pixbuf(pixels.clone());
            rows.push((
                "source icon pixbuf no site",
                size(widget.drag_source_get_target_list()),
            ));
            let _ = widget.drag_source_set_icon_stock("gtk-ok", &factories, None);
            rows.push((
                "source icon stock no site",
                size(widget.drag_source_get_target_list()),
            ));
            rows.push(("find_target no site", found(None)));
            let _ = widget.drag_dest_set(WidgetDragDefaults::new(0).unwrap(), None, copy());
            rows.push(("dest set empty", size(widget.drag_dest_get_target_list())));
            let _ = widget.drag_dest_add_uri_targets();
            rows.push(("dest uri", size(widget.drag_dest_get_target_list())));
            let _ = widget.drag_dest_set_track_motion(true);
            rows.push((
                "track motion",
                widget.drag_dest_get_track_motion().to_string(),
            ));
            rows.push(("find_target uri list", found(None)));
            let _ = widget.drag_dest_add_text_targets(None);
            rows.push(("find_target text", found(None)));
            rows.push(("find_target image list", found(Some(&images))));
            let _ = widget.drag_highlight();
            let _ = widget.drag_highlight();
            let active = widget.get_state_flags().bits() & WidgetStateFlags::DROP_ACTIVE.bits();
            rows.push(("drag_highlight twice", format!("0x{active:x}")));
            let _ = widget.drag_unhighlight();
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (step, got) in rows {
                let mut want = table.want(&format!("{}|{step}", phase.label()));
                if let Some((_, row)) = DESTROYED_ROWS
                    .iter()
                    .find(|(name, _)| destroyed && *name == step)
                {
                    want = row;
                }
                sweep.check(step, phase.label(), got.as_str(), want);
            }
        }
        let _ = wait(&scene, drag_cancel(context.native()));
        scene.settle_for(GRAB_SETTLE);
        sweep.finish();
    });
}
