//! Module: hex_toolkit.tests.fake_alsa.abi
//! Purpose: Own the Linux x86-64 ALSA record layouts, ioctl numbers and errno values of the fake.
//! Created: 2026-11-25
//! Architecture: Written independently from /usr/include/sound/asound.h and sound/tlv.h (LP64).
//! Every offset is derived from the preceding field sizes, record totals are checked at compile
//! time against the sizes asound.h implies, and fields are read and written with native-endian
//! byte conversions only, so the fake needs no unsafe code and never sees a pointer.

/// asm-generic/ioctl.h request encoding: number, type letter, size and direction fields.
const IOC_TYPE_SHIFT: u32 = 8;
const IOC_SIZE_SHIFT: u32 = 16;
const IOC_DIRECTION_SHIFT: u32 = 30;
pub const IOC_SIZE_MASK: u32 = 0x3fff;
const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const PCM_TYPE: u32 = b'A' as u32;
const CONTROL_TYPE: u32 = b'U' as u32;

pub const INT_BYTES: usize = 4;
pub const LONG_BYTES: usize = 8;
const TIMESPEC_BYTES: usize = 2 * LONG_BYTES;

/// SNDRV_PROTOCOL_VERSION(major, minor, patch) packing.
pub const fn protocol_version(major: u32, minor: u32, patch: u32) -> u32 {
    (major << 16) | (minor << 8) | patch
}

/// The versions the installed asound.h declares (SNDRV_PCM_VERSION, SNDRV_CTL_VERSION).
pub const PCM_PROTOCOL: u32 = protocol_version(2, 0, 18);
pub const CONTROL_PROTOCOL: u32 = protocol_version(2, 0, 9);

const fn ioc(direction: u32, kind: u32, number: u32, size: usize) -> u32 {
    (direction << IOC_DIRECTION_SHIFT)
        | ((size as u32) << IOC_SIZE_SHIFT)
        | (kind << IOC_TYPE_SHIFT)
        | number
}

/// Record size a request number encodes.
pub const fn ioc_size(command: u32) -> usize {
    ((command >> IOC_SIZE_SHIFT) & IOC_SIZE_MASK) as usize
}

// snd_pcm_info (288 bytes): selection words, names, class, substream counts, padding.
pub const PCM_INFO_DEVICE: usize = 0;
pub const PCM_INFO_SUBDEVICE: usize = PCM_INFO_DEVICE + INT_BYTES;
pub const PCM_INFO_STREAM: usize = PCM_INFO_SUBDEVICE + INT_BYTES;
pub const PCM_INFO_CARD: usize = PCM_INFO_STREAM + INT_BYTES;
pub const PCM_INFO_ID: usize = PCM_INFO_CARD + INT_BYTES;
pub const PCM_INFO_ID_BYTES: usize = 64;
pub const PCM_INFO_NAME: usize = PCM_INFO_ID + PCM_INFO_ID_BYTES;
pub const PCM_INFO_NAME_BYTES: usize = 80;
pub const PCM_INFO_SUBNAME: usize = PCM_INFO_NAME + PCM_INFO_NAME_BYTES;
pub const PCM_INFO_SUBNAME_BYTES: usize = 32;
pub const PCM_INFO_CLASS: usize = PCM_INFO_SUBNAME + PCM_INFO_SUBNAME_BYTES;
pub const PCM_INFO_SUBCLASS: usize = PCM_INFO_CLASS + INT_BYTES;
pub const PCM_INFO_SUBDEVICES_COUNT: usize = PCM_INFO_SUBCLASS + INT_BYTES;
pub const PCM_INFO_SUBDEVICES_AVAIL: usize = PCM_INFO_SUBDEVICES_COUNT + INT_BYTES;
const PCM_INFO_PAD_BYTES: usize = 16;
const PCM_INFO_RESERVED_BYTES: usize = 64;
pub const PCM_INFO_BYTES: usize =
    PCM_INFO_SUBDEVICES_AVAIL + INT_BYTES + PCM_INFO_PAD_BYTES + PCM_INFO_RESERVED_BYTES;

