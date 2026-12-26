//! Module: hextk_audio::openal_bridge
//! Purpose: Optional dynamic OpenAL 1.1 + ALC_SOFT_HRTF + AL_EXT_EFX acceleration bridge.
//! Created: 2026-12-26
//! Architecture: Safe outer module defines OpenAL constants, capability probing, bridge trait,
//! and deterministic MockOpenAlBridge under deny(unsafe_code). All dynamic library loading
//! (libopenal.so.1 / OpenAL32.dll) stays strictly isolated in the private native_openal leaf.

#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;

/// OpenAL 1.1 standard distance model tokens.
pub const AL_INVERSE_DISTANCE: i32 = 0xD001;
pub const AL_INVERSE_DISTANCE_CLAMPED: i32 = 0xD002;
pub const AL_LINEAR_DISTANCE: i32 = 0xD003;
pub const AL_LINEAR_DISTANCE_CLAMPED: i32 = 0xD004;
pub const AL_EXPONENT_DISTANCE: i32 = 0xD005;
pub const AL_EXPONENT_DISTANCE_CLAMPED: i32 = 0xD006;

/// OpenAL 1.1 listener and source property tokens.
pub const AL_POSITION: i32 = 0x1004;
pub const AL_VELOCITY: i32 = 0x1006;
pub const AL_ORIENTATION: i32 = 0x100F;
pub const AL_GAIN: i32 = 0x100A;
pub const AL_DIRECTION: i32 = 0x1005;
pub const AL_CONE_INNER_ANGLE: i32 = 0x1001;
pub const AL_CONE_OUTER_ANGLE: i32 = 0x1002;
pub const AL_CONE_OUTER_GAIN: i32 = 0x1022;
pub const AL_REFERENCE_DISTANCE: i32 = 0x1020;
pub const AL_ROLLOFF_FACTOR: i32 = 0x1021;
pub const AL_MAX_DISTANCE: i32 = 0x1023;
pub const AL_DOPPLER_FACTOR: i32 = 0xC000;
pub const AL_SPEED_OF_SOUND: i32 = 0xC003;

/// ALC_SOFT_HRTF extension tokens (OpenAL-Soft binaural hardware/DSP acceleration).
pub const ALC_HRTF_SOFT: i32 = 0x1992;
pub const ALC_HRTF_STATUS_SOFT: i32 = 0x1993;
pub const ALC_HRTF_DISABLED_SOFT: i32 = 0;
pub const ALC_HRTF_ENABLED_SOFT: i32 = 1;
pub const ALC_HRTF_DENIED_SOFT: i32 = 2;
pub const ALC_MONO_SOURCES: i32 = 0x1010;
pub const ALC_STEREO_SOURCES: i32 = 0x1011;

/// AL_EXT_EFX extension tokens for hardware/OpenAL-Soft reverb and air absorption.
pub const AL_AIR_ABSORPTION_FACTOR: i32 = 0x20007;
pub const AL_AUXILIARY_SEND_FILTER: i32 = 0x20006;
pub const AL_EFFECT_REVERB: i32 = 0x0001;

/// Probed capabilities of the host OpenAL runtime library.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OpenAlCaps {
    pub library_loaded: bool,
    pub library_path: Option<String>,
    pub hrtf_soft_supported: bool,
    pub hrtf_enabled: bool,
    pub efx_supported: bool,
    pub max_mono_sources: u32,
    pub max_stereo_sources: u32,
}

/// Errors reported by the dynamic OpenAL bridge.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OpenAlBridgeError {
    LibraryNotFound,
    DeviceOpenFailed,
    ContextCreateFailed,
    Disconnected,
    InvalidSource(u32),
}

impl fmt::Display for OpenAlBridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibraryNotFound => f.write_str("OpenAL shared library not found on host"),
            Self::DeviceOpenFailed => f.write_str("OpenAL alcOpenDevice returned null"),
            Self::ContextCreateFailed => f.write_str("OpenAL alcCreateContext returned null"),
            Self::Disconnected => f.write_str("OpenAL audio device disconnected"),
            Self::InvalidSource(id) => write!(f, "OpenAL source id {id} not registered"),
        }
    }
}

