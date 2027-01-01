//! Module: hex_toolkit
//! Purpose: Native Rust GUI toolkit without GTK or GLib bindings.
//! Created: 2026-10-05
//! Architecture: Signal/context own callbacks and future polling; layout/input own
//! local geometry/events; rendering uses a unified CPU vector/raster pipeline and
//! shared CSS box/icon painter (`css_paint`); `audio` provides lightweight PCM playback.

#![deny(unsafe_code)]

#[macro_use]
pub(crate) mod property_macros;
pub mod error;
pub use error::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
pub mod theme;
pub use theme::{
    AccentColor, MIN_ACCESSIBLE_HIT_TARGET_PX, ResolvedAccent, ScaledThemeMetrics, StyleEngine,
    THEME_PROVIDER_PRIORITY, Theme, ThemeBorders, ThemeChange, ThemeColor, ThemeDensity,
    ThemeMetrics, ThemePalette, ThemeStatus, ThemeSubscriptionId, ThemeSurfaces, ThemeText,
    ThemeTypography, ThemeVariant, theme_generation,
};
pub mod handle;
pub use handle::{RcHandle, WeakHandle};
pub mod concurrency;
pub use concurrency::{
    AsTaskScope, CancelToken, DurationExt, OffloadFuture, ParallelBuilder, TaskBuilder, TaskError,
    TaskHandle, TaskScope, ThreadBuilder, ThreadContext, ThreadPriority, WorkLane,
    cpu_pool_workers, io, io_ctx, net, net_ctx, offload, offload_ctx, offload_io, offload_io_ctx,
    offload_net, offload_net_ctx, parallel_map, submit_cpu, submit_io, submit_net, thread, work,
    work_ctx,
};

pub mod prelude {
    pub use crate::concurrency::{
        AsTaskScope, CancelToken, DurationExt, OffloadFuture, TaskError, TaskHandle, TaskScope,
        ThreadContext, ThreadPriority, offload, offload_ctx, offload_io, offload_io_ctx,
        offload_net, offload_net_ctx,
    };
    pub use crate::data_models::{
        ModelIndexFuture, ModelIndexSnapshot, ModelSnapshot, SnapshotStore, StreamClosed,
        StreamSubscription, TextSnapshot, TextStyleRange, UiStream,
    };
    pub use crate::gpu::{CanvasFrame, FrameProducer, GpuCanvas};
    pub use crate::island::{
        IslandEventRouter, IslandHandle, IslandId, IslandSurfaceKey, IslandWindowEvent,
        SurfaceRouteGuard, UiIsland, UiIslandSession,
    };
    pub use crate::observable::{
        BindingHandle, Observable, UiProxy, WidgetGone, WidgetId,
    };
    pub use crate::stall_detector::{
        StallGuard, StallObserver, StallReport, set_stall_observer, set_stall_warn_threshold_ms,
        stall_warn_threshold_ms,
    };
    pub use crate::{io, net, parallel, thread, work};
}
pub mod effects;
pub use effects::*;
pub mod motion;

pub use image::{
    ImageAnimation, ImageAnimationFrame, ImageGicon, ImageIcon, ImageIconProvider,
    ImageIconRequest, ImageResourceNamespace, ImageSourceId,
};
pub use widget::{WidgetLifecycleKind, WidgetPropertyValue};
pub use window::{OffscreenDamage, OffscreenWindow, WindowNativePopup};

pub use frame_pacing::GdkFrameClock;

pub use accelerator::{accelerator_get_label, bindings_activate, bindings_activate_event};
pub use dialog::{DialogButtonAlignment, DialogIcon, MessageButtons, MessageDialog, MessageType};
pub use gdk_desktop::{GdkCursorThemeSearch, GdkCursorThemeSource};
pub use gdk_window::{GdkWindow, GdkWindowDisplay, GdkWindowError, GdkWindowParent};

pub mod application;
pub mod clipboard;
pub(crate) mod cursor_blink;
pub mod gdk_cairo;
pub mod gdk_program;
pub mod gdk_window;
pub mod gpu;
pub mod island;
pub use island::{
    IslandEventRouter, IslandHandle, IslandId, IslandSurfaceKey, IslandWindowEvent,
    SurfaceRouteGuard, UiIsland, UiIslandSession,
};
pub mod localization;
pub use gpu::{
    AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS, AnimationEvent, AnimationEventKind, AnimationId,
    AudioComputeShaderKind, CanvasFrame, CanvasStreamBinding, CaretBlinkSpec,
    CompositorAnimation, CompositorCurve, ComputeQueueFamilyInfo, CssTiming, CursorBlinkPolicy,
    FFT_CONVOLVE_SPV, FrameProducer, GpuBackendKind, GpuCanvas, GpuDeviceInfo, GpuError,
    GpuFftConvolvePushConstants, GpuHrtfPushConstants, GpuHrtfSourceParamAbi, GpuMixPushConstants,
    GpuPreference, GpuPresenter, GpuVoiceParamAbi, HRTF_SPATIAL_SPV, KineticAxis, KineticPhase,
    KineticScroll2D, LayerId, LayerPropsPatch, LayerTransform, MIX_VOICES_SPV, PresentedFrame,
    RenderExecutor, RenderSurfaceHandle, RenderSurfaceId, RenderSurfaceMeta, RenderWorker,
    RendererDiagnostics, SPIRV_HEADER_WORDS, SPIRV_MAGIC, SceneDiff, SceneLayer, SceneTree,
    SelectedComputeQueue, SpirvComputeModuleInfo, SpirvValidationError, TransitionSpec,
    VK_ERROR_DEVICE_LOST, VK_QUEUE_COMPUTE_BIT, VK_QUEUE_GRAPHICS_BIT, VK_QUEUE_TRANSFER_BIT,
    VK_SUCCESS, VK_TIMEOUT, VulkanAudioComputeDevice, VulkanAudioComputeError,
    VulkanAudioComputeProbe, VulkanDispatchResult, WeakGpuCanvas, available_gpu_backends,
    gpu_preference, hardware_acceleration, is_compositor_safe_css_property, probe_gpu,
    probe_vulkan_audio_compute_caps, reset_gpu_preference, select_compute_queue_family,
    set_gpu_preference, set_hardware_acceleration, validate_spirv_compute_module,
};
pub mod popover;
pub use application::{
    Application, ApplicationInhibitFlags, ApplicationMenu, ApplicationMenuAttribute,
    ApplicationMenuEntry, ApplicationMenuHideWhen, ApplicationRuntime, ApplicationSessionPolicy,
    ApplicationWindow, GtkApiVersion, check_version, get_binary_age, get_interface_age,
    get_major_version, get_micro_version, get_minor_version,
};
pub use clipboard::{
    AsyncPipeStream, Clipboard, ClipboardBackend, ClipboardError, ClipboardOwner,
    ClipboardRuntime, ClipboardServer, ClipboardStreamOpen, PIPE_CHUNK_BYTES,
    PIPE_CREDIT_WINDOW_CHUNKS, PipeDirection, PriorityPipeScheduler, PriorityPumpReport,
    X11ClipboardBackend,
};
pub use dialog::{DialogWindow, NativeDialog, NativeDialogClass};
pub use popover::Popover;
pub mod variant;
pub use action::{DetailedActionName, parse_detailed_action_name};
pub use variant::VariantValue;