// snd_pcm_hw_params (608 bytes): 3 masks + 5 reserved, 12 intervals + 9 reserved, trailer.
pub const MASK_WORDS: usize = 8;
pub const MASK_BYTES: usize = MASK_WORDS * INT_BYTES;
pub const INTERVAL_BYTES: usize = 3 * INT_BYTES;
pub const MASK_COUNT: usize = 3;
pub const INTERVAL_COUNT: usize = 12;
const RESERVED_MASKS: usize = 5;
const RESERVED_INTERVALS: usize = 9;
pub const HW_FLAGS: usize = 0;
pub const HW_MASKS: usize = HW_FLAGS + INT_BYTES;
pub const HW_INTERVALS: usize = HW_MASKS + (MASK_COUNT + RESERVED_MASKS) * MASK_BYTES;
pub const HW_RMASK: usize = HW_INTERVALS + (INTERVAL_COUNT + RESERVED_INTERVALS) * INTERVAL_BYTES;
pub const HW_CMASK: usize = HW_RMASK + INT_BYTES;
pub const HW_INFO: usize = HW_CMASK + INT_BYTES;
pub const HW_MSBITS: usize = HW_INFO + INT_BYTES;
pub const HW_RATE_NUM: usize = HW_MSBITS + INT_BYTES;
pub const HW_RATE_DEN: usize = HW_RATE_NUM + INT_BYTES;
pub const HW_FIFO_SIZE: usize = HW_RATE_DEN + INT_BYTES;
const HW_SYNC_BYTES: usize = 16;
const HW_RESERVED_BYTES: usize = 48;
pub const HW_PARAMS_BYTES: usize = HW_FIFO_SIZE + LONG_BYTES + HW_SYNC_BYTES + HW_RESERVED_BYTES;

/// snd_interval bitfield flags in their little-endian bit order.
pub const INTERVAL_OPEN_MIN: u32 = 1;
pub const INTERVAL_OPEN_MAX: u32 = 1 << 1;
pub const INTERVAL_INTEGER: u32 = 1 << 2;
pub const INTERVAL_EMPTY: u32 = 1 << 3;

// snd_pcm_sw_params (136 bytes), with the LP64 padding word before avail_min.
pub const SW_TSTAMP_MODE: usize = 0;
pub const SW_PERIOD_STEP: usize = SW_TSTAMP_MODE + INT_BYTES;
pub const SW_SLEEP_MIN: usize = SW_PERIOD_STEP + INT_BYTES;
pub const SW_AVAIL_MIN: usize = SW_SLEEP_MIN + 2 * INT_BYTES;
pub const SW_XFER_ALIGN: usize = SW_AVAIL_MIN + LONG_BYTES;
pub const SW_START_THRESHOLD: usize = SW_XFER_ALIGN + LONG_BYTES;
pub const SW_STOP_THRESHOLD: usize = SW_START_THRESHOLD + LONG_BYTES;
pub const SW_SILENCE_THRESHOLD: usize = SW_STOP_THRESHOLD + LONG_BYTES;
pub const SW_SILENCE_SIZE: usize = SW_SILENCE_THRESHOLD + LONG_BYTES;
pub const SW_BOUNDARY: usize = SW_SILENCE_SIZE + LONG_BYTES;
pub const SW_PROTO: usize = SW_BOUNDARY + LONG_BYTES;
pub const SW_TSTAMP_TYPE: usize = SW_PROTO + INT_BYTES;
const SW_RESERVED_BYTES: usize = 56;
pub const SW_PARAMS_BYTES: usize = SW_TSTAMP_TYPE + INT_BYTES + SW_RESERVED_BYTES;