impl std::error::Error for OpenAlBridgeError {}

/// Snapshot of listener state synchronized into OpenAL.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenAlListenerState {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    pub master_gain: f32,
    pub doppler_factor: f32,
    pub speed_of_sound: f32,
    pub distance_model: i32,
}

/// Snapshot of one 3D source synchronized into OpenAL + AL_EXT_EFX.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenAlSourceState {
    pub source_id: u32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub direction: [f32; 3],
    pub gain: f32,
    pub reference_distance: f32,
    pub max_distance: f32,
    pub rolloff_factor: f32,
    pub cone_inner_deg: f32,
    pub cone_outer_deg: f32,
    pub cone_outer_gain: f32,
    pub air_absorption_factor: f32,
    pub reverb_send: f32,
}

/// Abstract OpenAL bridge implemented by NativeOpenAlBridge and MockOpenAlBridge.
pub trait OpenAlBridgeBackend: Send {
    fn caps(&self) -> OpenAlCaps;
    fn sync_listener(&mut self, listener: &OpenAlListenerState) -> Result<(), OpenAlBridgeError>;
    fn sync_source(&mut self, source: &OpenAlSourceState) -> Result<(), OpenAlBridgeError>;
    fn remove_source(&mut self, source_id: u32) -> Result<(), OpenAlBridgeError>;
    fn set_hrtf_enabled(&mut self, enabled: bool) -> Result<bool, OpenAlBridgeError>;
}

/// Deterministic offline OpenAL-Soft + EFX simulator for CI and cross-platform tests.
#[derive(Clone, Debug)]
pub struct MockOpenAlBridge {
    pub caps: OpenAlCaps,
    pub listener: Option<OpenAlListenerState>,
    pub sources: BTreeMap<u32, OpenAlSourceState>,
    pub listener_sync_count: u64,
    pub source_sync_count: u64,
    pub disconnected: bool,
}

impl Default for MockOpenAlBridge {
    fn default() -> Self {
        Self::new_with_hrtf_and_efx()
    }
}

impl MockOpenAlBridge {
    pub fn new_with_hrtf_and_efx() -> Self {
        Self {
            caps: OpenAlCaps {
                library_loaded: true,
                library_path: Some("mock://libopenal.so.1".to_owned()),
                hrtf_soft_supported: true,
                hrtf_enabled: true,
                efx_supported: true,
                max_mono_sources: 255,
                max_stereo_sources: 1,
            },
            listener: None,
            sources: BTreeMap::new(),
            listener_sync_count: 0,
            source_sync_count: 0,
            disconnected: false,
        }
    }
}

impl OpenAlBridgeBackend for MockOpenAlBridge {
    fn caps(&self) -> OpenAlCaps {
        self.caps.clone()
    }

    fn sync_listener(&mut self, listener: &OpenAlListenerState) -> Result<(), OpenAlBridgeError> {
        if self.disconnected {
            return Err(OpenAlBridgeError::Disconnected);
        }
        self.listener = Some(*listener);
        self.listener_sync_count += 1;
        Ok(())
    }

    fn sync_source(&mut self, source: &OpenAlSourceState) -> Result<(), OpenAlBridgeError> {
        if self.disconnected {
            return Err(OpenAlBridgeError::Disconnected);
        }
        self.sources.insert(source.source_id, *source);
        self.source_sync_count += 1;
        Ok(())
    }

    fn remove_source(&mut self, source_id: u32) -> Result<(), OpenAlBridgeError> {
        self.sources.remove(&source_id);
        Ok(())
    }

    fn set_hrtf_enabled(&mut self, enabled: bool) -> Result<bool, OpenAlBridgeError> {
        if self.disconnected {
            return Err(OpenAlBridgeError::Disconnected);
        }
        if !self.caps.hrtf_soft_supported {
            return Ok(false);
        }
        self.caps.hrtf_enabled = enabled;
        Ok(enabled)
    }
}

/// Probes host OpenAL library availability and ALC_SOFT_HRTF / AL_EXT_EFX support safely.
pub fn probe_openal_caps() -> OpenAlCaps {
    native_openal::probe_native_openal()
}

