//! Module: hex_toolkit.tests.verify_hex.seam.node
//! Purpose: Prove the public ALSA character-node seam with tiny scripted PCM and control nodes.
//! Created: 2026-11-25
//! Architecture: Scripted nodes answer the open handshake (PVERSION, INFO or CARD_INFO) at the
//! asound.h byte level, log every request and refuse the rest with EINVAL. Phase 2 owns the full
//! fake kernel; these tests only show that the seam carries identity, errno, mmap refusal and the
//! ReadOnly guard, and that no /dev/snd node is ever opened.

use hex_toolkit::{
    AudioControlCharacterNode, AudioControlDevice, AudioControlLockAction, AudioControlOpenMode,
    AudioControlValues, AudioDeviceError, AudioPcmAccess, AudioPcmCharacterNode, AudioPcmDevice,
    AudioPcmDirection, AudioPcmEndpoint, AudioPcmError, AudioPcmFormat, AudioPcmProtocol,
    AudioPcmRequest, AudioPcmTransfer, ChannelPosition,
};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

/// Linux asm-generic/ioctl.h request encoding: direction, record size, type letter, number.
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const IOC_NUMBER_SHIFT: u32 = 0;
const IOC_TYPE_SHIFT: u32 = 8;
const IOC_SIZE_SHIFT: u32 = 16;
const IOC_SIZE_MASK: u32 = 0x3fff;
const IOC_DIRECTION_SHIFT: u32 = 30;
const PCM_TYPE: u32 = b'A' as u32;
const CONTROL_TYPE: u32 = b'U' as u32;
const INT_BYTES: u32 = 4;

/// Kernel record sizes from sound/asound.h on Linux x86-64 (LP64).
const PCM_INFO_BYTES: u32 = 288;
const PCM_HW_PARAMS_BYTES: u32 = 608;
const PCM_SW_PARAMS_BYTES: u32 = 136;
const PCM_CHANNEL_INFO_BYTES: u32 = 24;
const CONTROL_CARD_INFO_BYTES: u32 = 376;
const CONTROL_ELEMENT_LIST_BYTES: u32 = 80;
const CONTROL_ELEMENT_ID_BYTES: usize = 64;

const fn ioc(direction: u32, kind: u32, number: u32, size: u32) -> u32 {
    (direction << IOC_DIRECTION_SHIFT)
        | (size << IOC_SIZE_SHIFT)
        | (kind << IOC_TYPE_SHIFT)
        | (number << IOC_NUMBER_SHIFT)
}

const PCM_PVERSION: u32 = ioc(IOC_READ, PCM_TYPE, 0x00, INT_BYTES);
const PCM_INFO: u32 = ioc(IOC_READ, PCM_TYPE, 0x01, PCM_INFO_BYTES);
const PCM_HW_REFINE: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x10, PCM_HW_PARAMS_BYTES);
const PCM_HW_PARAMS: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x11, PCM_HW_PARAMS_BYTES);
const PCM_SW_PARAMS: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x13, PCM_SW_PARAMS_BYTES);
const PCM_CHANNEL_INFO: u32 = ioc(IOC_READ, PCM_TYPE, 0x32, PCM_CHANNEL_INFO_BYTES);
const CONTROL_PVERSION: u32 = ioc(IOC_READ, CONTROL_TYPE, 0x00, INT_BYTES);
const CONTROL_CARD_INFO: u32 = ioc(IOC_READ, CONTROL_TYPE, 0x01, CONTROL_CARD_INFO_BYTES);
const CONTROL_ELEMENT_LIST: u32 = ioc(
    IOC_READ | IOC_WRITE,
    CONTROL_TYPE,
    0x10,
    CONTROL_ELEMENT_LIST_BYTES,
);