// snd_pcm_status (152 bytes): timespecs are two LP64 longs after a padded state word.
pub const STATUS_STATE: usize = 0;
pub const STATUS_TRIGGER: usize = STATUS_STATE + LONG_BYTES;
pub const STATUS_TSTAMP: usize = STATUS_TRIGGER + TIMESPEC_BYTES;
pub const STATUS_APPL_PTR: usize = STATUS_TSTAMP + TIMESPEC_BYTES;
pub const STATUS_HW_PTR: usize = STATUS_APPL_PTR + LONG_BYTES;
pub const STATUS_DELAY: usize = STATUS_HW_PTR + LONG_BYTES;
pub const STATUS_AVAIL: usize = STATUS_DELAY + LONG_BYTES;
pub const STATUS_AVAIL_MAX: usize = STATUS_AVAIL + LONG_BYTES;
pub const STATUS_OVERRANGE: usize = STATUS_AVAIL_MAX + LONG_BYTES;
pub const STATUS_SUSPENDED_STATE: usize = STATUS_OVERRANGE + LONG_BYTES;
pub const STATUS_AUDIO_TSTAMP_DATA: usize = STATUS_SUSPENDED_STATE + INT_BYTES;
pub const STATUS_AUDIO_TSTAMP: usize = STATUS_AUDIO_TSTAMP_DATA + INT_BYTES;
pub const STATUS_DRIVER_TSTAMP: usize = STATUS_AUDIO_TSTAMP + TIMESPEC_BYTES;
pub const STATUS_ACCURACY: usize = STATUS_DRIVER_TSTAMP + TIMESPEC_BYTES;
const STATUS_RESERVED_BYTES: usize = 52 - 2 * TIMESPEC_BYTES;
pub const STATUS_BYTES: usize = STATUS_ACCURACY + INT_BYTES + STATUS_RESERVED_BYTES;

// snd_pcm_sync_ptr (136 bytes on LP64): flags, then 64-byte status and control unions.
const SYNC_UNION_BYTES: usize = 64;
pub const SYNC_FLAGS: usize = 0;
pub const SYNC_STATUS: usize = SYNC_FLAGS + LONG_BYTES;
pub const SYNC_STATE: usize = SYNC_STATUS;
pub const SYNC_HW_PTR: usize = SYNC_STATE + LONG_BYTES;
pub const SYNC_TSTAMP: usize = SYNC_HW_PTR + LONG_BYTES;
pub const SYNC_SUSPENDED_STATE: usize = SYNC_TSTAMP + TIMESPEC_BYTES;
pub const SYNC_AUDIO_TSTAMP: usize = SYNC_SUSPENDED_STATE + LONG_BYTES;
pub const SYNC_CONTROL: usize = SYNC_STATUS + SYNC_UNION_BYTES;
pub const SYNC_APPL_PTR: usize = SYNC_CONTROL;
pub const SYNC_AVAIL_MIN: usize = SYNC_APPL_PTR + LONG_BYTES;
pub const SYNC_PTR_BYTES: usize = SYNC_CONTROL + SYNC_UNION_BYTES;
pub const SYNC_PTR_HWSYNC: u32 = 1;
pub const SYNC_PTR_APPL: u32 = 1 << 1;
pub const SYNC_PTR_AVAIL_MIN: u32 = 1 << 2;

// snd_pcm_channel_info (24 bytes): the LP64 off_t sits after a padding word.
pub const CHANNEL_INFO_CHANNEL: usize = 0;
pub const CHANNEL_INFO_OFFSET: usize = CHANNEL_INFO_CHANNEL + LONG_BYTES;
pub const CHANNEL_INFO_FIRST: usize = CHANNEL_INFO_OFFSET + LONG_BYTES;
pub const CHANNEL_INFO_STEP: usize = CHANNEL_INFO_FIRST + INT_BYTES;
pub const CHANNEL_INFO_BYTES: usize = CHANNEL_INFO_STEP + INT_BYTES;