pub(crate) mod alignment;
pub(crate) mod cell_area;
pub(crate) mod cell_renderer;
pub mod column_store;
pub mod data_models;
pub use data_models::{
    DEFAULT_STREAM_MAX_BATCH_SIZE, ModelIndexFuture, ModelIndexSnapshot, ModelSnapshot,
    SnapshotStore, StreamClosed, StreamSubscription, TextSnapshot, TextStyleRange, UiStream,
    build_filtered_offload, build_filtered_sorted_offload, build_sorted_offload, filter_rows,
    sort_rows,
};
pub(crate) mod container;
pub mod context;
pub mod desktop_bus;
pub mod event_controller;
pub mod file_chooser;
pub mod file_preview;
pub use file_preview::FilePreview;
pub mod font_chooser;

pub mod gdk_desktop;
pub mod gdk_device;
pub mod gdk_drag;
pub mod gdk_event;
pub mod gdk_values;
pub mod gesture;
pub mod im_context;
pub mod menu;
pub(crate) mod style_values;
pub use style_values::{StyleObject, StylePropertyRegistry};
pub mod text_attributes;
pub mod text_markup;
pub mod text_view;
pub mod tree_view;
pub(crate) mod tree_view_column;
pub mod uri_launcher;
pub(crate) mod widget_path;
pub mod window_group;

pub use event_controller::{
    ControllerError, ControllerInputMethod, ControllerKeyEvent, EventController,
    EventControllerClass, EventControllerKey, ShortcutInterceptor, EventControllerMotion,
    EventControllerScroll, PadController, PropagationPhase, WeakEventController,
};

pub use gesture::{
    EventSequenceState, Gesture, GestureAngle, GestureDrag, GestureKind, GestureLongPress,
    GestureMultiPress, GesturePan, GesturePanDirection, GesturePress, GestureRotate,
    GestureSingle, GestureStylus, GestureSwipe, GestureZoom,
};

pub use alignment::{Alignment, AlignmentValue};
pub use file_chooser::{
    FileChooser, FileChooserConfirmation, FileChooserDialog, FileChooserViewMode, FileChooserWidget,
};

pub use window_group::{WindowEnvironment, WindowGroup, WindowNativeServices, list_toplevels};

pub use cell_area::{
    CellArea, CellAreaAddEditable, CellAreaBox, CellAreaContext, CellAreaPacking, CellView,
    WeakCellArea,
};

pub use cell_renderer::{
    CellEditable, CellLayout, CellPaint, CellRenderContext, CellRenderer, CellRendererClass,
    CellRendererFlags, CellRendererMode, CellRendererText, CellRendererToggle, CellValue,
};

pub use tree_view_column::{TreeColumnProperty, TreeColumnSizing, TreeViewColumn};

pub use menu::SlidingController;
pub use menu::{
    CheckMenuItem, ImageMenuEnvironment, ImageMenuItem, Menu, MenuActivateCurrent, MenuBar,
    MenuCycleFocus, MenuDetach, MenuDetacher, MenuDirection, MenuEnvironment, MenuErrorCause,
    MenuGridAttachment, MenuId, MenuInsert, MenuItem, MenuItemClass, MenuItemId, MenuItemKind,
    MenuMoveCurrent, MenuMoveScroll, MenuMoveSelected, MenuNativePopup, MenuNativePopupAnchor,
    MenuPackDirection, MenuPoppedUp, MenuPopupPolicy, MenuProperty, MenuPropertyValue,
    MenuScrollArrow, MenuShell, MenuShellClass, MenuShellId, RadioMenuItem, SeparatorMenuItem,
    WeakMenu,
};
pub mod accelerator;
pub mod action;
pub mod adjustment;
pub mod file_filter;

pub use column_store::{
    ColumnIter, ColumnListStore, ColumnModel, ColumnModelFilter, ColumnModelSort,
    ColumnSortColumn, ColumnSortSelection, ColumnTreeStore, ColumnType, ColumnValue,
};

