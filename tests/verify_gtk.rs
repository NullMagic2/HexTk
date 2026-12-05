//! Module: hex_toolkit.tests.verify_gtk
//! Purpose: Sweep and scenario tests of the Gtk.* contracts against GTK 3.24.52 probe tables.
//! Created: 2026-11-22
//! Architecture: One shared binary; sweep.rs holds the shared sweep tables, lifecycle phases,
//! Xvfb scene and notify recorder, and each batch owns tests/verify_gtk/kNN/ with modules named
//! gtk_kNN_group added here by #[path] lines. Expected rows come from C probes kept under
//! V/probes/gtk-kNN/ (copied beside the batch as probes/*.out). Public crate API only.

#[path = "verify_smoke/fixture.rs"]
mod fixture;

#[path = "verify_gtk/sweep.rs"]
mod sweep;

#[path = "verify_gtk/k01/props.rs"]
mod gtk_k01_props;

#[path = "verify_gtk/k01/getters.rs"]
mod gtk_k01_getters;

#[path = "verify_gtk/k01/boundary.rs"]
mod gtk_k01_boundary;

#[path = "verify_gtk/k01/container.rs"]
mod gtk_k01_container;

#[path = "verify_gtk/k01/dnd.rs"]
mod gtk_k01_dnd;

#[path = "verify_gtk/k01/vfuncs.rs"]
mod gtk_k01_vfuncs;

#[path = "verify_gtk/k01/signals.rs"]
mod gtk_k01_signals;

#[path = "verify_gtk/k01/misc.rs"]
mod gtk_k01_misc;

#[path = "verify_gtk/k01/container_signals.rs"]
mod gtk_k01_container_signals;

#[path = "verify_gtk/k01/vfuncs_children.rs"]
mod gtk_k01_vfuncs_children;

#[path = "verify_gtk/k01/notify.rs"]
mod gtk_k01_notify;

#[path = "verify_gtk/k01/composite.rs"]
mod gtk_k01_composite;

#[path = "verify_gtk/k01/overrides.rs"]
mod gtk_k01_overrides;

#[path = "verify_gtk/k01/classes.rs"]
mod gtk_k01_classes;

#[path = "verify_gtk/k01/calls.rs"]
mod gtk_k01_calls;

#[path = "verify_gtk/k01/tooltip.rs"]
mod gtk_k01_tooltip;

#[path = "verify_gtk/k01/container_vfuncs.rs"]
mod gtk_k01_container_vfuncs;

#[path = "verify_gtk/k01/accels.rs"]
mod gtk_k01_accels;

#[path = "verify_gtk/k02/support.rs"]
mod gtk_k02_support;

#[path = "verify_gtk/k02/window_props.rs"]
mod gtk_k02_window_props;

#[path = "verify_gtk/k02/window_signals.rs"]
mod gtk_k02_window_signals;

#[path = "verify_gtk/k02/window_boundary.rs"]
mod gtk_k02_window_boundary;

#[path = "verify_gtk/k02/dialog.rs"]
mod gtk_k02_dialog;

#[path = "verify_gtk/k02/about.rs"]
mod gtk_k02_about;

#[path = "verify_gtk/k02/assistant.rs"]
mod gtk_k02_assistant;

#[path = "verify_gtk/k02/status_icon.rs"]
mod gtk_k02_status_icon;

#[path = "verify_gtk/k02/info_bar.rs"]
mod gtk_k02_info_bar;

#[path = "verify_gtk/k02/window_states.rs"]
mod gtk_k02_window_states;

#[path = "verify_gtk/k02/application.rs"]
mod gtk_k02_application;

#[path = "verify_gtk/k02/functions.rs"]
mod gtk_k02_functions;

#[path = "verify_gtk/k02/init.rs"]
mod gtk_k02_init;

#[path = "verify_gtk/k02/message_dialog.rs"]
mod gtk_k02_message_dialog;

#[path = "verify_gtk/k02/window_group.rs"]
mod gtk_k02_window_group;

#[path = "verify_gtk/k02/signals.rs"]
mod gtk_k02_signals;

// The Gdk fake kit is shared whole; this binary uses its server, session and window manager.
#[allow(dead_code)]
#[path = "verify_gdk/fakes.rs"]
mod fakes;

#[path = "verify_gtk/k02/wm.rs"]
mod gtk_k02_wm;

#[path = "verify_gtk/k02/misc.rs"]
mod gtk_k02_misc;

#[path = "verify_gtk/k02/extras.rs"]
mod gtk_k02_extras;

#[path = "verify_gtk/k03/support.rs"]
mod gtk_k03_support;

#[path = "verify_gtk/k03/entry_props.rs"]
mod gtk_k03_entry_props;

#[path = "verify_gtk/k03/entry_methods.rs"]
mod gtk_k03_entry_methods;