pub const PCM_PVERSION: u32 = ioc(IOC_READ, PCM_TYPE, 0x00, INT_BYTES);
pub const PCM_INFO: u32 = ioc(IOC_READ, PCM_TYPE, 0x01, PCM_INFO_BYTES);
pub const PCM_HW_REFINE: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x10, HW_PARAMS_BYTES);
pub const PCM_HW_PARAMS: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x11, HW_PARAMS_BYTES);
pub const PCM_SW_PARAMS: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x13, SW_PARAMS_BYTES);
pub const PCM_STATUS: u32 = ioc(IOC_READ, PCM_TYPE, 0x20, STATUS_BYTES);
pub const PCM_DELAY: u32 = ioc(IOC_READ, PCM_TYPE, 0x21, LONG_BYTES);
pub const PCM_SYNC_PTR: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x23, SYNC_PTR_BYTES);
pub const PCM_STATUS_EXT: u32 = ioc(IOC_READ | IOC_WRITE, PCM_TYPE, 0x24, STATUS_BYTES);
pub const PCM_CHANNEL_INFO: u32 = ioc(IOC_READ, PCM_TYPE, 0x32, CHANNEL_INFO_BYTES);
pub const PCM_PREPARE: u32 = ioc(IOC_NONE, PCM_TYPE, 0x40, 0);
pub const PCM_RESET: u32 = ioc(IOC_NONE, PCM_TYPE, 0x41, 0);
pub const PCM_START: u32 = ioc(IOC_NONE, PCM_TYPE, 0x42, 0);
pub const PCM_DROP: u32 = ioc(IOC_NONE, PCM_TYPE, 0x43, 0);
pub const PCM_DRAIN: u32 = ioc(IOC_NONE, PCM_TYPE, 0x44, 0);
pub const PCM_PAUSE: u32 = ioc(IOC_WRITE, PCM_TYPE, 0x45, INT_BYTES);
pub const PCM_REWIND: u32 = ioc(IOC_WRITE, PCM_TYPE, 0x46, LONG_BYTES);
pub const PCM_RESUME: u32 = ioc(IOC_NONE, PCM_TYPE, 0x47, 0);
pub const PCM_FORWARD: u32 = ioc(IOC_WRITE, PCM_TYPE, 0x49, LONG_BYTES);

/// Transfer pseudo-commands for logs and faults: the real WRITEI/READI/WRITEN/READN numbers
/// (the node trait carries these without their pointer-bearing records).
pub const PCM_WRITEI: u32 = ioc(IOC_WRITE, PCM_TYPE, 0x50, 3 * LONG_BYTES);
pub const PCM_READI: u32 = ioc(IOC_READ, PCM_TYPE, 0x51, 3 * LONG_BYTES);
pub const PCM_WRITEN: u32 = ioc(IOC_WRITE, PCM_TYPE, 0x52, 3 * LONG_BYTES);
pub const PCM_READN: u32 = ioc(IOC_READ, PCM_TYPE, 0x53, 3 * LONG_BYTES);

pub const PCM_STATE_OPEN: i32 = 0;
pub const PCM_STATE_SETUP: i32 = 1;
pub const PCM_STATE_PREPARED: i32 = 2;
pub const PCM_STATE_RUNNING: i32 = 3;
pub const PCM_STATE_XRUN: i32 = 4;
pub const PCM_STATE_DRAINING: i32 = 5;
pub const PCM_STATE_PAUSED: i32 = 6;
pub const PCM_STATE_SUSPENDED: i32 = 7;
pub const PCM_STATE_DISCONNECTED: i32 = 8;

pub const PCM_STREAM_PLAYBACK: i32 = 0;
pub const PCM_STREAM_CAPTURE: i32 = 1;

pub const PCM_ACCESS_MMAP_INTERLEAVED: u32 = 0;
pub const PCM_ACCESS_RW_INTERLEAVED: u32 = 3;
pub const PCM_ACCESS_RW_NONINTERLEAVED: u32 = 4;
pub const PCM_SUBFORMAT_STD: u32 = 0;