pub mod audio;
pub use audio::{
    AudioFormat, AudioOutput, MAX_CHANNELS, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE, play_raw_pcm,
};
pub mod box_layout;
pub mod color;
pub mod css;
pub(crate) mod css_paint;
pub(crate) mod css_animation;
pub(crate) mod css_image;
pub mod font;
pub(crate) mod font_kerning;
pub(crate) mod fontconfig;
pub mod icon_set;
pub mod system_fonts;
pub mod image;
pub mod jpeg;
pub mod png;
pub(crate) mod resource_registry;
pub mod style_context;
pub mod svg;
pub mod text_layout;
mod text_renderer;
pub use text_renderer::cached_glyph_mask_count;
pub mod text_run;
pub use text_run::cached_glyph_shape_count;
pub mod widget_box;
pub(crate) mod widget_box_measure;
pub(crate) mod widget_paint;
pub mod window;
pub mod toggle_style;
pub use toggle_style::{
    TOGGLE_BRIGHTNESS_TRANSITION_MS, TOGGLE_CLIP_EXPANSION_PX, TOGGLE_CORNER_RADIUS_PX,
    TOGGLE_HORIZONTAL_PADDING_PX, TOGGLE_ON_CONTENT_OFFSET_Y_PX, TOGGLE_STATE_TRANSITION_MS,
    TOGGLE_TOUCH_TARGET_PX, ToggleStyle, ToggleVisualState, paint_classic_toggle_button,
    toggle_button_css,
};
pub mod label_decoration;
pub use label_decoration::{
    DecorationFrameRect, DecorationRuleSpan, LABEL_DECORATION_ACCENT_LENGTH_PX,
    LABEL_DECORATION_ACCENT_THICKNESS_PX, LABEL_DECORATION_COMPACT_GAP_PX,
    LABEL_DECORATION_DEFAULT_GAP_PX, LABEL_DECORATION_DEFAULT_STROKE_PX,
    LABEL_DECORATION_DOT_DIAMETER_PX, LABEL_DECORATION_DOT_SPACING_PX,
    LABEL_DECORATION_DOUBLE_GAP_PX, LABEL_DECORATION_HORIZONTAL_PAD_PX,
    LABEL_DECORATION_INSET_BODY_PX, LABEL_DECORATION_MIN_HEIGHT_PX,
    LABEL_DECORATION_VERTICAL_PAD_PX, LabelAlignment, LabelDecoration, LabelDecorationInsets,
    LabelDecorationLayout, LabelDecorationStyle, LabelRole, LabelRuleStyle,
    ResolvedLabelDecorationStyle, SECTION_HEADING_STYLE_CLASS, SectionHeading,
    paint_label_decoration, rule_band_height, section_heading_css,
};
pub mod window_chrome;
pub use window_chrome::{
    CLASSIC_BUTTON_DIAMETER_PX, CLASSIC_BUTTON_GAP_PX, CLASSIC_BUTTON_TRAILING_INSET_PX,
    CLASSIC_COMPACT_BREAKPOINT_PX, CLASSIC_COMPACT_LEADING_INSET_PX, CLASSIC_CONTROL_ICON_PX,
    CLASSIC_CORNER_RADIUS_PX, CLASSIC_FOCUS_RING_OFFSET_PX, CLASSIC_FOCUS_RING_WIDTH_PX,
    CLASSIC_HOVER_TRANSITION_MS, CLASSIC_INNER_HIGHLIGHT_WIDTH_PX, CLASSIC_OUTER_RIM_WIDTH_PX,
    CLASSIC_PRESSED_BRIGHTNESS, CLASSIC_SHADOW_BLUR_PX, CLASSIC_SHADOW_COLOR,
    CLASSIC_SHADOW_OFFSET_X_PX, CLASSIC_SHADOW_OFFSET_Y_PX, CLASSIC_SHADOW_SPREAD_PX,
    CLASSIC_TITLE_COMPACT_FONT_PX, CLASSIC_TITLE_FONT_PX, CLASSIC_TITLE_LINE_HEIGHT,
    CLASSIC_TITLE_RESERVE_PX, CLASSIC_TITLE_TRACKING_EM, CLASSIC_TITLEBAR_HEIGHT_PX,
    WindowChromeAnimator, WindowChromeButtonSlot, WindowChromeLayout, WindowChromeMetrics,
    WindowChromeStyle, WindowControlIconProvider, WindowControlKind, WindowControlState,
    classic_light_decoration_css, corner_insets, paint_control_focus_ring,
    paint_window_chrome_background, paint_window_chrome_overlay, render_control_icon_pixels,
    window_control_svg,
};
pub use icon_set::IconSize;
pub mod combo_box;
pub use combo_box::{
    COMBO_ARROW_WIDTH_PX, COMBO_FIELD_MIN_HEIGHT_PX, COMBO_FIELD_PAD_H_PX, COMBO_ICON_HEIGHT_PX,
    COMBO_ICON_TEXT_GAP_PX, COMBO_ICON_WIDTH_PX, COMBO_POPUP_CORNER_EXTRA_PX,
    COMBO_POPUP_MAX_HEIGHT_PX, COMBO_POPUP_PADDING_PX, COMBO_POPUP_ROW_MIN_HEIGHT_PX,
    COMBO_POPUP_SEPARATOR_HEIGHT_PX, COMBO_TOUCH_TARGET_PX, ComboBox, ComboBoxStyle, ComboIcon,
    ComboPopupDirection, ComboPopupPlacement, ComboValidator, WeakComboBox,
    compute_combo_popup_placement,
};
pub mod check_button;
pub mod dialog;
pub(crate) mod dialog_actions;
pub(crate) mod editable;
pub mod entry;
pub mod frame_pacing;
pub mod geometry;
pub mod icc;
pub(crate) mod input;
pub mod keysym;
pub(crate) mod kinetic_scroll;
pub mod layout;
pub mod layout_snapshot;
pub use layout_snapshot::{
    GridCell, LayoutKind, LayoutMeasurement, LayoutNode, LayoutNodeId, LayoutRect, LayoutResult,
    LayoutSnapshot, LayoutSnapshotBuilder, layout_props_with_expand,
};
pub(crate) mod list_model;
pub mod list_selection;
pub mod overlay;
pub mod paned;
pub(crate) mod paned_layout;
pub(crate) mod paned_measure;
pub mod radio_box;
pub mod radio_button;
pub(crate) mod range;
pub(crate) mod range_input;
pub mod renderer;
pub use renderer::{
    FillMode, MAX_RENDER_WORKERS, RenderBackend, RenderFill, RenderSettings, RenderTechnique,
    Renderer,
};
pub mod scaling;
pub(crate) mod scroll_event;
pub(crate) mod scrollbar;
pub mod scrolled_window;
pub mod selection_data;
pub(crate) mod separator;
pub mod signal;
pub mod stall_detector;
pub use stall_detector::{
    StallGuard, StallObserver, StallReport, set_stall_observer, set_stall_warn_threshold_ms,
    stall_warn_threshold_ms,
};
pub mod surface;
pub(crate) mod text_bidi;
pub mod text_boundaries;
pub(crate) mod text_buffer;
pub(crate) mod text_buffer_format;
pub use text_boundaries::TextCursorMap;
pub(crate) mod text_tag;
pub(crate) mod tree_model;
pub(crate) mod tree_model_filter;
pub mod tree_model_sort;
pub(crate) mod tree_path;
pub mod vector_cpu;
pub mod vector_path;
pub mod vector_render;
pub(crate) mod vector_stroke;
pub mod vector_transform;
pub(crate) mod viewport;
pub mod widget;
pub mod widget_layout;
pub mod widget_object;
pub mod observable;
pub use observable::{BindingHandle, Observable, UiCommandQueue, UiProxy, WidgetGone, WidgetId};
#[cfg(target_os = "linux")]
pub(crate) mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::{
    WL_DND_ACTION_ASK, WL_DND_ACTION_COPY, WL_DND_ACTION_MOVE, WL_DND_ACTION_NONE,
    WaylandDndEvent, probe_wayland_display,
};
pub(crate) mod win32;
pub use win32::spatial_audio::{
    AUDIO_OBJECT_TYPE_7_1_4_BED, AUDIO_OBJECT_TYPE_BACK_LEFT, AUDIO_OBJECT_TYPE_BACK_RIGHT,
    AUDIO_OBJECT_TYPE_DYNAMIC, AUDIO_OBJECT_TYPE_FRONT_CENTER, AUDIO_OBJECT_TYPE_FRONT_LEFT,
    AUDIO_OBJECT_TYPE_FRONT_RIGHT, AUDIO_OBJECT_TYPE_LOW_FREQUENCY, AUDIO_OBJECT_TYPE_NONE,
    AUDIO_OBJECT_TYPE_SIDE_LEFT, AUDIO_OBJECT_TYPE_SIDE_RIGHT, AUDIO_OBJECT_TYPE_STEREO_BED,
    AUDIO_OBJECT_TYPE_TOP_BACK_LEFT, AUDIO_OBJECT_TYPE_TOP_BACK_RIGHT,
    AUDIO_OBJECT_TYPE_TOP_FRONT_LEFT, AUDIO_OBJECT_TYPE_TOP_FRONT_RIGHT,
    IID_IAUDIO_FORMAT_ENUMERATOR, IID_ISPATIAL_AUDIO_CLIENT, IID_ISPATIAL_AUDIO_OBJECT,
    IID_ISPATIAL_AUDIO_OBJECT_RENDER_STREAM, SpatialAudioClientCapabilities,
    SpatialAudioObjectRenderStreamActivationParams, WindowsSpatialObjectDescriptor,
    WindowsSpatialPassReport, clamp_dynamic_object_budget, probe_windows_spatial_audio_caps,
};
pub use win32::wasapi::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_ENDPOINT_OFFLOAD_NOT_CAPABLE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_E_OUT_OF_OFFLOAD_RESOURCES, AUDCLNT_E_RAW_MODE_UNSUPPORTED,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
    AUDCLNT_STREAMOPTIONS_AMBISONICS, AUDCLNT_STREAMOPTIONS_MATCH_FORMAT,
    AUDCLNT_STREAMOPTIONS_NONE, AUDCLNT_STREAMOPTIONS_RAW, AVRT_PRIORITY_CRITICAL,
    AudioClientProperties, AudioStreamCategory, CLSID_MMDEVICE_ENUMERATOR,
    DEFAULT_BUFFER_DURATION_HNS, E_CONSOLE, E_RENDER, Guid, HNS_PER_MILLISECOND, HNS_PER_SECOND,
    IID_IAUDIO_CLIENT, IID_IAUDIO_CLIENT2, IID_IAUDIO_CLIENT3, IID_IAUDIO_RENDER_CLIENT,
    IID_IMMDEVICE_ENUMERATOR, IID_ISIMPLE_AUDIO_VOLUME, WASAPI_EXCLUSIVE_TARGET_PERIOD_HNS,
    WAVE_FORMAT_PCM, WasapiOpenOutcome, WasapiProbeResult, WaveFormatEx,
    align_exclusive_period_hns, build_pcm_wave_format, clamp_offload_duration_hns, frames_to_hns,
    hns_to_frames, play_raw_pcm_wasapi_with_mode, probe_wasapi_offload_caps,
};
pub use win32::{Win32SurfaceHandles, probe_win32_display};
pub mod x11;
pub(crate) mod x11_input;
pub mod x11_keyboard;
pub mod x11_selection;
pub mod x11_worker;