#[path = "verify_gtk/k03/entry_boundary.rs"]
mod gtk_k03_entry_boundary;

#[path = "verify_gtk/k03/entry_signals.rs"]
mod gtk_k03_entry_signals;

#[path = "verify_gtk/k03/label_props.rs"]
mod gtk_k03_label_props;

#[path = "verify_gtk/k03/label_methods.rs"]
mod gtk_k03_label_methods;

#[path = "verify_gtk/k03/spin.rs"]
mod gtk_k03_spin;

#[path = "verify_gtk/k03/buffer.rs"]
mod gtk_k03_buffer;

#[path = "verify_gtk/k03/completion.rs"]
mod gtk_k03_completion;

#[path = "verify_gtk/k03/im.rs"]
mod gtk_k03_im;

#[path = "verify_gtk/k03/misc.rs"]
mod gtk_k03_misc;

#[path = "verify_gtk/k03/entry_icons.rs"]
mod gtk_k03_entry_icons;

#[path = "verify_gtk/k03/editable.rs"]
mod gtk_k03_editable;

#[path = "verify_gtk/k03/label_signals.rs"]
mod gtk_k03_label_signals;

#[path = "verify_gtk/k03/entry_vfuncs.rs"]
mod gtk_k03_entry_vfuncs;

#[path = "verify_gtk/k03/spin_vfuncs.rs"]
mod gtk_k03_spin_vfuncs;

#[path = "verify_gtk/k03/im_vfuncs.rs"]
mod gtk_k03_im_vfuncs;

#[path = "verify_gtk/k03/class_vfuncs.rs"]
mod gtk_k03_class_vfuncs;

#[path = "verify_gtk/k03/entry_im.rs"]
mod gtk_k03_entry_im;

#[path = "verify_gtk/k04/support.rs"]
mod gtk_k04_support;

#[path = "verify_gtk/k04/tag_props.rs"]
mod gtk_k04_tag_props;

#[path = "verify_gtk/k04/iter.rs"]
mod gtk_k04_iter;

#[path = "verify_gtk/k04/buffer.rs"]
mod gtk_k04_buffer;

#[path = "verify_gtk/k04/view_props.rs"]
mod gtk_k04_view_props;

#[path = "verify_gtk/k04/view_methods.rs"]
mod gtk_k04_view_methods;

#[path = "verify_gtk/k04/view_signals.rs"]
mod gtk_k04_view_signals;

#[path = "verify_gtk/k04/misc.rs"]
mod gtk_k04_misc;

#[path = "verify_gtk/k04/view_vfuncs.rs"]
mod gtk_k04_view_vfuncs;

#[path = "verify_gtk/k04/buffer_signals.rs"]
mod gtk_k04_buffer_signals;

#[path = "verify_gtk/k04/buffer_formats.rs"]
mod gtk_k04_buffer_formats;

#[path = "verify_gtk/k04/view_boundary.rs"]
mod gtk_k04_view_boundary;

#[path = "verify_gtk/k04/buffer_clipboard.rs"]
mod gtk_k04_buffer_clipboard;

#[path = "verify_gtk/k05/support.rs"]
mod gtk_k05_support;

#[path = "verify_gtk/k05/view_props.rs"]
mod gtk_k05_view_props;

#[path = "verify_gtk/k05/view_methods.rs"]
mod gtk_k05_view_methods;

#[path = "verify_gtk/k05/view_signals.rs"]
mod gtk_k05_view_signals;

#[path = "verify_gtk/k05/column_props.rs"]
mod gtk_k05_column_props;

#[path = "verify_gtk/k05/column_methods.rs"]
mod gtk_k05_column_methods;

#[path = "verify_gtk/k05/selection.rs"]
mod gtk_k05_selection;

#[path = "verify_gtk/k05/stores.rs"]
mod gtk_k05_stores;

#[path = "verify_gtk/k05/model_iface.rs"]
mod gtk_k05_model_iface;

#[path = "verify_gtk/k05/proxies.rs"]
mod gtk_k05_proxies;

#[path = "verify_gtk/k05/icon_view.rs"]
mod gtk_k05_icon_view;

#[path = "verify_gtk/k05/paths_refs.rs"]
mod gtk_k05_paths_refs;

#[path = "verify_gtk/k05/vfuncs.rs"]
mod gtk_k05_vfuncs;

#[path = "verify_gtk/k05/boundary.rs"]
mod gtk_k05_boundary;

#[path = "verify_gtk/k05/scenarios.rs"]
mod gtk_k05_scenarios;

#[path = "verify_gtk/k05/store_boundary.rs"]
mod gtk_k05_store_boundary;

#[path = "verify_gtk/k05/extra.rs"]
mod gtk_k05_extra;

#[path = "verify_gtk/k05/columns.rs"]
mod gtk_k05_columns;