pub const PCM_FORMAT_S8: u32 = 0;
pub const PCM_FORMAT_U8: u32 = 1;
pub const PCM_FORMAT_S16_LE: u32 = 2;
pub const PCM_FORMAT_U16_BE: u32 = 5;
pub const PCM_FORMAT_S24_LE: u32 = 6;
pub const PCM_FORMAT_U24_BE: u32 = 9;
pub const PCM_FORMAT_S32_LE: u32 = 10;
pub const PCM_FORMAT_U32_BE: u32 = 13;
pub const PCM_FORMAT_FLOAT_LE: u32 = 14;
pub const PCM_FORMAT_FLOAT_BE: u32 = 15;
pub const PCM_FORMAT_FLOAT64_LE: u32 = 16;
pub const PCM_FORMAT_FLOAT64_BE: u32 = 17;
pub const PCM_FORMAT_S20_LE: u32 = 25;
pub const PCM_FORMAT_U20_BE: u32 = 28;
pub const PCM_FORMAT_S24_3LE: u32 = 32;
pub const PCM_FORMAT_U24_3BE: u32 = 35;
pub const PCM_FORMAT_S20_3LE: u32 = 36;
pub const PCM_FORMAT_U20_3BE: u32 = 39;
pub const PCM_FORMAT_S18_3LE: u32 = 40;
pub const PCM_FORMAT_U18_3BE: u32 = 43;
pub const PCM_FORMAT_LAST: u32 = 52;

pub const PCM_INFO_MMAP: u32 = 0x0000_0001;
pub const PCM_INFO_MMAP_VALID: u32 = 0x0000_0002;
pub const PCM_INFO_INTERLEAVED: u32 = 0x0000_0100;
pub const PCM_INFO_NONINTERLEAVED: u32 = 0x0000_0200;
pub const PCM_INFO_RESUME: u32 = 0x0004_0000;
pub const PCM_INFO_PAUSE: u32 = 0x0008_0000;
pub const PCM_INFO_NO_REWINDS: u32 = 0x2000_0000;
pub const PCM_INFO_DRAIN_TRIGGER: u32 = 0x4000_0000;
pub const PCM_INFO_FIFO_IN_FRAMES: u32 = 0x8000_0000;

pub const PCM_TSTAMP_ENABLE: i32 = 1;
pub const PCM_TSTAMP_TYPE_LAST: u32 = 2;
pub const PCM_AUDIO_TSTAMP_TYPE_COMPAT: u32 = 0;
pub const PCM_AUDIO_TSTAMP_TYPE_DEFAULT: u32 = 1;
pub const AUDIO_TSTAMP_TYPE_MASK: u32 = 0xf;
pub const AUDIO_TSTAMP_REPORT_SHIFT: u32 = 16;
pub const AUDIO_TSTAMP_REQUEST_MASK: u32 = 0xffff;

// snd_ctl_elem_id (64 bytes).
pub const ELEM_ID_NUMID: usize = 0;
pub const ELEM_ID_IFACE: usize = ELEM_ID_NUMID + INT_BYTES;
pub const ELEM_ID_DEVICE: usize = ELEM_ID_IFACE + INT_BYTES;
pub const ELEM_ID_SUBDEVICE: usize = ELEM_ID_DEVICE + INT_BYTES;
pub const ELEM_ID_NAME: usize = ELEM_ID_SUBDEVICE + INT_BYTES;
pub const ELEM_ID_NAME_BYTES: usize = 44;
pub const ELEM_ID_INDEX: usize = ELEM_ID_NAME + ELEM_ID_NAME_BYTES;
pub const ELEM_ID_BYTES: usize = ELEM_ID_INDEX + INT_BYTES;

// snd_ctl_card_info (376 bytes).
pub const CARD_INFO_CARD: usize = 0;
pub const CARD_INFO_ID: usize = CARD_INFO_CARD + 2 * INT_BYTES;
pub const CARD_INFO_ID_BYTES: usize = 16;
pub const CARD_INFO_DRIVER: usize = CARD_INFO_ID + CARD_INFO_ID_BYTES;
pub const CARD_INFO_DRIVER_BYTES: usize = 16;
pub const CARD_INFO_NAME: usize = CARD_INFO_DRIVER + CARD_INFO_DRIVER_BYTES;
pub const CARD_INFO_NAME_BYTES: usize = 32;
pub const CARD_INFO_LONGNAME: usize = CARD_INFO_NAME + CARD_INFO_NAME_BYTES;
pub const CARD_INFO_LONGNAME_BYTES: usize = 80;
const CARD_INFO_RESERVED_BYTES: usize = 16;
pub const CARD_INFO_MIXERNAME: usize =
    CARD_INFO_LONGNAME + CARD_INFO_LONGNAME_BYTES + CARD_INFO_RESERVED_BYTES;