pub mod identity;

pub use x11_selection::{
    X11SelectionLargeTarget, X11SelectionOffer, X11SelectionOperation, X11SelectionPayload,
    X11SelectionReply, X11SelectionSession, X11SelectionStoreOutcome, X11SelectionStoreTargets,
    X11SelectionValue, X11SelectionWorker,
};

pub use text_tag::{
    TextTag, TextTagEntry, TextTagHandle, TextTagId, TextTagProperties, TextTagPropertyAspect,
    TextTagTable,
};

pub use image::{
    IMAGE_DEFAULT_PIXEL_SIZE, Image, ImageAlign, ImageError, ImageGeometry,
    ImageOrigin, ImagePixelChannels, ImagePixels, ImageResourceProvider, ImageSnapshot,
    ImageStorage, ImageStorageType,
};

pub use png::{
    DecodedPng, MAX_PNG_BYTES, PngDecodeOptions, PngEncodeOptions, decode_png_rgba,
    encode_png_rgba,
};

pub use selection_data::{
    SelectionData, SelectionFormat, SelectionTarget, SelectionTargetEntry, SelectionTargetFlags,
    SharedTargetList, selection_targets,
};
pub use text_buffer::{
    TextBuffer, TextIter, TextIterCoordinates, TextIterMoveKind, TextIterRange, TextMarkGravity,
    TextMarkHandle, TextSearchMatch, TextSearchVisibility, TextTagBoundary, TextTagRange,
    TextUserActionEvent, TextVisibleCoordinates,
};
pub use text_buffer::{
    TextChildAnchor, TextChildAnchorId, TextEmbeddedObject, TextEmbeddedSlot, TextMark,
    TextMarkNotificationKind,
};
pub use tree_model_filter::TreeModelFilter;
pub use tree_model_sort::{TreeModelSort, TreeSortOrder};