#[path = "verify_gtk/k05/misc.rs"]
mod gtk_k05_misc;

#[path = "verify_gtk/k06/show_focus.rs"]
mod gtk_k06_show_focus;

#[path = "verify_gtk/k06/support.rs"]
mod gtk_k06_support;

#[path = "verify_gtk/k06/renderer_props.rs"]
mod gtk_k06_renderer_props;

#[path = "verify_gtk/k06/renderer_methods.rs"]
mod gtk_k06_renderer_methods;

#[path = "verify_gtk/k06/renderer_signals.rs"]
mod gtk_k06_renderer_signals;

#[path = "verify_gtk/k06/cell_area.rs"]
mod gtk_k06_cell_area;

#[path = "verify_gtk/k06/combo_props.rs"]
mod gtk_k06_combo_props;

#[path = "verify_gtk/k06/cell_view.rs"]
mod gtk_k06_cell_view;

#[path = "verify_gtk/k06/combo_text.rs"]
mod gtk_k06_combo_text;

#[path = "verify_gtk/k06/combo_signals.rs"]
mod gtk_k06_combo_signals;

#[path = "verify_gtk/k06/app_chooser.rs"]
mod gtk_k06_app_chooser;

#[path = "verify_gtk/k06/cell_layout.rs"]
mod gtk_k06_cell_layout;

#[path = "verify_gtk/k06/editors.rs"]
mod gtk_k06_editors;

#[path = "verify_gtk/k06/vfuncs.rs"]
mod gtk_k06_vfuncs;

#[path = "verify_gtk/k06/row_refs.rs"]
mod gtk_k06_row_refs;

#[path = "verify_gtk/k06/area_signals.rs"]
mod gtk_k06_area_signals;

#[path = "verify_gtk/k06/combo_ctor.rs"]
mod gtk_k06_combo_ctor;

#[path = "verify_gtk/k06/area_alloc.rs"]
mod gtk_k06_area_alloc;

#[path = "verify_gtk/k06/area_event.rs"]
mod gtk_k06_area_event;

#[path = "verify_gtk/k07/support.rs"]
mod gtk_k07_support;

#[path = "verify_gtk/k07/widget_path.rs"]
mod gtk_k07_widget_path;

#[path = "verify_gtk/k07/style_context.rs"]
mod gtk_k07_style_context;

#[path = "verify_gtk/k07/style_values.rs"]
mod gtk_k07_style_values;

#[path = "verify_gtk/k07/css_provider.rs"]
mod gtk_k07_css_provider;

#[path = "verify_gtk/k07/settings.rs"]
mod gtk_k07_settings;

#[path = "verify_gtk/k07/image.rs"]
mod gtk_k07_image;

#[path = "verify_gtk/k07/icon_theme.rs"]
mod gtk_k07_icon_theme;

#[path = "verify_gtk/k07/icon_set.rs"]
mod gtk_k07_icon_set;

#[path = "verify_gtk/k07/style_legacy.rs"]
mod gtk_k07_style_legacy;

#[path = "verify_gtk/k07/render.rs"]
mod gtk_k07_render;

#[path = "verify_gtk/k07/numerable.rs"]
mod gtk_k07_numerable;

#[path = "verify_gtk/k07/legacy.rs"]
mod gtk_k07_legacy;

#[path = "verify_gtk/k07/signals.rs"]
mod gtk_k07_signals;

#[path = "verify_gtk/k07/style_props.rs"]
mod gtk_k07_style_props;

#[path = "verify_gtk/k08/support.rs"]
mod gtk_k08_support;

#[path = "verify_gtk/k08/button.rs"]
mod gtk_k08_button;

#[path = "verify_gtk/k08/toggle.rs"]
mod gtk_k08_toggle;

#[path = "verify_gtk/k08/range.rs"]
mod gtk_k08_range;

#[path = "verify_gtk/k08/controls.rs"]
mod gtk_k08_controls;

#[path = "verify_gtk/k08/calendar.rs"]
mod gtk_k08_calendar;

#[path = "verify_gtk/k08/buttons.rs"]
mod gtk_k08_buttons;

#[path = "verify_gtk/k08/misc.rs"]
mod gtk_k08_misc;

#[path = "verify_gtk/k08/vfuncs.rs"]
mod gtk_k08_vfuncs;

#[path = "verify_gtk/k08/reenter.rs"]
mod gtk_k08_reenter;

#[path = "verify_gtk/k08/activatable.rs"]
mod gtk_k08_activatable;

#[path = "verify_gtk/k09/support.rs"]
mod gtk_k09_support;

#[path = "verify_gtk/k09/boxes.rs"]
mod gtk_k09_boxes;

#[path = "verify_gtk/k09/grid.rs"]
mod gtk_k09_grid;

