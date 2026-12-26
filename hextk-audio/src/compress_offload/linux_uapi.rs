//! Module: hextk_audio::compress_offload::linux_uapi
//! Purpose: Isolate Linux ALSA compress offload UAPI structs, ioctls, and poll/write syscalls.
//! Created: 2026-12-26
//! Architecture: Private unsafe leaf module matching linux/include/uapi/sound/compress_offload.h
//! and compress_params.h (protocol 0.4.1). All unsafe FFI calls stay strictly inside this file.

#![allow(unsafe_code)]

use std::ffi::{c_int, c_ulong, c_void};
use std::io;
use std::mem::size_of;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use std::fs::{File, OpenOptions};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(target_os = "linux")]
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};

pub const MAX_NUM_CODECS: usize = 32;
pub const MAX_NUM_CODEC_DESCRIPTORS: usize = 32;
pub const MAX_NUM_BITRATES: usize = 32;
pub const MAX_NUM_SAMPLE_RATES: usize = 32;

/// Linux ALSA compress offload UAPI protocol version 0.4.1.
pub const SNDRV_COMPRESS_VERSION: u32 = (0 << 16) | (4 << 8) | 1;

pub const SND_AUDIOCODEC_PCM: u32 = 0x0000_0001;
pub const SND_AUDIOCODEC_MP3: u32 = 0x0000_0002;
pub const SND_AUDIOCODEC_AAC: u32 = 0x0000_0006;
pub const SND_AUDIOCODEC_VORBIS: u32 = 0x0000_0009;
pub const SND_AUDIOCODEC_FLAC: u32 = 0x0000_000A;
pub const SND_AUDIOCODEC_ALAC: u32 = 0x0000_000F;
pub const SND_AUDIOCODEC_OPUS_RAW: u32 = 0x0000_0011;

pub const SND_COMPRESS_PLAYBACK: u32 = 0;
pub const SND_COMPRESS_CAPTURE: u32 = 1;
pub const SND_COMPRESS_ACCEL: u32 = 2;

pub const SNDRV_COMPRESS_ENCODER_PADDING: u32 = 1;
pub const SNDRV_COMPRESS_ENCODER_DELAY: u32 = 2;

const IOC_NRBITS: u32 = 8;
const IOC_TYPEBITS: u32 = 8;
const IOC_SIZEBITS: u32 = 14;
const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = IOC_NRSHIFT + IOC_NRBITS;
const IOC_SIZESHIFT: u32 = IOC_TYPESHIFT + IOC_TYPEBITS;
const IOC_DIRSHIFT: u32 = IOC_SIZESHIFT + IOC_SIZEBITS;
const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;
const COMPRESS_IOC_MAGIC: u8 = b'C';

const fn ioc(dir: u32, kind: u8, nr: u8, size: usize) -> u32 {
    (dir << IOC_DIRSHIFT)
        | ((kind as u32) << IOC_TYPESHIFT)
        | ((nr as u32) << IOC_NRSHIFT)
        | ((size as u32) << IOC_SIZESHIFT)
}

const fn io_none(nr: u8) -> u32 {
    ioc(IOC_NONE, COMPRESS_IOC_MAGIC, nr, 0)
}

const fn io_read<T>(nr: u8) -> u32 {
    ioc(IOC_READ, COMPRESS_IOC_MAGIC, nr, size_of::<T>())
}

const fn io_write<T>(nr: u8) -> u32 {
    ioc(IOC_WRITE, COMPRESS_IOC_MAGIC, nr, size_of::<T>())
}

const fn io_read_write<T>(nr: u8) -> u32 {
    ioc(IOC_READ | IOC_WRITE, COMPRESS_IOC_MAGIC, nr, size_of::<T>())
}

/// Mirror of Linux UAPI struct snd_compressed_buffer.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndCompressedBuffer {
    pub fragment_size: u32,
    pub fragments: u32,
}

/// Mirror of Linux UAPI union snd_codec_options (64 bytes, 4-byte aligned).
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SndCodecOptions {
    pub raw_words: [u32; 16],
}

impl Default for SndCodecOptions {
    fn default() -> Self {
        Self { raw_words: [0; 16] }
    }
}