pub use desktop_bus::{BusMessage, BusMessageKind, BusValue, DesktopBusConnection, DesktopBusError};
pub use scrollbar::{
    Scrollbar, ScrollbarInputAdapter, ScrollbarInputApplicationKind, ScrollbarInputKey,
    ScrollbarSteppers,
};
pub use scrolled_window::{
    SCROLLED_WINDOW_VISIBILITY_RETRY_THRESHOLD, ScrolledWindow, ScrolledWindowAxisSizing,
    ScrolledWindowBody, ScrolledWindowPlacement, ScrolledWindowPolicies, ScrolledWindowPolicy,
    ScrolledWindowScrollContext, ScrolledWindowVisibility, UNSET_SCROLLED_WINDOW_CONTENT_SIZE,
};
pub use separator::{HSeparator, Separator, VSeparator};
pub use vector_cpu::render_vector_cpu_with_icc;
pub use vector_path::{
    FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint,
    PathSnapshot,
};
pub use vector_render::{
    MAX_VECTOR_IMAGE_TEXELS, VectorClipRect, VectorCompositing, VectorCoverage, VectorFill,
    VectorImageExtend, VectorImageFilter, VectorImageInterpolation, VectorImagePaint, VectorPaint,
    VectorPaintFill, VectorScene,
};

pub use vector_transform::VectorTransform;
pub use viewport::ScrollablePolicies;
pub use viewport::{
    Scrollable, VIEWPORT_PAGE_FRACTION, VIEWPORT_STEP_FRACTION, Viewport, ViewportAllocation,
    ViewportContentSize, ViewportFractionalOffset, ViewportFractionalPoint, ViewportPoint,
    ViewportScrollPolicy, ViewportScrollUnit,
};

pub use paned::{Paned, PanedChildId, PanedMeasuredChild, PanedSlot, WeakPaned};

pub use widget_layout::{
    Border, WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection, WidgetMargins,
    WidgetSizeRequest,
};
pub use x11_keyboard::{X11CoreKeymap, X11CoreModifierMap, X11CoreModifierSlot};

pub use adjustment::{Adjustment, AdjustmentDomain};
pub use context::{MainContext, TaskId};
pub use frame_pacing::NANOSECONDS_PER_SECOND;
pub use box_layout::{BOX_PADDING_EDGES, BoxChild, BoxLayout, BoxMeasurement, BoxOrientation};
pub use color::{GdkRgba, ProfiledColor, RgbProfile};
pub use combo_box::{ComboBoxModel, ComboBoxText};
pub use editable::{
    EditableBuffer, EditableBufferDeletedText, EditableBufferInsertedText, EditableBufferProperty,
    EditableModel, EditableSelectionBounds, MAX_EDITABLE_CHARACTERS, TextSelection,
};
pub use entry::{
    Entry, EntryActivation, EntryDeleteType, EntryDisplayKind, EntryInputHints, EntryInputPurpose,
    EntryMovementStep, EntryProgressGeometry, EntryScrollGeometry, WeakEntry,
};
pub use icc::{IccError, IccProfile, MAX_ICC_CURVE_SAMPLES, MAX_ICC_PROFILE_BYTES};
pub use x11::outputs::{
    MAX_X11_OUTPUTS, X11DesktopSettings, X11Output as X11MonitorOutput, X11OutputOptions,
    X11OutputRule, X11OutputScaleSource,
};

