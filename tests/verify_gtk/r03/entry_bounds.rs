//! Module: hex_toolkit.tests.verify_gtk.r03.entry_bounds
//! Purpose: Sweep GtkEntry members at their edges against GTK 3.24, unrealized and mapped:
//! repeated and extreme writes, empty icon slots, odd tooltips and stock ids, multibyte text,
//! shared and limited buffers, and the frame and text-area class handlers on allocation.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/entry_bounds.c (probes/entry_bounds.out).
//! Each member runs on a fresh lazily buffered entry (gtk_entry_new) and prints value|notify
//! names; geometry prints "sized"/"empty", since theme metrics differ.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::placed_entry;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::GdkRectangle;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::editable::EditableBuffer;
use hex_toolkit::entry::{
    Entry, EntryClass, EntryError, EntryIconPosition, EntryInputHints, EntryInputPurpose,
};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::image::{ImageGicon, ImageStorageType};
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::widget_layout::Border;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/entry_bounds.out");
const SETTLE: Duration = Duration::from_millis(20);
const SIZE_SETTLE: Duration = Duration::from_millis(50);
const EMOJI: char = '\u{1F600}';
/// gtk-k03's run of its member probe on the installed fonts: an entry outside the fixture
/// toplevel resolves the system fonts, whose default invisible character GTK picks there.
const SYSTEM_FONTS: &str = include_str!("../k03/probes/entry_methods.sysfonts.out");
const PRIMARY: EntryIconPosition = EntryIconPosition::Primary;
const SECONDARY: EntryIconPosition = EntryIconPosition::Secondary;

fn sized(value: i32) -> &'static str {
    if value > 0 { "sized" } else { "empty" }
}