#[path = "verify_gtk/k09/paned.rs"]
mod gtk_k09_paned;

#[path = "verify_gtk/k09/notebook.rs"]
mod gtk_k09_notebook;

#[path = "verify_gtk/k09/stack.rs"]
mod gtk_k09_stack;

#[path = "verify_gtk/k09/listbox.rs"]
mod gtk_k09_listbox;

#[path = "verify_gtk/k09/flowbox.rs"]
mod gtk_k09_flowbox;

#[path = "verify_gtk/k09/scrolled.rs"]
mod gtk_k09_scrolled;

#[path = "verify_gtk/k09/bins.rs"]
mod gtk_k09_bins;

#[path = "verify_gtk/k09/headerbar.rs"]
mod gtk_k09_headerbar;

#[path = "verify_gtk/k09/legacy.rs"]
mod gtk_k09_legacy;

#[path = "verify_gtk/k09/vfuncs.rs"]
mod gtk_k09_vfuncs;

#[path = "verify_gtk/k09/reenter.rs"]
mod gtk_k09_reenter;

#[path = "verify_gtk/k09/alloc.rs"]
mod gtk_k09_alloc;

#[path = "verify_gtk/k09/timed.rs"]
mod gtk_k09_timed;

#[path = "verify_gtk/k09/switcher.rs"]
mod gtk_k09_switcher;

#[path = "verify_gtk/k09/ownerdrop.rs"]
mod gtk_k09_ownerdrop;

#[path = "verify_gtk/k10/support.rs"]
mod gtk_k10_support;

#[path = "verify_gtk/k10/items.rs"]
mod gtk_k10_items;

#[path = "verify_gtk/k10/menus.rs"]
mod gtk_k10_menus;

#[path = "verify_gtk/k10/popovers.rs"]
mod gtk_k10_popovers;

#[path = "verify_gtk/k10/toolbar.rs"]
mod gtk_k10_toolbar;

#[path = "verify_gtk/k10/accel.rs"]
mod gtk_k10_accel;

#[path = "verify_gtk/k10/actions.rs"]
mod gtk_k10_actions;

#[path = "verify_gtk/k10/statusbar.rs"]
mod gtk_k10_statusbar;

#[path = "verify_gtk/k10/image_items.rs"]
mod gtk_k10_image_items;

#[path = "verify_gtk/k10/palette.rs"]
mod gtk_k10_palette;

#[path = "verify_gtk/k10/reenter.rs"]
mod gtk_k10_reenter;

#[path = "verify_gtk/k10/vfuncs.rs"]
mod gtk_k10_vfuncs;

#[path = "verify_gtk/k10/shortcuts.rs"]
mod gtk_k10_shortcuts;

#[path = "verify_gtk/k10/binding.rs"]
mod gtk_k10_binding;

#[path = "verify_gtk/k10/uimanager.rs"]
mod gtk_k10_uimanager;

#[path = "verify_gtk/k10/toolshell.rs"]
mod gtk_k10_toolshell;

#[path = "verify_gtk/k10/extras.rs"]
mod gtk_k10_extras;

#[path = "verify_gtk/k10/ownerdrop.rs"]
mod gtk_k10_ownerdrop;

#[path = "verify_gtk/k11/support.rs"]
mod gtk_k11_support;

#[path = "verify_gtk/k11/filters.rs"]
mod gtk_k11_filters;

#[path = "verify_gtk/k11/recent.rs"]
mod gtk_k11_recent;

#[path = "verify_gtk/k11/file_chooser.rs"]
mod gtk_k11_file_chooser;

#[path = "verify_gtk/k11/actions.rs"]
mod gtk_k11_actions;

#[path = "verify_gtk/k11/colors.rs"]
mod gtk_k11_colors;

#[path = "verify_gtk/k11/color_chooser.rs"]
mod gtk_k11_color_chooser;

#[path = "verify_gtk/k11/fonts.rs"]
mod gtk_k11_fonts;

#[path = "verify_gtk/k11/recent_chooser.rs"]
mod gtk_k11_recent_chooser;

#[path = "verify_gtk/k11/places.rs"]
mod gtk_k11_places;

#[path = "verify_gtk/k11/native.rs"]
mod gtk_k11_native;

#[path = "verify_gtk/k12/support.rs"]
mod gtk_k12_support;

#[path = "verify_gtk/k12/settings.rs"]
mod gtk_k12_settings;

#[path = "verify_gtk/k12/paper.rs"]
mod gtk_k12_paper;

#[path = "verify_gtk/k12/setup.rs"]
mod gtk_k12_setup;

#[path = "verify_gtk/k12/operation.rs"]
mod gtk_k12_operation;

#[path = "verify_gtk/k12/preview.rs"]
mod gtk_k12_preview;

#[path = "verify_gtk/k12/vfuncs.rs"]
mod gtk_k12_vfuncs;