pub const CARD_INFO_MIXERNAME_BYTES: usize = 80;
pub const CARD_INFO_COMPONENTS: usize = CARD_INFO_MIXERNAME + CARD_INFO_MIXERNAME_BYTES;
pub const CARD_INFO_COMPONENTS_BYTES: usize = 128;
pub const CARD_INFO_BYTES: usize = CARD_INFO_COMPONENTS + CARD_INFO_COMPONENTS_BYTES;

// snd_ctl_elem_list (80 bytes: 74 bytes of fields padded to pointer alignment).
pub const LIST_OFFSET: usize = 0;
pub const LIST_SPACE: usize = LIST_OFFSET + INT_BYTES;
pub const LIST_USED: usize = LIST_SPACE + INT_BYTES;
pub const LIST_COUNT: usize = LIST_USED + INT_BYTES;
pub const LIST_PIDS: usize = LIST_COUNT + INT_BYTES;
const LIST_RESERVED_BYTES: usize = 50;
pub const ELEM_LIST_BYTES: usize =
    (LIST_PIDS + LONG_BYTES + LIST_RESERVED_BYTES).div_ceil(LONG_BYTES) * LONG_BYTES;

// snd_ctl_elem_info (272 bytes): the value union is 128 bytes, aligned to a long.
pub const INFO_TYPE: usize = ELEM_ID_BYTES;
pub const INFO_ACCESS: usize = INFO_TYPE + INT_BYTES;
pub const INFO_COUNT: usize = INFO_ACCESS + INT_BYTES;
pub const INFO_OWNER: usize = INFO_COUNT + INT_BYTES;
pub const INFO_VALUE: usize = INFO_OWNER + INT_BYTES;
pub const INFO_INTEGER_MIN: usize = INFO_VALUE;
pub const INFO_INTEGER_MAX: usize = INFO_INTEGER_MIN + LONG_BYTES;
pub const INFO_INTEGER_STEP: usize = INFO_INTEGER_MAX + LONG_BYTES;
pub const INFO_ENUM_ITEMS: usize = INFO_VALUE;
pub const INFO_ENUM_ITEM: usize = INFO_ENUM_ITEMS + INT_BYTES;
pub const INFO_ENUM_NAME: usize = INFO_ENUM_ITEM + INT_BYTES;
pub const INFO_ENUM_NAME_BYTES: usize = 64;
const INFO_VALUE_BYTES: usize = 128;
const INFO_RESERVED_BYTES: usize = 64;
pub const ELEM_INFO_BYTES: usize = INFO_VALUE + INFO_VALUE_BYTES + INFO_RESERVED_BYTES;

// snd_ctl_elem_value (1224 bytes): indirect bitfield word, padding, 1024-byte union, reserved.
pub const VALUE_DATA: usize = ELEM_ID_BYTES + LONG_BYTES;
pub const VALUE_LONG_SLOTS: usize = 128;
const VALUE_UNION_BYTES: usize = VALUE_LONG_SLOTS * LONG_BYTES;
const VALUE_RESERVED_BYTES: usize = 128;
pub const ELEM_VALUE_BYTES: usize = VALUE_DATA + VALUE_UNION_BYTES + VALUE_RESERVED_BYTES;
/// struct snd_aes_iec958: status[24], subcode[147], pad, dig_subframe[4].
pub const IEC958_BYTES: usize = 24 + 147 + 1 + 4;