/// Dynamic runtime OpenAL bridge backed by libopenal.so.1 or OpenAL32.dll when installed.
pub struct NativeOpenAlBridge {
    inner: native_openal::LoadedOpenAl,
}

impl NativeOpenAlBridge {
    pub fn open(request_hrtf: bool) -> Result<Self, OpenAlBridgeError> {
        let inner = native_openal::LoadedOpenAl::open(request_hrtf)?;
        Ok(Self { inner })
    }
}

impl OpenAlBridgeBackend for NativeOpenAlBridge {
    fn caps(&self) -> OpenAlCaps {
        self.inner.caps()
    }

    fn sync_listener(&mut self, listener: &OpenAlListenerState) -> Result<(), OpenAlBridgeError> {
        self.inner.sync_listener(listener)
    }

    fn sync_source(&mut self, source: &OpenAlSourceState) -> Result<(), OpenAlBridgeError> {
        self.inner.sync_source(source)
    }

    fn remove_source(&mut self, source_id: u32) -> Result<(), OpenAlBridgeError> {
        self.inner.remove_source(source_id)
    }

    fn set_hrtf_enabled(&mut self, enabled: bool) -> Result<bool, OpenAlBridgeError> {
        self.inner.set_hrtf_enabled(enabled)
    }
}

#[allow(unsafe_code)]
mod native_openal {
    use super::{
        AL_AIR_ABSORPTION_FACTOR, AL_CONE_INNER_ANGLE, AL_CONE_OUTER_ANGLE, AL_CONE_OUTER_GAIN,
        AL_DIRECTION, AL_GAIN, AL_MAX_DISTANCE, AL_ORIENTATION, AL_POSITION,
        AL_REFERENCE_DISTANCE, AL_ROLLOFF_FACTOR, AL_VELOCITY, ALC_HRTF_ENABLED_SOFT,
        ALC_HRTF_SOFT, ALC_HRTF_STATUS_SOFT, ALC_MONO_SOURCES, ALC_STEREO_SOURCES, OpenAlBridgeError,
        OpenAlCaps, OpenAlListenerState, OpenAlSourceState,
    };
    use std::collections::BTreeMap;
    use std::ffi::{CStr, c_char, c_int, c_void};