#[path = "verify_gtk/k12/dialog.rs"]
mod gtk_k12_dialog;

#[path = "verify_gtk/k12/context.rs"]
mod gtk_k12_context;

#[path = "verify_gtk/k12/signals.rs"]
mod gtk_k12_signals;

#[path = "verify_gtk/k13/support.rs"]
mod gtk_k13_support;

#[path = "verify_gtk/k13/selection.rs"]
mod gtk_k13_selection;

#[path = "verify_gtk/k13/target_list.rs"]
mod gtk_k13_target_list;

#[path = "verify_gtk/k13/builder.rs"]
mod gtk_k13_builder;

#[path = "verify_gtk/k13/clipboard.rs"]
mod gtk_k13_clipboard;

#[path = "verify_gtk/k13/gestures.rs"]
mod gtk_k13_gestures;

#[path = "verify_gtk/k13/gl_area.rs"]
mod gtk_k13_gl_area;

#[path = "verify_gtk/k13/functions.rs"]
mod gtk_k13_functions;

#[path = "verify_gtk/k13/buildable.rs"]
mod gtk_k13_buildable;

#[path = "verify_gtk/r01/events.rs"]
mod gtk_r01_events;

#[path = "verify_gtk/r01/setters.rs"]
mod gtk_r01_setters;

#[path = "verify_gtk/r01/container.rs"]
mod gtk_r01_container;

#[path = "verify_gtk/r01/native.rs"]
mod gtk_r01_native;

#[path = "verify_gtk/r01/legacy_style.rs"]
mod gtk_r01_legacy_style;

#[path = "verify_gtk/r01/vfunc_phases.rs"]
mod gtk_r01_vfunc_phases;

#[path = "verify_gtk/r01/dnd.rs"]
mod gtk_r01_dnd;

#[path = "verify_gtk/r01/frame.rs"]
mod gtk_r01_frame;

#[path = "verify_gtk/r01/props_signals.rs"]
mod gtk_r01_props_signals;

#[path = "verify_gtk/r01/templates.rs"]
mod gtk_r01_templates;

#[path = "verify_gtk/r01/focus_change.rs"]
mod gtk_r01_focus_change;

#[path = "verify_gtk/r01/dnd_members.rs"]
mod gtk_r01_dnd_members;

#[path = "verify_gtk/r01/class_members.rs"]
mod gtk_r01_class_members;

#[path = "verify_gtk/r02/support.rs"]
mod gtk_r02_support;

#[path = "verify_gtk/r02/window_reads.rs"]
mod gtk_r02_window_reads;

#[path = "verify_gtk/r02/window_setters.rs"]
mod gtk_r02_window_setters;

#[path = "verify_gtk/r02/window_requests.rs"]
mod gtk_r02_window_requests;

#[path = "verify_gtk/r02/window_lifecycle.rs"]
mod gtk_r02_window_lifecycle;

#[path = "verify_gtk/r02/dialog_bounds.rs"]
mod gtk_r02_dialog_bounds;

#[path = "verify_gtk/r02/message_more.rs"]
mod gtk_r02_message_more;

#[path = "verify_gtk/r02/assistant_more.rs"]
mod gtk_r02_assistant_more;

#[path = "verify_gtk/r02/about_link.rs"]
mod gtk_r02_about_link;

#[path = "verify_gtk/r02/status_tray.rs"]
mod gtk_r02_status_tray;

#[path = "verify_gtk/r02/status_class.rs"]
mod gtk_r02_status_class;

#[path = "verify_gtk/r02/application_more.rs"]
mod gtk_r02_application_more;

#[path = "verify_gtk/r02/window_vfuncs.rs"]
mod gtk_r02_window_vfuncs;

#[path = "verify_gtk/r02/accessible_widget.rs"]
mod gtk_r02_accessible_widget;

#[path = "verify_gtk/r02/misc_more.rs"]
mod gtk_r02_misc_more;

#[path = "verify_gtk/r02/xembed_more.rs"]
mod gtk_r02_xembed_more;

#[path = "verify_gtk/r02/functions_more.rs"]
mod gtk_r02_functions_more;

#[path = "verify_gtk/r02/small_more.rs"]
mod gtk_r02_small_more;

#[path = "verify_gtk/r03/view_more.rs"]
mod gtk_r03_view_more;

#[path = "verify_gtk/r03/view_bounds.rs"]
mod gtk_r03_view_bounds;

#[path = "verify_gtk/r03/entry_bounds.rs"]
mod gtk_r03_entry_bounds;

#[path = "verify_gtk/r03/label_bounds.rs"]
mod gtk_r03_label_bounds;

#[path = "verify_gtk/r03/im_more.rs"]
mod gtk_r03_im_more;

