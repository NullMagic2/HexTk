//! Module: hex_toolkit.tests.verify_gtk.r02.misc_more
//! Purpose: Verify GtkWindowGroup's lifecycle and boundary inputs (double adds, strangers,
//! destroyed members, a destroyed window added, a destroyed grab holder), GtkInfoBar built
//! with buttons through destroy and the default icon list, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: One scenario per probe case (probes/misc_more.out from
//! V/probes/gtk2-r02/misc_more.c, one probe process per case). GTK's default icon list is the
//! scene environment's.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{pixels, tag, tagged};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::info_bar::InfoBar;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window_group::WindowGroup;

const TABLE: &str = include_str!("probes/misc_more.out");
const KEY_FIELDS: usize = 2;
/// Terminal destroy (gtk-k02 rule): GTK keeps a destroyed grab holder on the group's grab
/// stack; HexTk drops it.
const DESTROYED_GRAB: &str = "null";

fn compare(sweep: &mut Sweep, table: &ProbeTable, case: &str, rows: Vec<(&str, String)>) {
    for (step, got) in rows {
        sweep.check(
            step,
            case,
            got.as_str(),
            table.want(&format!("{case}|{step}")),
        );
    }
}

#[test]
fn window_groups_take_members_once_ignore_strangers_and_drop_destroyed_windows_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("window group lifecycle");
        let group = WindowGroup::new();
        let grab = |group: &WindowGroup| {
            if group.get_current_grab().is_some() {
                "grab"
            } else {
                "null"
            }
        };
        let mut rows = vec![(
            "new",
            format!("{} {}", group.list_windows().len(), grab(&group)),
        )];
        let (w1, w2) = (scene.window(), scene.window());
        let _ = group.add_window(&w1);
        let _ = group.add_window(&w1);
        rows.push(("add twice", group.list_windows().len().to_string()));
        let _ = group.remove_window(&w2);
        let w2_group = if w2.has_group() { "own" } else { "default" };
        rows.push((
            "remove stranger",
            format!("{} {w2_group}", group.list_windows().len()),
        ));
        let _ = group.add_window(&w2);
        let button = Button::new("b");
        let button_tag = tag(button.widget());
        w1.set_child(Some(&OwnedWidget::new(button.clone())))
            .unwrap();
        button.widget().show().unwrap();
        w1.widget().show().unwrap();
        assert!(scene.settle_until(|| w1.widget().get_mapped()));
        let _ = button.widget().grab_add();
        let holder = match group.get_current_grab() {
            Some(g) if tagged(&g.widget_state(), &button_tag) => "button",
            Some(_) => "other",
            None => "null",
        };
        rows.push(("grab", holder.to_owned()));
        button.widget().destroy();
        let mut destroyed_rows = vec![("grab holder destroyed", grab(&group).to_owned())];
        w1.widget().destroy();
        scene.settle_for(std::time::Duration::from_millis(20));
        let w2_group = if w2.has_group() {
            "w2 own"
        } else {
            "w2 default"
        };
        rows.push((
            "member destroyed",
            format!("{} {w2_group}", group.list_windows().len()),
        ));
        w2.widget().destroy();
        rows.push(("all destroyed", group.list_windows().len().to_string()));
        drop(group);
        rows.push(("unref", "ok".to_owned()));
        compare(&mut sweep, &table, "group", rows);
        let (step, got) = destroyed_rows.remove(0);
        sweep.check(step, "group", got.as_str(), DESTROYED_GRAB);

        let other = WindowGroup::new();
        let gone = scene.window();
        gone.widget().destroy();
        let _ = other.add_window(&gone);
        compare(
            &mut sweep,
            &table,
            "group add destroyed",
            vec![("add destroyed", other.list_windows().len().to_string())],
        );
        sweep.finish();
    });
}

#[test]
fn info_bar_built_with_buttons_destroys_them_with_the_bar_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("info bar with buttons");
    let bar =
        InfoBar::new_with_buttons(&[("_OK", ResponseId::OK), ("_Cancel", ResponseId::CANCEL)])
            .unwrap();
    let children = bar.get_action_area().snapshot().children;
    let first = children.first().map(|child| child.widget.clone());
    let mut rows = vec![("built", children.len().to_string())];
    bar.widget().destroy();
    let parented = first.is_some_and(|w| w.container_parent().is_some());
    rows.push(("destroyed button", parented.to_string()));
    compare(&mut sweep, &table, "info bar", rows);
    sweep.finish();
}

#[test]
fn default_icon_list_is_set_read_and_cleared_without_touching_window_lists_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let mut sweep = Sweep::new("default icon");
        let window = scene.window();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| window.widget().get_mapped()));
        let _ = wait(&scene, environment.set_default_icon(pixels(16)));
        scene.settle_for(std::time::Duration::from_millis(30));
        let fresh = scene.window();
        let icon = if fresh.get_icon().is_some() {
            "pixbuf"
        } else {
            "null"
        };
        let rows = vec![(
            "set_default_icon",
            format!(
                "{} {} {} {icon}",
                environment.get_default_icon_list().len(),
                window.get_icon_list().len(),
                fresh.get_icon_list().len()
            ),
        )];
        compare(&mut sweep, &table, "default icon", rows);
        let _ = wait(&scene, environment.set_default_icon_list(&[]));
        compare(
            &mut sweep,
            &table,
            "default icon",
            vec![(
                "set_default_icon_list null",
                environment.get_default_icon_list().len().to_string(),
            )],
        );
        window.widget().destroy();
        fresh.widget().destroy();
        sweep.finish();
    });
}