/// Mirror of Linux UAPI struct snd_codec.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndCodec {
    pub id: u32,
    pub ch_in: u32,
    pub ch_out: u32,
    pub sample_rate: u32,
    pub bit_rate: u32,
    pub rate_control: u32,
    pub profile: u32,
    pub level: u32,
    pub ch_mode: u32,
    pub format: u32,
    pub align: u32,
    pub options: SndCodecOptions,
    pub pcm_format: u32,
    pub reserved: [u32; 2],
}

/// Mirror of Linux UAPI struct snd_compr_params.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprParams {
    pub buffer: SndCompressedBuffer,
    pub codec: SndCodec,
    pub no_wake_mode: u8,
}

/// Mirror of Linux UAPI struct snd_compr_tstamp.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprTstamp {
    pub byte_offset: u32,
    pub copied_total: u32,
    pub pcm_frames: u32,
    pub pcm_io_frames: u32,
    pub sampling_rate: u32,
}

/// Mirror of Linux UAPI struct snd_compr_tstamp64.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprTstamp64 {
    pub byte_offset: u32,
    pub copied_total: u64,
    pub pcm_frames: u64,
    pub pcm_io_frames: u64,
    pub sampling_rate: u32,
}

/// Mirror of Linux UAPI struct snd_compr_avail.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprAvail {
    pub avail: u64,
    pub tstamp: SndComprTstamp,
}

/// Mirror of Linux UAPI struct snd_compr_avail64.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprAvail64 {
    pub avail: u64,
    pub tstamp: SndComprTstamp64,
}

/// Mirror of Linux UAPI struct snd_compr_caps.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SndComprCaps {
    pub num_codecs: u32,
    pub direction: u32,
    pub min_fragment_size: u32,
    pub max_fragment_size: u32,
    pub min_fragments: u32,
    pub max_fragments: u32,
    pub codecs: [u32; MAX_NUM_CODECS],
    pub reserved: [u32; 11],
}

impl Default for SndComprCaps {
    fn default() -> Self {
        Self {
            num_codecs: 0,
            direction: SND_COMPRESS_PLAYBACK,
            min_fragment_size: 0,
            max_fragment_size: 0,
            min_fragments: 0,
            max_fragments: 0,
            codecs: [0; MAX_NUM_CODECS],
            reserved: [0; 11],
        }
    }
}

/// Mirror of Linux UAPI struct snd_codec_desc.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SndCodecDesc {
    pub max_ch: u32,
    pub sample_rates: [u32; MAX_NUM_SAMPLE_RATES],
    pub num_sample_rates: u32,
    pub bit_rate: [u32; MAX_NUM_BITRATES],
    pub num_bitrates: u32,
    pub rate_control: u32,
    pub profiles: u32,
    pub modes: u32,
    pub formats: u32,
    pub min_buffer: u32,
    pub pcm_formats: u32,
    pub u_space: [u32; 6],
    pub reserved: [u32; 8],
}

impl Default for SndCodecDesc {
    fn default() -> Self {
        Self {
            max_ch: 0,
            sample_rates: [0; MAX_NUM_SAMPLE_RATES],
            num_sample_rates: 0,
            bit_rate: [0; MAX_NUM_BITRATES],
            num_bitrates: 0,
            rate_control: 0,
            profiles: 0,
            modes: 0,
            formats: 0,
            min_buffer: 0,
            pcm_formats: 0,
            u_space: [0; 6],
            reserved: [0; 8],
        }
    }
}

/// Mirror of Linux UAPI struct snd_compr_codec_caps.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SndComprCodecCaps {
    pub codec: u32,
    pub num_descriptors: u32,
    pub descriptor: [SndCodecDesc; MAX_NUM_CODEC_DESCRIPTORS],
}

impl Default for SndComprCodecCaps {
    fn default() -> Self {
        Self {
            codec: 0,
            num_descriptors: 0,
            descriptor: [SndCodecDesc::default(); MAX_NUM_CODEC_DESCRIPTORS],
        }
    }
}

/// Mirror of Linux UAPI struct snd_compr_metadata.
#[repr(C, packed(4))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SndComprMetadata {
    pub key: u32,
    pub value: [u32; 8],
}

