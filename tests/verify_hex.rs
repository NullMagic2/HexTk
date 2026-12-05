//! Module: hex_toolkit.tests.verify_hex
//! Purpose: Scenario tests proving the crate's own HexToolkit and Hexface contracts.
//! Created: 2026-11-18
//! Architecture: One shared binary; each batch owns tests/verify_hex/hNN/ and adds its
//! modules here with #[path] lines. Module names start with the batch label (hex_h01_...).
//! Batches use only the public crate API and never open real devices.

#[path = "verify_hex/h01/support.rs"]
mod hex_h01_support;

#[path = "verify_hex/h01/rings.rs"]
mod hex_h01_rings;

#[path = "verify_hex/h01/process.rs"]
mod hex_h01_process;

#[path = "verify_hex/h01/mixing.rs"]
mod hex_h01_mixing;

#[path = "verify_hex/h01/resample.rs"]
mod hex_h01_resample;

#[path = "verify_hex/h01/formats.rs"]
mod hex_h01_formats;

#[path = "verify_hex/h01/worker.rs"]
mod hex_h01_worker;

#[path = "verify_hex/h01/bridge.rs"]
mod hex_h01_bridge;

#[path = "verify_hex/h02/support.rs"]
mod hex_h02_support;

#[path = "verify_hex/h02/pulse_worker.rs"]
mod hex_h02_pulse_worker;

#[path = "verify_hex/h02/pulse_endpoints.rs"]
mod hex_h02_pulse_endpoints;

#[path = "verify_hex/h02/pulse_cards.rs"]
mod hex_h02_pulse_cards;

#[path = "verify_hex/h02/pulse_native.rs"]
mod hex_h02_pulse_native;

#[path = "verify_hex/h02/control_db.rs"]
mod hex_h02_control_db;

#[path = "verify_hex/h02/control_worker.rs"]
mod hex_h02_control_worker;

#[path = "verify_hex/h02/control_hw.rs"]
mod hex_h02_control_hw;

#[path = "verify_hex/h02/mixer_routes.rs"]
mod hex_h02_mixer_routes;

#[path = "verify_hex/h02/session.rs"]
mod hex_h02_session;

#[path = "verify_hex/h02/pulse_events.rs"]
mod hex_h02_pulse_events;

#[path = "verify_hex/h03/support.rs"]
mod hex_h03_support;

#[path = "verify_hex/h03/core.rs"]
mod hex_h03_core;

#[path = "verify_hex/h03/wm.rs"]
mod hex_h03_wm;

#[path = "verify_hex/h03/worker.rs"]
mod hex_h03_worker;

#[path = "verify_hex/h03/native.rs"]
mod hex_h03_native;

#[path = "verify_hex/h03/keyboard.rs"]
mod hex_h03_keyboard;

#[path = "verify_hex/h03/input.rs"]
mod hex_h03_input;

#[path = "verify_hex/h03/binding.rs"]
mod hex_h03_binding;

#[path = "verify_hex/h03/selection.rs"]
mod hex_h03_selection;

#[path = "verify_hex/h03/png.rs"]
mod hex_h03_png;

#[path = "verify_hex/h03/seldata.rs"]
mod hex_h03_seldata;

#[path = "verify_hex/h03/outputs.rs"]
mod hex_h03_outputs;

#[path = "verify_hex/h03/xtest.rs"]
mod hex_h03_xtest;

#[path = "verify_hex/h03/raster.rs"]
mod hex_h03_raster;

#[path = "verify_hex/h03/jobs.rs"]
mod hex_h03_jobs;

#[path = "verify_hex/h03/queries.rs"]
mod hex_h03_queries;

#[path = "verify_hex/h04/support.rs"]
mod hex_h04_support;

#[path = "verify_hex/h04/basics.rs"]
mod hex_h04_basics;

#[path = "verify_hex/h04/paths.rs"]
mod hex_h04_paths;

#[path = "verify_hex/h04/transform.rs"]
mod hex_h04_transform;