// snd_ctl_tlv header and snd_ctl_event (72 bytes).
pub const TLV_NUMID: usize = 0;
pub const TLV_LENGTH: usize = TLV_NUMID + INT_BYTES;
pub const TLV_HEADER_BYTES: usize = TLV_LENGTH + INT_BYTES;
pub const EVENT_TYPE: usize = 0;
pub const EVENT_MASK: usize = EVENT_TYPE + INT_BYTES;
pub const EVENT_ID: usize = EVENT_MASK + INT_BYTES;
pub const EVENT_BYTES: usize = EVENT_ID + ELEM_ID_BYTES;

pub const CTL_PVERSION: u32 = ioc(IOC_READ, CONTROL_TYPE, 0x00, INT_BYTES);
pub const CTL_CARD_INFO: u32 = ioc(IOC_READ, CONTROL_TYPE, 0x01, CARD_INFO_BYTES);
pub const CTL_ELEM_LIST: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x10, ELEM_LIST_BYTES);
pub const CTL_ELEM_INFO: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x11, ELEM_INFO_BYTES);
pub const CTL_ELEM_READ: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x12, ELEM_VALUE_BYTES);
pub const CTL_ELEM_WRITE: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x13, ELEM_VALUE_BYTES);
pub const CTL_ELEM_LOCK: u32 = ioc(IOC_WRITE, CONTROL_TYPE, 0x14, ELEM_ID_BYTES);
pub const CTL_ELEM_UNLOCK: u32 = ioc(IOC_WRITE, CONTROL_TYPE, 0x15, ELEM_ID_BYTES);
pub const CTL_SUBSCRIBE_EVENTS: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x16, INT_BYTES);
pub const CTL_TLV_READ: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x1a, TLV_HEADER_BYTES);
pub const CTL_PCM_NEXT_DEVICE: u32 = ioc(IOC_READ, CONTROL_TYPE, 0x30, INT_BYTES);
pub const CTL_PCM_INFO: u32 = ioc(IOC_READ | IOC_WRITE, CONTROL_TYPE, 0x31, PCM_INFO_BYTES);
/// Event read pseudo-command used only in control call logs and fault tables.
pub const CTL_READ_EVENTS: u32 = ioc(IOC_READ, CONTROL_TYPE, 0xff, EVENT_BYTES);

pub const IFACE_CARD: i32 = 0;
pub const IFACE_MIXER: i32 = 2;
pub const IFACE_PCM: i32 = 3;
pub const ELEM_TYPE_BOOLEAN: i32 = 1;
pub const ELEM_TYPE_INTEGER: i32 = 2;
pub const ELEM_TYPE_ENUMERATED: i32 = 3;
pub const ELEM_TYPE_BYTES: i32 = 4;
pub const ELEM_TYPE_IEC958: i32 = 5;
pub const ELEM_TYPE_INTEGER64: i32 = 6;
pub const ACCESS_READ: u32 = 1;
pub const ACCESS_WRITE: u32 = 1 << 1;
pub const ACCESS_VOLATILE: u32 = 1 << 2;
pub const ACCESS_TLV_READ: u32 = 1 << 4;
pub const ACCESS_INACTIVE: u32 = 1 << 8;
pub const ACCESS_LOCK: u32 = 1 << 9;
pub const ACCESS_OWNER: u32 = 1 << 10;
pub const ACCESS_TLV_CALLBACK: u32 = 1 << 28;
pub const EVENT_ELEM: i32 = 0;
pub const EVENT_MASK_VALUE: u32 = 1;
pub const EVENT_MASK_INFO: u32 = 1 << 1;
pub const EVENT_MASK_ADD: u32 = 1 << 2;
pub const EVENT_MASK_TLV: u32 = 1 << 3;
pub const EVENT_MASK_REMOVE: u32 = u32::MAX;

/// sound/tlv.h types and the channel-map position values the fake publishes.
pub const TLV_CONTAINER: u32 = 0;
pub const TLV_DB_SCALE: u32 = 1;
pub const TLV_DB_LINEAR: u32 = 2;
pub const TLV_DB_RANGE: u32 = 3;
pub const TLV_DB_MINMAX: u32 = 4;
pub const TLV_DB_MINMAX_MUTE: u32 = 5;
pub const TLV_CHMAP_FIXED: u32 = 0x101;
pub const TLV_DB_SCALE_MUTE: u32 = 0x10000;
pub const CHMAP_POSITION_LAST: i64 = 36;