pub const SNDRV_COMPRESS_IOCTL_VERSION: u32 = io_read::<c_int>(0x00);
pub const SNDRV_COMPRESS_GET_CAPS: u32 = io_read_write::<SndComprCaps>(0x10);
pub const SNDRV_COMPRESS_GET_CODEC_CAPS: u32 = io_read_write::<SndComprCodecCaps>(0x11);
pub const SNDRV_COMPRESS_SET_PARAMS: u32 = io_write::<SndComprParams>(0x12);
pub const SNDRV_COMPRESS_GET_PARAMS: u32 = io_read::<SndCodec>(0x13);
pub const SNDRV_COMPRESS_SET_METADATA: u32 = io_write::<SndComprMetadata>(0x14);
pub const SNDRV_COMPRESS_GET_METADATA: u32 = io_read_write::<SndComprMetadata>(0x15);
pub const SNDRV_COMPRESS_TSTAMP: u32 = io_read::<SndComprTstamp>(0x20);
pub const SNDRV_COMPRESS_AVAIL: u32 = io_read::<SndComprAvail>(0x21);
pub const SNDRV_COMPRESS_TSTAMP64: u32 = io_read::<SndComprTstamp64>(0x22);
pub const SNDRV_COMPRESS_AVAIL64: u32 = io_read::<SndComprAvail64>(0x23);
pub const SNDRV_COMPRESS_PAUSE: u32 = io_none(0x30);
pub const SNDRV_COMPRESS_RESUME: u32 = io_none(0x31);
pub const SNDRV_COMPRESS_START: u32 = io_none(0x32);
pub const SNDRV_COMPRESS_STOP: u32 = io_none(0x33);
pub const SNDRV_COMPRESS_DRAIN: u32 = io_none(0x34);
pub const SNDRV_COMPRESS_NEXT_TRACK: u32 = io_none(0x35);
pub const SNDRV_COMPRESS_PARTIAL_DRAIN: u32 = io_none(0x36);

// Compile-time kernel ABI guards verified against Linux sound/compress_offload.h.
const _: () = assert!(size_of::<SndCompressedBuffer>() == 8);
const _: () = assert!(size_of::<SndCodecOptions>() == 64);
const _: () = assert!(size_of::<SndCodec>() == 120);
const _: () = assert!(size_of::<SndComprParams>() == 132);
const _: () = assert!(size_of::<SndComprTstamp>() == 20);
const _: () = assert!(size_of::<SndComprTstamp64>() == 32);
const _: () = assert!(size_of::<SndComprAvail>() == 28);
const _: () = assert!(size_of::<SndComprAvail64>() == 40);
const _: () = assert!(size_of::<SndComprCaps>() == 196);
const _: () = assert!(size_of::<SndCodecDesc>() == 348);
const _: () = assert!(size_of::<SndComprCodecCaps>() == 11_144);
const _: () = assert!(size_of::<SndComprMetadata>() == 36);

const _: () = assert!(SNDRV_COMPRESS_IOCTL_VERSION == 0x8004_4300);
const _: () = assert!(SNDRV_COMPRESS_GET_CAPS == 0xc0c4_4310);
const _: () = assert!(SNDRV_COMPRESS_GET_CODEC_CAPS == 0xeb88_4311);
const _: () = assert!(SNDRV_COMPRESS_SET_PARAMS == 0x4084_4312);
const _: () = assert!(SNDRV_COMPRESS_GET_PARAMS == 0x8078_4313);
const _: () = assert!(SNDRV_COMPRESS_SET_METADATA == 0x4024_4314);
const _: () = assert!(SNDRV_COMPRESS_GET_METADATA == 0xc024_4315);
const _: () = assert!(SNDRV_COMPRESS_TSTAMP == 0x8014_4320);
const _: () = assert!(SNDRV_COMPRESS_AVAIL == 0x801c_4321);
const _: () = assert!(SNDRV_COMPRESS_TSTAMP64 == 0x8020_4322);
const _: () = assert!(SNDRV_COMPRESS_AVAIL64 == 0x8028_4323);
const _: () = assert!(SNDRV_COMPRESS_PAUSE == 0x0000_4330);
const _: () = assert!(SNDRV_COMPRESS_RESUME == 0x0000_4331);
const _: () = assert!(SNDRV_COMPRESS_START == 0x0000_4332);
const _: () = assert!(SNDRV_COMPRESS_STOP == 0x0000_4333);
const _: () = assert!(SNDRV_COMPRESS_DRAIN == 0x0000_4334);
const _: () = assert!(SNDRV_COMPRESS_NEXT_TRACK == 0x0000_4335);
const _: () = assert!(SNDRV_COMPRESS_PARTIAL_DRAIN == 0x0000_4336);