fn area(rectangle: GdkRectangle) -> String {
    format!("{} {}", sized(rectangle.width), sized(rectangle.height))
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

/// GtkImageType numbers, as the probe prints gtk_entry_get_icon_storage_type.
fn storage(entry: &Entry, position: EntryIconPosition) -> i32 {
    match entry.get_icon_storage_type(position) {
        ImageStorageType::Empty => 0,
        ImageStorageType::Pixels => 1,
        ImageStorageType::Stock => 2,
        ImageStorageType::IconSet => 3,
        ImageStorageType::Animation => 4,
        ImageStorageType::IconName => 5,
        ImageStorageType::Gicon => 6,
        ImageStorageType::Surface => 7,
    }
}

fn drag_source(entry: &Entry) -> i32 {
    entry
        .get_current_icon_drag_source()
        .map_or(-1, |position| position as i32)
}

type Member = fn(&Entry, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("activates_default", |e, _| {
            e.set_activates_default(true);
            e.set_activates_default(true);
            u8::from(e.activates_default()).to_string()
        }),
        ("has_frame", |e, _| {
            e.set_has_frame(false);
            e.set_has_frame(false);
            u8::from(e.has_frame()).to_string()
        }),
        ("visibility", |e, notes| {
            e.set_text("pw").unwrap();
            notes.take();
            e.set_visibility(false);
            e.set_visibility(false);
            format!("{} {}", u8::from(e.get_visibility()), e.get_text().unwrap())
        }),
        ("invisible_char", |e, _| {
            e.set_invisible_char('\0');
            e.set_invisible_char('\0');
            u32::from(e.get_invisible_char()).to_string()
        }),
        ("invisible_char_high", |e, _| {
            e.set_invisible_char(EMOJI);
            u32::from(e.get_invisible_char()).to_string()
        }),
        ("unset_invisible_char", |e, _| {
            e.unset_invisible_char();
            e.unset_invisible_char();
            u32::from(e.get_invisible_char()).to_string()
        }),
        ("input_hints", |e, _| {
            e.set_input_hints(EntryInputHints::NONE);
            e.set_input_hints(EntryInputHints::ALL_KNOWN);
            e.set_input_hints(EntryInputHints::ALL_KNOWN);
            format!("0x{:x}", e.get_input_hints().bits())
        }),
        ("input_purpose", |e, _| {
            e.set_input_purpose(EntryInputPurpose::FreeForm);
            e.set_input_purpose(EntryInputPurpose::Password);
            e.set_input_purpose(EntryInputPurpose::Password);
            format!(
                "{} {}",
                e.get_input_purpose().raw(),
                u8::from(e.get_visibility())
            )
        }),
        ("inner_border", |e, _| {
            e.set_inner_border(None);
            let zero = Border {
                left: 0,
                right: 0,
                top: 0,
                bottom: 0,
            };
            e.set_inner_border(Some(&zero));
            e.get_inner_border().map_or("null".to_owned(), |b| {
                format!("{},{},{},{}", b.left, b.right, b.top, b.bottom)
            })
        }),
        ("cursor_hadjustment", |e, _| {
            e.set_cursor_hadjustment(None);
            let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
            e.set_cursor_hadjustment(Some(&adjustment));
            e.set_cursor_hadjustment(Some(&adjustment));
            let same = e
                .get_cursor_hadjustment()
                .is_some_and(|current| current.same_owner(&adjustment));
            if same { "same" } else { "other" }.to_owned()
        }),
        ("attributes", |e, _| {
            let before = if e.get_attributes().is_some() {
                "set"
            } else {
                "null"
            };
            let _ = e.set_attributes(None);
            let after = if e.get_attributes().is_some() {
                "set"
            } else {
                "null"
            };
            format!("{before} {after}")
        }),
        ("text_length", |e, _| {
            e.set_text("\u{e9}\u{20ac}").unwrap();
            let a = e.text_length().unwrap();
            e.set_max_length(1).unwrap();
            format!("{a} {} {}", e.text_length().unwrap(), e.get_text().unwrap())
        }),
        ("layout_offsets", |e, _| match e.get_layout_offsets() {
            Ok((x, y)) => {
                e.set_text("abc").unwrap();
                let (x2, y2) = e.get_layout_offsets().unwrap_or((-7, -7));
                format!("{} {} {}", sized(y), u8::from(x2 == x), u8::from(y2 == y))
            }
            Err(_) => "error".to_owned(),
        }),
        ("text_area", |e, _| {
            e.get_text_area().map_or("error".to_owned(), area)
        }),
        ("icon_reads_empty", |e, _| {
            let r = e.allocated_icon_area(SECONDARY).unwrap_or(GdkRectangle {
                x: -7,
                y: -7,
                width: -7,
                height: -7,
            });
            format!(
                "{} {} {} {} {} {} {} {} {} {}",
                u8::from(e.get_icon_activatable(PRIMARY)),
                u8::from(e.get_icon_sensitive(SECONDARY)),
                text(e.get_icon_tooltip_text(PRIMARY)),
                text(e.get_icon_tooltip_markup(SECONDARY)),
                r.x,
                r.y,
                r.width,
                r.height,
                drag_source(e),
                storage(e, PRIMARY)
            )
        }),
        ("icon_flags_empty", |e, _| {
            e.set_icon_activatable(PRIMARY, false);
            e.set_icon_activatable(PRIMARY, false);
            e.set_icon_sensitive(SECONDARY, false);
            e.set_icon_sensitive(SECONDARY, false);
            format!(
                "{} {} {}",
                u8::from(e.get_icon_activatable(PRIMARY)),
                u8::from(e.get_icon_sensitive(SECONDARY)),
                storage(e, PRIMARY)
            )
        }),
        ("tooltip_markup_edges", |e, _| {
            let _ = e.set_icon_tooltip_markup(PRIMARY, None);
            let a = text(e.get_icon_tooltip_markup(PRIMARY));
            let _ = e.set_icon_tooltip_markup(PRIMARY, Some(""));
            let b = text(e.get_icon_tooltip_markup(PRIMARY));
            let _ = e.set_icon_tooltip_markup(PRIMARY, Some("a &amp; <b>b</b>"));
            let c = format!(
                "{}/{}",
                text(e.get_icon_tooltip_markup(PRIMARY)),
                text(e.get_icon_tooltip_text(PRIMARY))
            );
            let _ = e.set_icon_tooltip_markup(PRIMARY, Some("a & b"));
            let d = format!(
                "{}/{}",
                text(e.get_icon_tooltip_markup(PRIMARY)),
                text(e.get_icon_tooltip_text(PRIMARY))
            );
            let tooltip = u8::from(e.widget().get_has_tooltip());
            format!("{a} [{b}] {c} {d} {tooltip}")
        }),
        ("icon_gicon_null", |e, notes| {
            let _ = e.set_icon_from_gicon(PRIMARY, None::<std::sync::Arc<ImageGicon>>, None);
            let a = storage(e, PRIMARY);
            let _ = e.set_icon_from_icon_name(PRIMARY, Some("edit-find"), None);
            notes.take();
            let _ = e.set_icon_from_gicon(PRIMARY, None, None);
            let name = e.get_icon_name(PRIMARY).map(|name| name.to_string());
            format!("{a} {} {}", storage(e, PRIMARY), text(name))
        }),
        ("icon_stock_edges", |e, _| {
            let _ = e.set_icon_from_stock(SECONDARY, Some("gtk-no-such-stock"), None);
            let stock = e.get_icon_stock(SECONDARY).map(|s| s.to_string());
            let a = format!("{} {}", storage(e, SECONDARY), text(stock));
            let _ = e.set_icon_from_stock(SECONDARY, None, None);
            let stock = e.get_icon_stock(SECONDARY).map(|s| s.to_string());
            format!("{a} {} {}", storage(e, SECONDARY), text(stock))
        }),
        ("icon_drag_empty", |e, _| {
            let targets = SharedTargetList::new(&[]);
            let copy = GdkDragActions::new([GdkDragAction::Copy]);
            e.set_icon_drag_source(PRIMARY, Some(&targets), copy);
            e.set_icon_drag_source(PRIMARY, None, copy);
            format!("{} {}", drag_source(e), storage(e, PRIMARY))
        }),
        ("progress_pulse_fresh", |e, _| {
            let _ = e.progress_pulse(1);
            format!(
                "{:.3} {:.3}",
                e.get_progress_fraction(),
                e.get_progress_pulse_step()
            )
        }),
        ("progress_pulse_zero_step", |e, notes| {
            let _ = e.set_progress_pulse_step(0.0);
            let _ = e.set_progress_fraction(0.5);
            notes.take();
            let _ = e.progress_pulse(1);
            let _ = e.progress_pulse(2);
            format!(
                "{:.3} {:.3}",
                e.get_progress_fraction(),
                e.get_progress_pulse_step()
            )
        }),
        ("grab_focus_insensitive", |e, notes| {
            e.set_text("abcd").unwrap();
            notes.take();
            e.widget().set_sensitive(false).unwrap();
            notes.take();
            let _ = e.grab_focus_without_selecting();
            let selected = e.editable().get_selection_bounds().selected;
            format!(
                "{} {}",
                u8::from(e.widget().has_focus()),
                u8::from(selected)
            )
        }),
        ("grab_focus_hidden", |e, notes| {
            e.set_text("abcd").unwrap();
            e.widget().hide().unwrap();
            notes.take();
            let _ = e.grab_focus_without_selecting();
            format!(
                "{} {}",
                u8::from(e.widget().has_focus()),
                e.editable().get_position()
            )
        }),
        ("reset_im_twice", |e, notes| {
            e.set_text("ab").unwrap();
            notes.take();
            let _ = e.reset_im_context();
            let _ = e.reset_im_context();
            format!("{} {}", e.get_text().unwrap(), e.editable().get_position())
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in [Phase::Unrealized, Phase::Mapped] {
            for (name, run) in members() {
                if !names.contains(&name) {
                    continue;
                }
                let (entry, _placed) = placed_entry(&scene, phase);
                scene.settle_for(SETTLE);
                let notes = Notes::watch(&entry.widget());
                let got = format!("{}|{}", run(&entry, &notes), notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label())).to_owned();
                if phase == Phase::Unrealized && name == "unset_invisible_char" {
                    let system = ProbeTable::parse(SYSTEM_FONTS, 2);
                    let row = system.want("unrealized|unset_invisible_char");
                    let character = row.split(' ').next().unwrap_or_default();
                    want = format!("{character}|[]");
                }
                sweep.check(name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn entry_flag_and_mask_setters_take_repeated_and_extreme_values_like_gtk() {
    sweep_members(
        "entry flag edges",
        &[
            "activates_default",
            "has_frame",
            "visibility",
            "invisible_char",
            "invisible_char_high",
            "unset_invisible_char",
        ],
    );
}

#[test]
fn entry_input_border_adjustment_and_attribute_setters_take_edge_values_like_gtk() {
    sweep_members(
        "entry input edges",
        &[
            "input_hints",
            "input_purpose",
            "inner_border",
            "cursor_hadjustment",
            "attributes",
        ],
    );
}

#[test]
fn entry_length_and_geometry_reads_follow_multibyte_text_and_placement_like_gtk() {
    sweep_members(
        "entry geometry edges",
        &["text_length", "layout_offsets", "text_area"],
    );
}

#[test]
fn entry_empty_icon_slots_answer_and_take_flags_tooltips_and_sources_like_gtk() {
    sweep_members(
        "entry icon slot edges",
        &[
            "icon_reads_empty",
            "icon_flags_empty",
            "tooltip_markup_edges",
            "icon_gicon_null",
            "icon_stock_edges",
            "icon_drag_empty",
        ],
    );
}

#[test]
fn entry_progress_focus_and_input_method_calls_take_edge_states_like_gtk() {
    sweep_members(
        "entry action edges",
        &[
            "progress_pulse_fresh",
            "progress_pulse_zero_step",
            "grab_focus_insensitive",
            "grab_focus_hidden",
            "reset_im_twice",
        ],
    );
}

/// Logs the frame and text-area class handlers (sizes only), keeping the defaults.
struct SizeClass(Rc<RefCell<Vec<String>>>);

impl EntryClass for SizeClass {
    fn get_frame_size(&self, entry: &Entry) -> Result<GdkRectangle, EntryError> {
        let frame = entry.get_frame_size_default()?;
        self.0.borrow_mut().push(format!(
            "frame {} {}",
            sized(frame.width),
            sized(frame.height)
        ));
        Ok(frame)
    }

    fn get_text_area_size(&self, entry: &Entry) -> Result<GdkRectangle, EntryError> {
        let text = entry.get_text_area_size_default()?;
        self.0.borrow_mut().push(format!(
            "text_area {} {}",
            sized(text.width),
            sized(text.height)
        ));
        Ok(text)
    }
}

/// The probe's "reallocate empty" row is not swept: a 0x0 text area is negative only with
/// Adwaita's entry padding, which HexTk's built-in stylesheet lacks.
#[test]
fn entry_text_area_class_handler_runs_on_visible_allocation_only_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("entry frame and text area");
        let rows = [
            "unrealized",
            "reallocate",
            "hidden reallocate",
            "text area query",
            "frame direct",
            "destroyed reallocate",
        ];
        for name in rows {
            let entry = Entry::new_lazy().unwrap();
            let log = Rc::new(RefCell::new(Vec::new()));
            entry.set_class(Some(Rc::new(SizeClass(log.clone()))));
            let phase = if name == "unrealized" {
                Phase::Unrealized
            } else {
                Phase::Mapped
            };
            let _placed = scene.place(&OwnedWidget::new(entry.clone()), phase);
            scene.settle_for(SIZE_SETTLE);
            log.borrow_mut().clear();
            let allocation = |width, height| GdkRectangle {
                x: 0,
                y: 0,
                width,
                height,
            };
            match name {
                "unrealized" | "text area query" => drop(entry.get_text_area()),
                "reallocate" => drop(entry.widget().size_allocate(allocation(120, 40))),
                "hidden reallocate" => {
                    entry.widget().hide().unwrap();
                    drop(entry.widget().size_allocate(allocation(120, 40)));
                }
                "destroyed reallocate" => {
                    entry.widget().destroy();
                    drop(entry.widget().size_allocate(allocation(120, 40)));
                }
                "frame direct" => {
                    let frame = entry.get_frame_size().unwrap();
                    log.borrow_mut().push(format!(
                        "direct {} {}",
                        sized(frame.width),
                        sized(frame.height)
                    ));
                }
                other => panic!("no row {other}"),
            }
            let got = format!("[{}]", log.borrow().join(","));
            sweep.check(
                name,
                "size",
                got.as_str(),
                table.want(&format!("size|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn entry_constructors_and_buffer_bytes_follow_shared_limited_and_multibyte_buffers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("entry constructors");
        let limited = EditableBuffer::new("abcdef").unwrap();
        limited.set_max_length_clamped(3);
        let a = Entry::new_with_buffer(&limited).unwrap();
        let b = Entry::new_with_buffer(&limited).unwrap();
        a.set_text("xy").unwrap();
        let same = a
            .peek_buffer()
            .zip(b.peek_buffer())
            .is_some_and(|(x, y)| x == y);
        let got = format!(
            "{} {} {} {}|-",
            a.get_text().unwrap(),
            b.get_text().unwrap(),
            b.get_max_length().unwrap(),
            u8::from(same)
        );
        let want = table.want("ctor|new_with_buffer shared");
        sweep.check("new_with_buffer", "shared", got.as_str(), want);
        let c = Entry::new_lazy().unwrap();
        let got = format!(
            "{} {} {}|-",
            c.get_text().unwrap(),
            c.get_max_length().unwrap(),
            c.text_length().unwrap()
        );
        sweep.check("new", "fresh", got.as_str(), table.want("ctor|new"));
        let bytes = EditableBuffer::new("").unwrap();
        let b0 = bytes.byte_length();
        bytes.set_text("\u{e9}\u{20ac}").unwrap();
        let b1 = bytes.byte_length();
        bytes.set_max_length_clamped(1);
        let got = format!("{b0} {b1} {}|-", bytes.byte_length());
        sweep.check(
            "get_bytes",
            "buffer",
            got.as_str(),
            table.want("buffer|get_bytes"),
        );
        sweep.finish();
    });
}