/// Linux asm-generic/errno values the fake returns.
pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const EINTR: i32 = 4;
pub const ENXIO: i32 = 6;
pub const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EBUSY: i32 = 16;
pub const ENODEV: i32 = 19;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;
pub const EPIPE: i32 = 32;
pub const ENOSYS: i32 = 38;
pub const EBADFD: i32 = 77;
pub const ESTRPIPE: i32 = 86;

// Totals asound.h implies for x86-64 LP64; a layout drift fails the build.
const _: () = {
    assert!(PCM_INFO_BYTES == 288);
    assert!(HW_PARAMS_BYTES == 608);
    assert!(HW_FIFO_SIZE % LONG_BYTES == 0);
    assert!(SW_PARAMS_BYTES == 136);
    assert!(STATUS_BYTES == 152);
    assert!(SYNC_PTR_BYTES == 136);
    assert!(CHANNEL_INFO_BYTES == 24);
    assert!(ELEM_ID_BYTES == 64);
    assert!(CARD_INFO_BYTES == 376);
    assert!(ELEM_LIST_BYTES == 80);
    assert!(ELEM_INFO_BYTES == 272);
    assert!(INFO_VALUE % LONG_BYTES == 0);
    assert!(ELEM_VALUE_BYTES == 1224);
    assert!(EVENT_BYTES == 72);
    assert!(IEC958_BYTES <= VALUE_UNION_BYTES);
};

pub fn get_u32(record: &[u8], offset: usize) -> u32 {
    let mut bytes = [0; INT_BYTES];
    bytes.copy_from_slice(&record[offset..offset + INT_BYTES]);
    u32::from_ne_bytes(bytes)
}

pub fn get_i32(record: &[u8], offset: usize) -> i32 {
    get_u32(record, offset) as i32
}

pub fn put_u32(record: &mut [u8], offset: usize, value: u32) {
    record[offset..offset + INT_BYTES].copy_from_slice(&value.to_ne_bytes());
}

pub fn put_i32(record: &mut [u8], offset: usize, value: i32) {
    put_u32(record, offset, value as u32);
}

pub fn get_u64(record: &[u8], offset: usize) -> u64 {
    let mut bytes = [0; LONG_BYTES];
    bytes.copy_from_slice(&record[offset..offset + LONG_BYTES]);
    u64::from_ne_bytes(bytes)
}

pub fn get_i64(record: &[u8], offset: usize) -> i64 {
    get_u64(record, offset) as i64
}

pub fn put_u64(record: &mut [u8], offset: usize, value: u64) {
    record[offset..offset + LONG_BYTES].copy_from_slice(&value.to_ne_bytes());
}

pub fn put_i64(record: &mut [u8], offset: usize, value: i64) {
    put_u64(record, offset, value as u64);
}

/// Copy text into a fixed field, truncated to leave its NUL terminator, and zero the rest.
pub fn put_text(record: &mut [u8], offset: usize, capacity: usize, text: &str) {
    let field = &mut record[offset..offset + capacity];
    field.fill(0);
    let length = text.len().min(capacity - 1);
    field[..length].copy_from_slice(&text.as_bytes()[..length]);
}

/// Field bytes up to the first NUL.
pub fn get_text(record: &[u8], offset: usize, capacity: usize) -> Vec<u8> {
    let field = &record[offset..offset + capacity];
    let end = field.iter().position(|byte| *byte == 0).unwrap_or(capacity);
    field[..end].to_vec()
}

/// Encode one timespec as two native longs.
pub fn put_timespec(record: &mut [u8], offset: usize, nanoseconds: u64) {
    put_u64(record, offset, nanoseconds / NANOSECONDS_PER_SECOND);
    put_u64(
        record,
        offset + LONG_BYTES,
        nanoseconds % NANOSECONDS_PER_SECOND,
    );
}

pub const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
