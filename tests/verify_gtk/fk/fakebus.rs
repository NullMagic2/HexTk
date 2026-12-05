//! Module: hex_toolkit.tests.verify_gtk.fk.fakebus
//! Purpose: Fake desktop services on the runner's private no-activation session bus.
//! Created: 2026-12-04
//! Architecture: FakeService owns well-known names on its own connection and serves method
//! calls on a thread with a caller handler; each call is logged in GVariant text form (as the
//! C fake V/probes/fake-gtk/fakebus.c prints it) so logs compare with the GTK probe's .fake
//! file. Drop stops the thread and closes the connection, releasing every name. Nothing is
//! launched, opened or forwarded.

use hex_toolkit::desktop_bus::{BusMessage, BusMessageKind, BusValue, DesktopBusConnection};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const RECEIVE_STEP: Duration = Duration::from_millis(10);
const NAME_FLAG_DO_NOT_QUEUE: u32 = 4;
const NAME_PRIMARY_OWNER: u32 = 1;
/// Bound for a logged call to arrive and for the service to stop.
pub const FAKE_WAIT: Duration = Duration::from_secs(5);

/// One signal the service emits, unicast when destination is set.
pub struct FakeSignal {
    pub destination: Option<String>,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub body: Vec<BusValue>,
}

/// A handler's answer to one method call.
pub enum FakeAnswer {
    Return(Vec<BusValue>),
    Error(&'static str),
    /// Reply, then emit the signal once the delay has passed.
    ReturnThen(Vec<BusValue>, FakeSignal, Duration),
}

pub type FakeHandler = Box<dyn FnMut(&BusMessage) -> FakeAnswer + Send>;

pub struct FakeService {
    stop: Arc<AtomicBool>,
    log: Arc<Mutex<Vec<String>>>,
    senders: Arc<Mutex<Vec<String>>>,
    signals: mpsc::Sender<FakeSignal>,
    thread: Option<JoinHandle<()>>,
}

impl FakeService {
    /// Owns every name (primary owner, never queued) and serves calls with the handler.
    pub fn start(names: &[&str], mut handler: FakeHandler) -> Self {
        let mut connection = DesktopBusConnection::connect_session().expect("private session bus");
        for name in names {
            let result = connection
                .request_name(name, NAME_FLAG_DO_NOT_QUEUE)
                .expect("RequestName");
            assert_eq!(result, NAME_PRIMARY_OWNER, "the fake owns {name}");
        }
        let stop = Arc::new(AtomicBool::new(false));
        let log = Arc::new(Mutex::new(Vec::new()));
        let senders = Arc::new(Mutex::new(Vec::new()));
        let (signals, inbox) = mpsc::channel::<FakeSignal>();
        let (stopped, sink, callers) = (stop.clone(), log.clone(), senders.clone());
        let thread = std::thread::spawn(move || {
            let mut delayed: Vec<(Instant, FakeSignal)> = Vec::new();
            while !stopped.load(Ordering::Acquire) {
                while let Ok(signal) = inbox.try_recv() {
                    emit(&mut connection, signal);
                }
                let now = Instant::now();
                let (due, later): (Vec<_>, Vec<_>) =
                    delayed.drain(..).partition(|(when, _)| *when <= now);
                delayed = later;
                for (_, signal) in due {
                    emit(&mut connection, signal);
                }
                let message = match connection.receive(RECEIVE_STEP) {
                    Ok(Some(message)) => message,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                if message.kind != BusMessageKind::MethodCall {
                    continue;
                }
                sink.lock().unwrap().push(describe(&message));
                let caller = message.sender.clone().unwrap_or_default();
                callers.lock().unwrap().push(caller);
                let _ = match handler(&message) {
                    FakeAnswer::Return(body) => connection.reply(&message, body),
                    FakeAnswer::Error(name) => connection.reply_error(
                        &message,
                        name,
                        vec![BusValue::String(name.to_owned())],
                    ),
                    FakeAnswer::ReturnThen(body, signal, delay) => {
                        delayed.push((Instant::now() + delay, signal));
                        connection.reply(&message, body)
                    }
                };
            }
        });
        Self {
            stop,
            log,
            senders,
            signals,
            thread: Some(thread),
        }
    }

    pub fn emit(&self, signal: FakeSignal) {
        self.signals.send(signal).expect("fake service runs");
    }

    /// The calls served so far.
    pub fn calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// The unique bus names of the callers, one per served call.
    pub fn senders(&self) -> Vec<String> {
        self.senders.lock().unwrap().clone()
    }

    /// Takes the calls served so far.
    pub fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }

    /// Waits (bounded) until at least count calls were served.
    pub fn wait_calls(&self, count: usize) -> bool {
        let deadline = Instant::now() + FAKE_WAIT;
        while self.log.lock().unwrap().len() < count {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(RECEIVE_STEP);
        }
        true
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn emit(connection: &mut DesktopBusConnection, signal: FakeSignal) {
    let mut message = BusMessage::new(BusMessageKind::Signal, signal.body);
    message.destination = signal.destination;
    message.path = Some(signal.path);
    message.interface = Some(signal.interface);
    message.member = Some(signal.member);
    let _ = connection.send(message);
}

/// "Interface.Member (args)" with the arguments in GVariant text form.
pub fn describe(message: &BusMessage) -> String {
    format!(
        "{}.{} {}",
        message.interface.as_deref().unwrap_or(""),
        message.member.as_deref().unwrap_or(""),
        gvariant_tuple(&message.body)
    )
}

/// g_variant_print(value, TRUE) for the value kinds the fakes see.
pub fn gvariant_tuple(values: &[BusValue]) -> String {
    let items: Vec<String> = values.iter().map(gvariant).collect();
    match items.len() {
        0 => "()".to_owned(),
        1 => format!("({},)", items[0]),
        _ => format!("({})", items.join(", ")),
    }
}

fn gvariant(value: &BusValue) -> String {
    match value {
        BusValue::Bool(value) => value.to_string(),
        BusValue::Byte(value) => format!("byte 0x{value:02x}"),
        BusValue::I32(value) => value.to_string(),
        BusValue::U32(value) => format!("uint32 {value}"),
        BusValue::I16(value) => format!("int16 {value}"),
        BusValue::U16(value) => format!("uint16 {value}"),
        BusValue::I64(value) => format!("int64 {value}"),
        BusValue::U64(value) => format!("uint64 {value}"),
        BusValue::Double(value) => format!("{value:?}"),
        BusValue::String(text) => format!("'{text}'"),
        BusValue::ObjectPath(path) => format!("objectpath '{path}'"),
        BusValue::Signature(signature) => format!("signature '{signature}'"),
        BusValue::ByteArray(bytes) => format!("b'{}'", String::from_utf8_lossy(bytes)),
        BusValue::Variant(inner) => format!("<{}>", gvariant(inner)),
        BusValue::Struct(items) => gvariant_tuple(items),
        BusValue::DictEntry(key, value) => format!("{}: {}", gvariant(key), gvariant(value)),
        BusValue::Array {
            element_signature,
            values,
        } => {
            let items: Vec<String> = values.iter().map(gvariant).collect();
            if element_signature.starts_with('{') {
                if items.is_empty() {
                    format!("@a{element_signature} {{}}")
                } else {
                    format!("{{{}}}", items.join(", "))
                }
            } else if items.is_empty() {
                format!("@a{element_signature} []")
            } else {
                format!("[{}]", items.join(", "))
            }
        }
    }
}

/// The method-call lines of a C fake's log (V/probes/fake-gtk/*.fake), without the
/// "call client " prefix and the trailing object path.
pub fn probe_calls(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("call client "))
        .map(|line| line.split(" path=").next().unwrap_or(line).to_owned())
        .collect()
}