#[path = "verify_hex/h04/strokes.rs"]
mod hex_h04_strokes;

#[path = "verify_hex/h04/scenes.rs"]
mod hex_h04_scenes;

#[path = "verify_hex/h04/raster.rs"]
mod hex_h04_raster;

#[path = "verify_hex/h04/gpu.rs"]
mod hex_h04_gpu;

#[path = "verify_hex/h04/icc.rs"]
mod hex_h04_icc;

#[path = "verify_hex/h04/queues.rs"]
mod hex_h04_queues;

#[path = "verify_hex/h04/present.rs"]
mod hex_h04_present;

#[path = "verify_hex/h04/worker.rs"]
mod hex_h04_worker;

#[path = "verify_hex/h05/support.rs"]
mod hex_h05_support;

#[path = "verify_hex/h05/editable.rs"]
mod hex_h05_editable;

#[path = "verify_hex/h05/entry.rs"]
mod hex_h05_entry;

#[path = "verify_hex/h05/fonts.rs"]
mod hex_h05_fonts;

#[path = "verify_hex/h05/runs.rs"]
mod hex_h05_runs;

#[path = "verify_hex/h05/layout.rs"]
mod hex_h05_layout;

#[path = "verify_hex/h05/shaped.rs"]
mod hex_h05_shaped;

#[path = "verify_hex/h05/buffer.rs"]
mod hex_h05_buffer;

#[path = "verify_hex/h05/tags.rs"]
mod hex_h05_tags;

#[path = "verify_hex/h05/iters.rs"]
mod hex_h05_iters;

#[path = "verify_hex/h05/calendar.rs"]
mod hex_h05_calendar;

#[path = "verify_hex/h05/search.rs"]
mod hex_h05_search;

#[path = "verify_hex/h05/combo.rs"]
mod hex_h05_combo;

#[path = "verify_hex/h05/input.rs"]
mod hex_h05_input;

#[path = "verify_hex/h05/actions.rs"]
mod hex_h05_actions;

#[path = "verify_hex/h06/support.rs"]
mod hex_h06_support;

#[path = "verify_hex/h06/desktop.rs"]
mod hex_h06_desktop;

#[path = "verify_hex/h06/dialog.rs"]
mod hex_h06_dialog;

#[path = "verify_hex/h06/css.rs"]
mod hex_h06_css;

#[path = "verify_hex/h06/widgets.rs"]
mod hex_h06_widgets;

#[path = "verify_hex/h06/builder.rs"]
mod hex_h06_builder;

#[path = "verify_hex/h06/window.rs"]
mod hex_h06_window;

#[path = "verify_hex/h06/headerbar.rs"]
mod hex_h06_headerbar;

#[path = "verify_hex/h06/drawing.rs"]
mod hex_h06_drawing;

#[path = "verify_hex/h06/paint.rs"]
mod hex_h06_paint;

#[path = "verify_hex/h07/support.rs"]
mod hex_h07_support;

#[path = "verify_hex/h07/core.rs"]
mod hex_h07_core;

#[path = "verify_hex/h07/models.rs"]
mod hex_h07_models;

#[path = "verify_hex/h07/layout.rs"]
mod hex_h07_layout;

#[path = "verify_hex/h07/boxes.rs"]
mod hex_h07_boxes;

#[path = "verify_hex/h07/grid.rs"]
mod hex_h07_grid;

#[path = "verify_hex/h07/paned.rs"]
mod hex_h07_paned;

#[path = "verify_hex/h07/groups.rs"]
mod hex_h07_groups;

#[path = "verify_hex/h07/containers.rs"]
mod hex_h07_containers;

#[path = "verify_hex/h07/scrolling.rs"]
mod hex_h07_scrolling;

#[path = "verify_hex/h07/controls.rs"]
mod hex_h07_controls;

#[path = "verify_hex/h07/notebook.rs"]
mod hex_h07_notebook;