#[path = "verify_gtk/r03/completion_more.rs"]
mod gtk_r03_completion_more;

#[path = "verify_gtk/r03/buffer_more.rs"]
mod gtk_r03_buffer_more;

#[path = "verify_gtk/r03/text_misc_more.rs"]
mod gtk_r03_text_misc_more;

#[path = "verify_gtk/r03/entry_more.rs"]
mod gtk_r03_entry_more;

#[path = "verify_gtk/r03/misc_more.rs"]
mod gtk_r03_misc_more;

#[path = "verify_gtk/r03/buffer_paste.rs"]
mod gtk_r03_buffer_paste;

#[path = "verify_gtk/r04/support.rs"]
mod gtk_r04_support;

#[path = "verify_gtk/r04/tv_bounds.rs"]
mod gtk_r04_tv_bounds;

#[path = "verify_gtk/r04/col_bounds.rs"]
mod gtk_r04_col_bounds;

#[path = "verify_gtk/r04/iv_bounds.rs"]
mod gtk_r04_iv_bounds;

#[path = "verify_gtk/r04/box_bounds.rs"]
mod gtk_r04_box_bounds;

#[path = "verify_gtk/r04/lists.rs"]
mod gtk_r04_lists;

#[path = "verify_gtk/r04/nb.rs"]
mod gtk_r04_nb;

#[path = "verify_gtk/r04/models.rs"]
mod gtk_r04_models;

#[path = "verify_gtk/r04/drag_icons.rs"]
mod gtk_r04_drag_icons;

#[path = "verify_gtk/r04/misc.rs"]
mod gtk_r04_misc;

#[path = "verify_gtk/r04/handlebox.rs"]
mod gtk_r04_handlebox;

#[path = "verify_gtk/r04/search.rs"]
mod gtk_r04_search;

#[path = "verify_gtk/r04/page_accessible.rs"]
mod gtk_r04_page_accessible;

#[path = "verify_gtk/r05/cap.rs"]
mod gtk_r05_cap;

#[path = "verify_gtk/r05/cellacc.rs"]
mod gtk_r05_cellacc;

#[path = "verify_gtk/r05/rbounds.rs"]
mod gtk_r05_rbounds;

#[path = "verify_gtk/r05/area.rs"]
mod gtk_r05_area;

#[path = "verify_gtk/r05/combo.rs"]
mod gtk_r05_combo;

#[path = "verify_gtk/r05/app.rs"]
mod gtk_r05_app;

#[path = "verify_gtk/r05/editors.rs"]
mod gtk_r05_editors;

#[path = "verify_gtk/r05/views.rs"]
mod gtk_r05_views;

#[path = "verify_gtk/r06/support.rs"]
mod gtk_r06_support;

#[path = "verify_gtk/r06/paint.rs"]
mod gtk_r06_paint;

#[path = "verify_gtk/r06/render.rs"]
mod gtk_r06_render;

#[path = "verify_gtk/r06/context.rs"]
mod gtk_r06_context;

#[path = "verify_gtk/r06/style.rs"]
mod gtk_r06_style;

#[path = "verify_gtk/r06/values.rs"]
mod gtk_r06_values;

#[path = "verify_gtk/r06/path.rs"]
mod gtk_r06_path;

#[path = "verify_gtk/r06/css.rs"]
mod gtk_r06_css;

#[path = "verify_gtk/r06/numerable.rs"]
mod gtk_r06_numerable;

#[path = "verify_gtk/r06/icons.rs"]
mod gtk_r06_icons;

#[path = "verify_gtk/r06/theme.rs"]
mod gtk_r06_theme;

#[path = "verify_gtk/r06/imagector.rs"]
mod gtk_r06_imagector;

#[path = "verify_gtk/r06/rc.rs"]
mod gtk_r06_rc;

#[path = "verify_gtk/r06/misc.rs"]
mod gtk_r06_misc;

#[path = "verify_gtk/r06/provider.rs"]
mod gtk_r06_provider;

#[path = "verify_gtk/r07/psettings.rs"]
mod gtk_r07_psettings;

#[path = "verify_gtk/r07/psetup.rs"]
mod gtk_r07_psetup;

#[path = "verify_gtk/r07/printop.rs"]
mod gtk_r07_printop;

#[path = "verify_gtk/r07/prview.rs"]
mod gtk_r07_prview;

#[path = "verify_gtk/r07/psdialog.rs"]
mod gtk_r07_psdialog;

#[path = "verify_gtk/r07/cfbutton.rs"]
mod gtk_r07_cfbutton;

#[path = "verify_gtk/r07/places2.rs"]
mod gtk_r07_places2;

#[path = "verify_gtk/r07/adjust.rs"]
mod gtk_r07_adjust;

#[path = "verify_gtk/r07/rangeb.rs"]
mod gtk_r07_rangeb;