pub use check_button::{
    CHECK_CORNER_RADIUS_PX, CHECK_ICON_TEXT_GAP_PX, CHECK_INDICATOR_GAP_PX,
    CHECK_INDICATOR_SIZE_PX, CHECK_ROW_MIN_HEIGHT_PX, CHECK_TOUCH_TARGET_PX, CheckButton,
    CheckButtonPresentation, DEFAULT_CHECK_INDICATOR_GAP, DEFAULT_CHECK_INDICATOR_SIZE,
    WeakCheckButton,
};
pub use css::CssStylesheet;
pub use dialog::{Dialog, DialogResponseRevision, ResponseId};
pub use font::Font;
pub use geometry::{GdkRectangle, MAX_PIXEL_DIMENSION, PixelDimensions, PixelRect};
pub use keysym::{
    KEYVAL_VOID_SYMBOL, keyval_case, keyval_from_name, keyval_name, keyval_to_unicode,
    lower_keyval, unicode_to_keyval,
};
pub use list_model::{ListModel, ListRowHandle};
pub use list_selection::{ListSelection, ListSelectionMode};
pub use overlay::{Overlay, OverlayEdges, OverlayHit, OverlayPositionQuery};
pub use radio_box::{RadioBox, WeakRadioBox};
pub use radio_button::{
    RADIO_HOVER_TRANSITION_MS, RADIO_INDICATOR_DIAMETER_PX, RADIO_INDICATOR_GAP_PX,
    RADIO_INNER_DOT_DIAMETER_PX, RADIO_ROW_MIN_HEIGHT_PX, RADIO_SELECT_TRANSITION_MS,
    RADIO_TOUCH_TARGET_PX, RadioButton, RadioButtonGroup, RadioStyle, WeakRadioButton,
};
pub use range::{
    RangeAction, RangeAutoscroll, RangeBorder, RangeModel, RangeSensitivity, RangeTextDirection,
};
pub use scaling::ScaleFactor;
pub use signal::{HandlerId, Signal};
pub use surface::{CpuSurface, MAX_SURFACE_PIXELS, RgbaPixel, SurfaceError};
pub use text_run::{MissingGlyphPolicy, TextShapingConfig};
pub use tree_model::{TreeModel, TreeRowHandle, TreeRowSignal};
pub use tree_path::TreePath;
pub use widget::{
    Button, ButtonAlignmentAxis, ButtonClass, ButtonImagePosition, ButtonRelief, Label,
    LabelJustification, LabelSelection, LabelSelectionAction, LabelWidthMetrics, LabelWrapMode,
    PropertyChange, ToggleButton, WIDGET_DEFAULT_STYLE_CLASS, WeakButton, WeakLabel,
    WeakToggleButton, WeakWidgetState, WidgetChange, WidgetError, WidgetParentEvent,
    WidgetParentLifecycleKind, WidgetState,
};
pub use widget_box::{
    WeakWidgetBox, WidgetBox, WidgetBoxAllocation, WidgetBoxBaselinePosition, WidgetBoxChildId,
    WidgetBoxMeasurement, WidgetBoxPack, WidgetBoxPacking,
};
pub use widget_object::{OwnedWidget, WidgetObject};
pub use window::{
    UNSET_WINDOW_DEFAULT_SIZE, WeakWindow, Window, WindowActivationKind, WindowControlRequest,
    WindowDefaultBinding, WindowDefaultButtonBinding, WindowDefaultId, WindowDefaultSize,
    WindowDefaultTarget, WindowFocusBinding, WindowFocusId, WindowGeometrySpec, WindowPosition,
    WindowSlot, WindowType, WindowWmClass,
};
pub use x11::{
    MAX_X11_IMAGE_READBACK_BYTES, MAX_X11_IMAGE_REQUEST_BYTES, X11ImageFormat, X11ImagePosition,
    X11ImageReadback, X11ImageReadbackError, X11ImageTarget,
};
pub use x11::{X11_NORMAL_SIZE_HINT_WORDS, X11WindowControl};
pub use x11::{
    X11Atom, X11AtomName, X11PeerWindow, X11PropertyData, X11PropertyReply, X11PropertyState,
    X11SelectionNotifyEvent, X11SelectionRequestEvent, X11WindowTitle,
};
pub use x11::{
    X11Connection, X11Display, X11Error, X11Event, X11EventKind, X11EventMask, X11InputEvent,
    X11InputKind, X11PixmapFormat, X11ServerMessage, X11Visual, X11Window, X11WindowGeometry,
};
pub use x11::{X11FocusDestination, X11FocusRevert, X11FocusTime, X11ObservedFocus};
pub use x11_worker::{X11Operation, X11OperationResult, X11Worker};

// Continuous notified transport shares the existing explicit native PCM worker.
pub use text_layout::{ItemizedTextLine, ItemizedTextLineOptions, TextEllipsizeMode};

pub use accelerator::{AcceleratorLabel, AcceleratorLabelStyle, AcceleratorMap, ShortcutLabel};
pub use adjustment::AdjustmentProperty;
pub use box_layout::Orientable;
pub use container::{Container, ContainerClass, ContainerEvent, ContainerResizeMode, WeakContainer};
pub use im_context::{ImContext, ImContextClass, ImError};
pub use text_view::{LinkMode, MarkdownOptions, MarkerMode, TextView, TextViewAction, TextViewClass};
pub use tree_view::{TreeSelection, TreeView, TreeViewAction, WeakTreeView};

pub use widget::{
    ButtonAction, ButtonInteraction, LabelAction, LabelAttribute, LabelAttributes,
    LabelMnemonicTarget, LabelServices,
};
pub use widget_object::Bin;


pub(crate) mod tooltip;

pub use action::{
    Actionable, WidgetActionGroup, WidgetActionParameter, WidgetActionPresentation,
    WidgetActionRole, WidgetActionState, WidgetActionSyncKind, WidgetActionTarget,
};
pub use entry::EntryIconPosition;
pub use text_buffer::{
    TextBufferDeserializer, TextBufferOperation, TextBufferOperationKind, TextBufferPasteDone,
    TextBufferSerializer, TextBufferTargetInfo,
};
pub use tooltip::Tooltip;

pub(crate) mod button_box;
pub(crate) mod misc;
pub use context::{EventRuntime, MainLoop, MainSourceId};

pub use button_box::{ButtonBox, ButtonBoxStyle};
pub use gdk_desktop::{
    GdkMonitorGeometry, GdkMonitorSnapshot, GdkNativeDesktopError, GdkNativeDisplay,
    GdkNativeDisplayManager, GdkSubpixelLayout,
};
pub use gdk_window::{GdkAnchorHints, GdkWindowTypeHint};
pub use misc::{Arrow, ArrowType, Misc};
pub use text_buffer::TextBufferSelectionBounds;
pub use widget::WidgetTooltipQuery;
pub use window::WindowNative;

pub use cell_renderer::{
    CellAccelEdited, CellAccelMode, CellComboChanged, CellPixbufSource, CellRendererAccel,
    CellRendererCombo, CellRendererPixbuf, CellRendererProgress, CellTextServices,
};

pub use widget::WidgetDirectionDefaults;


pub(crate) mod gdk_keymap;
pub mod icon_theme;
pub mod places_sidebar;


pub mod settings;
pub mod toolkit_init;



pub use editable::EditableClipboard;
pub use entry::EntryClipboardServices;

pub use im_context::{ImModuleRegistry, ImMulticontext};

pub mod unicode_normalization;

pub use text_buffer::TextSearchFlags;

pub use entry::EntryEmojiChooser;


pub use window_group::{device_grab_add, device_grab_remove, grab_get_current};

pub use widget::{
    WeakWidgetDragContext, WidgetDragContext, WidgetDragDataContext, WidgetDragDataEvent,
    WidgetDragDataReceived, WidgetDragDefaults, WidgetDragDestinationEvent,
    WidgetDragDestinationKind, WidgetDragFailure, WidgetDragLeave, WidgetDragMotion,
    WidgetDragResult, drag_cancel, drag_cancel_at, drag_get_source_widget, drag_set_icon_gicon,
    drag_set_icon_name, drag_set_icon_pixbuf, drag_set_icon_surface, drag_set_icon_widget,
};