/// Byte offsets inside snd_pcm_info, snd_pcm_hw_params, snd_pcm_channel_info and the control
/// card-info, element-list and element-id records.
const INFO_DEVICE: usize = 0;
const INFO_STREAM: usize = 8;
const INFO_CARD: usize = 12;
const INFO_ID: usize = 16;
const INFO_NAME: usize = 80;
const INFO_SUBDEVICES_TOTAL: usize = 200;
const INFO_SUBDEVICES_AVAILABLE: usize = 204;
const HW_PARAMS_INFO: usize = 520;
const CHANNEL_INFO_CHANNEL: usize = 0;
const CHANNEL_INFO_FIRST: usize = 16;
const CHANNEL_INFO_STEP: usize = 20;
const CARD_INFO_CARD: usize = 0;
const CARD_INFO_ID: usize = 8;
const LIST_SPACE: usize = 4;
const LIST_USED: usize = 8;
const LIST_COUNT: usize = 12;
const ELEMENT_NUMID: usize = 0;
const ELEMENT_INTERFACE: usize = 4;
const ELEMENT_NAME: usize = 16;

/// Scripted identities: PCM protocol 2.0.18, card 7 playback device 3, one mixer element.
const PROTOCOL_2_0_18: u32 = (2 << 16) | 18;
const PROTOCOL_3_0_0: u32 = 3 << 16;
const PCM_MMAP_FLAGS: u32 = 0x1 | 0x2;
const STREAM_PLAYBACK: u32 = 0;
const CARD: u32 = 7;
const DEVICE: u32 = 3;
const PCM_ID: &str = "SeamPcm";
const PCM_NAME: &str = "Scripted seam playback";
const CARD_ID: &str = "SeamCard";
const ELEMENT_ID: u32 = 5;
const INTERFACE_MIXER: u32 = 2;
const ELEMENT_NAME_TEXT: &str = "Seam Playback Volume";
const ERRNO_INVALID: i32 = 22;
const ERRNO_WOULD_BLOCK: i32 = 11;

/// Stereo S16_LE: 16 sample bits, 32 frame bits; 4 periods of 256 frames.
const SAMPLE_BITS: u32 = 16;
const FRAME_BITS: u32 = 32;
const RATE: u32 = 48_000;
const PERIOD_FRAMES: usize = 256;
const BUFFER_FRAMES: usize = 1_024;