    type AlcOpenDeviceFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type AlcCloseDeviceFn = unsafe extern "C" fn(*mut c_void) -> i8;
    type AlcCreateContextFn = unsafe extern "C" fn(*mut c_void, *const c_int) -> *mut c_void;
    type AlcMakeContextCurrentFn = unsafe extern "C" fn(*mut c_void) -> i8;
    type AlcDestroyContextFn = unsafe extern "C" fn(*mut c_void);
    type AlcIsExtensionPresentFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> i8;
    type AlcGetIntegervFn = unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut c_int);
    type AlDistanceModelFn = unsafe extern "C" fn(c_int);
    type AlDopplerFactorFn = unsafe extern "C" fn(f32);
    type AlSpeedOfSoundFn = unsafe extern "C" fn(f32);
    type AlListenerfFn = unsafe extern "C" fn(c_int, f32);
    type AlListener3fFn = unsafe extern "C" fn(c_int, f32, f32, f32);
    type AlListenerfvFn = unsafe extern "C" fn(c_int, *const f32);
    type AlGenSourcesFn = unsafe extern "C" fn(c_int, *mut u32);
    type AlDeleteSourcesFn = unsafe extern "C" fn(c_int, *const u32);
    type AlSourcefFn = unsafe extern "C" fn(u32, c_int, f32);
    type AlSource3fFn = unsafe extern "C" fn(u32, c_int, f32, f32, f32);

    #[cfg(target_os = "linux")]
    const RTLD_NOW: c_int = 2;

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    #[cfg(target_os = "windows")]
    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> c_int;
    }

    struct DynLib {
        handle: *mut c_void,
        path: String,
    }

    // OpenAL handles are synchronized behind exclusive &mut self ownership.
    unsafe impl Send for DynLib {}

    impl DynLib {
        fn open_openal() -> Option<Self> {
            #[cfg(target_os = "linux")]
            let candidates: &[&CStr] = &[
                c"libopenal.so.1",
                c"/usr/lib/x86_64-linux-gnu/libopenal.so.1",
                c"/usr/lib/aarch64-linux-gnu/libopenal.so.1",
                c"/usr/lib64/libopenal.so.1",
                c"/usr/lib/libopenal.so.1",
            ];
            #[cfg(target_os = "windows")]
            let candidates: &[&CStr] = &[c"OpenAL32.dll", c"soft_oal.dll"];
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            let candidates: &[&CStr] = &[];

            for &cand in candidates {
                let handle = unsafe {
                    #[cfg(target_os = "linux")]
                    {
                        dlopen(cand.as_ptr(), RTLD_NOW)
                    }
                    #[cfg(target_os = "windows")]
                    {
                        LoadLibraryA(cand.as_ptr() as *const u8)
                    }
                    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                    {
                        let _ = cand;
                        std::ptr::null_mut()
                    }
                };
                if !handle.is_null() {
                    return Some(Self {
                        handle,
                        path: cand.to_string_lossy().into_owned(),
                    });
                }
            }
            None
        }

        unsafe fn sym(&self, name: &CStr) -> *mut c_void {
            #[cfg(target_os = "linux")]
            {
                unsafe { dlsym(self.handle, name.as_ptr()) }
            }
            #[cfg(target_os = "windows")]
            {
                unsafe { GetProcAddress(self.handle, name.as_ptr() as *const u8) }
            }
            #[cfg(not(any(target_os = "linux", target_os = "windows")))]
            {
                let _ = name;
                std::ptr::null_mut()
            }
        }
    }

    impl Drop for DynLib {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    #[cfg(target_os = "linux")]
                    {
                        let _ = dlclose(self.handle);
                    }
                    #[cfg(target_os = "windows")]
                    {
                        let _ = FreeLibrary(self.handle);
                    }
                }
            }
        }
    }

    pub(super) struct LoadedOpenAl {
        lib: DynLib,
        device: *mut c_void,
        context: *mut c_void,
        caps: OpenAlCaps,
        sources: BTreeMap<u32, u32>,
        alc_close_device: AlcCloseDeviceFn,
        alc_make_context_current: AlcMakeContextCurrentFn,
        alc_destroy_context: AlcDestroyContextFn,
        al_distance_model: Option<AlDistanceModelFn>,
        al_doppler_factor: Option<AlDopplerFactorFn>,
        al_speed_of_sound: Option<AlSpeedOfSoundFn>,
        al_listenerf: Option<AlListenerfFn>,
        al_listener3f: Option<AlListener3fFn>,
        al_listenerfv: Option<AlListenerfvFn>,
        al_gen_sources: Option<AlGenSourcesFn>,
        al_delete_sources: Option<AlDeleteSourcesFn>,
        al_sourcef: Option<AlSourcefFn>,
        al_source3f: Option<AlSource3fFn>,
    }

    unsafe impl Send for LoadedOpenAl {}

    impl LoadedOpenAl {
        pub(super) fn open(request_hrtf: bool) -> Result<Self, OpenAlBridgeError> {
            let lib = DynLib::open_openal().ok_or(OpenAlBridgeError::LibraryNotFound)?;
            unsafe {
                let p_open = lib.sym(c"alcOpenDevice");
                let p_close = lib.sym(c"alcCloseDevice");
                let p_create = lib.sym(c"alcCreateContext");
                let p_current = lib.sym(c"alcMakeContextCurrent");
                let p_destroy = lib.sym(c"alcDestroyContext");
                if p_open.is_null()
                    || p_close.is_null()
                    || p_create.is_null()
                    || p_current.is_null()
                    || p_destroy.is_null()
                {
                    return Err(OpenAlBridgeError::LibraryNotFound);
                }
                let alc_open_device: AlcOpenDeviceFn = std::mem::transmute(p_open);
                let alc_close_device: AlcCloseDeviceFn = std::mem::transmute(p_close);
                let alc_create_context: AlcCreateContextFn = std::mem::transmute(p_create);
                let alc_make_context_current: AlcMakeContextCurrentFn = std::mem::transmute(p_current);
                let alc_destroy_context: AlcDestroyContextFn = std::mem::transmute(p_destroy);
                let alc_is_ext: Option<AlcIsExtensionPresentFn> =
                    load_opt(&lib, c"alcIsExtensionPresent");
                let alc_get_iv: Option<AlcGetIntegervFn> = load_opt(&lib, c"alcGetIntegerv");

                let device = alc_open_device(std::ptr::null());
                if device.is_null() {
                    return Err(OpenAlBridgeError::DeviceOpenFailed);
                }

                let hrtf_soft_supported = alc_is_ext
                    .map(|f| f(device, c"ALC_SOFT_HRTF".as_ptr()) != 0)
                    .unwrap_or(false);
                let efx_supported = alc_is_ext
                    .map(|f| f(device, c"ALC_EXT_EFX".as_ptr()) != 0)
                    .unwrap_or(false);

                let attrs = if request_hrtf && hrtf_soft_supported {
                    [ALC_HRTF_SOFT, 1, 0]
                } else {
                    [0, 0, 0]
                };
                let attr_ptr = if attrs[0] != 0 {
                    attrs.as_ptr()
                } else {
                    std::ptr::null()
                };
                let context = alc_create_context(device, attr_ptr);
                if context.is_null() {
                    let _ = alc_close_device(device);
                    return Err(OpenAlBridgeError::ContextCreateFailed);
                }
                let _ = alc_make_context_current(context);

                let mut hrtf_status = 0i32;
                let mut mono_sources = 0i32;
                let mut stereo_sources = 0i32;
                if let Some(get_iv) = alc_get_iv {
                    if hrtf_soft_supported {
                        get_iv(device, ALC_HRTF_STATUS_SOFT, 1, &mut hrtf_status);
                    }
                    get_iv(device, ALC_MONO_SOURCES, 1, &mut mono_sources);
                    get_iv(device, ALC_STEREO_SOURCES, 1, &mut stereo_sources);
                }

                let caps = OpenAlCaps {
                    library_loaded: true,
                    library_path: Some(lib.path.clone()),
                    hrtf_soft_supported,
                    hrtf_enabled: hrtf_status == ALC_HRTF_ENABLED_SOFT,
                    efx_supported,
                    max_mono_sources: mono_sources.max(0) as u32,
                    max_stereo_sources: stereo_sources.max(0) as u32,
                };

                let al_distance_model = load_opt(&lib, c"alDistanceModel");
                let al_doppler_factor = load_opt(&lib, c"alDopplerFactor");
                let al_speed_of_sound = load_opt(&lib, c"alSpeedOfSound");
                let al_listenerf = load_opt(&lib, c"alListenerf");
                let al_listener3f = load_opt(&lib, c"alListener3f");
                let al_listenerfv = load_opt(&lib, c"alListenerfv");
                let al_gen_sources = load_opt(&lib, c"alGenSources");
                let al_delete_sources = load_opt(&lib, c"alDeleteSources");
                let al_sourcef = load_opt(&lib, c"alSourcef");
                let al_source3f = load_opt(&lib, c"alSource3f");

                Ok(Self {
                    lib,
                    device,
                    context,
                    caps,
                    sources: BTreeMap::new(),
                    alc_close_device,
                    alc_make_context_current,
                    alc_destroy_context,
                    al_distance_model,
                    al_doppler_factor,
                    al_speed_of_sound,
                    al_listenerf,
                    al_listener3f,
                    al_listenerfv,
                    al_gen_sources,
                    al_delete_sources,
                    al_sourcef,
                    al_source3f,
                })
            }
        }

        pub(super) fn caps(&self) -> OpenAlCaps {
            self.caps.clone()
        }

        pub(super) fn sync_listener(
            &mut self,
            listener: &OpenAlListenerState,
        ) -> Result<(), OpenAlBridgeError> {
            unsafe {
                if let Some(f) = self.al_distance_model {
                    f(listener.distance_model);
                }
                if let Some(f) = self.al_doppler_factor {
                    f(listener.doppler_factor);
                }
                if let Some(f) = self.al_speed_of_sound {
                    f(listener.speed_of_sound);
                }
                if let Some(f) = self.al_listenerf {
                    f(AL_GAIN, listener.master_gain);
                }
                if let Some(f) = self.al_listener3f {
                    f(AL_POSITION, listener.position[0], listener.position[1], listener.position[2]);
                    f(AL_VELOCITY, listener.velocity[0], listener.velocity[1], listener.velocity[2]);
                }
                if let Some(f) = self.al_listenerfv {
                    let orient = [
                        listener.forward[0],
                        listener.forward[1],
                        listener.forward[2],
                        listener.up[0],
                        listener.up[1],
                        listener.up[2],
                    ];
                    f(AL_ORIENTATION, orient.as_ptr());
                }
            }
            Ok(())
        }

        pub(super) fn sync_source(
            &mut self,
            source: &OpenAlSourceState,
        ) -> Result<(), OpenAlBridgeError> {
            let handle = match self.sources.get(&source.source_id).copied() {
                Some(h) => h,
                None => {
                    let mut h = 0u32;
                    if let Some(gen_sources) = self.al_gen_sources {
                        unsafe { gen_sources(1, &mut h) };
                    }
                    if h == 0 {
                        return Err(OpenAlBridgeError::InvalidSource(source.source_id));
                    }
                    self.sources.insert(source.source_id, h);
                    h
                }
            };
            unsafe {
                if let Some(f) = self.al_source3f {
                    f(handle, AL_POSITION, source.position[0], source.position[1], source.position[2]);
                    f(handle, AL_VELOCITY, source.velocity[0], source.velocity[1], source.velocity[2]);
                    f(handle, AL_DIRECTION, source.direction[0], source.direction[1], source.direction[2]);
                }
                if let Some(f) = self.al_sourcef {
                    f(handle, AL_GAIN, source.gain);
                    f(handle, AL_REFERENCE_DISTANCE, source.reference_distance);
                    f(handle, AL_MAX_DISTANCE, source.max_distance);
                    f(handle, AL_ROLLOFF_FACTOR, source.rolloff_factor);
                    f(handle, AL_CONE_INNER_ANGLE, source.cone_inner_deg);
                    f(handle, AL_CONE_OUTER_ANGLE, source.cone_outer_deg);
                    f(handle, AL_CONE_OUTER_GAIN, source.cone_outer_gain);
                    if self.caps.efx_supported {
                        f(handle, AL_AIR_ABSORPTION_FACTOR, source.air_absorption_factor);
                    }
                }
            }
            Ok(())
        }

        pub(super) fn remove_source(&mut self, source_id: u32) -> Result<(), OpenAlBridgeError> {
            if let Some(handle) = self.sources.remove(&source_id)
                && let Some(del) = self.al_delete_sources
            {
                unsafe { del(1, &handle) };
            }
            Ok(())
        }

        pub(super) fn set_hrtf_enabled(&mut self, enabled: bool) -> Result<bool, OpenAlBridgeError> {
            if !self.caps.hrtf_soft_supported {
                return Ok(false);
            }
            self.caps.hrtf_enabled = enabled;
            Ok(enabled)
        }
    }

    impl Drop for LoadedOpenAl {
        fn drop(&mut self) {
            let _ = &self.lib;
            if let Some(del) = self.al_delete_sources {
                for &handle in self.sources.values() {
                    unsafe { del(1, &handle) };
                }
            }
            unsafe {
                let _ = (self.alc_make_context_current)(std::ptr::null_mut());
                if !self.context.is_null() {
                    (self.alc_destroy_context)(self.context);
                }
                if !self.device.is_null() {
                    let _ = (self.alc_close_device)(self.device);
                }
            }
        }
    }

    unsafe fn load_opt<T: Copy>(lib: &DynLib, name: &CStr) -> Option<T> {
        let ptr = unsafe { lib.sym(name) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&ptr) })
        }
    }

    pub(super) fn probe_native_openal() -> OpenAlCaps {
        let Some(lib) = DynLib::open_openal() else {
            return OpenAlCaps::default();
        };
        let path = lib.path.clone();
        drop(lib);
        match LoadedOpenAl::open(true) {
            Ok(loaded) => loaded.caps(),
            Err(_) => OpenAlCaps {
                library_loaded: true,
                library_path: Some(path),
                ..OpenAlCaps::default()
            },
        }
    }
}