#[path = "verify_hex/h07/input.rs"]
mod hex_h07_input;

#[path = "verify_hex/h06b/support.rs"]
mod hex_h06b_support;

#[path = "verify_hex/h06b/gadgets.rs"]
mod hex_h06b_gadgets;

#[path = "verify_hex/h06b/text.rs"]
mod hex_h06b_text;

#[path = "verify_hex/h06b/selection.rs"]
mod hex_h06b_selection;

#[path = "verify_hex/h06b/mixed.rs"]
mod hex_h06b_mixed;

#[path = "verify_hex/h06b/hooks.rs"]
mod hex_h06b_hooks;

#[path = "verify_hex/h06b/build.rs"]
mod hex_h06b_build;

#[path = "verify_hex/h06b/builder_more.rs"]
mod hex_h06b_builder_more;

#[path = "verify_hex/h06b/widgets.rs"]
mod hex_h06b_widgets;

#[path = "verify_hex/h06b/windows.rs"]
mod hex_h06b_windows;

#[path = "verify_hex/h06b/headerbars.rs"]
mod hex_h06b_headerbars;

#[path = "verify_hex/h06b/drawing.rs"]
mod hex_h06b_drawing;

#[path = "verify_hex/h06b/css.rs"]
mod hex_h06b_css;

#[path = "verify_hex/h06b/desktop.rs"]
mod hex_h06b_desktop;

#[path = "verify_hex/h06b/dialogs.rs"]
mod hex_h06b_dialogs;

#[path = "verify_hex/h06b/objects.rs"]
mod hex_h06b_objects;

#[path = "verify_hex/h06b/sweeps.rs"]
mod hex_h06b_sweeps;

#[path = "verify_hex/h06b/actions.rs"]
mod hex_h06b_actions;

#[path = "verify_hex/h07b/models.rs"]
mod hex_h07b_models;

#[path = "verify_hex/h07b/core.rs"]
mod hex_h07b_core;

#[path = "verify_hex/h07b/layout.rs"]
mod hex_h07b_layout;

#[path = "verify_hex/h07b/measure.rs"]
mod hex_h07b_measure;

#[path = "verify_hex/h07b/indicators.rs"]
mod hex_h07b_indicators;

#[path = "verify_hex/h07b/buttons.rs"]
mod hex_h07b_buttons;

#[path = "verify_hex/h07b/scales.rs"]
mod hex_h07b_scales;

#[path = "verify_hex/h07b/scrolling.rs"]
mod hex_h07b_scrolling;

#[path = "verify_hex/h07b/containers.rs"]
mod hex_h07b_containers;

#[path = "verify_hex/h07b/spins.rs"]
mod hex_h07b_spins;

#[path = "verify_hex/h07b/groups.rs"]
mod hex_h07b_groups;

#[path = "verify_hex/h07b/extras.rs"]
mod hex_h07b_extras;

#[path = "verify_hex/h05b/entry_life.rs"]
mod hex_h05b_entry_life;

#[path = "verify_hex/h05b/entry_actions.rs"]
mod hex_h05b_entry_actions;

#[path = "verify_hex/h05b/editable_life.rs"]
mod hex_h05b_editable_life;

#[path = "verify_hex/h05b/runs_life.rs"]
mod hex_h05b_runs_life;

#[path = "verify_hex/h05b/fonts_life.rs"]
mod hex_h05b_fonts_life;

#[path = "verify_hex/h05b/layout_life.rs"]
mod hex_h05b_layout_life;

#[path = "verify_hex/h05b/buffer_life.rs"]
mod hex_h05b_buffer_life;

#[path = "verify_hex/h05b/calendar_life.rs"]
mod hex_h05b_calendar_life;

#[path = "verify_hex/h05b/search_life.rs"]
mod hex_h05b_search_life;

#[path = "verify_hex/h05b/combo_life.rs"]
mod hex_h05b_combo_life;

#[path = "verify_hex/h05b/input_life.rs"]
mod hex_h05b_input_life;