fn put_u32(record: &mut [u8], offset: usize, value: u32) {
    record[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
}

fn get_u32(record: &[u8], offset: usize) -> u32 {
    let mut bytes = [0; 4];
    bytes.copy_from_slice(&record[offset..offset + 4]);
    u32::from_ne_bytes(bytes)
}

fn put_text(record: &mut [u8], offset: usize, text: &str) {
    record[offset..offset + text.len()].copy_from_slice(text.as_bytes());
}

fn refused() -> io::Error {
    io::Error::from_raw_os_error(ERRNO_INVALID)
}

fn assert_record_size(command: u32, record: &[u8]) {
    let encoded = (command >> IOC_SIZE_SHIFT) & IOC_SIZE_MASK;
    assert_eq!(
        record.len(),
        encoded as usize,
        "record size of {command:#x}"
    );
}

fn assert_no_sound_node() {
    for entry in std::fs::read_dir("/proc/self/fd")
        .expect("descriptor table")
        .flatten()
    {
        if let Ok(target) = std::fs::read_link(entry.path()) {
            assert!(
                !target.starts_with("/dev/snd"),
                "open: {}",
                target.display()
            );
        }
    }
}

type Log = Arc<Mutex<Vec<u32>>>;

/// PCM script: protocol word, the answered identity, and whether configuration is echoed.
struct ScriptedPcm {
    protocol: u32,
    accept_configuration: bool,
    log: Log,
    written: Arc<Mutex<Vec<u8>>>,
    readiness: (UnixStream, UnixStream),
}

impl ScriptedPcm {
    fn new(protocol: u32, accept_configuration: bool) -> (Self, Log, Arc<Mutex<Vec<u8>>>) {
        let log = Log::default();
        let written = Arc::new(Mutex::new(Vec::new()));
        let node = Self {
            protocol,
            accept_configuration,
            log: log.clone(),
            written: written.clone(),
            readiness: UnixStream::pair().expect("readiness pair"),
        };
        (node, log, written)
    }
}

impl AudioPcmCharacterNode for ScriptedPcm {
    fn ioctl(&mut self, command: u32, record: &mut [u8]) -> io::Result<()> {
        self.log.lock().unwrap().push(command);
        assert_record_size(command, record);
        match command {
            PCM_PVERSION => put_u32(record, 0, self.protocol),
            PCM_INFO => {
                put_u32(record, INFO_DEVICE, DEVICE);
                put_u32(record, INFO_STREAM, STREAM_PLAYBACK);
                put_u32(record, INFO_CARD, CARD);
                put_text(record, INFO_ID, PCM_ID);
                put_text(record, INFO_NAME, PCM_NAME);
                put_u32(record, INFO_SUBDEVICES_TOTAL, 1);
                put_u32(record, INFO_SUBDEVICES_AVAILABLE, 1);
            }
            PCM_HW_REFINE | PCM_HW_PARAMS if self.accept_configuration => {
                put_u32(record, HW_PARAMS_INFO, PCM_MMAP_FLAGS);
            }
            PCM_SW_PARAMS if self.accept_configuration => {}
            PCM_CHANNEL_INFO if self.accept_configuration => {
                let channel = get_u32(record, CHANNEL_INFO_CHANNEL);
                put_u32(record, CHANNEL_INFO_FIRST, channel * SAMPLE_BITS);
                put_u32(record, CHANNEL_INFO_STEP, FRAME_BITS);
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    fn write_interleaved(&mut self, samples: &[u8], frames: usize) -> io::Result<usize> {
        self.written.lock().unwrap().extend_from_slice(samples);
        Ok(frames - 1)
    }

    fn read_interleaved(&mut self, _samples: &mut [u8], _frames: usize) -> io::Result<usize> {
        Err(refused())
    }

    fn write_planar(&mut self, _planes: &[&[u8]], _frames: usize) -> io::Result<usize> {
        Err(refused())
    }

    fn read_planar(&mut self, _planes: &mut [&mut [u8]], _frames: usize) -> io::Result<usize> {
        Err(refused())
    }

    fn readiness(&self) -> BorrowedFd<'_> {
        self.readiness.0.as_fd()
    }
}

fn endpoint(device_index: u32, direction: AudioPcmDirection) -> AudioPcmEndpoint {
    AudioPcmEndpoint {
        card_index: CARD,
        device_index,
        direction,
    }
}

fn stereo_request() -> AudioPcmRequest {
    AudioPcmRequest {
        format: AudioPcmFormat::Signed16Le,
        rate: RATE,
        positions: vec![ChannelPosition::FrontLeft, ChannelPosition::FrontRight],
        period_frames: PERIOD_FRAMES,
        buffer_frames: BUFFER_FRAMES,
    }
}

fn open_scripted(accept_configuration: bool) -> (AudioPcmDevice, Log, Arc<Mutex<Vec<u8>>>) {
    let (node, log, written) = ScriptedPcm::new(PROTOCOL_2_0_18, accept_configuration);
    let device = AudioPcmDevice::open_node(
        endpoint(DEVICE, AudioPcmDirection::Playback),
        Box::new(node),
    )
    .expect("scripted node opens");
    (device, log, written)
}

#[test]
fn pcm_open_node_reports_the_scripted_identity_and_no_filesystem_node() {
    let (device, log, _) = open_scripted(false);
    let info = device.info();
    assert_eq!(info.endpoint, endpoint(DEVICE, AudioPcmDirection::Playback));
    assert_eq!((info.id.as_str(), info.name.as_str()), (PCM_ID, PCM_NAME));
    assert_eq!(
        (
            info.subdevice,
            info.subdevices_total,
            info.subdevices_available
        ),
        (0, 1, 1)
    );
    let protocol = AudioPcmProtocol {
        major: 2,
        minor: 0,
        patch: 18,
    };
    assert_eq!(device.protocol(), protocol);
    assert_eq!(*log.lock().unwrap(), vec![PCM_PVERSION, PCM_INFO]);
    assert!(matches!(
        device.node_metadata(),
        Err(AudioPcmError::NotCharacterDevice)
    ));
    assert_eq!(
        log.lock().unwrap().len(),
        2,
        "node_metadata sends no request"
    );
    assert_no_sound_node();
}

#[test]
fn pcm_open_node_refuses_identity_and_protocol_mismatches() {
    for wrong in [
        endpoint(DEVICE + 1, AudioPcmDirection::Playback),
        endpoint(DEVICE, AudioPcmDirection::Capture),
    ] {
        let (node, log, _) = ScriptedPcm::new(PROTOCOL_2_0_18, false);
        let result = AudioPcmDevice::open_node(wrong, Box::new(node));
        assert!(matches!(result, Err(AudioPcmError::IdentityChanged)));
        assert_eq!(*log.lock().unwrap(), vec![PCM_PVERSION, PCM_INFO]);
    }
    let (node, log, _) = ScriptedPcm::new(PROTOCOL_3_0_0, false);
    let result = AudioPcmDevice::open_node(
        endpoint(DEVICE, AudioPcmDirection::Playback),
        Box::new(node),
    );
    assert!(matches!(result, Err(AudioPcmError::IncompatibleProtocol)));
    assert_eq!(
        *log.lock().unwrap(),
        vec![PCM_PVERSION],
        "INFO never follows a bad version"
    );
    assert_no_sound_node();
}

#[test]
fn pcm_refused_request_surfaces_its_errno_through_the_typed_error() {
    let (device, log, _) = open_scripted(false);
    let Err(AudioPcmError::ConfigurationRejected { operation, source }) =
        device.configure(stereo_request())
    else {
        panic!("a refused HW_REFINE must reject the configuration");
    };
    assert_eq!(operation, "refine exact PCM hardware parameters");
    assert_eq!(source.raw_os_error(), Some(ERRNO_INVALID));
    assert_eq!(
        *log.lock().unwrap(),
        vec![PCM_PVERSION, PCM_INFO, PCM_HW_REFINE]
    );
    assert_no_sound_node();
}

#[test]
fn pcm_node_mmap_access_is_refused_at_the_mapping_step() {
    let (device, log, _) = open_scripted(true);
    let result = device.configure_with_access(stereo_request(), AudioPcmAccess::MmapInterleaved);
    assert!(matches!(result, Err(AudioPcmError::UnsupportedMapping)));
    let expected = vec![
        PCM_PVERSION,
        PCM_INFO,
        PCM_HW_REFINE,
        PCM_HW_PARAMS,
        PCM_SW_PARAMS,
        PCM_CHANNEL_INFO,
        PCM_CHANNEL_INFO,
    ];
    assert_eq!(
        *log.lock().unwrap(),
        expected,
        "geometry checked, then mapping refused"
    );
    assert_no_sound_node();
}

#[test]
fn pcm_node_interleaved_write_stages_native_order_bytes() {
    let (device, log, written) = open_scripted(true);
    let mut stream = device
        .configure(stereo_request())
        .expect("echoed configuration");
    assert_eq!(stream.config().channels, 2);
    let outcome = stream.write_i16(&[1, -2, 3, -4]).expect("node write");
    let expected = AudioPcmTransfer::Frames {
        frames: 1,
        requested_frames: 2,
    };
    assert_eq!(outcome, expected);
    let bytes: Vec<u8> = [1i16, -2, 3, -4]
        .iter()
        .flat_map(|sample| sample.to_ne_bytes())
        .collect();
    assert_eq!(*written.lock().unwrap(), bytes);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            PCM_PVERSION,
            PCM_INFO,
            PCM_HW_REFINE,
            PCM_HW_PARAMS,
            PCM_SW_PARAMS
        ],
        "a node transfer is not an ioctl"
    );
    assert!(matches!(
        stream.node_metadata(),
        Err(AudioPcmError::NotCharacterDevice)
    ));
    assert_no_sound_node();
}

/// Control script: version, card identity and a one-element mixer catalog; nothing else.
struct ScriptedControl {
    log: Log,
}

impl AudioControlCharacterNode for ScriptedControl {
    fn ioctl(&mut self, command: u32, record: &mut [u8]) -> io::Result<()> {
        self.log.lock().unwrap().push(command);
        assert_record_size(command, record);
        match command {
            CONTROL_PVERSION => put_u32(record, 0, PROTOCOL_2_0_18),
            CONTROL_CARD_INFO => {
                put_u32(record, CARD_INFO_CARD, CARD);
                put_text(record, CARD_INFO_ID, CARD_ID);
            }
            _ => return Err(refused()),
        }
        Ok(())
    }

    fn element_list(&mut self, record: &mut [u8], ids: &mut [u8]) -> io::Result<()> {
        self.log.lock().unwrap().push(CONTROL_ELEMENT_LIST);
        assert_record_size(CONTROL_ELEMENT_LIST, record);
        let space = get_u32(record, LIST_SPACE) as usize;
        assert_eq!(ids.len(), space * CONTROL_ELEMENT_ID_BYTES);
        put_u32(record, LIST_COUNT, 1);
        if space == 0 {
            return Ok(());
        }
        put_u32(ids, ELEMENT_NUMID, ELEMENT_ID);
        put_u32(ids, ELEMENT_INTERFACE, INTERFACE_MIXER);
        put_text(ids, ELEMENT_NAME, ELEMENT_NAME_TEXT);
        put_u32(record, LIST_USED, 1);
        Ok(())
    }

    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(ERRNO_WOULD_BLOCK))
    }
}

