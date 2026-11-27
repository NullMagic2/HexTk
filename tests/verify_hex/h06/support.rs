//! Module: hex_toolkit.tests.verify_hex.h06.support
//! Purpose: Share bus services, callback logs and raster helpers of the h06 widget batch.
//! Created: 2026-11-18
//! Architecture: BusService owns a well-known name on the private dbus-run-session bus from a
//! thread and answers method calls through a scripted handler, so notification and tray clients
//! make real protocol round trips. Raster helpers prepare widget paint scenes and render them
//! on the CPU for exact pixel assertions. Every wait is bounded by DEADLINE.

use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::desktop_bus::{BusMessage, BusMessageKind, BusValue, DesktopBusConnection};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_render::VectorCoverage;
use hex_toolkit::vector_transform::LogicalVectorScene;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use crate::hex_h01_support::{Gate, wait};

/// Upper bound for one service start, round trip or settle loop.
pub const DEADLINE: Duration = Duration::from_secs(5);
/// Read turn of service threads and polling loops.
pub const TURN: Duration = Duration::from_millis(20);
/// Quiet period used to show that something did not happen.
pub const QUIET: Duration = Duration::from_millis(300);
const DO_NOT_QUEUE: u32 = 0x04;
const PRIMARY_OWNER: u32 = 1;
const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

pub const WHITE: RgbaPixel = RgbaPixel::new(255, 255, 255, 255);
pub const BLACK: RgbaPixel = RgbaPixel::new(0, 0, 0, 255);
pub const RED: RgbaPixel = RgbaPixel::new(255, 0, 0, 255);
pub const GREEN: RgbaPixel = RgbaPixel::new(0, 255, 0, 255);
pub const BLUE: RgbaPixel = RgbaPixel::new(0, 0, 255, 255);
pub const YELLOW: RgbaPixel = RgbaPixel::new(255, 255, 0, 255);
pub const GRAY: RgbaPixel = RgbaPixel::new(128, 128, 128, 255);

/// Ordered text records shared by callbacks; clones share one log.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    pub fn entries(&self) -> Vec<String> {
        self.0.borrow().clone()
    }
}

/// Polls until the condition holds or DEADLINE passes; returns the final condition.
pub fn poll_until(mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(TURN);
    }
    condition()
}