#[path = "verify_hex/h05b/buffer_more.rs"]
mod hex_h05b_buffer_more;

#[path = "verify_hex/h05b/layout_more.rs"]
mod hex_h05b_layout_more;

#[path = "verify_hex/h05b/entry_more.rs"]
mod hex_h05b_entry_more;

#[path = "verify_hex/h05b/misc_more.rs"]
mod hex_h05b_misc_more;

#[path = "verify_hex/h05b/input_more.rs"]
mod hex_h05b_input_more;

#[path = "verify_hex/h05b/entry_bounds.rs"]
mod hex_h05b_entry_bounds;

#[path = "verify_hex/h05b/fonts_more.rs"]
mod hex_h05b_fonts_more;

#[path = "verify_hex/h05b/buffer_bounds.rs"]
mod hex_h05b_buffer_bounds;

#[path = "verify_hex/h05b/runs_more.rs"]
mod hex_h05b_runs_more;

#[path = "verify_hex/h05b/edges.rs"]
mod hex_h05b_edges;

#[path = "verify_hex/h03b/support.rs"]
mod hex_h03b_support;

#[path = "verify_hex/h03b/seldata_life.rs"]
mod hex_h03b_seldata_life;

#[path = "verify_hex/h03b/png_life.rs"]
mod hex_h03b_png_life;

#[path = "verify_hex/h03b/selection_life.rs"]
mod hex_h03b_selection_life;

#[path = "verify_hex/h03b/worker_life.rs"]
mod hex_h03b_worker_life;

#[path = "verify_hex/h03b/core_life.rs"]
mod hex_h03b_core_life;

#[path = "verify_hex/h03b/window_life.rs"]
mod hex_h03b_window_life;

#[path = "verify_hex/h03b/input_life.rs"]
mod hex_h03b_input_life;

#[path = "verify_hex/h03b/keys_life.rs"]
mod hex_h03b_keys_life;

#[path = "verify_hex/h03b/gpu_life.rs"]
mod hex_h03b_gpu_life;

#[path = "verify_hex/h03b/dri3_life.rs"]
mod hex_h03b_dri3_life;

#[path = "verify_hex/h03b/outputs_life.rs"]
mod hex_h03b_outputs_life;

#[path = "verify_hex/h03b/misc_life.rs"]
mod hex_h03b_misc_life;

#[path = "verify_hex/h04b/support.rs"]
mod hex_h04b_support;

#[path = "verify_hex/h04b/window.rs"]
mod hex_h04b_window;

#[path = "verify_hex/h04b/present_life.rs"]
mod hex_h04b_present_life;

#[path = "verify_hex/h04b/compute_life.rs"]
mod hex_h04b_compute_life;

#[path = "verify_hex/h04b/queue_life.rs"]
mod hex_h04b_queue_life;

#[path = "verify_hex/h04b/worker_life.rs"]
mod hex_h04b_worker_life;

#[path = "verify_hex/h04b/icc_life.rs"]
mod hex_h04b_icc_life;

#[path = "verify_hex/h04b/cpu_life.rs"]
mod hex_h04b_cpu_life;

#[path = "verify_hex/h04b/native_more.rs"]
mod hex_h04b_native_more;

#[path = "verify_hex/h04b/compute_more.rs"]
mod hex_h04b_compute_more;

#[path = "verify_hex/h04b/window_loss.rs"]
mod hex_h04b_window_loss;

#[path = "verify_hex/h04b/managed_more.rs"]
mod hex_h04b_managed_more;

#[path = "verify_hex/h01b/support.rs"]
mod hex_h01b_support;

#[path = "verify_hex/h01b/worker_life.rs"]
mod hex_h01b_worker_life;

#[path = "verify_hex/h01b/hooks.rs"]
mod hex_h01b_hooks;

#[path = "verify_hex/h01b/bridge_life.rs"]
mod hex_h01b_bridge_life;

#[path = "verify_hex/h01b/mixer_life.rs"]
mod hex_h01b_mixer_life;