#[path = "verify_gtk/r07/buttons.rs"]
mod gtk_r07_buttons;

#[path = "verify_gtk/r07/controls.rs"]
mod gtk_r07_controls;

#[path = "verify_gtk/r08/actlife.rs"]
mod gtk_r08_actlife;

#[path = "verify_gtk/r08/grplife.rs"]
mod gtk_r08_grplife;

#[path = "verify_gtk/r08/togglife.rs"]
mod gtk_r08_togglife;

#[path = "verify_gtk/r08/uilife.rs"]
mod gtk_r08_uilife;

#[path = "verify_gtk/r08/acclife.rs"]
mod gtk_r08_acclife;

#[path = "verify_gtk/r08/tooledge.rs"]
mod gtk_r08_tooledge;

#[path = "verify_gtk/r08/toolkinds.rs"]
mod gtk_r08_toolkinds;

#[path = "verify_gtk/r08/menuedge.rs"]
mod gtk_r08_menuedge;

#[path = "verify_gtk/r08/popedge.rs"]
mod gtk_r08_popedge;

#[path = "verify_gtk/r08/shortcuts2.rs"]
mod gtk_r08_shortcuts2;

#[path = "verify_gtk/r08/misc.rs"]
mod gtk_r08_misc;

#[path = "verify_gtk/r09/gestlife.rs"]
mod gtk_r09_gestlife;

#[path = "verify_gtk/r09/support.rs"]
mod gtk_r09_support;

#[path = "verify_gtk/r09/ctllife.rs"]
mod gtk_r09_ctllife;

#[path = "verify_gtk/r09/cliplife.rs"]
mod gtk_r09_cliplife;

#[path = "verify_gtk/r09/buildlife.rs"]
mod gtk_r09_buildlife;

#[path = "verify_gtk/r09/gllife.rs"]
mod gtk_r09_gllife;

#[path = "verify_gtk/r09/seldlife.rs"]
mod gtk_r09_seldlife;

#[path = "verify_gtk/r09/fnlife.rs"]
mod gtk_r09_fnlife;

#[path = "verify_gtk/r09/dndfn.rs"]
mod gtk_r09_dndfn;

#[path = "verify_gtk/r09/selfn.rs"]
mod gtk_r09_selfn;

#[path = "verify_gtk/s01/calendar.rs"]
mod gtk_s01_calendar;

#[path = "verify_gtk/s01/rangegeo.rs"]
mod gtk_s01_rangegeo;

#[path = "verify_gtk/s01/native.rs"]
mod gtk_s01_native;

#[path = "verify_gtk/s01/style.rs"]
mod gtk_s01_style;

#[path = "verify_gtk/s01/dnd.rs"]
mod gtk_s01_dnd;

#[path = "verify_gtk/s01/props.rs"]
mod gtk_s01_props;

#[path = "verify_gtk/s01/container.rs"]
mod gtk_s01_container;

#[path = "verify_gtk/s01/controls.rs"]
mod gtk_s01_controls;

#[path = "verify_gtk/s01/classes.rs"]
mod gtk_s01_classes;

#[path = "verify_gtk/s01/misc.rs"]
mod gtk_s01_misc;

#[path = "verify_gtk/s01/legacy.rs"]
mod gtk_s01_legacy;

#[path = "verify_gtk/s01/tooltip.rs"]
mod gtk_s01_tooltip;

#[path = "verify_gtk/s01/extra.rs"]
mod gtk_s01_extra;

#[path = "verify_gtk/s02/window.rs"]
mod gtk_s02_window;

#[path = "verify_gtk/s02/functions.rs"]
mod gtk_s02_functions;

#[path = "verify_gtk/s02/dialogs.rs"]
mod gtk_s02_dialogs;

#[path = "verify_gtk/s02/text.rs"]
mod gtk_s02_text;

#[path = "verify_gtk/s02/trees.rs"]
mod gtk_s02_trees;

#[path = "verify_gtk/s02/entries.rs"]
mod gtk_s02_entries;

#[path = "verify_gtk/s02/status.rs"]
mod gtk_s02_status;

#[path = "verify_gtk/s02/misc.rs"]
mod gtk_s02_misc;

#[path = "verify_gtk/s02/support.rs"]
mod gtk_s02_support;

#[path = "verify_gtk/s03/support.rs"]
mod gtk_s03_support;

#[path = "verify_gtk/s03/engine.rs"]
mod gtk_s03_engine;

#[path = "verify_gtk/s03/context.rs"]
mod gtk_s03_context;

#[path = "verify_gtk/s03/css.rs"]
mod gtk_s03_css;

#[path = "verify_gtk/s03/legacy.rs"]
mod gtk_s03_legacy;

#[path = "verify_gtk/s03/values.rs"]
mod gtk_s03_values;