pub use widget::{
    WidgetSelectionCleanup, WidgetSelectionContext, WidgetSelectionGet, WidgetSelectionOwnership,
    WidgetSelectionReceived,
};

pub(crate) mod mount_operation;
pub use mount_operation::{MountOperation, MountProcess, MountPrompt, MountReply};

pub use gdk_drag::drag_find_window_for_screen;
pub use gdk_window::GdkBackgroundPattern;
pub use widget::{
    LabelMarkupAttributeOrigin, LabelRenderServices, WidgetDragSourceEvent, WidgetDragSourceKind,
    WidgetPreparedTextLayout, WidgetTextContext, WidgetTextLayout, WidgetTextLayoutOptions,
    WidgetTextRenderServices,
};


pub use text_view::{TextViewPopup, TextViewPopupContainer};
pub use widget::WidgetConstructionContext;


pub use image::ImageFormat;

pub use event_controller::EventCoordinates;
pub use gdk_event::GdkNotifyType;


pub use gdk_event::GdkEventMask;

pub use widget::WidgetNativeLifecycleKind;

pub use text_view::TextViewWindowType;


pub use gesture::GestureSignalKind;


pub use gdk_cairo::{GdkRasterContent, GdkRasterContext, GdkRasterSurface};


pub use gdk_program::{GdkBackendKind as DisplayBackend, GdkProgram, is_hexface, session_backend};

/// Version of the linked HexTk crate. The GTK compatibility version is separate.
pub const HEXTK_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use cell_renderer::CellRendererClassType;

mod xml;

pub(crate) mod invisible;




pub use window::{
    WindowSystemMenu, WindowSystemMenuAction, WindowSystemMenuPopup, WindowSystemMenuState,
    WindowTitlebarAction, WindowTitlebarGesture,
};

pub use text_markup::TextMarkup;
pub use widget::LabelLink;


pub use file_chooser::FileChooserNative;
pub use file_filter::MimeGlob;
pub use places_sidebar::{DesktopPlacesMonitor, DesktopVolume, DesktopVolumeMount};



pub use application::{get_debug_flags, set_debug_flags};


pub use gdk_drag::{
    GdkDragOffer, GdkDropContext, GdkDropPhase, GdkDropSelectionService, WeakGdkDropContext,
    drag_status, drop_finish,
};
#[cfg(target_os = "linux")]
pub use gdk_drag::accept_wayland_drop_enter;

pub use gdk_drag::drag_finish;

pub(crate) mod expander;
pub mod fixed;
pub mod frame;
pub(crate) mod frame_layout;
pub mod grid;
pub(crate) mod grid_layout;
pub(crate) mod grid_measure;
pub(crate) mod revealer;
pub(crate) mod revealer_layout;
pub use expander::{Expander, ExpanderActivation, ExpanderSlot};
pub use fixed::{Fixed, FixedChildId, WeakFixed, LayoutCanvas};
pub use frame::{
    AspectFrame, AspectFramePolicy, DEFAULT_FRAME_ASPECT_RATIO, FRAME_CAPTION_CLEARANCE_PX,
    FRAME_CAPTION_STYLE_CLASS, FRAME_DEFAULT_CORNER_RADIUS_PX, FRAME_DEFAULT_PADDING_H_PX,
    FRAME_DEFAULT_PADDING_V_PX, Frame, FrameChildId, FrameLabelAlignment, FrameRelief, FrameSlot,
    FrameStyle, MAX_FRAME_ASPECT_RATIO, MIN_FRAME_ASPECT_RATIO, paint_classic_frame,
};
pub use frame_layout::FrameInsets;
pub use grid::{
    Grid, GridAttachment, GridAxis, GridBaselinePosition, GridChildId, GridSide, MAX_GRID_SPACING,
};
pub use revealer::{
    REVEALER_NANOSECONDS_PER_MILLISECOND, REVEALER_OPACITY_STEPS, Revealer, RevealerChildId,
    RevealerProperty, RevealerTransitionType, WeakRevealer,
};

pub mod about_dialog;
pub use about_dialog::{AboutDialog, AboutDialogStyle, AboutLicense};

pub(crate) mod action_bar;
pub use action_bar::ActionBar;

pub mod app_chooser;
pub use app_chooser::{AppChooser, AppChooserButton, AppChooserDialog, AppChooserWidget};

pub(crate) mod assistant;
pub use assistant::{
    Assistant, AssistantAction, AssistantEvent, AssistantEventKind, AssistantLayout, AssistantOptions,
    AssistantPageId, AssistantPageNotification, AssistantPageProperty, AssistantPageType, AssistantSidebarStyle,
};

pub mod calendar;
pub use calendar::{Calendar, CalendarChange, CalendarDate, CalendarEntry, CalendarEvent, CalendarGrid, CalendarNavigation};

pub(crate) mod color_chooser;
pub use color_chooser::{ColorButton, ColorButtonVariant, ColorChooser, ColorEditor, ColorFan, ColorPalette, ColorSwatch, PlusPosition, SwatchShape};
pub use color_chooser::ColorChooserDialog;

pub mod drawing_area;
pub use drawing_area::{
    DrawingArea, DrawingAreaCanvas, DrawingAreaDrawControl, DrawingAreaPaint,
    DrawingAreaWindowPolicy,
};

pub(crate) mod event_box;
pub use event_box::{EventBox, EventBoxHit};

pub(crate) mod flow_box;
pub use flow_box::{FlowBox, FlowBoxChild};

pub(crate) mod gl_area;

pub mod header_bar;
pub use header_bar::{
    HeaderBar, HeaderBarChildId, HeaderBarDecorationContext, HeaderBarExpand, HeaderBarPack, HeaderBarVariant,
    WeakHeaderBar,
};

pub(crate) mod icon_view;
pub use icon_view::{IconView, IconViewAction, IconViewItemEvent};
pub use icon_view::IconViewModelDrag;