/// Summary of verified Linux ALSA compress UAPI struct sizes for runtime diagnostics and tests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompressUapiLayout {
    pub protocol_version: u32,
    pub snd_compressed_buffer: usize,
    pub snd_codec_options: usize,
    pub snd_codec: usize,
    pub snd_compr_params: usize,
    pub snd_compr_tstamp: usize,
    pub snd_compr_tstamp64: usize,
    pub snd_compr_avail: usize,
    pub snd_compr_avail64: usize,
    pub snd_compr_caps: usize,
    pub snd_codec_desc: usize,
    pub snd_compr_codec_caps: usize,
    pub snd_compr_metadata: usize,
}

pub const fn uapi_layout() -> CompressUapiLayout {
    CompressUapiLayout {
        protocol_version: SNDRV_COMPRESS_VERSION,
        snd_compressed_buffer: size_of::<SndCompressedBuffer>(),
        snd_codec_options: size_of::<SndCodecOptions>(),
        snd_codec: size_of::<SndCodec>(),
        snd_compr_params: size_of::<SndComprParams>(),
        snd_compr_tstamp: size_of::<SndComprTstamp>(),
        snd_compr_tstamp64: size_of::<SndComprTstamp64>(),
        snd_compr_avail: size_of::<SndComprAvail>(),
        snd_compr_avail64: size_of::<SndComprAvail64>(),
        snd_compr_caps: size_of::<SndComprCaps>(),
        snd_codec_desc: size_of::<SndCodecDesc>(),
        snd_compr_codec_caps: size_of::<SndComprCodecCaps>(),
        snd_compr_metadata: size_of::<SndComprMetadata>(),
    }
}

/// Result of polling a Linux compress device fd for write readiness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativePollOutcome {
    Writable,
    Timeout,
    HungUp,
    Error,
}

#[cfg(target_os = "linux")]
const O_NONBLOCK: i32 = 0o4000;
#[cfg(target_os = "linux")]
const O_CLOEXEC: i32 = 0o2000000;
#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(target_os = "linux")]
const POLLOUT: i16 = 0x0004;
#[cfg(target_os = "linux")]
const POLLERR: i16 = 0x0008;
#[cfg(target_os = "linux")]
const POLLHUP: i16 = 0x0010;
#[cfg(target_os = "linux")]
const POLLNVAL: i16 = 0x0020;

#[cfg(target_os = "linux")]
#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
}

/// Safe wrapper over an opened Linux /dev/snd/comprC{card}D{device} character device.
pub struct LinuxCompressDevice {
    #[cfg(target_os = "linux")]
    file: File,
    path: PathBuf,
}