#[path = "verify_hex/h01b/streaming_life.rs"]
mod hex_h01b_streaming_life;

#[path = "verify_hex/h01b/process_life.rs"]
mod hex_h01b_process_life;

#[path = "verify_hex/h01b/formats_life.rs"]
mod hex_h01b_formats_life;

#[path = "verify_hex/h02b/support.rs"]
mod hex_h02b_support;

#[path = "verify_hex/h02b/pulse_live.rs"]
mod hex_h02b_pulse_live;

#[path = "verify_hex/h02b/native_life.rs"]
mod hex_h02b_native_life;

#[path = "verify_hex/h02b/control_life.rs"]
mod hex_h02b_control_life;

#[path = "verify_hex/h02b/session_life.rs"]
mod hex_h02b_session_life;

#[path = "verify_hex/seam/node.rs"]
mod hex_seam_node;

#[path = "verify_hex/fake_alsa/mod.rs"]
mod fake_alsa;

#[path = "verify_hex/fake_alsa_tests/support.rs"]
mod hex_fake_support;

#[path = "verify_hex/fake_alsa_tests/layout.rs"]
mod hex_fake_layout;

#[path = "verify_hex/fake_alsa_tests/pcm.rs"]
mod hex_fake_pcm;

#[path = "verify_hex/fake_alsa_tests/worker.rs"]
mod hex_fake_worker;

#[path = "verify_hex/fake_alsa_tests/session.rs"]
mod hex_fake_session;

#[path = "verify_hex/fake_alsa_tests/mixer.rs"]
mod hex_fake_mixer;

#[path = "verify_hex/fake_alsa_tests/control.rs"]
mod hex_fake_control;

#[path = "verify_hex/fake_alsa_tests/faults.rs"]
mod hex_fake_faults;

#[path = "verify_hex/a3/support.rs"]
mod hex_a3_support;

#[path = "verify_hex/a3/bridge_float.rs"]
mod hex_a3_bridge_float;

#[path = "verify_hex/a3/bridge_ramp.rs"]
mod hex_a3_bridge_ramp;

#[path = "verify_hex/a3/bridge_codec.rs"]
mod hex_a3_bridge_codec;

#[path = "verify_hex/a3/bridge_planar.rs"]
mod hex_a3_bridge_planar;

#[path = "verify_hex/a3/bridge_resample.rs"]
mod hex_a3_bridge_resample;

#[path = "verify_hex/a3/stream.rs"]
mod hex_a3_stream;

#[path = "verify_hex/a3/stream_more.rs"]
mod hex_a3_stream_more;

#[path = "verify_hex/a3/streaming.rs"]
mod hex_a3_streaming;

#[path = "verify_hex/a3/worker.rs"]
mod hex_a3_worker;

#[path = "verify_hex/a3/mixer.rs"]
mod hex_a3_mixer;

#[path = "verify_hex/a3/bridge_life.rs"]
mod hex_a3_bridge_life;

#[path = "verify_hex/b3/support.rs"]
mod hex_b3_support;

#[path = "verify_hex/b3/session_open.rs"]
mod hex_b3_session_open;

#[path = "verify_hex/b3/session_pcm.rs"]
mod hex_b3_session_pcm;

#[path = "verify_hex/b3/session_recovery.rs"]
mod hex_b3_session_recovery;

#[path = "verify_hex/b3/session_controls.rs"]
mod hex_b3_session_controls;

#[path = "verify_hex/b3/session_mixer.rs"]
mod hex_b3_session_mixer;

#[path = "verify_hex/b3/session_routes.rs"]
mod hex_b3_session_routes;

#[path = "verify_hex/b3/routes.rs"]
mod hex_b3_routes;

#[path = "verify_hex/b3/mixer.rs"]
mod hex_b3_mixer;

#[path = "verify_hex/b3/controls.rs"]
mod hex_b3_controls;

#[path = "verify_hex/b3/plan.rs"]
mod hex_b3_plan;

