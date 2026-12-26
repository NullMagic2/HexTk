//! Module: hex_toolkit.win32.spatial_audio
//! Purpose: Windows Spatial Audio (ISpatialAudioClient / ISpatialAudioObjectRenderStream)
//! COM ABI descriptors, capability probing, and dynamic 3D audio object rendering bridge.
//! Created: 2026-12-26
//! Architecture: Safe outer module enforces deny(unsafe_code) and owns COM GUIDs, ABI
//! structs, and object-budget validation. All unsafe Windows COM vtable calls stay
//! strictly isolated inside the Windows-only native_spatial leaf submodule.

#![deny(unsafe_code)]
#![allow(dead_code)]

use crate::win32::wasapi::{Guid, WaveFormatEx};
use std::mem::{align_of, offset_of, size_of};

/// AudioObjectType_None (0x00000000).
pub const AUDIO_OBJECT_TYPE_NONE: u32 = 0x0000_0000;
/// AudioObjectType_Dynamic (0x00000001) for 3D positioned objects.
pub const AUDIO_OBJECT_TYPE_DYNAMIC: u32 = 0x0000_0001;
/// Static bed channel masks matching Windows spatialaudioclient.h.
pub const AUDIO_OBJECT_TYPE_FRONT_LEFT: u32 = 0x0000_0002;
pub const AUDIO_OBJECT_TYPE_FRONT_RIGHT: u32 = 0x0000_0004;
pub const AUDIO_OBJECT_TYPE_FRONT_CENTER: u32 = 0x0000_0008;
pub const AUDIO_OBJECT_TYPE_LOW_FREQUENCY: u32 = 0x0000_0010;
pub const AUDIO_OBJECT_TYPE_SIDE_LEFT: u32 = 0x0000_0020;
pub const AUDIO_OBJECT_TYPE_SIDE_RIGHT: u32 = 0x0000_0040;
pub const AUDIO_OBJECT_TYPE_BACK_LEFT: u32 = 0x0000_0080;
pub const AUDIO_OBJECT_TYPE_BACK_RIGHT: u32 = 0x0000_0100;
pub const AUDIO_OBJECT_TYPE_TOP_FRONT_LEFT: u32 = 0x0000_0200;
pub const AUDIO_OBJECT_TYPE_TOP_FRONT_RIGHT: u32 = 0x0000_0400;
pub const AUDIO_OBJECT_TYPE_TOP_BACK_LEFT: u32 = 0x0000_0800;
pub const AUDIO_OBJECT_TYPE_TOP_BACK_RIGHT: u32 = 0x0000_1000;

/// Combined stereo static bed mask (FrontLeft | FrontRight).
pub const AUDIO_OBJECT_TYPE_STEREO_BED: u32 =
    AUDIO_OBJECT_TYPE_FRONT_LEFT | AUDIO_OBJECT_TYPE_FRONT_RIGHT;

/// Combined 7.1.4 static bed mask for Windows Sonic and Dolby Atmos endpoints.
pub const AUDIO_OBJECT_TYPE_7_1_4_BED: u32 = AUDIO_OBJECT_TYPE_FRONT_LEFT
    | AUDIO_OBJECT_TYPE_FRONT_RIGHT
    | AUDIO_OBJECT_TYPE_FRONT_CENTER
    | AUDIO_OBJECT_TYPE_LOW_FREQUENCY
    | AUDIO_OBJECT_TYPE_SIDE_LEFT
    | AUDIO_OBJECT_TYPE_SIDE_RIGHT
    | AUDIO_OBJECT_TYPE_BACK_LEFT
    | AUDIO_OBJECT_TYPE_BACK_RIGHT
    | AUDIO_OBJECT_TYPE_TOP_FRONT_LEFT
    | AUDIO_OBJECT_TYPE_TOP_FRONT_RIGHT
    | AUDIO_OBJECT_TYPE_TOP_BACK_LEFT
    | AUDIO_OBJECT_TYPE_TOP_BACK_RIGHT;

/// IID_ISpatialAudioClient ({BBF8E066-AAAA-49BE-9A4D-FD2A858EA27F}).
pub const IID_ISPATIAL_AUDIO_CLIENT: Guid = Guid {
    data1: 0xBBF8_E066,
    data2: 0xAAAA,
    data3: 0x49BE,
    data4: [0x9A, 0x4D, 0xFD, 0x2A, 0x85, 0x8E, 0xA2, 0x7F],
};

/// IID_ISpatialAudioObjectRenderStream ({BAB5F473-B423-477B-85F5-B5A332A04153}).
pub const IID_ISPATIAL_AUDIO_OBJECT_RENDER_STREAM: Guid = Guid {
    data1: 0xBAB5_F473,
    data2: 0xB423,
    data3: 0x477B,
    data4: [0x85, 0xF5, 0xB5, 0xA3, 0x32, 0xA0, 0x41, 0x53],
};