/// What a scripted service answers to one method call.
pub enum Answer {
    Return(Vec<BusValue>),
    Error(&'static str),
    /// Reply first, then emit these signals from the service path.
    ReturnThenSignals(Vec<BusValue>, Vec<ServiceSignal>),
    /// Emit these signals first, then reply.
    SignalsThenReturn(Vec<ServiceSignal>, Vec<BusValue>),
    Silent,
}

#[derive(Clone)]
pub struct ServiceSignal {
    pub path: String,
    pub interface: String,
    pub member: String,
    pub body: Vec<BusValue>,
}

type Handler = Box<dyn FnMut(&BusMessage) -> Answer + Send>;

/// One well-known name owned from a thread on the private session bus. Calls are recorded
/// in arrival order; dropping the service releases the name and joins the thread.
pub struct BusService {
    pub unique_name: String,
    pub calls: Arc<Mutex<Vec<BusMessage>>>,
    signals: Sender<ServiceSignal>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl BusService {
    pub fn start(name: &str, handler: impl FnMut(&BusMessage) -> Answer + Send + 'static) -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (signals, signal_queue) = channel();
        let (ready, started) = channel();
        let thread_calls = calls.clone();
        let thread_stop = stop.clone();
        let owned = name.to_owned();
        let thread = std::thread::spawn(move || {
            serve(
                owned,
                Box::new(handler),
                thread_calls,
                thread_stop,
                signal_queue,
                ready,
            )
        });
        let unique_name = started
            .recv_timeout(DEADLINE)
            .expect("bus service starts in time");
        Self {
            unique_name,
            calls,
            signals,
            stop,
            thread: Some(thread),
        }
    }

    pub fn emit(&self, signal: ServiceSignal) {
        self.signals.send(signal).expect("service thread alive");
    }

    pub fn calls(&self) -> Vec<BusMessage> {
        self.calls.lock().unwrap().clone()
    }

    pub fn members(&self) -> Vec<String> {
        self.calls()
            .iter()
            .map(|call| call.member.clone().unwrap_or_default())
            .collect()
    }

    pub fn wait_calls(&self, count: usize) -> bool {
        poll_until(|| self.calls.lock().unwrap().len() >= count)
    }
}

impl Drop for BusService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    name: String,
    mut handler: Handler,
    calls: Arc<Mutex<Vec<BusMessage>>>,
    stop: Arc<AtomicBool>,
    signals: Receiver<ServiceSignal>,
    ready: Sender<String>,
) {
    let mut connection = DesktopBusConnection::connect_session().expect("private session bus");
    let deadline = Instant::now() + DEADLINE;
    loop {
        let result = connection.request_name(&name, DO_NOT_QUEUE).expect("name");
        if result == PRIMARY_OWNER {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "name {name} stays owned elsewhere"
        );
        std::thread::sleep(TURN);
    }
    ready.send(connection.unique_name().to_owned()).unwrap();
    while !stop.load(Ordering::Acquire) {
        while let Ok(signal) = signals.try_recv() {
            connection
                .signal(&signal.path, &signal.interface, &signal.member, signal.body)
                .expect("service signal");
        }
        let Ok(Some(message)) = connection.receive(TURN) else {
            continue;
        };
        if message.kind != BusMessageKind::MethodCall {
            continue;
        }
        calls.lock().unwrap().push(message.clone());
        let follow = match handler(&message) {
            Answer::Return(body) => {
                connection.reply(&message, body).expect("service reply");
                Vec::new()
            }
            Answer::ReturnThenSignals(body, follow) => {
                connection.reply(&message, body).expect("service reply");
                follow
            }
            Answer::SignalsThenReturn(first, body) => {
                for signal in first {
                    connection
                        .signal(&signal.path, &signal.interface, &signal.member, signal.body)
                        .expect("service signal");
                }
                connection.reply(&message, body).expect("service reply");
                Vec::new()
            }
            Answer::Error(error) => {
                connection
                    .reply_error(&message, error, Vec::new())
                    .expect("service error reply");
                Vec::new()
            }
            Answer::Silent => Vec::new(),
        };
        for signal in follow {
            connection
                .signal(&signal.path, &signal.interface, &signal.member, signal.body)
                .expect("service signal");
        }
    }
    let _ = connection.call(
        DBUS_NAME,
        DBUS_PATH,
        DBUS_NAME,
        "ReleaseName",
        vec![BusValue::String(name)],
    );
}

/// A second client connection on the private bus for peer method calls.
pub fn peer() -> DesktopBusConnection {
    DesktopBusConnection::connect_session().expect("private session bus")
}

pub fn strings(values: &[&str]) -> BusValue {
    BusValue::Array {
        element_signature: "s".into(),
        values: values
            .iter()
            .map(|value| BusValue::String((*value).into()))
            .collect(),
    }
}

pub fn dims(width: u32, height: u32) -> PixelDimensions {
    PixelDimensions::new(width, height).unwrap()
}

pub fn rect(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

pub fn srgb(pixel: RgbaPixel) -> ProfiledColor {
    ProfiledColor::from_pixel(pixel, RgbProfile::Srgb)
}

/// Renders a prepared logical scene on the CPU.
pub fn render(scene: &LogicalVectorScene) -> CpuSurface {
    render_vector_cpu(&scene.scene).expect("cpu render")
}

pub fn identity_scale() -> ScaleFactor {
    ScaleFactor::new(1, 1).expect("unit scale")
}

pub fn coverage() -> VectorCoverage {
    VectorCoverage::Center
}

/// The pixel at physical (x, y).
pub fn pixel(surface: &CpuSurface, x: u32, y: u32) -> RgbaPixel {
    surface.pixel(x, y).expect("pixel inside the surface")
}

pub use crate::hex_h05_support::dejavu;

/// Caption size used by paint scenarios; small enough to keep glyph work tiny.
pub const CAPTION_SIZE: f64 = 10.0;

pub fn palette(
    background: RgbaPixel,
    border: RgbaPixel,
    text: RgbaPixel,
) -> hex_toolkit::widget_paint::WidgetPaintPalette {
    hex_toolkit::widget_paint::WidgetPaintPalette {
        background: srgb(background),
        border: srgb(border),
        text: srgb(text),
    }
}

/// One palette per state: normal, disabled, active and active-disabled.
pub fn state_style(
    palettes: [hex_toolkit::widget_paint::WidgetPaintPalette; 4],
    border_width: u32,
) -> hex_toolkit::widget_paint::WidgetPaintStyle {
    use hex_toolkit::widget_paint::{WidgetPaintAlignment, WidgetPaintPadding, WidgetPaintStyle};
    let [normal, disabled, active, active_disabled] = palettes;
    WidgetPaintStyle {
        normal,
        disabled,
        active,
        active_disabled,
        border_width,
        padding: WidgetPaintPadding::default(),
        font_size: CAPTION_SIZE,
        horizontal: WidgetPaintAlignment::Center,
        vertical: WidgetPaintAlignment::Center,
        missing_glyphs: hex_toolkit::text_run::MissingGlyphPolicy::Reject,
        kerning: hex_toolkit::text_run::TextKerningPolicy::Disabled,
    }
}

/// The same palette in every state.
pub fn uniform_style(
    background: RgbaPixel,
    border: RgbaPixel,
    text: RgbaPixel,
    border_width: u32,
) -> hex_toolkit::widget_paint::WidgetPaintStyle {
    let one = palette(background, border, text);
    state_style([one; 4], border_width)
}

/// Prepares one widget paint over a white logical canvas at unit scale and renders it.
pub fn raster(
    paint: &hex_toolkit::widget_paint::WidgetPaint,
    width: u32,
    height: u32,
) -> CpuSurface {
    let scene = paint
        .prepare_scene(
            dims(width, height),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
        )
        .expect("scene prepares");
    render(&scene)
}

pub fn raster_batch(
    batch: &hex_toolkit::widget_paint::WidgetPaintBatch,
    width: u32,
    height: u32,
) -> CpuSurface {
    let scene = batch
        .prepare_scene(
            dims(width, height),
            srgb(WHITE),
            identity_scale(),
            RgbProfile::Srgb,
            coverage(),
        )
        .expect("batch scene prepares");
    render(&scene)
}

/// Rows of the surface as strings: one character per pixel from a legend of exact colors.
pub fn picture(surface: &CpuSurface, legend: &[(RgbaPixel, char)]) -> Vec<String> {
    let width = surface.dimensions().width();
    surface
        .pixels()
        .chunks(width as usize)
        .map(|row| {
            row.iter()
                .map(|pixel| {
                    legend
                        .iter()
                        .find(|(color, _)| color == pixel)
                        .map_or('?', |(_, symbol)| *symbol)
                })
                .collect()
        })
        .collect()
}