#[path = "verify_hex/b3/executor.rs"]
mod hex_b3_executor;

#[path = "verify_hex/b3/session_life.rs"]
mod hex_b3_session_life;

#[path = "verify_hex/b3/session_edges.rs"]
mod hex_b3_session_edges;

#[path = "verify_hex/b3/paired_native.rs"]
mod hex_b3_paired_native;

#[path = "verify_hex/b3/device_worker.rs"]
mod hex_b3_device_worker;

#[path = "verify_hex/a4/support.rs"]
mod hex_a4_support;

#[path = "verify_hex/a4/gpu_capacity.rs"]
mod hex_a4_gpu_capacity;

#[path = "verify_hex/a4/gpu_waiting.rs"]
mod hex_a4_gpu_waiting;

#[path = "verify_hex/a4/gpu_cadence.rs"]
mod hex_a4_gpu_cadence;

#[path = "verify_hex/a4/gpu_poll.rs"]
mod hex_a4_gpu_poll;

#[path = "verify_hex/a4/window_bounds.rs"]
mod hex_a4_window_bounds;

#[path = "verify_hex/a4/prepared.rs"]
mod hex_a4_prepared;

#[path = "verify_hex/a4/scale_life.rs"]
mod hex_a4_scale_life;

#[path = "verify_hex/a4/window_offers.rs"]
mod hex_a4_window_offers;

#[path = "verify_hex/a4/audio.rs"]
mod hex_a4_audio;

#[path = "verify_hex/a4/vector.rs"]
mod hex_a4_vector;

#[path = "verify_hex/a4/gpu_icc.rs"]
mod hex_a4_gpu_icc;

#[path = "verify_hex/a4/focus_order.rs"]
mod hex_a4_focus_order;

#[path = "verify_hex/b4/grid.rs"]
mod hex_b4_grid;

#[path = "verify_hex/b4/paned.rs"]
mod hex_b4_paned;

#[path = "verify_hex/b4/groups.rs"]
mod hex_b4_groups;

#[path = "verify_hex/b4/boxes.rs"]
mod hex_b4_boxes;

#[path = "verify_hex/b4/scrolled.rs"]
mod hex_b4_scrolled;

#[path = "verify_hex/b4/scales.rs"]
mod hex_b4_scales;

#[path = "verify_hex/b4/containers.rs"]
mod hex_b4_containers;

#[path = "verify_hex/b4/text.rs"]
mod hex_b4_text;

#[path = "verify_hex/b4/editing.rs"]
mod hex_b4_editing;

#[path = "verify_hex/b4/widgets.rs"]
mod hex_b4_widgets;

#[path = "verify_hex/b4/viewports.rs"]
mod hex_b4_viewports;

#[path = "verify_hex/b4/notebooks.rs"]
mod hex_b4_notebooks;

#[path = "verify_hex/b4/misc.rs"]
mod hex_b4_misc;

#[path = "verify_hex/c4/builder_life.rs"]
mod hex_c4_builder_life;

#[path = "verify_hex/c4/windows.rs"]
mod hex_c4_windows;

#[path = "verify_hex/c4/headerbars.rs"]
mod hex_c4_headerbars;

#[path = "verify_hex/c4/drawing.rs"]
mod hex_c4_drawing;

#[path = "verify_hex/c4/styles.rs"]
mod hex_c4_styles;

#[path = "verify_hex/c4/widgets.rs"]
mod hex_c4_widgets;

#[path = "verify_hex/c4/paint_bounds.rs"]
mod hex_c4_paint_bounds;

#[path = "verify_hex/c4/paint_life.rs"]
mod hex_c4_paint_life;

#[path = "verify_hex/c4/css.rs"]
mod hex_c4_css;

#[path = "verify_hex/c4/desktop.rs"]
mod hex_c4_desktop;

#[path = "verify_hex/c4/paint_more.rs"]
mod hex_c4_paint_more;