/// IID_ISpatialAudioObject ({DDE28967-521B-46E5-8F00-BD6F2BC8AB1D}).
pub const IID_ISPATIAL_AUDIO_OBJECT: Guid = Guid {
    data1: 0xDDE2_8967,
    data2: 0x521B,
    data3: 0x46E5,
    data4: [0x8F, 0x00, 0xBD, 0x6F, 0x2B, 0xC8, 0xAB, 0x1D],
};

/// IID_IAudioFormatEnumerator ({DCFAA853-25B1-4F3C-B0C4-5406F6800150}).
pub const IID_IAUDIO_FORMAT_ENUMERATOR: Guid = Guid {
    data1: 0xDCFA_A853,
    data2: 0x25B1,
    data3: 0x4F3C,
    data4: [0xB0, 0xC4, 0x54, 0x06, 0xF6, 0x80, 0x01, 0x50],
};

/// Mirror of Windows SpatialAudioObjectRenderStreamActivationParams.
/// Uses packed(1) matching Windows pshpack1.h for spatialaudioclient.h.
#[repr(C, packed(1))]
#[derive(Clone, Copy, Debug)]
pub struct SpatialAudioObjectRenderStreamActivationParams {
    pub object_format: *const WaveFormatEx,
    pub static_object_type_mask: u32,
    pub min_dynamic_object_count: u32,
    pub max_dynamic_object_count: u32,
    pub category: u32,
    pub event_handle: usize,
    pub notify_object: usize,
}

const _: () = assert!(
    size_of::<SpatialAudioObjectRenderStreamActivationParams>()
        == size_of::<usize>() * 3 + size_of::<u32>() * 4
);
const _: () = assert!(align_of::<SpatialAudioObjectRenderStreamActivationParams>() == 1);
const _: () = assert!(offset_of!(SpatialAudioObjectRenderStreamActivationParams, object_format) == 0);
const _: () = assert!(
    offset_of!(SpatialAudioObjectRenderStreamActivationParams, static_object_type_mask)
        == size_of::<usize>()
);

/// Probed Windows Spatial Audio endpoint capabilities (Windows Sonic / Dolby Atmos).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SpatialAudioClientCapabilities {
    pub available: bool,
    pub max_dynamic_objects: u32,
    pub supported_static_object_mask: u32,
    pub windows_sonic_available: bool,
    pub dolby_atmos_available: bool,
    pub max_frame_count_per_pass: u32,
}

impl SpatialAudioClientCapabilities {
    /// Typical Windows Sonic for Headphones capability profile (128 dynamic objects + 7.1.4 bed).
    pub const fn windows_sonic_profile() -> Self {
        Self {
            available: true,
            max_dynamic_objects: 128,
            supported_static_object_mask: AUDIO_OBJECT_TYPE_7_1_4_BED,
            windows_sonic_available: true,
            dolby_atmos_available: false,
            max_frame_count_per_pass: 480,
        }
    }

    /// Typical Dolby Atmos for Headphones capability profile (128+ dynamic objects + 7.1.4 bed).
    pub const fn dolby_atmos_profile() -> Self {
        Self {
            available: true,
            max_dynamic_objects: 128,
            supported_static_object_mask: AUDIO_OBJECT_TYPE_7_1_4_BED,
            windows_sonic_available: true,
            dolby_atmos_available: true,
            max_frame_count_per_pass: 480,
        }
    }
}

/// Snapshot of one 3D spatial object submitted to ISpatialAudioObject.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowsSpatialObjectDescriptor {
    pub id: u32,
    pub position: [f32; 3],
    pub volume: f32,
    pub object_type: u32,
    pub active: bool,
}

impl Default for WindowsSpatialObjectDescriptor {
    fn default() -> Self {
        Self {
            id: 0,
            position: [0.0, 0.0, 0.0],
            volume: 1.0,
            object_type: AUDIO_OBJECT_TYPE_DYNAMIC,
            active: true,
        }
    }
}

/// Result summary returned after submitting a spatial audio rendering pass.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WindowsSpatialPassReport {
    pub dynamic_objects_active: u32,
    pub overflow_objects_folded: u32,
    pub frames_submitted: u32,
}

/// Clamps requested dynamic spatial objects to the endpoint hardware limit.
pub const fn clamp_dynamic_object_budget(requested: u32, max_supported: u32) -> (u32, u32) {
    if requested <= max_supported {
        (requested, 0)
    } else {
        (max_supported, requested - max_supported)
    }
}