impl LinuxCompressDevice {
    pub fn open_path(path: &Path) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(O_NONBLOCK | O_CLOEXEC | O_NOFOLLOW)
                .open(path)?;
            let meta = file.metadata()?;
            if !meta.file_type().is_char_device() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "compress node is not a character device",
                ));
            }
            Ok(Self {
                file,
                path: path.to_path_buf(),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = path;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "ALSA compress offload is only available on Linux",
            ))
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(target_os = "linux")]
    fn ioctl_arg<T>(&self, request: u32, arg: *mut T) -> io::Result<()> {
        let rc = unsafe { ioctl(self.file.as_raw_fd(), c_ulong::from(request), arg as *mut c_void) };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(target_os = "linux")]
    fn ioctl_no_arg(&self, request: u32) -> io::Result<()> {
        let rc = unsafe { ioctl(self.file.as_raw_fd(), c_ulong::from(request)) };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn get_version(&self) -> io::Result<u32> {
        #[cfg(target_os = "linux")]
        {
            let mut ver: c_int = 0;
            self.ioctl_arg(SNDRV_COMPRESS_IOCTL_VERSION, &mut ver)?;
            Ok(ver as u32)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn get_caps(&self) -> io::Result<SndComprCaps> {
        #[cfg(target_os = "linux")]
        {
            let mut caps = SndComprCaps::default();
            self.ioctl_arg(SNDRV_COMPRESS_GET_CAPS, &mut caps)?;
            Ok(caps)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn get_codec_caps(&self, codec_id: u32) -> io::Result<Box<SndComprCodecCaps>> {
        #[cfg(target_os = "linux")]
        {
            let mut caps = Box::new(SndComprCodecCaps::default());
            caps.codec = codec_id;
            self.ioctl_arg(SNDRV_COMPRESS_GET_CODEC_CAPS, caps.as_mut())?;
            Ok(caps)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = codec_id;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn set_params(&self, params: &SndComprParams) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut copy = *params;
            self.ioctl_arg(SNDRV_COMPRESS_SET_PARAMS, &mut copy)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = params;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn get_params(&self) -> io::Result<SndCodec> {
        #[cfg(target_os = "linux")]
        {
            let mut codec = SndCodec::default();
            self.ioctl_arg(SNDRV_COMPRESS_GET_PARAMS, &mut codec)?;
            Ok(codec)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn set_metadata(&self, metadata: &SndComprMetadata) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            let mut copy = *metadata;
            self.ioctl_arg(SNDRV_COMPRESS_SET_METADATA, &mut copy)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = metadata;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn get_metadata(&self, key: u32) -> io::Result<SndComprMetadata> {
        #[cfg(target_os = "linux")]
        {
            let mut meta = SndComprMetadata { key, value: [0; 8] };
            self.ioctl_arg(SNDRV_COMPRESS_GET_METADATA, &mut meta)?;
            Ok(meta)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = key;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn tstamp(&self) -> io::Result<SndComprTstamp64> {
        #[cfg(target_os = "linux")]
        {
            let mut ts64 = SndComprTstamp64::default();
            if self.ioctl_arg(SNDRV_COMPRESS_TSTAMP64, &mut ts64).is_ok() {
                return Ok(ts64);
            }
            let mut ts32 = SndComprTstamp::default();
            self.ioctl_arg(SNDRV_COMPRESS_TSTAMP, &mut ts32)?;
            Ok(SndComprTstamp64 {
                byte_offset: ts32.byte_offset,
                copied_total: u64::from(ts32.copied_total),
                pcm_frames: u64::from(ts32.pcm_frames),
                pcm_io_frames: u64::from(ts32.pcm_io_frames),
                sampling_rate: ts32.sampling_rate,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn avail(&self) -> io::Result<SndComprAvail64> {
        #[cfg(target_os = "linux")]
        {
            let mut av64 = SndComprAvail64::default();
            if self.ioctl_arg(SNDRV_COMPRESS_AVAIL64, &mut av64).is_ok() {
                return Ok(av64);
            }
            let mut av32 = SndComprAvail::default();
            self.ioctl_arg(SNDRV_COMPRESS_AVAIL, &mut av32)?;
            let tstamp = av32.tstamp;
            Ok(SndComprAvail64 {
                avail: av32.avail,
                tstamp: SndComprTstamp64 {
                    byte_offset: tstamp.byte_offset,
                    copied_total: u64::from(tstamp.copied_total),
                    pcm_frames: u64::from(tstamp.pcm_frames),
                    pcm_io_frames: u64::from(tstamp.pcm_io_frames),
                    sampling_rate: tstamp.sampling_rate,
                },
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn write_nonblocking(&self, data: &[u8]) -> io::Result<usize> {
        #[cfg(target_os = "linux")]
        {
            if data.is_empty() {
                return Ok(0);
            }
            let n = unsafe {
                write(
                    self.file.as_raw_fd(),
                    data.as_ptr() as *const c_void,
                    data.len(),
                )
            };
            if n < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = data;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn poll_writable(&self, timeout_ms: i32) -> io::Result<NativePollOutcome> {
        #[cfg(target_os = "linux")]
        {
            let mut pfd = PollFd {
                fd: self.file.as_raw_fd(),
                events: POLLOUT,
                revents: 0,
            };
            loop {
                let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
                if rc < 0 {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(err);
                }
                if rc == 0 {
                    return Ok(NativePollOutcome::Timeout);
                }
                if (pfd.revents & POLLHUP) != 0 {
                    return Ok(NativePollOutcome::HungUp);
                }
                if (pfd.revents & (POLLERR | POLLNVAL)) != 0 {
                    return Ok(NativePollOutcome::Error);
                }
                if (pfd.revents & POLLOUT) != 0 {
                    return Ok(NativePollOutcome::Writable);
                }
                return Ok(NativePollOutcome::Timeout);
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = timeout_ms;
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn start(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_START)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn stop(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_STOP)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn pause(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_PAUSE)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn resume(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_RESUME)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn drain(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_DRAIN)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn next_track(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_NEXT_TRACK)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }

    pub fn partial_drain(&self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.ioctl_no_arg(SNDRV_COMPRESS_PARTIAL_DRAIN)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(io::Error::new(io::ErrorKind::Unsupported, "linux only"))
        }
    }
}