#[path = "verify_hex/clip/support.rs"]
mod hex_clip_support;

#[path = "verify_hex/clip/multiple.rs"]
mod hex_clip_multiple;

#[path = "verify_hex/clip/decoded.rs"]
mod hex_clip_decoded;

#[path = "verify_hex/clip/label.rs"]
mod hex_clip_label;

#[path = "verify_hex/clip/entry.rs"]
mod hex_clip_entry;

#[path = "verify_hex/clip/scheduling.rs"]
mod hex_clip_scheduling;

#[path = "verify_hex/clip/outgoing.rs"]
mod hex_clip_outgoing;

#[path = "verify_hex/clip/serve.rs"]
mod hex_clip_serve;

#[path = "verify_hex/clip/cycle.rs"]
mod hex_clip_cycle;

#[path = "verify_hex/fa/scrollbar.rs"]
mod hex_fa_scrollbar;

#[path = "verify_hex/fa/scrolled.rs"]
mod hex_fa_scrolled;

#[path = "verify_hex/fa/text.rs"]
mod hex_fa_text;

#[path = "verify_hex/fa/fonts.rs"]
mod hex_fa_fonts;

#[path = "verify_hex/fa/containers.rs"]
mod hex_fa_containers;

#[path = "verify_hex/fa/inputs.rs"]
mod hex_fa_inputs;

#[path = "verify_hex/fa/windows.rs"]
mod hex_fa_windows;

#[path = "verify_hex/fa/gpu.rs"]
mod hex_fa_gpu;

#[path = "verify_hex/fa/desktop.rs"]
mod hex_fa_desktop;

#[path = "verify_hex/fb/editable.rs"]
mod hex_fb_editable;

#[path = "verify_hex/fb/entry.rs"]
mod hex_fb_entry;

#[path = "verify_hex/fb/text_buffer.rs"]
mod hex_fb_text_buffer;

#[path = "verify_hex/fb/label.rs"]
mod hex_fb_label;

#[path = "verify_hex/fb/paint.rs"]
mod hex_fb_paint;

#[path = "verify_hex/fb/measure.rs"]
mod hex_fb_measure;

#[path = "verify_hex/fb/calendar.rs"]
mod hex_fb_calendar;

#[path = "verify_hex/fb/guards.rs"]
mod hex_fb_guards;

#[path = "verify_hex/fb/scheduling.rs"]
mod hex_fb_scheduling;

#[path = "verify_hex/fb/scrolled.rs"]
mod hex_fb_scrolled;

#[path = "verify_hex/fb/deviations.rs"]
mod hex_fb_deviations;

#[path = "verify_hex/fb/ellipsis.rs"]
mod hex_fb_ellipsis;

#[path = "verify_hex/fc/bounds.rs"]
mod hex_fc_bounds;

#[path = "verify_hex/fc/workers.rs"]
mod hex_fc_workers;

#[path = "verify_hex/fc/input.rs"]
mod hex_fc_input;

#[path = "verify_hex/fc/window.rs"]
mod hex_fc_window;

#[path = "verify_hex/fc/media.rs"]
mod hex_fc_media;

#[path = "verify_hex/fc/gpu_output.rs"]
mod hex_fc_gpu_output;

#[path = "verify_hex/fc/gpu_icc.rs"]
mod hex_fc_gpu_icc;

#[path = "verify_hex/fl/x11_reports.rs"]
mod hex_fl_x11_reports;

#[path = "verify_hex/fl/x11_epochs.rs"]
mod hex_fl_x11_epochs;

#[path = "verify_hex/fl/x11_gpu.rs"]
mod hex_fl_x11_gpu;

#[path = "verify_hex/fl/windows.rs"]
mod hex_fl_windows;

#[path = "verify_hex/fl/widgets.rs"]
mod hex_fl_widgets;

#[path = "verify_hex/aa/mod.rs"]
mod hex_aa;

#[path = "verify_hex/ab/mod.rs"]
mod hex_ab;