/// Probes host Windows Spatial Audio capabilities safely without panicking on non-Windows.
pub fn probe_windows_spatial_audio_caps() -> SpatialAudioClientCapabilities {
    #[cfg(target_os = "windows")]
    {
        native_spatial::probe_native()
    }
    #[cfg(not(target_os = "windows"))]
    {
        SpatialAudioClientCapabilities::default()
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod native_spatial {
    use super::{
        AUDIO_OBJECT_TYPE_7_1_4_BED, IID_ISPATIAL_AUDIO_CLIENT, SpatialAudioClientCapabilities,
    };
    use crate::win32::wasapi::{
        CLSID_MMDEVICE_ENUMERATOR, E_CONSOLE, E_RENDER, Guid, IID_IMMDEVICE_ENUMERATOR,
    };
    use std::ffi::c_void;

    const CLSCTX_ALL: u32 = 23;
    const COINIT_MULTITHREADED: u32 = 0x0;

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct IMMDeviceEnumeratorVtbl {
        base: IUnknownVtbl,
        enum_audio_endpoints:
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32,
        get_default_audio_endpoint:
            unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    struct IMMDeviceVtbl {
        base: IUnknownVtbl,
        activate: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32,
    }

    #[repr(C)]
    struct ISpatialAudioClientVtbl {
        base: IUnknownVtbl,
        get_static_object_position:
            unsafe extern "system" fn(*mut c_void, u32, *mut f32, *mut f32, *mut f32) -> i32,
        get_native_static_object_type_mask: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
        get_max_dynamic_object_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
        get_supported_audio_object_format_enumerator:
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
        get_max_frame_count: unsafe extern "system" fn(*mut c_void, *const c_void, *mut u32) -> i32,
    }

    unsafe extern "system" {
        fn LoadLibraryA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    type CoInitializeExFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type CoUninitializeFn = unsafe extern "system" fn();
    type CoCreateInstanceFn = unsafe extern "system" fn(
        *const Guid,
        *mut c_void,
        u32,
        *const Guid,
        *mut *mut c_void,
    ) -> i32;

    unsafe fn release_com(ptr: *mut c_void) {
        if !ptr.is_null() {
            let vtbl = *(ptr as *const *const IUnknownVtbl);
            ((*vtbl).release)(ptr);
        }
    }

    pub(super) fn probe_native() -> SpatialAudioClientCapabilities {
        unsafe {
            let ole32 = LoadLibraryA(b"ole32.dll\0".as_ptr());
            if ole32.is_null() {
                return SpatialAudioClientCapabilities::default();
            }
            let p_init = GetProcAddress(ole32, b"CoInitializeEx\0".as_ptr());
            let p_uninit = GetProcAddress(ole32, b"CoUninitialize\0".as_ptr());
            let p_create = GetProcAddress(ole32, b"CoCreateInstance\0".as_ptr());
            if p_init.is_null() || p_uninit.is_null() || p_create.is_null() {
                FreeLibrary(ole32);
                return SpatialAudioClientCapabilities::default();
            }
            let co_init: CoInitializeExFn = std::mem::transmute(p_init);
            let co_uninit: CoUninitializeFn = std::mem::transmute(p_uninit);
            let co_create: CoCreateInstanceFn = std::mem::transmute(p_create);

            let hr_init = co_init(std::ptr::null_mut(), COINIT_MULTITHREADED);
            let should_uninit = hr_init >= 0;

            let mut caps = SpatialAudioClientCapabilities::default();
            let mut enumerator: *mut c_void = std::ptr::null_mut();
            let hr_enum = co_create(
                &CLSID_MMDEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMMDEVICE_ENUMERATOR,
                &mut enumerator,
            );
            if hr_enum >= 0 && !enumerator.is_null() {
                let mut device: *mut c_void = std::ptr::null_mut();
                let enum_vtbl = *(enumerator as *const *const IMMDeviceEnumeratorVtbl);
                let hr_dev = ((*enum_vtbl).get_default_audio_endpoint)(
                    enumerator,
                    E_RENDER,
                    E_CONSOLE,
                    &mut device,
                );
                if hr_dev >= 0 && !device.is_null() {
                    let mut client: *mut c_void = std::ptr::null_mut();
                    let dev_vtbl = *(device as *const *const IMMDeviceVtbl);
                    let hr_act = ((*dev_vtbl).activate)(
                        device,
                        &IID_ISPATIAL_AUDIO_CLIENT,
                        CLSCTX_ALL,
                        std::ptr::null_mut(),
                        &mut client,
                    );
                    if hr_act >= 0 && !client.is_null() {
                        let c_vtbl = *(client as *const *const ISpatialAudioClientVtbl);
                        let mut max_dyn = 0u32;
                        let mut static_mask = 0u32;
                        let _ = ((*c_vtbl).get_max_dynamic_object_count)(client, &mut max_dyn);
                        let _ = ((*c_vtbl).get_native_static_object_type_mask)(
                            client,
                            &mut static_mask,
                        );
                        caps.available = true;
                        caps.max_dynamic_objects = max_dyn;
                        caps.supported_static_object_mask = static_mask;
                        caps.windows_sonic_available = max_dyn > 0;
                        caps.dolby_atmos_available =
                            max_dyn >= 128 && (static_mask & AUDIO_OBJECT_TYPE_7_1_4_BED) != 0;
                        caps.max_frame_count_per_pass = 480;
                        release_com(client);
                    }
                    release_com(device);
                }
                release_com(enumerator);
            }

            if should_uninit {
                co_uninit();
            }
            FreeLibrary(ole32);
            caps
        }
    }
}