#[path = "verify_gtk/s03/icons.rs"]
mod gtk_s03_icons;

#[path = "verify_gtk/s03/misc.rs"]
mod gtk_s03_misc;

#[path = "verify_gtk/s04/support.rs"]
mod gtk_s04_support;

#[path = "verify_gtk/s04/cells.rs"]
mod gtk_s04_cells;

#[path = "verify_gtk/s04/accel.rs"]
mod gtk_s04_accel;

#[path = "verify_gtk/s04/combo.rs"]
mod gtk_s04_combo;

#[path = "verify_gtk/s04/app.rs"]
mod gtk_s04_app;

#[path = "verify_gtk/s04/recent.rs"]
mod gtk_s04_recent;

#[path = "verify_gtk/s04/misc.rs"]
mod gtk_s04_misc;

#[path = "verify_gtk/s04/fonts.rs"]
mod gtk_s04_fonts;

#[path = "verify_gtk/s04/files.rs"]
mod gtk_s04_files;

#[path = "verify_gtk/s05/accel.rs"]
mod gtk_s05_accel;

#[path = "verify_gtk/s05/tooltip.rs"]
mod gtk_s05_tooltip;

#[path = "verify_gtk/s05/gl.rs"]
mod gtk_s05_gl;

#[path = "verify_gtk/s05/shortcuts.rs"]
mod gtk_s05_shortcuts;

#[path = "verify_gtk/s05/tools.rs"]
mod gtk_s05_tools;

#[path = "verify_gtk/s05/menus.rs"]
mod gtk_s05_menus;

#[path = "verify_gtk/s05/actions.rs"]
mod gtk_s05_actions;

#[path = "verify_gtk/s05/functions.rs"]
mod gtk_s05_functions;

#[path = "verify_gtk/s05/dnd.rs"]
mod gtk_s05_dnd;

#[path = "verify_gtk/s05/builder.rs"]
mod gtk_s05_builder;

#[path = "verify_gtk/s05/gestures.rs"]
mod gtk_s05_gestures;

#[path = "verify_gtk/s05/longpress.rs"]
mod gtk_s05_longpress;

#[path = "verify_gtk/s05/sel.rs"]
mod gtk_s05_sel;

#[path = "verify_gtk/s05/finish.rs"]
mod gtk_s05_finish;

#[path = "verify_gtk/s06/support.rs"]
mod gtk_s06_support;

#[path = "verify_gtk/s06/widget.rs"]
mod gtk_s06_widget;

#[path = "verify_gtk/s06/classes.rs"]
mod gtk_s06_classes;

#[path = "verify_gtk/gm/support.rs"]
mod gtk_gm_support;

#[path = "verify_gtk/gm/buffer.rs"]
mod gtk_gm_buffer;

#[path = "verify_gtk/gm/cells.rs"]
mod gtk_gm_cells;

#[path = "verify_gtk/gm/recent.rs"]
mod gtk_gm_recent;

#[path = "verify_gtk/gm/radio.rs"]
mod gtk_gm_radio;

#[path = "verify_gtk/gm/scale.rs"]
mod gtk_gm_scale;

#[path = "verify_gtk/gm/style.rs"]
mod gtk_gm_style;

#[path = "verify_gtk/s06/windows.rs"]
mod gtk_s06_windows;

#[path = "verify_gtk/s06/embed.rs"]
mod gtk_s06_embed;

#[path = "verify_gtk/s06/app.rs"]
mod gtk_s06_app;

#[path = "verify_gtk/s06/im.rs"]
mod gtk_s06_im;

#[path = "verify_gtk/s06/cells.rs"]
mod gtk_s06_cells;

#[path = "verify_gtk/s06/entry.rs"]
mod gtk_s06_entry;

#[path = "verify_gtk/s06/completion.rs"]
mod gtk_s06_completion;

#[path = "verify_gtk/s06/native.rs"]
mod gtk_s06_native;

#[path = "verify_gtk/s06/scale.rs"]
mod gtk_s06_scale;

#[path = "verify_gtk/s06/places.rs"]
mod gtk_s06_places;

#[path = "verify_gtk/s06/overlay.rs"]
mod gtk_s06_overlay;

#[path = "verify_gtk/fin/completion.rs"]
mod gtk_fin_completion;

#[path = "verify_gtk/fin/text.rs"]
mod gtk_fin_text;

#[path = "verify_gtk/fin/style.rs"]
mod gtk_fin_style;

#[path = "verify_gtk/fin2/dnd.rs"]
mod gtk_fin2_dnd;

#[path = "verify_gtk/fin2/handlebox.rs"]
mod gtk_fin2_handlebox;

#[path = "verify_gtk/fin2/shapes.rs"]
mod gtk_fin2_shapes;

#[path = "verify_gtk/fk/mod.rs"]
mod gtk_fk;