pub(crate) mod info_bar;
pub use info_bar::{InfoBar, InfoBarActionId, InfoBarMessageType, InfoBarResponse};

pub(crate) mod level_bar;
pub use level_bar::{LevelBar, LevelBarMode, LevelBarOffset};

pub(crate) mod link_button;
pub use link_button::LinkButton;

pub mod list_box;
pub use list_box::{ListBox, ListBoxRow};

pub(crate) mod lock_button;

pub mod menu_button;
pub use menu_button::MenuButton;

pub(crate) mod model_button;
pub use model_button::{ModelButton, ModelButtonRole, ModelButtonValue};

pub(crate) mod notebook;
pub use notebook::{Notebook, NotebookPageId, NotebookSlot, NotebookTabLabel, NotebookTabPosition};
pub use notebook::{NotebookAction, NotebookPageEvent};
pub use notebook::NotebookArrow;

pub(crate) mod progress_bar;
pub use progress_bar::{
    ProgressBar, ProgressBarActivityDirection, ProgressBarEllipsize, ProgressBarGeometry,
    ProgressBarLayoutMetrics,
};

pub(crate) mod recent;
pub use recent::{
    RecentApplicationDefaults, RecentChooser, RecentChooserDialog, RecentChooserMenu,
    RecentChooserWidget, RecentManager,
};
pub use recent::{RecentEnvironment, RecentStorage};

pub mod scale;
pub use scale::{Scale, ScaleMark, ScaleMarkId, ScaleMarkSide, ScalePosition, ScaleSize};

pub(crate) mod scale_button;
pub use scale_button::{ScaleButton, ScaleButtonIcons, VolumeButton};


pub(crate) mod search_bar;
pub use search_bar::SearchBar;

pub mod search_entry;
pub use search_entry::{SearchEntry, WeakSearchEntry};

pub(crate) mod shortcuts_window;
pub use shortcuts_window::ShortcutsWindow;

pub(crate) mod spin_button;
pub use spin_button::{
    MAX_SPIN_BUTTON_DIGITS, SpinButton, SpinButtonInput, SpinButtonOutput, SpinButtonUpdatePolicy,
    SpinType,
};

pub mod spinner;
pub use spinner::{DEFAULT_SPINNER_PERIOD_NS, Spinner, SpinnerLayoutMetrics};

pub mod stack;
pub use stack::{
    Stack, StackChildId, StackChildProperty, StackChildPropertyValue, StackProperty,
    StackTransitionType, StackTranslation, WeakStack,
};

pub(crate) mod stack_sidebar;
pub use stack_sidebar::StackSidebar;

pub mod stack_switcher;
pub use stack_switcher::StackSwitcher;

pub(crate) mod statusbar;
pub use statusbar::{Statusbar, StatusbarMessage, StatusbarStyle, StatusbarText};

pub mod switch;
pub use switch::Switch;

pub mod tool_item;
pub use tool_item::{
    MenuToolButton, RadioToolButton, SeparatorToolItem, ToggleToolButton, ToolButton,
    ToolEnvironment, ToolItem, ToolItemKind, Toolbar, ToolbarClass, ToolbarStyle, WeakToolItem,
};
pub use tool_item::ToolbarItemPlacement;

pub mod xembed;
pub use xembed::{Plug, Socket};

pub(crate) mod size_group;
pub use size_group::{SizeGroup, SizeGroupId, SizeGroupMode, SizeGroupProperties, SizeGroupWidgetId};

pub mod local_time;

pub(crate) mod gdk_gl;

pub mod accessibility;
pub use accessibility::AccessibleRole;
pub use accessibility::WeakAccessible;



















#[cfg(unix)]
pub mod pulse_native;
#[cfg(unix)]
pub use pulse_native::{
    PulseNativeBufferAttributes, PulseNativeConnection, PulseNativeCookie, PulseNativeDirection,
    PulseNativeError, PulseNativeEvent, PulseNativeQuery, PulseNativeSampleFormat,
    PulseNativeSampleSpec, PulseNativeState, PulseNativeStream, PulseNativeStreamConfig,
    PulseNativeStreamControl, PulseNativeTagReader, PulseNativeValue,
};


pub use font_chooser::{
    FontButton, FontChooser, FontChooserDialog, FontChooserLevel, FontChooserWidget, FontFace,
    FontFamily, FontMap,
};
pub use popover::PopoverMenu;

pub use audio::{
    AudioBackend, AudioCard, AudioCardId, AudioCommand, AudioController, MixerError,
    AudioSelection, AudioSnapshot, ChannelControl, ChannelPosition, MAX_PCM_FRAMES, SoundMode,
    VirtualMixer, Volume, WeakAudioController,
};

#[cfg(target_os = "linux")]
pub mod linux_poll;

pub mod dmabuf;
pub use dmabuf::{
    DRM_FORMAT_ABGR8888, DRM_FORMAT_ARGB8888, DRM_FORMAT_BGRA8888, DRM_FORMAT_BGRX8888,
    DRM_FORMAT_MOD_INVALID, DRM_FORMAT_MOD_LINEAR, DRM_FORMAT_RGBA8888, DRM_FORMAT_RGBX8888,
    DRM_FORMAT_XBGR8888, DRM_FORMAT_XRGB8888, DmabufCapabilities, DmabufContentFit, DmabufFrame,
    DmabufPlane, DmabufSurface, DmabufView, SUPPORTED_DRM_FOURCCS, WeakDmabufSurface,
    clamp_corner_radii, fourcc_code,
};

pub use cell_renderer::{CellRendererSpin, CellRendererSpinner};

pub use gl_area::GlArea;
pub use lock_button::{
    LockButton, LockButtonNotification, LockButtonValue, Permission, PermissionAction,
    PermissionBackend, PermissionFuture, PermissionState,
};
pub use invisible::Invisible;
pub use places_sidebar::{Place, PlaceKind, PlaceLocation, PlacesAction, PlacesBoolean, PlacesCatalog, PlacesOpenFlags, PlacesSidebar};