#[test]
fn control_read_only_node_refuses_writes_before_any_request() {
    let log = Log::default();
    let node = ScriptedControl { log: log.clone() };
    let mut device =
        AudioControlDevice::open_node(CARD, AudioControlOpenMode::ReadOnly, Box::new(node))
            .expect("scripted control opens");
    assert_eq!(
        (
            device.card_info().card_index,
            device.card_info().id.as_str()
        ),
        (CARD, CARD_ID)
    );
    assert!(matches!(
        device.node_metadata(),
        Err(AudioDeviceError::NotCharacterDevice)
    ));
    let ids = device.list_controls().expect("one scripted element");
    assert_eq!(ids.len(), 1);
    assert_eq!(
        (ids[0].numid(), ids[0].name_bytes()),
        (ELEMENT_ID, ELEMENT_NAME_TEXT.as_bytes())
    );
    let before = log.lock().unwrap().clone();
    assert_eq!(
        before,
        vec![
            CONTROL_PVERSION,
            CONTROL_CARD_INFO,
            CONTROL_ELEMENT_LIST,
            CONTROL_ELEMENT_LIST
        ]
    );
    let write = device.write_control(&ids[0], &AudioControlValues::Integer(vec![1]));
    assert!(matches!(write, Err(AudioDeviceError::NotWritable)));
    for action in [
        AudioControlLockAction::Acquire,
        AudioControlLockAction::Release,
    ] {
        let lock = device.change_control_lock(&ids[0], action);
        assert!(matches!(lock, Err(AudioDeviceError::NotWritable)));
    }
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    assert_eq!(
        *log.lock().unwrap(),
        before,
        "no refused request reached the node"
    );
    let wrong = AudioControlDevice::open_node(
        CARD + 1,
        AudioControlOpenMode::ReadOnly,
        Box::new(ScriptedControl {
            log: Log::default(),
        }),
    );
    assert!(matches!(wrong, Err(AudioDeviceError::MalformedResponse)));
    assert_no_sound_node();
}
