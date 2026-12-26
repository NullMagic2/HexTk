//! Module: hex_toolkit::gpu::audio_compute
//! Purpose: Dynamic Vulkan Compute audio DSP backend with pre-encoded SPIR-V
//! shaders, dedicated compute queue selection, double-buffered SSBO rings,
//! and timeline semaphore or fence waits without runtime shader compilers.
//! Created: 2026-12-26
//! Architecture: Isolates all unsafe libloading Vulkan Compute FFI behind
//! safe RAII handles consumed by hextk_audio::gpu_dsp and capability probes.

#![allow(unsafe_code)]

use std::fmt;
use std::mem::size_of;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use libloading::Library;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::ffi::{CStr, c_char, c_void};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::mem::zeroed;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::ptr;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::time::Instant;

/// SPIR-V binary magic number defined by the Khronos SPIR-V specification.
pub const SPIRV_MAGIC: u32 = 0x0723_0203;

/// Number of words in a standard SPIR-V module header.
pub const SPIRV_HEADER_WORDS: usize = 5;

/// Number of host-visible coherent SSBO slots used for ping-pong double buffering.
pub const AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS: usize = 2;

/// Vulkan queue family bit flags used when selecting compute queues.
pub const VK_QUEUE_GRAPHICS_BIT: u32 = 0x0000_0001;
pub const VK_QUEUE_COMPUTE_BIT: u32 = 0x0000_0002;
pub const VK_QUEUE_TRANSFER_BIT: u32 = 0x0000_0004;

/// Vulkan status codes relevant to real-time audio compute execution.
pub const VK_SUCCESS: i32 = 0;
pub const VK_TIMEOUT: i32 = 2;
pub const VK_ERROR_DEVICE_LOST: i32 = -4;

const SPIRV_OP_MEMORY_MODEL: u16 = 14;
const SPIRV_OP_ENTRY_POINT: u16 = 15;
const SPIRV_OP_EXECUTION_MODE: u16 = 16;
const SPIRV_OP_CAPABILITY: u16 = 17;
const SPIRV_OP_DECORATE: u16 = 71;

const SPIRV_CAPABILITY_SHADER: u32 = 1;
const SPIRV_ADDRESSING_LOGICAL: u32 = 0;
const SPIRV_MEMORY_MODEL_GLSL450: u32 = 1;
const SPIRV_EXECUTION_MODEL_GL_COMPUTE: u32 = 5;
const SPIRV_EXECUTION_MODE_LOCAL_SIZE: u32 = 17;
const SPIRV_DECORATION_BINDING: u32 = 33;

const WORKGROUP_SIZE_MIX_VOICES: u32 = 64;
const WORKGROUP_SIZE_FFT_CONVOLVE: u32 = 256;
const WORKGROUP_SIZE_HRTF_SPATIAL: u32 = 64;

/// Identifies one of HexTk's three embedded SPIR-V audio compute shaders.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioComputeShaderKind {
    MixVoices,
    FftConvolve,
    HrtfSpatial,
}

impl AudioComputeShaderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MixVoices => "mix_voices",
            Self::FftConvolve => "fft_convolve",
            Self::HrtfSpatial => "hrtf_spatial",
        }
    }

    pub const fn spirv_words(self) -> &'static [u32] {
        match self {
            Self::MixVoices => MIX_VOICES_SPV,
            Self::FftConvolve => FFT_CONVOLVE_SPV,
            Self::HrtfSpatial => HRTF_SPATIAL_SPV,
        }
    }
}

/// Structural metadata extracted from a validated SPIR-V compute shader module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpirvComputeModuleInfo {
    pub version_major: u8,
    pub version_minor: u8,
    pub bound: u32,
    pub word_count: usize,
    pub entry_point: String,
    pub local_size: [u32; 3],
    pub ssbo_bindings: Vec<u32>,
}

/// Failure modes returned by validate_spirv_compute_module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpirvValidationError {
    TooShort { word_count: usize },
    InvalidMagic(u32),
    UnsupportedVersion { major: u8, minor: u8 },
    ZeroBound,
    NonZeroSchema(u32),
    ZeroWordCount { word_index: usize },
    TruncatedInstruction { word_index: usize },
    MissingShaderCapability,
    MissingGlsl450MemoryModel,
    MissingComputeEntryPoint,
    MissingLocalSize,
}

impl fmt::Display for SpirvValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::TooShort { word_count } => {
                write!(f, "SPIR-V module too short ({word_count} words)")
            }
            Self::InvalidMagic(magic) => write!(f, "invalid SPIR-V magic 0x{magic:08x}"),
            Self::UnsupportedVersion { major, minor } => {
                write!(f, "unsupported SPIR-V version {major}.{minor}")
            }
            Self::ZeroBound => f.write_str("SPIR-V ID bound must be non-zero"),
            Self::NonZeroSchema(schema) => {
                write!(f, "SPIR-V reserved schema must be zero (got {schema})")
            }
            Self::ZeroWordCount { word_index } => {
                write!(f, "zero-length SPIR-V instruction at word {word_index}")
            }
            Self::TruncatedInstruction { word_index } => {
                write!(f, "truncated SPIR-V instruction at word {word_index}")
            }
            Self::MissingShaderCapability => f.write_str("missing OpCapability Shader"),
            Self::MissingGlsl450MemoryModel => {
                f.write_str("missing OpMemoryModel Logical GLSL450")
            }
            Self::MissingComputeEntryPoint => f.write_str("missing OpEntryPoint GLCompute"),
            Self::MissingLocalSize => f.write_str("missing OpExecutionMode LocalSize"),
        }
    }
}

impl std::error::Error for SpirvValidationError {}

fn decode_spirv_literal_string(words: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for &word in words {
        for b in word.to_le_bytes() {
            if b == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            bytes.push(b);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Validates a SPIR-V 1.0 through 1.6 compute module header and instruction stream.
pub fn validate_spirv_compute_module(
    words: &[u32],
) -> Result<SpirvComputeModuleInfo, SpirvValidationError> {
    if words.len() < SPIRV_HEADER_WORDS {
        return Err(SpirvValidationError::TooShort {
            word_count: words.len(),
        });
    }
    if words[0] != SPIRV_MAGIC {
        return Err(SpirvValidationError::InvalidMagic(words[0]));
    }
    let version_major = ((words[1] >> 16) & 0xff) as u8;
    let version_minor = ((words[1] >> 8) & 0xff) as u8;
    if version_major != 1 || version_minor > 6 {
        return Err(SpirvValidationError::UnsupportedVersion {
            major: version_major,
            minor: version_minor,
        });
    }
    let bound = words[3];
    if bound == 0 {
        return Err(SpirvValidationError::ZeroBound);
    }
    if words[4] != 0 {
        return Err(SpirvValidationError::NonZeroSchema(words[4]));
    }

    let mut has_shader_cap = false;
    let mut has_glsl450_mem = false;
    let mut entry_point: Option<String> = None;
    let mut local_size: Option<[u32; 3]> = None;
    let mut ssbo_bindings = Vec::new();

    let mut idx = SPIRV_HEADER_WORDS;
    while idx < words.len() {
        let header = words[idx];
        let word_count = (header >> 16) as usize;
        let opcode = (header & 0xffff) as u16;
        if word_count == 0 {
            return Err(SpirvValidationError::ZeroWordCount { word_index: idx });
        }
        if idx + word_count > words.len() {
            return Err(SpirvValidationError::TruncatedInstruction { word_index: idx });
        }
        let ops = &words[idx + 1..idx + word_count];
        match opcode {
            SPIRV_OP_CAPABILITY if !ops.is_empty() && ops[0] == SPIRV_CAPABILITY_SHADER => {
                has_shader_cap = true;
            }
            SPIRV_OP_MEMORY_MODEL
                if ops.len() >= 2
                    && ops[0] == SPIRV_ADDRESSING_LOGICAL
                    && ops[1] == SPIRV_MEMORY_MODEL_GLSL450 =>
            {
                has_glsl450_mem = true;
            }
            SPIRV_OP_ENTRY_POINT
                if ops.len() >= 3 && ops[0] == SPIRV_EXECUTION_MODEL_GL_COMPUTE =>
            {
                entry_point = Some(decode_spirv_literal_string(&ops[2..]));
            }
            SPIRV_OP_EXECUTION_MODE
                if ops.len() >= 5 && ops[1] == SPIRV_EXECUTION_MODE_LOCAL_SIZE =>
            {
                local_size = Some([ops[2], ops[3], ops[4]]);
            }
            SPIRV_OP_DECORATE if ops.len() >= 3 && ops[1] == SPIRV_DECORATION_BINDING => {
                if !ssbo_bindings.contains(&ops[2]) {
                    ssbo_bindings.push(ops[2]);
                }
            }
            _ => {}
        }
        idx += word_count;
    }

    if !has_shader_cap {
        return Err(SpirvValidationError::MissingShaderCapability);
    }
    if !has_glsl450_mem {
        return Err(SpirvValidationError::MissingGlsl450MemoryModel);
    }
    let entry_point = entry_point.ok_or(SpirvValidationError::MissingComputeEntryPoint)?;
    let local_size = local_size.ok_or(SpirvValidationError::MissingLocalSize)?;
    ssbo_bindings.sort_unstable();

    Ok(SpirvComputeModuleInfo {
        version_major,
        version_minor,
        bound,
        word_count: words.len(),
        entry_point,
        local_size,
        ssbo_bindings,
    })
}

/// Queue family descriptor used to select an async or shared compute queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ComputeQueueFamilyInfo {
    pub family_index: u32,
    pub queue_flags: u32,
    pub queue_count: u32,
}

/// Result of selecting the best compute-capable queue family on a physical device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectedComputeQueue {
    pub family_index: u32,
    pub dedicated: bool,
    pub queue_count: u32,
}

/// Prefers a dedicated compute queue family (compute without graphics) when exposed,
/// falling back to the first graphics+compute family otherwise.
pub fn select_compute_queue_family(
    families: &[ComputeQueueFamilyInfo],
) -> Option<SelectedComputeQueue> {
    if let Some(fam) = families.iter().find(|f| {
        f.queue_count > 0
            && (f.queue_flags & VK_QUEUE_COMPUTE_BIT) != 0
            && (f.queue_flags & VK_QUEUE_GRAPHICS_BIT) == 0
    }) {
        return Some(SelectedComputeQueue {
            family_index: fam.family_index,
            dedicated: true,
            queue_count: fam.queue_count,
        });
    }
    families
        .iter()
        .find(|f| f.queue_count > 0 && (f.queue_flags & VK_QUEUE_COMPUTE_BIT) != 0)
        .map(|fam| SelectedComputeQueue {
            family_index: fam.family_index,
            dedicated: false,
            queue_count: fam.queue_count,
        })
}

/// Per-voice std430 SSBO record matching mix_voices.comp VoiceParam.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuVoiceParamAbi {
    pub sample_offset: u32,
    pub gain: f32,
    pub ramp_slope: f32,
    pub pan: f32,
    pub bus_sends: [f32; 4],
}
const _: () = assert!(size_of::<GpuVoiceParamAbi>() == 32);

/// Push constants matching mix_voices.comp MixPushConstants.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GpuMixPushConstants {
    pub voice_count: u32,
    pub frame_count: u32,
    pub bus_count: u32,
    pub flags: u32,
}
const _: () = assert!(size_of::<GpuMixPushConstants>() == 16);

/// Push constants matching fft_convolve.comp FftConvolvePushConstants.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GpuFftConvolvePushConstants {
    pub fft_size: u32,
    pub log2_fft_size: u32,
    pub partition_count: u32,
    pub mode: u32,
    pub fdl_slot: u32,
    pub channel_index: u32,
}
const _: () = assert!(size_of::<GpuFftConvolvePushConstants>() == 24);

/// Per-source std430 SSBO record matching hrtf_spatial.comp HrtfSourceParam.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuHrtfSourceParamAbi {
    pub gain: f32,
    pub itd_delay_l: f32,
    pub itd_delay_r: f32,
    pub enabled: u32,
}
const _: () = assert!(size_of::<GpuHrtfSourceParamAbi>() == 16);

/// Push constants matching hrtf_spatial.comp HrtfPushConstants.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GpuHrtfPushConstants {
    pub source_count: u32,
    pub frame_count: u32,
    pub hrir_len: u32,
    pub history_stride: u32,
}
const _: () = assert!(size_of::<GpuHrtfPushConstants>() == 16);

/// Runtime probe summary for Vulkan Compute audio capabilities.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VulkanAudioComputeProbe {
    pub available: bool,
    pub hardware_gpu: bool,
    pub device_name: Option<String>,
    pub api_version: u32,
    pub dedicated_compute_queue: bool,
    pub compute_queue_family: Option<u32>,
    pub subgroup_size: u32,
    pub max_workgroup_invocations: u32,
    pub max_workgroup_size: [u32; 3],
    pub max_shared_memory_bytes: u32,
    pub timeline_semaphores_supported: bool,
}

/// Errors produced when opening or dispatching to the Vulkan Compute audio device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VulkanAudioComputeError {
    Unavailable(String),
    DeviceLost,
    Timeout,
    InvalidInput(String),
    DriverError(i32),
}

impl fmt::Display for VulkanAudioComputeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "Vulkan compute audio unavailable: {msg}"),
            Self::DeviceLost => f.write_str("Vulkan compute audio device lost (VK_ERROR_DEVICE_LOST)"),
            Self::Timeout => f.write_str("Vulkan compute audio wait timed out (VK_TIMEOUT)"),
            Self::InvalidInput(msg) => write!(f, "invalid Vulkan compute audio input: {msg}"),
            Self::DriverError(code) => write!(f, "Vulkan compute driver error ({code})"),
        }
    }
}

impl std::error::Error for VulkanAudioComputeError {}

/// Timing and synchronization metadata returned by a completed GPU compute dispatch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VulkanDispatchResult {
    pub elapsed_us: u32,
    pub slot_used: usize,
    pub timeline_value: u64,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod vk_ffi {
    use super::*;

    pub type VkResult = i32;
    pub type VkBool32 = u32;
    pub type VkFlags = u32;
    pub type VkDeviceSize = u64;
    pub type VkInstance = *mut c_void;
    pub type VkPhysicalDevice = *mut c_void;
    pub type VkDevice = *mut c_void;
    pub type VkQueue = *mut c_void;
    pub type VkCommandBuffer = *mut c_void;
    pub type VkBuffer = u64;
    pub type VkDeviceMemory = u64;
    pub type VkCommandPool = u64;
    pub type VkFence = u64;
    pub type VkSemaphore = u64;
    pub type VkShaderModule = u64;
    pub type VkDescriptorSetLayout = u64;
    pub type VkPipelineLayout = u64;
    pub type VkPipeline = u64;
    pub type VkPipelineCache = u64;
    pub type VkDescriptorPool = u64;
    pub type VkDescriptorSet = u64;

    pub const VK_API_VERSION_1_0: u32 = 1 << 22;
    pub const VK_API_VERSION_1_1: u32 = (1 << 22) | (1 << 12);
    pub const VK_API_VERSION_1_2: u32 = (1 << 22) | (2 << 12);

    pub const VK_STYPE_APPLICATION_INFO: u32 = 0;
    pub const VK_STYPE_INSTANCE_CREATE_INFO: u32 = 1;
    pub const VK_STYPE_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
    pub const VK_STYPE_DEVICE_CREATE_INFO: u32 = 3;
    pub const VK_STYPE_SUBMIT_INFO: u32 = 4;
    pub const VK_STYPE_MEMORY_ALLOCATE_INFO: u32 = 5;
    pub const VK_STYPE_FENCE_CREATE_INFO: u32 = 8;
    pub const VK_STYPE_SEMAPHORE_CREATE_INFO: u32 = 9;
    pub const VK_STYPE_BUFFER_CREATE_INFO: u32 = 12;
    pub const VK_STYPE_SHADER_MODULE_CREATE_INFO: u32 = 16;
    pub const VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
    pub const VK_STYPE_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
    pub const VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
    pub const VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;
    pub const VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO: u32 = 33;
    pub const VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO: u32 = 34;
    pub const VK_STYPE_WRITE_DESCRIPTOR_SET: u32 = 35;
    pub const VK_STYPE_COMMAND_POOL_CREATE_INFO: u32 = 39;
    pub const VK_STYPE_COMMAND_BUFFER_ALLOCATE_INFO: u32 = 40;
    pub const VK_STYPE_COMMAND_BUFFER_BEGIN_INFO: u32 = 42;
    pub const VK_STYPE_BUFFER_MEMORY_BARRIER: u32 = 44;
    pub const VK_STYPE_PHYSICAL_DEVICE_FEATURES_2: u32 = 1_000_059_000;
    pub const VK_STYPE_PHYSICAL_DEVICE_PROPERTIES_2: u32 = 1_000_059_001;
    pub const VK_STYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES: u32 = 1_000_094_000;
    pub const VK_STYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES: u32 = 1_000_207_000;
    pub const VK_STYPE_SEMAPHORE_TYPE_CREATE_INFO: u32 = 1_000_207_002;
    pub const VK_STYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO: u32 = 1_000_207_003;
    pub const VK_STYPE_SEMAPHORE_WAIT_INFO: u32 = 1_000_207_004;

    pub const VK_PIPELINE_BIND_POINT_COMPUTE: u32 = 1;
    pub const VK_SHADER_STAGE_COMPUTE_BIT: VkFlags = 0x20;
    pub const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: u32 = 7;
    pub const VK_BUFFER_USAGE_STORAGE_BUFFER_BIT: VkFlags = 0x20;
    pub const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x2;
    pub const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x4;
    pub const VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT: VkFlags = 0x2;
    pub const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: VkFlags = 0x1;
    pub const VK_SEMAPHORE_TYPE_TIMELINE: u32 = 1;
    pub const VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT: VkFlags = 0x800;
    pub const VK_PIPELINE_STAGE_HOST_BIT: VkFlags = 0x4000;
    pub const VK_ACCESS_SHADER_WRITE_BIT: VkFlags = 0x40;
    pub const VK_ACCESS_HOST_READ_BIT: VkFlags = 0x2000;
    pub const VK_QUEUE_FAMILY_IGNORED: u32 = !0u32;
    pub const VK_WHOLE_SIZE: VkDeviceSize = !0u64;

    pub const VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: u32 = 1;
    pub const VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: u32 = 2;
    pub const VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU: u32 = 3;

    #[repr(C)]
    pub struct VkApplicationInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub p_application_name: *const c_char,
        pub application_version: u32,
        pub p_engine_name: *const c_char,
        pub engine_version: u32,
        pub api_version: u32,
    }

    #[repr(C)]
    pub struct VkInstanceCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub p_application_info: *const VkApplicationInfo,
        pub enabled_layer_count: u32,
        pub pp_enabled_layer_names: *const *const c_char,
        pub enabled_extension_count: u32,
        pub pp_enabled_extension_names: *const *const c_char,
    }

    #[repr(C)]
    pub struct VkPhysicalDevicePropertiesRaw {
        pub api_version: u32,
        pub driver_version: u32,
        pub vendor_id: u32,
        pub device_id: u32,
        pub device_type: u32,
        pub device_name: [c_char; 256],
        pub _pad_before_compute: [u8; 512 - 276],
        pub max_compute_shared_memory_size: u32,
        pub max_compute_work_group_count: [u32; 3],
        pub max_compute_work_group_invocations: u32,
        pub max_compute_work_group_size: [u32; 3],
        pub _rest: [u8; 824 - 544],
    }
    const _: () = assert!(size_of::<VkPhysicalDevicePropertiesRaw>() == 824);

    #[repr(C)]
    pub struct VkPhysicalDeviceProperties2 {
        pub s_type: u32,
        pub p_next: *mut c_void,
        pub properties: VkPhysicalDevicePropertiesRaw,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkPhysicalDeviceProperties2>() == 840);

    #[repr(C)]
    pub struct VkPhysicalDeviceSubgroupProperties {
        pub s_type: u32,
        pub p_next: *mut c_void,
        pub subgroup_size: u32,
        pub supported_stages: VkFlags,
        pub supported_operations: VkFlags,
        pub quad_operations_in_all_stages: VkBool32,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkPhysicalDeviceSubgroupProperties>() == 32);

    #[repr(C)]
    pub struct VkPhysicalDeviceFeatures2 {
        pub s_type: u32,
        pub p_next: *mut c_void,
        pub _features: [VkBool32; 55],
    }

    #[repr(C)]
    pub struct VkPhysicalDeviceTimelineSemaphoreFeatures {
        pub s_type: u32,
        pub p_next: *mut c_void,
        pub timeline_semaphore: VkBool32,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkPhysicalDeviceTimelineSemaphoreFeatures>() == 24);

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkExtent3D {
        pub width: u32,
        pub height: u32,
        pub depth: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkQueueFamilyProperties {
        pub queue_flags: VkFlags,
        pub queue_count: u32,
        pub timestamp_valid_bits: u32,
        pub min_image_transfer_granularity: VkExtent3D,
    }
    const _: () = assert!(size_of::<VkQueueFamilyProperties>() == 24);

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkMemoryType {
        pub property_flags: VkFlags,
        pub heap_index: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkPhysicalDeviceMemoryPropertiesRaw {
        pub memory_type_count: u32,
        pub memory_types: [VkMemoryType; 32],
        pub _heaps: [u8; 520 - 4 - 256],
    }
    const _: () = assert!(size_of::<VkPhysicalDeviceMemoryPropertiesRaw>() == 520);

    #[repr(C)]
    pub struct VkDeviceQueueCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub queue_family_index: u32,
        pub queue_count: u32,
        pub p_queue_priorities: *const f32,
    }

    #[repr(C)]
    pub struct VkDeviceCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub queue_create_info_count: u32,
        pub p_queue_create_infos: *const VkDeviceQueueCreateInfo,
        pub enabled_layer_count: u32,
        pub pp_enabled_layer_names: *const *const c_char,
        pub enabled_extension_count: u32,
        pub pp_enabled_extension_names: *const *const c_char,
        pub p_enabled_features: *const c_void,
    }

    #[repr(C)]
    pub struct VkShaderModuleCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub code_size: usize,
        pub p_code: *const u32,
    }

    #[repr(C)]
    pub struct VkDescriptorSetLayoutBinding {
        pub binding: u32,
        pub descriptor_type: u32,
        pub descriptor_count: u32,
        pub stage_flags: VkFlags,
        pub p_immutable_samplers: *const u64,
    }

    #[repr(C)]
    pub struct VkDescriptorSetLayoutCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub binding_count: u32,
        pub p_bindings: *const VkDescriptorSetLayoutBinding,
    }

    #[repr(C)]
    pub struct VkPushConstantRange {
        pub stage_flags: VkFlags,
        pub offset: u32,
        pub size: u32,
    }

    #[repr(C)]
    pub struct VkPipelineLayoutCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub set_layout_count: u32,
        pub p_set_layouts: *const VkDescriptorSetLayout,
        pub push_constant_range_count: u32,
        pub p_push_constant_ranges: *const VkPushConstantRange,
    }

    #[repr(C)]
    pub struct VkPipelineShaderStageCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub stage: VkFlags,
        pub module: VkShaderModule,
        pub p_name: *const c_char,
        pub p_specialization_info: *const c_void,
    }

    #[repr(C)]
    pub struct VkComputePipelineCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub stage: VkPipelineShaderStageCreateInfo,
        pub layout: VkPipelineLayout,
        pub base_pipeline_handle: VkPipeline,
        pub base_pipeline_index: i32,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkComputePipelineCreateInfo>() == 96);

    #[repr(C)]
    pub struct VkDescriptorPoolSize {
        pub ty: u32,
        pub descriptor_count: u32,
    }

    #[repr(C)]
    pub struct VkDescriptorPoolCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub max_sets: u32,
        pub pool_size_count: u32,
        pub p_pool_sizes: *const VkDescriptorPoolSize,
    }

    #[repr(C)]
    pub struct VkDescriptorSetAllocateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub descriptor_pool: VkDescriptorPool,
        pub descriptor_set_count: u32,
        pub p_set_layouts: *const VkDescriptorSetLayout,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkDescriptorBufferInfo {
        pub buffer: VkBuffer,
        pub offset: VkDeviceSize,
        pub range: VkDeviceSize,
    }
    const _: () = assert!(size_of::<VkDescriptorBufferInfo>() == 24);

    #[repr(C)]
    pub struct VkWriteDescriptorSet {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub dst_set: VkDescriptorSet,
        pub dst_binding: u32,
        pub dst_array_element: u32,
        pub descriptor_count: u32,
        pub descriptor_type: u32,
        pub p_image_info: *const c_void,
        pub p_buffer_info: *const VkDescriptorBufferInfo,
        pub p_texel_buffer_view: *const c_void,
    }

    #[repr(C)]
    pub struct VkBufferCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub size: VkDeviceSize,
        pub usage: VkFlags,
        pub sharing_mode: u32,
        pub queue_family_index_count: u32,
        pub p_queue_family_indices: *const u32,
    }

    #[repr(C)]
    pub struct VkMemoryRequirements {
        pub size: VkDeviceSize,
        pub alignment: VkDeviceSize,
        pub memory_type_bits: u32,
    }

    #[repr(C)]
    pub struct VkMemoryAllocateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub allocation_size: VkDeviceSize,
        pub memory_type_index: u32,
    }

    #[repr(C)]
    pub struct VkCommandPoolCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub queue_family_index: u32,
    }

    #[repr(C)]
    pub struct VkCommandBufferAllocateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub command_pool: VkCommandPool,
        pub level: u32,
        pub command_buffer_count: u32,
    }

    #[repr(C)]
    pub struct VkCommandBufferBeginInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub p_inheritance_info: *const c_void,
    }

    #[repr(C)]
    pub struct VkBufferMemoryBarrier {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub src_access_mask: VkFlags,
        pub dst_access_mask: VkFlags,
        pub src_queue_family_index: u32,
        pub dst_queue_family_index: u32,
        pub buffer: VkBuffer,
        pub offset: VkDeviceSize,
        pub size: VkDeviceSize,
    }

    #[repr(C)]
    pub struct VkFenceCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
    }

    #[repr(C)]
    pub struct VkSemaphoreTypeCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub semaphore_type: u32,
        pub initial_value: u64,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkSemaphoreTypeCreateInfo>() == 32);

    #[repr(C)]
    pub struct VkSemaphoreCreateInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
    }

    #[repr(C)]
    pub struct VkTimelineSemaphoreSubmitInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub wait_semaphore_value_count: u32,
        pub p_wait_semaphore_values: *const u64,
        pub signal_semaphore_value_count: u32,
        pub p_signal_semaphore_values: *const u64,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkTimelineSemaphoreSubmitInfo>() == 48);

    #[repr(C)]
    pub struct VkSemaphoreWaitInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub flags: VkFlags,
        pub semaphore_count: u32,
        pub p_semaphores: *const VkSemaphore,
        pub p_values: *const u64,
    }
    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(size_of::<VkSemaphoreWaitInfo>() == 40);

    #[repr(C)]
    pub struct VkSubmitInfo {
        pub s_type: u32,
        pub p_next: *const c_void,
        pub wait_semaphore_count: u32,
        pub p_wait_semaphores: *const VkSemaphore,
        pub p_wait_dst_stage_mask: *const VkFlags,
        pub command_buffer_count: u32,
        pub p_command_buffers: *const VkCommandBuffer,
        pub signal_semaphore_count: u32,
        pub p_signal_semaphores: *const VkSemaphore,
    }

    pub type PfnGetInstanceProcAddr =
        unsafe extern "C" fn(VkInstance, *const c_char) -> *const c_void;
    pub type PfnEnumerateInstanceVersion = unsafe extern "C" fn(*mut u32) -> VkResult;
    pub type PfnCreateInstance =
        unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> VkResult;
    pub type PfnDestroyInstance = unsafe extern "C" fn(VkInstance, *const c_void);
    pub type PfnEnumeratePhysicalDevices =
        unsafe extern "C" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
    pub type PfnGetPhysicalDeviceProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDevicePropertiesRaw);
    pub type PfnGetPhysicalDeviceProperties2 =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties2);
    pub type PfnGetPhysicalDeviceFeatures2 =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceFeatures2);
    pub type PfnGetPhysicalDeviceQueueFamilyProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
    pub type PfnGetPhysicalDeviceMemoryProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceMemoryPropertiesRaw);
    pub type PfnCreateDevice = unsafe extern "C" fn(
        VkPhysicalDevice,
        *const VkDeviceCreateInfo,
        *const c_void,
        *mut VkDevice,
    ) -> VkResult;
    pub type PfnDestroyDevice = unsafe extern "C" fn(VkDevice, *const c_void);
    pub type PfnDeviceWaitIdle = unsafe extern "C" fn(VkDevice) -> VkResult;
    pub type PfnGetDeviceQueue = unsafe extern "C" fn(VkDevice, u32, u32, *mut VkQueue);
    pub type PfnCreateShaderModule = unsafe extern "C" fn(
        VkDevice,
        *const VkShaderModuleCreateInfo,
        *const c_void,
        *mut VkShaderModule,
    ) -> VkResult;
    pub type PfnDestroyShaderModule = unsafe extern "C" fn(VkDevice, VkShaderModule, *const c_void);
    pub type PfnCreateDescriptorSetLayout = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorSetLayoutCreateInfo,
        *const c_void,
        *mut VkDescriptorSetLayout,
    ) -> VkResult;
    pub type PfnDestroyDescriptorSetLayout =
        unsafe extern "C" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
    pub type PfnCreatePipelineLayout = unsafe extern "C" fn(
        VkDevice,
        *const VkPipelineLayoutCreateInfo,
        *const c_void,
        *mut VkPipelineLayout,
    ) -> VkResult;
    pub type PfnDestroyPipelineLayout =
        unsafe extern "C" fn(VkDevice, VkPipelineLayout, *const c_void);
    pub type PfnCreateComputePipelines = unsafe extern "C" fn(
        VkDevice,
        VkPipelineCache,
        u32,
        *const VkComputePipelineCreateInfo,
        *const c_void,
        *mut VkPipeline,
    ) -> VkResult;
    pub type PfnDestroyPipeline = unsafe extern "C" fn(VkDevice, VkPipeline, *const c_void);
    pub type PfnCreateDescriptorPool = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorPoolCreateInfo,
        *const c_void,
        *mut VkDescriptorPool,
    ) -> VkResult;
    pub type PfnDestroyDescriptorPool =
        unsafe extern "C" fn(VkDevice, VkDescriptorPool, *const c_void);
    pub type PfnAllocateDescriptorSets = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorSetAllocateInfo,
        *mut VkDescriptorSet,
    ) -> VkResult;
    pub type PfnUpdateDescriptorSets =
        unsafe extern "C" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
    pub type PfnCreateBuffer = unsafe extern "C" fn(
        VkDevice,
        *const VkBufferCreateInfo,
        *const c_void,
        *mut VkBuffer,
    ) -> VkResult;
    pub type PfnDestroyBuffer = unsafe extern "C" fn(VkDevice, VkBuffer, *const c_void);
    pub type PfnGetBufferMemoryRequirements =
        unsafe extern "C" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
    pub type PfnAllocateMemory = unsafe extern "C" fn(
        VkDevice,
        *const VkMemoryAllocateInfo,
        *const c_void,
        *mut VkDeviceMemory,
    ) -> VkResult;
    pub type PfnFreeMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory, *const c_void);
    pub type PfnBindBufferMemory =
        unsafe extern "C" fn(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) -> VkResult;
    pub type PfnMapMemory = unsafe extern "C" fn(
        VkDevice,
        VkDeviceMemory,
        VkDeviceSize,
        VkDeviceSize,
        VkFlags,
        *mut *mut c_void,
    ) -> VkResult;
    pub type PfnUnmapMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory);
    pub type PfnCreateCommandPool = unsafe extern "C" fn(
        VkDevice,
        *const VkCommandPoolCreateInfo,
        *const c_void,
        *mut VkCommandPool,
    ) -> VkResult;
    pub type PfnDestroyCommandPool = unsafe extern "C" fn(VkDevice, VkCommandPool, *const c_void);
    pub type PfnAllocateCommandBuffers = unsafe extern "C" fn(
        VkDevice,
        *const VkCommandBufferAllocateInfo,
        *mut VkCommandBuffer,
    ) -> VkResult;
    pub type PfnBeginCommandBuffer =
        unsafe extern "C" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> VkResult;
    pub type PfnEndCommandBuffer = unsafe extern "C" fn(VkCommandBuffer) -> VkResult;
    pub type PfnResetCommandBuffer = unsafe extern "C" fn(VkCommandBuffer, VkFlags) -> VkResult;
    pub type PfnCmdBindPipeline = unsafe extern "C" fn(VkCommandBuffer, u32, VkPipeline);
    pub type PfnCmdBindDescriptorSets = unsafe extern "C" fn(
        VkCommandBuffer,
        u32,
        VkPipelineLayout,
        u32,
        u32,
        *const VkDescriptorSet,
        u32,
        *const u32,
    );
    pub type PfnCmdPushConstants =
        unsafe extern "C" fn(VkCommandBuffer, VkPipelineLayout, VkFlags, u32, u32, *const c_void);
    pub type PfnCmdDispatch = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32);
    pub type PfnCmdPipelineBarrier = unsafe extern "C" fn(
        VkCommandBuffer,
        VkFlags,
        VkFlags,
        VkFlags,
        u32,
        *const c_void,
        u32,
        *const VkBufferMemoryBarrier,
        u32,
        *const c_void,
    );
    pub type PfnCreateFence = unsafe extern "C" fn(
        VkDevice,
        *const VkFenceCreateInfo,
        *const c_void,
        *mut VkFence,
    ) -> VkResult;
    pub type PfnDestroyFence = unsafe extern "C" fn(VkDevice, VkFence, *const c_void);
    pub type PfnWaitForFences =
        unsafe extern "C" fn(VkDevice, u32, *const VkFence, VkBool32, u64) -> VkResult;
    pub type PfnResetFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence) -> VkResult;
    pub type PfnCreateSemaphore = unsafe extern "C" fn(
        VkDevice,
        *const VkSemaphoreCreateInfo,
        *const c_void,
        *mut VkSemaphore,
    ) -> VkResult;
    pub type PfnDestroySemaphore = unsafe extern "C" fn(VkDevice, VkSemaphore, *const c_void);
    pub type PfnWaitSemaphores =
        unsafe extern "C" fn(VkDevice, *const VkSemaphoreWaitInfo, u64) -> VkResult;
    pub type PfnQueueSubmit =
        unsafe extern "C" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> VkResult;

    #[derive(Clone, Copy)]
    pub struct VkComputeFns {
        pub destroy_instance: PfnDestroyInstance,
        pub destroy_device: PfnDestroyDevice,
        pub device_wait_idle: PfnDeviceWaitIdle,
        pub get_device_queue: PfnGetDeviceQueue,
        pub create_shader_module: PfnCreateShaderModule,
        pub destroy_shader_module: PfnDestroyShaderModule,
        pub create_desc_set_layout: PfnCreateDescriptorSetLayout,
        pub destroy_desc_set_layout: PfnDestroyDescriptorSetLayout,
        pub create_pipeline_layout: PfnCreatePipelineLayout,
        pub destroy_pipeline_layout: PfnDestroyPipelineLayout,
        pub create_compute_pipelines: PfnCreateComputePipelines,
        pub destroy_pipeline: PfnDestroyPipeline,
        pub create_desc_pool: PfnCreateDescriptorPool,
        pub destroy_desc_pool: PfnDestroyDescriptorPool,
        pub allocate_desc_sets: PfnAllocateDescriptorSets,
        pub update_desc_sets: PfnUpdateDescriptorSets,
        pub create_buffer: PfnCreateBuffer,
        pub destroy_buffer: PfnDestroyBuffer,
        pub get_buffer_mem_req: PfnGetBufferMemoryRequirements,
        pub allocate_memory: PfnAllocateMemory,
        pub free_memory: PfnFreeMemory,
        pub bind_buffer_mem: PfnBindBufferMemory,
        pub map_memory: PfnMapMemory,
        pub unmap_memory: PfnUnmapMemory,
        pub create_command_pool: PfnCreateCommandPool,
        pub destroy_command_pool: PfnDestroyCommandPool,
        pub allocate_command_buffers: PfnAllocateCommandBuffers,
        pub begin_command_buffer: PfnBeginCommandBuffer,
        pub end_command_buffer: PfnEndCommandBuffer,
        pub reset_command_buffer: PfnResetCommandBuffer,
        pub cmd_bind_pipeline: PfnCmdBindPipeline,
        pub cmd_bind_desc_sets: PfnCmdBindDescriptorSets,
        pub cmd_push_constants: PfnCmdPushConstants,
        pub cmd_dispatch: PfnCmdDispatch,
        pub cmd_pipeline_barrier: PfnCmdPipelineBarrier,
        pub create_fence: PfnCreateFence,
        pub destroy_fence: PfnDestroyFence,
        pub wait_for_fences: PfnWaitForFences,
        pub reset_fences: PfnResetFences,
        pub create_semaphore: PfnCreateSemaphore,
        pub destroy_semaphore: PfnDestroySemaphore,
        pub wait_semaphores: Option<PfnWaitSemaphores>,
        pub queue_submit: PfnQueueSubmit,
    }

    pub unsafe fn load_proc<T: Copy>(
        get_proc: PfnGetInstanceProcAddr,
        instance: VkInstance,
        name: &'static [u8],
    ) -> Result<T, VulkanAudioComputeError> {
        let ptr = unsafe { get_proc(instance, name.as_ptr().cast()) };
        if ptr.is_null() {
            let label = CStr::from_bytes_with_nul(name)
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(VulkanAudioComputeError::Unavailable(format!(
                "missing Vulkan compute symbol {label}"
            )));
        }
        Ok(unsafe { std::mem::transmute_copy(&ptr) })
    }

    pub unsafe fn load_proc_opt<T: Copy>(
        get_proc: PfnGetInstanceProcAddr,
        instance: VkInstance,
        name: &'static [u8],
    ) -> Option<T> {
        let ptr = unsafe { get_proc(instance, name.as_ptr().cast()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy(&ptr) })
        }
    }

    pub fn map_vk_result(res: VkResult) -> Result<(), VulkanAudioComputeError> {
        match res {
            VK_SUCCESS => Ok(()),
            VK_TIMEOUT => Err(VulkanAudioComputeError::Timeout),
            VK_ERROR_DEVICE_LOST => Err(VulkanAudioComputeError::DeviceLost),
            other => Err(VulkanAudioComputeError::DriverError(other)),
        }
    }

    pub fn create_compute_instance() -> Result<(Library, VkInstance, PfnGetInstanceProcAddr, u32), VulkanAudioComputeError> {
        #[cfg(target_os = "windows")]
        const VULKAN_LIB: &str = "vulkan-1.dll";
        #[cfg(not(target_os = "windows"))]
        const VULKAN_LIB: &str = "libvulkan.so.1";

        let lib = unsafe { Library::new(VULKAN_LIB) }
            .map_err(|e| VulkanAudioComputeError::Unavailable(format!("{VULKAN_LIB}: {e}")))?;
        let get_proc: PfnGetInstanceProcAddr = unsafe {
            *lib.get::<PfnGetInstanceProcAddr>(b"vkGetInstanceProcAddr\0")
                .map_err(|e| {
                    VulkanAudioComputeError::Unavailable(format!(
                        "vkGetInstanceProcAddr missing: {e}"
                    ))
                })?
        };
        let create_instance: PfnCreateInstance =
            unsafe { load_proc(get_proc, ptr::null_mut(), b"vkCreateInstance\0") }?;

        let mut api_version = VK_API_VERSION_1_0;
        if let Some(enum_ver) = unsafe {
            load_proc_opt::<PfnEnumerateInstanceVersion>(
                get_proc,
                ptr::null_mut(),
                b"vkEnumerateInstanceVersion\0",
            )
        } {
            let mut ver = 0u32;
            if unsafe { enum_ver(&mut ver) } == VK_SUCCESS {
                if ver >= VK_API_VERSION_1_2 {
                    api_version = VK_API_VERSION_1_2;
                } else if ver >= VK_API_VERSION_1_1 {
                    api_version = VK_API_VERSION_1_1;
                }
            }
        }

        let app_name = b"HexTkAudioCompute\0";
        let app_info = VkApplicationInfo {
            s_type: VK_STYPE_APPLICATION_INFO,
            p_next: ptr::null(),
            p_application_name: app_name.as_ptr().cast(),
            application_version: 1,
            p_engine_name: app_name.as_ptr().cast(),
            engine_version: 1,
            api_version,
        };
        let create_info = VkInstanceCreateInfo {
            s_type: VK_STYPE_INSTANCE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            p_application_info: &app_info,
            enabled_layer_count: 0,
            pp_enabled_layer_names: ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: ptr::null(),
        };
        let mut instance = ptr::null_mut();
        let res = unsafe { create_instance(&create_info, ptr::null(), &mut instance) };
        if res != VK_SUCCESS || instance.is_null() {
            return Err(VulkanAudioComputeError::Unavailable(format!(
                "vkCreateInstance failed ({res})"
            )));
        }
        Ok((lib, instance, get_proc, api_version))
    }

    pub fn device_rank(device_type: u32, name: &str) -> u8 {
        if crate::gpu::is_software_driver_name(name) {
            return 1;
        }
        match device_type {
            VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU => 4,
            VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU => 3,
            VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU => 2,
            _ => 1,
        }
    }

    pub fn device_is_hardware(device_type: u32, name: &str) -> bool {
        matches!(
            device_type,
            VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
                | VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU
                | VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU
        ) && !crate::gpu::is_software_driver_name(name)
    }

    pub fn pick_best_compute_physical_device(
        instance: VkInstance,
        get_proc: PfnGetInstanceProcAddr,
        instance_api_version: u32,
    ) -> Result<(VkPhysicalDevice, VulkanAudioComputeProbe), VulkanAudioComputeError> {
        let enum_devs: PfnEnumeratePhysicalDevices =
            unsafe { load_proc(get_proc, instance, b"vkEnumeratePhysicalDevices\0") }?;
        let get_props: PfnGetPhysicalDeviceProperties =
            unsafe { load_proc(get_proc, instance, b"vkGetPhysicalDeviceProperties\0") }?;
        let get_qprops: PfnGetPhysicalDeviceQueueFamilyProperties = unsafe {
            load_proc(
                get_proc,
                instance,
                b"vkGetPhysicalDeviceQueueFamilyProperties\0",
            )
        }?;
        let get_props2 = if instance_api_version >= VK_API_VERSION_1_1 {
            unsafe {
                load_proc_opt::<PfnGetPhysicalDeviceProperties2>(
                    get_proc,
                    instance,
                    b"vkGetPhysicalDeviceProperties2\0",
                )
            }
        } else {
            None
        };
        let get_features2 = if instance_api_version >= VK_API_VERSION_1_2 {
            unsafe {
                load_proc_opt::<PfnGetPhysicalDeviceFeatures2>(
                    get_proc,
                    instance,
                    b"vkGetPhysicalDeviceFeatures2\0",
                )
            }
        } else {
            None
        };

        let mut dev_count = 0u32;
        map_vk_result(unsafe { enum_devs(instance, &mut dev_count, ptr::null_mut()) })?;
        if dev_count == 0 {
            return Err(VulkanAudioComputeError::Unavailable(
                "no Vulkan physical devices found".into(),
            ));
        }
        let mut devs = vec![ptr::null_mut(); dev_count as usize];
        map_vk_result(unsafe { enum_devs(instance, &mut dev_count, devs.as_mut_ptr()) })?;
        devs.truncate(dev_count as usize);

        let mut best: Option<(u8, VkPhysicalDevice, VulkanAudioComputeProbe)> = None;
        for phys in devs {
            let mut props: VkPhysicalDevicePropertiesRaw = unsafe { zeroed() };
            unsafe { get_props(phys, &mut props) };
            let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }
                .to_string_lossy()
                .into_owned();

            let mut qcount = 0u32;
            unsafe { get_qprops(phys, &mut qcount, ptr::null_mut()) };
            if qcount == 0 {
                continue;
            }
            let mut qprops = vec![unsafe { zeroed::<VkQueueFamilyProperties>() }; qcount as usize];
            unsafe { get_qprops(phys, &mut qcount, qprops.as_mut_ptr()) };
            qprops.truncate(qcount as usize);

            let families: Vec<ComputeQueueFamilyInfo> = qprops
                .iter()
                .enumerate()
                .map(|(idx, q)| ComputeQueueFamilyInfo {
                    family_index: idx as u32,
                    queue_flags: q.queue_flags,
                    queue_count: q.queue_count,
                })
                .collect();
            let Some(selected_q) = select_compute_queue_family(&families) else {
                continue;
            };

            let mut subgroup_size = 0u32;
            if props.api_version >= VK_API_VERSION_1_1 {
                if let Some(gp2) = get_props2 {
                    let mut subgroup = VkPhysicalDeviceSubgroupProperties {
                        s_type: VK_STYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES,
                        p_next: ptr::null_mut(),
                        subgroup_size: 0,
                        supported_stages: 0,
                        supported_operations: 0,
                        quad_operations_in_all_stages: 0,
                    };
                    let mut props2 = VkPhysicalDeviceProperties2 {
                        s_type: VK_STYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                        p_next: (&mut subgroup as *mut VkPhysicalDeviceSubgroupProperties).cast(),
                        properties: unsafe { zeroed() },
                    };
                    unsafe { gp2(phys, &mut props2) };
                    subgroup_size = subgroup.subgroup_size;
                }
            }

            let mut timeline_supported = false;
            if props.api_version >= VK_API_VERSION_1_2 {
                if let Some(gf2) = get_features2 {
                    let mut tl = VkPhysicalDeviceTimelineSemaphoreFeatures {
                        s_type: VK_STYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES,
                        p_next: ptr::null_mut(),
                        timeline_semaphore: 0,
                    };
                    let mut feats2 = VkPhysicalDeviceFeatures2 {
                        s_type: VK_STYPE_PHYSICAL_DEVICE_FEATURES_2,
                        p_next: (&mut tl as *mut VkPhysicalDeviceTimelineSemaphoreFeatures).cast(),
                        _features: [0; 55],
                    };
                    unsafe { gf2(phys, &mut feats2) };
                    timeline_supported = tl.timeline_semaphore != 0;
                }
            }

            let hardware_gpu = device_is_hardware(props.device_type, &name);
            let rank = device_rank(props.device_type, &name)
                .saturating_mul(2)
                .saturating_add(u8::from(selected_q.dedicated));
            let probe = VulkanAudioComputeProbe {
                available: true,
                hardware_gpu,
                device_name: Some(name),
                api_version: props.api_version,
                dedicated_compute_queue: selected_q.dedicated,
                compute_queue_family: Some(selected_q.family_index),
                subgroup_size,
                max_workgroup_invocations: props.max_compute_work_group_invocations,
                max_workgroup_size: props.max_compute_work_group_size,
                max_shared_memory_bytes: props.max_compute_shared_memory_size,
                timeline_semaphores_supported: timeline_supported,
            };
            if best.as_ref().is_none_or(|(r, _, _)| rank > *r) {
                best = Some((rank, phys, probe));
            }
        }

        best.map(|(_, phys, probe)| (phys, probe))
            .ok_or_else(|| {
                VulkanAudioComputeError::Unavailable(
                    "no compute-capable Vulkan physical device found".into(),
                )
            })
    }

    pub fn load_compute_fns(
        get_proc: PfnGetInstanceProcAddr,
        instance: VkInstance,
    ) -> Result<VkComputeFns, VulkanAudioComputeError> {
        unsafe {
            Ok(VkComputeFns {
                destroy_instance: load_proc(get_proc, instance, b"vkDestroyInstance\0")?,
                destroy_device: load_proc(get_proc, instance, b"vkDestroyDevice\0")?,
                device_wait_idle: load_proc(get_proc, instance, b"vkDeviceWaitIdle\0")?,
                get_device_queue: load_proc(get_proc, instance, b"vkGetDeviceQueue\0")?,
                create_shader_module: load_proc(get_proc, instance, b"vkCreateShaderModule\0")?,
                destroy_shader_module: load_proc(get_proc, instance, b"vkDestroyShaderModule\0")?,
                create_desc_set_layout: load_proc(
                    get_proc,
                    instance,
                    b"vkCreateDescriptorSetLayout\0",
                )?,
                destroy_desc_set_layout: load_proc(
                    get_proc,
                    instance,
                    b"vkDestroyDescriptorSetLayout\0",
                )?,
                create_pipeline_layout: load_proc(get_proc, instance, b"vkCreatePipelineLayout\0")?,
                destroy_pipeline_layout: load_proc(
                    get_proc,
                    instance,
                    b"vkDestroyPipelineLayout\0",
                )?,
                create_compute_pipelines: load_proc(
                    get_proc,
                    instance,
                    b"vkCreateComputePipelines\0",
                )?,
                destroy_pipeline: load_proc(get_proc, instance, b"vkDestroyPipeline\0")?,
                create_desc_pool: load_proc(get_proc, instance, b"vkCreateDescriptorPool\0")?,
                destroy_desc_pool: load_proc(get_proc, instance, b"vkDestroyDescriptorPool\0")?,
                allocate_desc_sets: load_proc(get_proc, instance, b"vkAllocateDescriptorSets\0")?,
                update_desc_sets: load_proc(get_proc, instance, b"vkUpdateDescriptorSets\0")?,
                create_buffer: load_proc(get_proc, instance, b"vkCreateBuffer\0")?,
                destroy_buffer: load_proc(get_proc, instance, b"vkDestroyBuffer\0")?,
                get_buffer_mem_req: load_proc(
                    get_proc,
                    instance,
                    b"vkGetBufferMemoryRequirements\0",
                )?,
                allocate_memory: load_proc(get_proc, instance, b"vkAllocateMemory\0")?,
                free_memory: load_proc(get_proc, instance, b"vkFreeMemory\0")?,
                bind_buffer_mem: load_proc(get_proc, instance, b"vkBindBufferMemory\0")?,
                map_memory: load_proc(get_proc, instance, b"vkMapMemory\0")?,
                unmap_memory: load_proc(get_proc, instance, b"vkUnmapMemory\0")?,
                create_command_pool: load_proc(get_proc, instance, b"vkCreateCommandPool\0")?,
                destroy_command_pool: load_proc(get_proc, instance, b"vkDestroyCommandPool\0")?,
                allocate_command_buffers: load_proc(
                    get_proc,
                    instance,
                    b"vkAllocateCommandBuffers\0",
                )?,
                begin_command_buffer: load_proc(get_proc, instance, b"vkBeginCommandBuffer\0")?,
                end_command_buffer: load_proc(get_proc, instance, b"vkEndCommandBuffer\0")?,
                reset_command_buffer: load_proc(get_proc, instance, b"vkResetCommandBuffer\0")?,
                cmd_bind_pipeline: load_proc(get_proc, instance, b"vkCmdBindPipeline\0")?,
                cmd_bind_desc_sets: load_proc(get_proc, instance, b"vkCmdBindDescriptorSets\0")?,
                cmd_push_constants: load_proc(get_proc, instance, b"vkCmdPushConstants\0")?,
                cmd_dispatch: load_proc(get_proc, instance, b"vkCmdDispatch\0")?,
                cmd_pipeline_barrier: load_proc(get_proc, instance, b"vkCmdPipelineBarrier\0")?,
                create_fence: load_proc(get_proc, instance, b"vkCreateFence\0")?,
                destroy_fence: load_proc(get_proc, instance, b"vkDestroyFence\0")?,
                wait_for_fences: load_proc(get_proc, instance, b"vkWaitForFences\0")?,
                reset_fences: load_proc(get_proc, instance, b"vkResetFences\0")?,
                create_semaphore: load_proc(get_proc, instance, b"vkCreateSemaphore\0")?,
                destroy_semaphore: load_proc(get_proc, instance, b"vkDestroySemaphore\0")?,
                wait_semaphores: load_proc_opt(get_proc, instance, b"vkWaitSemaphores\0"),
                queue_submit: load_proc(get_proc, instance, b"vkQueueSubmit\0")?,
            })
        }
    }

    pub fn find_host_coherent_memory_type(
        mem_props: &VkPhysicalDeviceMemoryPropertiesRaw,
        type_bits: u32,
    ) -> Option<u32> {
        let required = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
        let count = mem_props.memory_type_count.min(32);
        for i in 0..count {
            let matches_bits = (type_bits & (1u32 << i)) != 0;
            let matches_flags = (mem_props.memory_types[i as usize].property_flags & required) == required;
            if matches_bits && matches_flags {
                return Some(i);
            }
        }
        None
    }

    pub struct HostCoherentSsbo {
        pub buffer: VkBuffer,
        pub memory: VkDeviceMemory,
        pub mapped: *mut u8,
        pub capacity_bytes: usize,
    }

    impl HostCoherentSsbo {
        pub fn new(
            fns: &VkComputeFns,
            device: VkDevice,
            mem_props: &VkPhysicalDeviceMemoryPropertiesRaw,
            min_bytes: usize,
        ) -> Result<Self, VulkanAudioComputeError> {
            let capacity_bytes = min_bytes.max(256).next_power_of_two();
            let buf_info = VkBufferCreateInfo {
                s_type: VK_STYPE_BUFFER_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                size: capacity_bytes as VkDeviceSize,
                usage: VK_BUFFER_USAGE_STORAGE_BUFFER_BIT,
                sharing_mode: 0,
                queue_family_index_count: 0,
                p_queue_family_indices: ptr::null(),
            };
            let mut buffer = 0u64;
            map_vk_result(unsafe {
                (fns.create_buffer)(device, &buf_info, ptr::null(), &mut buffer)
            })?;

            let mut req: VkMemoryRequirements = unsafe { zeroed() };
            unsafe { (fns.get_buffer_mem_req)(device, buffer, &mut req) };
            let Some(mem_type) = find_host_coherent_memory_type(mem_props, req.memory_type_bits)
            else {
                unsafe { (fns.destroy_buffer)(device, buffer, ptr::null()) };
                return Err(VulkanAudioComputeError::Unavailable(
                    "no host-visible coherent Vulkan memory type available".into(),
                ));
            };

            let alloc_info = VkMemoryAllocateInfo {
                s_type: VK_STYPE_MEMORY_ALLOCATE_INFO,
                p_next: ptr::null(),
                allocation_size: req.size,
                memory_type_index: mem_type,
            };
            let mut memory = 0u64;
            if let Err(err) = map_vk_result(unsafe {
                (fns.allocate_memory)(device, &alloc_info, ptr::null(), &mut memory)
            }) {
                unsafe { (fns.destroy_buffer)(device, buffer, ptr::null()) };
                return Err(err);
            }

            if let Err(err) =
                map_vk_result(unsafe { (fns.bind_buffer_mem)(device, buffer, memory, 0) })
            {
                unsafe {
                    (fns.free_memory)(device, memory, ptr::null());
                    (fns.destroy_buffer)(device, buffer, ptr::null());
                }
                return Err(err);
            }

            let mut mapped_ptr = ptr::null_mut();
            if let Err(err) = map_vk_result(unsafe {
                (fns.map_memory)(device, memory, 0, VK_WHOLE_SIZE, 0, &mut mapped_ptr)
            }) {
                unsafe {
                    (fns.free_memory)(device, memory, ptr::null());
                    (fns.destroy_buffer)(device, buffer, ptr::null());
                }
                return Err(err);
            }

            Ok(Self {
                buffer,
                memory,
                mapped: mapped_ptr.cast(),
                capacity_bytes,
            })
        }

        pub fn ensure_capacity(
            &mut self,
            fns: &VkComputeFns,
            device: VkDevice,
            mem_props: &VkPhysicalDeviceMemoryPropertiesRaw,
            required_bytes: usize,
        ) -> Result<bool, VulkanAudioComputeError> {
            if required_bytes <= self.capacity_bytes {
                return Ok(false);
            }
            let replacement = Self::new(fns, device, mem_props, required_bytes)?;
            self.destroy(fns, device);
            *self = replacement;
            Ok(true)
        }

        pub fn write_bytes(&mut self, bytes: &[u8]) {
            if !bytes.is_empty() {
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), self.mapped, bytes.len());
                }
            }
        }

        pub fn read_bytes(&self, out: &mut [u8]) {
            if !out.is_empty() {
                unsafe {
                    ptr::copy_nonoverlapping(self.mapped, out.as_mut_ptr(), out.len());
                }
            }
        }

        pub fn destroy(&mut self, fns: &VkComputeFns, device: VkDevice) {
            unsafe {
                if !self.mapped.is_null() && self.memory != 0 {
                    (fns.unmap_memory)(device, self.memory);
                    self.mapped = ptr::null_mut();
                }
                if self.buffer != 0 {
                    (fns.destroy_buffer)(device, self.buffer, ptr::null());
                    self.buffer = 0;
                }
                if self.memory != 0 {
                    (fns.free_memory)(device, self.memory, ptr::null());
                    self.memory = 0;
                }
            }
            self.capacity_bytes = 0;
        }
    }

    pub struct ComputePipelineBundle {
        pub desc_set_layout: VkDescriptorSetLayout,
        pub pipeline_layout: VkPipelineLayout,
        pub pipeline: VkPipeline,
        pub desc_sets: [VkDescriptorSet; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS],
        pub buffers: [Vec<HostCoherentSsbo>; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS],
    }

    impl ComputePipelineBundle {
        pub fn create(
            fns: &VkComputeFns,
            device: VkDevice,
            mem_props: &VkPhysicalDeviceMemoryPropertiesRaw,
            desc_pool: VkDescriptorPool,
            spirv_words: &[u32],
            binding_count: usize,
            push_constant_bytes: u32,
            initial_buffer_bytes: usize,
        ) -> Result<Self, VulkanAudioComputeError> {
            validate_spirv_compute_module(spirv_words).map_err(|e| {
                VulkanAudioComputeError::InvalidInput(format!("invalid SPIR-V module: {e}"))
            })?;

            let bindings: Vec<VkDescriptorSetLayoutBinding> = (0..binding_count)
                .map(|b| VkDescriptorSetLayoutBinding {
                    binding: b as u32,
                    descriptor_type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                    descriptor_count: 1,
                    stage_flags: VK_SHADER_STAGE_COMPUTE_BIT,
                    p_immutable_samplers: ptr::null(),
                })
                .collect();
            let layout_info = VkDescriptorSetLayoutCreateInfo {
                s_type: VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                binding_count: bindings.len() as u32,
                p_bindings: bindings.as_ptr(),
            };
            let mut desc_set_layout = 0u64;
            map_vk_result(unsafe {
                (fns.create_desc_set_layout)(device, &layout_info, ptr::null(), &mut desc_set_layout)
            })?;

            let push_range = VkPushConstantRange {
                stage_flags: VK_SHADER_STAGE_COMPUTE_BIT,
                offset: 0,
                size: push_constant_bytes,
            };
            let pl_info = VkPipelineLayoutCreateInfo {
                s_type: VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                set_layout_count: 1,
                p_set_layouts: &desc_set_layout,
                push_constant_range_count: 1,
                p_push_constant_ranges: &push_range,
            };
            let mut pipeline_layout = 0u64;
            if let Err(err) = map_vk_result(unsafe {
                (fns.create_pipeline_layout)(device, &pl_info, ptr::null(), &mut pipeline_layout)
            }) {
                unsafe { (fns.destroy_desc_set_layout)(device, desc_set_layout, ptr::null()) };
                return Err(err);
            }

            let sm_info = VkShaderModuleCreateInfo {
                s_type: VK_STYPE_SHADER_MODULE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                code_size: spirv_words.len() * size_of::<u32>(),
                p_code: spirv_words.as_ptr(),
            };
            let mut shader_module = 0u64;
            if let Err(err) = map_vk_result(unsafe {
                (fns.create_shader_module)(device, &sm_info, ptr::null(), &mut shader_module)
            }) {
                unsafe {
                    (fns.destroy_pipeline_layout)(device, pipeline_layout, ptr::null());
                    (fns.destroy_desc_set_layout)(device, desc_set_layout, ptr::null());
                }
                return Err(err);
            }

            let entry_name = b"main\0";
            let cp_info = VkComputePipelineCreateInfo {
                s_type: VK_STYPE_COMPUTE_PIPELINE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VkPipelineShaderStageCreateInfo {
                    s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                    p_next: ptr::null(),
                    flags: 0,
                    stage: VK_SHADER_STAGE_COMPUTE_BIT,
                    module: shader_module,
                    p_name: entry_name.as_ptr().cast(),
                    p_specialization_info: ptr::null(),
                },
                layout: pipeline_layout,
                base_pipeline_handle: 0,
                base_pipeline_index: -1,
            };
            let mut pipeline = 0u64;
            let pipe_res = map_vk_result(unsafe {
                (fns.create_compute_pipelines)(device, 0, 1, &cp_info, ptr::null(), &mut pipeline)
            });
            unsafe { (fns.destroy_shader_module)(device, shader_module, ptr::null()) };
            if let Err(err) = pipe_res {
                unsafe {
                    (fns.destroy_pipeline_layout)(device, pipeline_layout, ptr::null());
                    (fns.destroy_desc_set_layout)(device, desc_set_layout, ptr::null());
                }
                return Err(err);
            }

            let set_layouts = [desc_set_layout; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS];
            let alloc_info = VkDescriptorSetAllocateInfo {
                s_type: VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                p_next: ptr::null(),
                descriptor_pool: desc_pool,
                descriptor_set_count: AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS as u32,
                p_set_layouts: set_layouts.as_ptr(),
            };
            let mut desc_sets = [0u64; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS];
            if let Err(err) = map_vk_result(unsafe {
                (fns.allocate_desc_sets)(device, &alloc_info, desc_sets.as_mut_ptr())
            }) {
                unsafe {
                    (fns.destroy_pipeline)(device, pipeline, ptr::null());
                    (fns.destroy_pipeline_layout)(device, pipeline_layout, ptr::null());
                    (fns.destroy_desc_set_layout)(device, desc_set_layout, ptr::null());
                }
                return Err(err);
            }

            let mut slot0 = Vec::with_capacity(binding_count);
            let mut slot1 = Vec::with_capacity(binding_count);
            for _ in 0..binding_count {
                slot0.push(HostCoherentSsbo::new(fns, device, mem_props, initial_buffer_bytes)?);
                slot1.push(HostCoherentSsbo::new(fns, device, mem_props, initial_buffer_bytes)?);
            }

            let bundle = Self {
                desc_set_layout,
                pipeline_layout,
                pipeline,
                desc_sets,
                buffers: [slot0, slot1],
            };
            for slot in 0..AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS {
                bundle.update_descriptors(fns, device, slot);
            }
            Ok(bundle)
        }

        pub fn update_descriptors(&self, fns: &VkComputeFns, device: VkDevice, slot: usize) {
            let infos: Vec<VkDescriptorBufferInfo> = self.buffers[slot]
                .iter()
                .map(|ssbo| VkDescriptorBufferInfo {
                    buffer: ssbo.buffer,
                    offset: 0,
                    range: VK_WHOLE_SIZE,
                })
                .collect();
            let writes: Vec<VkWriteDescriptorSet> = infos
                .iter()
                .enumerate()
                .map(|(binding, info)| VkWriteDescriptorSet {
                    s_type: VK_STYPE_WRITE_DESCRIPTOR_SET,
                    p_next: ptr::null(),
                    dst_set: self.desc_sets[slot],
                    dst_binding: binding as u32,
                    dst_array_element: 0,
                    descriptor_count: 1,
                    descriptor_type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                    p_image_info: ptr::null(),
                    p_buffer_info: info,
                    p_texel_buffer_view: ptr::null(),
                })
                .collect();
            unsafe {
                (fns.update_desc_sets)(device, writes.len() as u32, writes.as_ptr(), 0, ptr::null());
            }
        }

        pub fn destroy(&mut self, fns: &VkComputeFns, device: VkDevice) {
            for slot in &mut self.buffers {
                for ssbo in slot.iter_mut() {
                    ssbo.destroy(fns, device);
                }
            }
            unsafe {
                if self.pipeline != 0 {
                    (fns.destroy_pipeline)(device, self.pipeline, ptr::null());
                    self.pipeline = 0;
                }
                if self.pipeline_layout != 0 {
                    (fns.destroy_pipeline_layout)(device, self.pipeline_layout, ptr::null());
                    self.pipeline_layout = 0;
                }
                if self.desc_set_layout != 0 {
                    (fns.destroy_desc_set_layout)(device, self.desc_set_layout, ptr::null());
                    self.desc_set_layout = 0;
                }
            }
        }
    }
}

/// Safely probes libvulkan for audio compute capabilities without panicking on headless hosts.
pub fn probe_vulkan_audio_compute_caps() -> VulkanAudioComputeProbe {
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let Ok((_lib, instance, get_proc, api_ver)) = vk_ffi::create_compute_instance() else {
            return VulkanAudioComputeProbe::default();
        };
        let destroy_inst = unsafe {
            vk_ffi::load_proc_opt::<vk_ffi::PfnDestroyInstance>(
                get_proc,
                instance,
                b"vkDestroyInstance\0",
            )
        };
        let probed = vk_ffi::pick_best_compute_physical_device(instance, get_proc, api_ver)
            .map(|(_, caps)| caps)
            .unwrap_or_default();
        if let Some(destroy) = destroy_inst {
            unsafe { destroy(instance, ptr::null()) };
        }
        probed
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        VulkanAudioComputeProbe::default()
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn slice_as_bytes<T>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn slice_as_bytes_mut<T>(slice: &mut [T]) -> &mut [u8] {
    unsafe {
        std::slice::from_raw_parts_mut(
            slice.as_mut_ptr().cast::<u8>(),
            std::mem::size_of_val(slice),
        )
    }
}

/// Live Vulkan Compute audio execution device holding pre-compiled SPIR-V pipelines,
/// double-buffered host-visible coherent SSBOs, fences, and optional timeline semaphores.
pub struct VulkanAudioComputeDevice {
    caps: VulkanAudioComputeProbe,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    _vk_lib: Library,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fns: vk_ffi::VkComputeFns,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    instance: vk_ffi::VkInstance,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    mem_props: vk_ffi::VkPhysicalDeviceMemoryPropertiesRaw,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    device: vk_ffi::VkDevice,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    queue: vk_ffi::VkQueue,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    command_pool: vk_ffi::VkCommandPool,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    command_buffers: [vk_ffi::VkCommandBuffer; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS],
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fences: [vk_ffi::VkFence; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS],
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    timeline_semaphore: vk_ffi::VkSemaphore,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    timeline_counter: u64,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    desc_pool: vk_ffi::VkDescriptorPool,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    mix_pipeline: vk_ffi::ComputePipelineBundle,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fft_pipeline: vk_ffi::ComputePipelineBundle,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    hrtf_pipeline: vk_ffi::ComputePipelineBundle,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    next_slot: usize,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
unsafe impl Send for VulkanAudioComputeDevice {}

impl VulkanAudioComputeDevice {
    /// Opens the best hardware Vulkan compute device for audio DSP, rejecting software drivers.
    pub fn open_default() -> Result<Self, VulkanAudioComputeError> {
        Self::open_with_options(false)
    }

    /// Opens a Vulkan compute audio device, optionally allowing software Vulkan implementations.
    pub fn open_with_options(allow_software: bool) -> Result<Self, VulkanAudioComputeError> {
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = allow_software;
            Err(VulkanAudioComputeError::Unavailable(
                "Vulkan compute audio requires Linux or Windows".into(),
            ))
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            use vk_ffi::*;

            let (vk_lib, instance, get_proc, api_ver) = create_compute_instance()?;
            let fns = match load_compute_fns(get_proc, instance) {
                Ok(fns) => fns,
                Err(err) => {
                    if let Some(destroy) = unsafe {
                        load_proc_opt::<PfnDestroyInstance>(get_proc, instance, b"vkDestroyInstance\0")
                    } {
                        unsafe { destroy(instance, ptr::null()) };
                    }
                    return Err(err);
                }
            };

            let (physical, caps) =
                match pick_best_compute_physical_device(instance, get_proc, api_ver) {
                    Ok(pair) => pair,
                    Err(err) => {
                        unsafe { (fns.destroy_instance)(instance, ptr::null()) };
                        return Err(err);
                    }
                };

            if !allow_software && !caps.hardware_gpu {
                unsafe { (fns.destroy_instance)(instance, ptr::null()) };
                return Err(VulkanAudioComputeError::Unavailable(format!(
                    "Vulkan device '{}' is a software driver",
                    caps.device_name.as_deref().unwrap_or("unknown")
                )));
            }

            let queue_family = caps.compute_queue_family.unwrap_or(0);
            let get_mem_props: PfnGetPhysicalDeviceMemoryProperties = unsafe {
                load_proc(
                    get_proc,
                    instance,
                    b"vkGetPhysicalDeviceMemoryProperties\0",
                )
            }?;
            let mut mem_props: VkPhysicalDeviceMemoryPropertiesRaw = unsafe { zeroed() };
            unsafe { get_mem_props(physical, &mut mem_props) };

            let create_device: PfnCreateDevice =
                unsafe { load_proc(get_proc, instance, b"vkCreateDevice\0") }?;
            let queue_prio = 1.0f32;
            let queue_info = VkDeviceQueueCreateInfo {
                s_type: VK_STYPE_DEVICE_QUEUE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                queue_family_index: queue_family,
                queue_count: 1,
                p_queue_priorities: &queue_prio,
            };
            let use_timeline =
                caps.timeline_semaphores_supported && fns.wait_semaphores.is_some();
            let mut timeline_feat = VkPhysicalDeviceTimelineSemaphoreFeatures {
                s_type: VK_STYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES,
                p_next: ptr::null_mut(),
                timeline_semaphore: u32::from(use_timeline),
            };
            let dev_info = VkDeviceCreateInfo {
                s_type: VK_STYPE_DEVICE_CREATE_INFO,
                p_next: if use_timeline {
                    (&mut timeline_feat as *mut VkPhysicalDeviceTimelineSemaphoreFeatures).cast()
                } else {
                    ptr::null()
                },
                flags: 0,
                queue_create_info_count: 1,
                p_queue_create_infos: &queue_info,
                enabled_layer_count: 0,
                pp_enabled_layer_names: ptr::null(),
                enabled_extension_count: 0,
                pp_enabled_extension_names: ptr::null(),
                p_enabled_features: ptr::null(),
            };
            let mut device = ptr::null_mut();
            if let Err(err) = map_vk_result(unsafe {
                create_device(physical, &dev_info, ptr::null(), &mut device)
            }) {
                unsafe { (fns.destroy_instance)(instance, ptr::null()) };
                return Err(err);
            }

            let mut queue = ptr::null_mut();
            unsafe { (fns.get_device_queue)(device, queue_family, 0, &mut queue) };

            let pool_info = VkCommandPoolCreateInfo {
                s_type: VK_STYPE_COMMAND_POOL_CREATE_INFO,
                p_next: ptr::null(),
                flags: VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
                queue_family_index: queue_family,
            };
            let mut command_pool = 0u64;
            if let Err(err) = map_vk_result(unsafe {
                (fns.create_command_pool)(device, &pool_info, ptr::null(), &mut command_pool)
            }) {
                unsafe {
                    (fns.destroy_device)(device, ptr::null());
                    (fns.destroy_instance)(instance, ptr::null());
                }
                return Err(err);
            }

            let cb_alloc = VkCommandBufferAllocateInfo {
                s_type: VK_STYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                p_next: ptr::null(),
                command_pool,
                level: 0,
                command_buffer_count: AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS as u32,
            };
            let mut command_buffers = [ptr::null_mut(); AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS];
            map_vk_result(unsafe {
                (fns.allocate_command_buffers)(device, &cb_alloc, command_buffers.as_mut_ptr())
            })?;

            let fence_info = VkFenceCreateInfo {
                s_type: VK_STYPE_FENCE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
            };
            let mut fences = [0u64; AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS];
            for fence in &mut fences {
                map_vk_result(unsafe {
                    (fns.create_fence)(device, &fence_info, ptr::null(), fence)
                })?;
            }

            let mut timeline_semaphore = 0u64;
            if use_timeline {
                let tl_type = VkSemaphoreTypeCreateInfo {
                    s_type: VK_STYPE_SEMAPHORE_TYPE_CREATE_INFO,
                    p_next: ptr::null(),
                    semaphore_type: VK_SEMAPHORE_TYPE_TIMELINE,
                    initial_value: 0,
                };
                let sem_info = VkSemaphoreCreateInfo {
                    s_type: VK_STYPE_SEMAPHORE_CREATE_INFO,
                    p_next: (&tl_type as *const VkSemaphoreTypeCreateInfo).cast(),
                    flags: 0,
                };
                let _ = unsafe {
                    (fns.create_semaphore)(device, &sem_info, ptr::null(), &mut timeline_semaphore)
                };
            }

            // 3 pipelines * 2 double-buffer slots = 6 sets; (3 + 3 + 4) * 2 = 20 SSBOs.
            let pool_size = VkDescriptorPoolSize {
                ty: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                descriptor_count: 24,
            };
            let dp_info = VkDescriptorPoolCreateInfo {
                s_type: VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                max_sets: 8,
                pool_size_count: 1,
                p_pool_sizes: &pool_size,
            };
            let mut desc_pool = 0u64;
            map_vk_result(unsafe {
                (fns.create_desc_pool)(device, &dp_info, ptr::null(), &mut desc_pool)
            })?;

            let mix_pipeline = ComputePipelineBundle::create(
                &fns,
                device,
                &mem_props,
                desc_pool,
                MIX_VOICES_SPV,
                3,
                size_of::<GpuMixPushConstants>() as u32,
                65_536,
            )?;
            let fft_pipeline = ComputePipelineBundle::create(
                &fns,
                device,
                &mem_props,
                desc_pool,
                FFT_CONVOLVE_SPV,
                3,
                size_of::<GpuFftConvolvePushConstants>() as u32,
                65_536,
            )?;
            let hrtf_pipeline = ComputePipelineBundle::create(
                &fns,
                device,
                &mem_props,
                desc_pool,
                HRTF_SPATIAL_SPV,
                4,
                size_of::<GpuHrtfPushConstants>() as u32,
                65_536,
            )?;

            Ok(Self {
                caps,
                _vk_lib: vk_lib,
                fns,
                instance,
                mem_props,
                device,
                queue,
                command_pool,
                command_buffers,
                fences,
                timeline_semaphore,
                timeline_counter: 0,
                desc_pool,
                mix_pipeline,
                fft_pipeline,
                hrtf_pipeline,
                next_slot: 0,
            })
        }
    }

    pub fn caps(&self) -> &VulkanAudioComputeProbe {
        &self.caps
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn submit_and_wait(
        &mut self,
        slot: usize,
        pipeline: vk_ffi::VkPipeline,
        pipeline_layout: vk_ffi::VkPipelineLayout,
        desc_set: vk_ffi::VkDescriptorSet,
        push_bytes: &[u8],
        group_count_x: u32,
        output_buffer: vk_ffi::VkBuffer,
        timeout_ns: u64,
    ) -> Result<VulkanDispatchResult, VulkanAudioComputeError> {
        use vk_ffi::*;

        let start = Instant::now();
        let cb = self.command_buffers[slot];
        let fence = self.fences[slot];

        map_vk_result(unsafe { (self.fns.reset_command_buffer)(cb, 0) })?;
        let begin_info = VkCommandBufferBeginInfo {
            s_type: VK_STYPE_COMMAND_BUFFER_BEGIN_INFO,
            p_next: ptr::null(),
            flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
            p_inheritance_info: ptr::null(),
        };
        map_vk_result(unsafe { (self.fns.begin_command_buffer)(cb, &begin_info) })?;

        unsafe {
            (self.fns.cmd_bind_pipeline)(cb, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
            (self.fns.cmd_bind_desc_sets)(
                cb,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                pipeline_layout,
                0,
                1,
                &desc_set,
                0,
                ptr::null(),
            );
            (self.fns.cmd_push_constants)(
                cb,
                pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                push_bytes.len() as u32,
                push_bytes.as_ptr().cast(),
            );
            (self.fns.cmd_dispatch)(cb, group_count_x.max(1), 1, 1);

            let barrier = VkBufferMemoryBarrier {
                s_type: VK_STYPE_BUFFER_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_SHADER_WRITE_BIT,
                dst_access_mask: VK_ACCESS_HOST_READ_BIT,
                src_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
                dst_queue_family_index: VK_QUEUE_FAMILY_IGNORED,
                buffer: output_buffer,
                offset: 0,
                size: VK_WHOLE_SIZE,
            };
            (self.fns.cmd_pipeline_barrier)(
                cb,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_HOST_BIT,
                0,
                0,
                ptr::null(),
                1,
                &barrier,
                0,
                ptr::null(),
            );
        }
        map_vk_result(unsafe { (self.fns.end_command_buffer)(cb) })?;
        map_vk_result(unsafe { (self.fns.reset_fences)(self.device, 1, &fence) })?;

        let use_timeline = self.timeline_semaphore != 0 && self.fns.wait_semaphores.is_some();
        let next_value = if use_timeline {
            self.timeline_counter = self.timeline_counter.saturating_add(1);
            self.timeline_counter
        } else {
            0
        };

        let tl_submit = VkTimelineSemaphoreSubmitInfo {
            s_type: VK_STYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,
            p_next: ptr::null(),
            wait_semaphore_value_count: 0,
            p_wait_semaphore_values: ptr::null(),
            signal_semaphore_value_count: u32::from(use_timeline),
            p_signal_semaphore_values: &next_value,
        };
        let submit = VkSubmitInfo {
            s_type: VK_STYPE_SUBMIT_INFO,
            p_next: if use_timeline {
                (&tl_submit as *const VkTimelineSemaphoreSubmitInfo).cast()
            } else {
                ptr::null()
            },
            wait_semaphore_count: 0,
            p_wait_semaphores: ptr::null(),
            p_wait_dst_stage_mask: ptr::null(),
            command_buffer_count: 1,
            p_command_buffers: &cb,
            signal_semaphore_count: u32::from(use_timeline),
            p_signal_semaphores: if use_timeline {
                &self.timeline_semaphore
            } else {
                ptr::null()
            },
        };
        map_vk_result(unsafe { (self.fns.queue_submit)(self.queue, 1, &submit, fence) })?;

        if use_timeline {
            if let Some(wait_sems) = self.fns.wait_semaphores {
                let wait_info = VkSemaphoreWaitInfo {
                    s_type: VK_STYPE_SEMAPHORE_WAIT_INFO,
                    p_next: ptr::null(),
                    flags: 0,
                    semaphore_count: 1,
                    p_semaphores: &self.timeline_semaphore,
                    p_values: &next_value,
                };
                map_vk_result(unsafe { wait_sems(self.device, &wait_info, timeout_ns) })?;
            }
        } else {
            map_vk_result(unsafe {
                (self.fns.wait_for_fences)(self.device, 1, &fence, 1, timeout_ns)
            })?;
        }

        let elapsed_us = start.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        Ok(VulkanDispatchResult {
            elapsed_us,
            slot_used: slot,
            timeline_value: next_value,
        })
    }

    /// Executes mix_voices.comp on the GPU using the next double-buffered SSBO slot.
    pub fn dispatch_mix_voices(
        &mut self,
        voice_params: &[GpuVoiceParamAbi],
        voice_samples: &[f32],
        frame_count: u32,
        bus_count: u32,
        timeout_ns: u64,
        out_bus_samples: &mut [f32],
    ) -> Result<VulkanDispatchResult, VulkanAudioComputeError> {
        let expected_out = (bus_count as usize)
            .saturating_mul(frame_count as usize)
            .saturating_mul(2);
        if frame_count == 0 || bus_count == 0 || bus_count > 4 || out_bus_samples.len() < expected_out
        {
            return Err(VulkanAudioComputeError::InvalidInput(
                "invalid mix_voices dimensions or output buffer size".into(),
            ));
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (voice_params, voice_samples, timeout_ns);
            Err(VulkanAudioComputeError::Unavailable("unsupported platform".into()))
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let slot = self.next_slot;
            self.next_slot = (self.next_slot + 1) % AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS;

            let param_bytes = slice_as_bytes(voice_params);
            let sample_bytes = slice_as_bytes(voice_samples);
            let out_bytes = expected_out * size_of::<f32>();

            let mut resized = false;
            resized |= self.mix_pipeline.buffers[slot][0].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                param_bytes.len().max(32),
            )?;
            resized |= self.mix_pipeline.buffers[slot][1].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                sample_bytes.len().max(16),
            )?;
            resized |= self.mix_pipeline.buffers[slot][2].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                out_bytes,
            )?;
            if resized {
                self.mix_pipeline
                    .update_descriptors(&self.fns, self.device, slot);
            }

            self.mix_pipeline.buffers[slot][0].write_bytes(param_bytes);
            self.mix_pipeline.buffers[slot][1].write_bytes(sample_bytes);

            let pc = GpuMixPushConstants {
                voice_count: voice_params.len() as u32,
                frame_count,
                bus_count,
                flags: 0,
            };
            let pc_bytes = slice_as_bytes(std::slice::from_ref(&pc));
            let groups = frame_count.div_ceil(WORKGROUP_SIZE_MIX_VOICES);
            let out_buf = self.mix_pipeline.buffers[slot][2].buffer;
            let result = self.submit_and_wait(
                slot,
                self.mix_pipeline.pipeline,
                self.mix_pipeline.pipeline_layout,
                self.mix_pipeline.desc_sets[slot],
                pc_bytes,
                groups,
                out_buf,
                timeout_ns,
            )?;

            self.mix_pipeline.buffers[slot][2]
                .read_bytes(slice_as_bytes_mut(&mut out_bus_samples[..expected_out]));
            Ok(result)
        }
    }

    /// Executes one stage of fft_convolve.comp (forward FFT, spectral MAC, or inverse FFT).
    pub fn dispatch_fft_convolve(
        &mut self,
        push: GpuFftConvolvePushConstants,
        input_complex: &[[f32; 2]],
        ir_spectra: &[[f32; 2]],
        timeout_ns: u64,
        out_complex: &mut [[f32; 2]],
    ) -> Result<VulkanDispatchResult, VulkanAudioComputeError> {
        if push.fft_size == 0 || !push.fft_size.is_power_of_two() || out_complex.is_empty() {
            return Err(VulkanAudioComputeError::InvalidInput(
                "invalid fft_convolve size or output buffer".into(),
            ));
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (input_complex, ir_spectra, timeout_ns);
            Err(VulkanAudioComputeError::Unavailable("unsupported platform".into()))
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let slot = self.next_slot;
            self.next_slot = (self.next_slot + 1) % AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS;

            let in_bytes = slice_as_bytes(input_complex);
            let ir_bytes = slice_as_bytes(ir_spectra);
            let out_bytes = std::mem::size_of_val(out_complex);

            let mut resized = false;
            resized |= self.fft_pipeline.buffers[slot][0].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                in_bytes.len().max(16),
            )?;
            resized |= self.fft_pipeline.buffers[slot][1].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                ir_bytes.len().max(16),
            )?;
            resized |= self.fft_pipeline.buffers[slot][2].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                out_bytes.max(16),
            )?;
            if resized {
                self.fft_pipeline
                    .update_descriptors(&self.fns, self.device, slot);
            }

            self.fft_pipeline.buffers[slot][0].write_bytes(in_bytes);
            self.fft_pipeline.buffers[slot][1].write_bytes(ir_bytes);

            let pc_bytes = slice_as_bytes(std::slice::from_ref(&push));
            let groups = if push.mode == 1 {
                push.fft_size.div_ceil(WORKGROUP_SIZE_FFT_CONVOLVE)
            } else {
                1
            };
            let out_buf = self.fft_pipeline.buffers[slot][2].buffer;
            let result = self.submit_and_wait(
                slot,
                self.fft_pipeline.pipeline,
                self.fft_pipeline.pipeline_layout,
                self.fft_pipeline.desc_sets[slot],
                pc_bytes,
                groups,
                out_buf,
                timeout_ns,
            )?;

            self.fft_pipeline.buffers[slot][2].read_bytes(slice_as_bytes_mut(out_complex));
            Ok(result)
        }
    }

    /// Executes batched binaural HRIR convolution via hrtf_spatial.comp on the GPU.
    pub fn dispatch_hrtf_spatial(
        &mut self,
        source_params: &[GpuHrtfSourceParamAbi],
        history: &[f32],
        hrir_lr: &[[f32; 2]],
        frame_count: u32,
        hrir_len: u32,
        history_stride: u32,
        timeout_ns: u64,
        out_lr: &mut [[f32; 2]],
    ) -> Result<VulkanDispatchResult, VulkanAudioComputeError> {
        if frame_count == 0
            || hrir_len == 0
            || history_stride < hrir_len.saturating_sub(1).saturating_add(frame_count)
            || out_lr.len() < frame_count as usize
        {
            return Err(VulkanAudioComputeError::InvalidInput(
                "invalid hrtf_spatial dimensions or output buffer".into(),
            ));
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (source_params, history, hrir_lr, timeout_ns);
            Err(VulkanAudioComputeError::Unavailable("unsupported platform".into()))
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let slot = self.next_slot;
            self.next_slot = (self.next_slot + 1) % AUDIO_COMPUTE_DOUBLE_BUFFER_SLOTS;

            let param_bytes = slice_as_bytes(source_params);
            let hist_bytes = slice_as_bytes(history);
            let ir_bytes = slice_as_bytes(hrir_lr);
            let out_count = frame_count as usize;
            let out_bytes = out_count * size_of::<[f32; 2]>();

            let mut resized = false;
            resized |= self.hrtf_pipeline.buffers[slot][0].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                param_bytes.len().max(16),
            )?;
            resized |= self.hrtf_pipeline.buffers[slot][1].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                hist_bytes.len().max(16),
            )?;
            resized |= self.hrtf_pipeline.buffers[slot][2].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                ir_bytes.len().max(16),
            )?;
            resized |= self.hrtf_pipeline.buffers[slot][3].ensure_capacity(
                &self.fns,
                self.device,
                &self.mem_props,
                out_bytes,
            )?;
            if resized {
                self.hrtf_pipeline
                    .update_descriptors(&self.fns, self.device, slot);
            }

            self.hrtf_pipeline.buffers[slot][0].write_bytes(param_bytes);
            self.hrtf_pipeline.buffers[slot][1].write_bytes(hist_bytes);
            self.hrtf_pipeline.buffers[slot][2].write_bytes(ir_bytes);

            let pc = GpuHrtfPushConstants {
                source_count: source_params.len() as u32,
                frame_count,
                hrir_len,
                history_stride,
            };
            let pc_bytes = slice_as_bytes(std::slice::from_ref(&pc));
            let groups = frame_count.div_ceil(WORKGROUP_SIZE_HRTF_SPATIAL);
            let out_buf = self.hrtf_pipeline.buffers[slot][3].buffer;
            let result = self.submit_and_wait(
                slot,
                self.hrtf_pipeline.pipeline,
                self.hrtf_pipeline.pipeline_layout,
                self.hrtf_pipeline.desc_sets[slot],
                pc_bytes,
                groups,
                out_buf,
                timeout_ns,
            )?;

            self.hrtf_pipeline.buffers[slot][3]
                .read_bytes(slice_as_bytes_mut(&mut out_lr[..out_count]));
            Ok(result)
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Drop for VulkanAudioComputeDevice {
    fn drop(&mut self) {
        unsafe {
            if !self.device.is_null() {
                let _ = (self.fns.device_wait_idle)(self.device);
                self.mix_pipeline.destroy(&self.fns, self.device);
                self.fft_pipeline.destroy(&self.fns, self.device);
                self.hrtf_pipeline.destroy(&self.fns, self.device);
                if self.desc_pool != 0 {
                    (self.fns.destroy_desc_pool)(self.device, self.desc_pool, ptr::null());
                }
                if self.timeline_semaphore != 0 {
                    (self.fns.destroy_semaphore)(self.device, self.timeline_semaphore, ptr::null());
                }
                for &fence in &self.fences {
                    if fence != 0 {
                        (self.fns.destroy_fence)(self.device, fence, ptr::null());
                    }
                }
                if self.command_pool != 0 {
                    (self.fns.destroy_command_pool)(self.device, self.command_pool, ptr::null());
                }
                (self.fns.destroy_device)(self.device, ptr::null());
            }
            if !self.instance.is_null() {
                (self.fns.destroy_instance)(self.instance, ptr::null());
            }
        }
    }
}

// Pre-encoded Vulkan 1.0 SPIR-V compute shaders compiled offline via
// glslc -O --target-env=vulkan1.0 from reference/shaders/audio/*.comp.
pub const MIX_VOICES_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x000d000b, 0x0000010f, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0006000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000001b, 0x00060010, 0x00000004,
    0x00000011, 0x00000040, 0x00000001, 0x00000001, 0x00040047, 0x0000001b, 0x0000000b, 0x0000001c,
    0x00030047, 0x00000021, 0x00000002, 0x00050048, 0x00000021, 0x00000000, 0x00000023, 0x00000000,
    0x00050048, 0x00000021, 0x00000001, 0x00000023, 0x00000004, 0x00050048, 0x00000021, 0x00000002,
    0x00000023, 0x00000008, 0x00050048, 0x00000021, 0x00000003, 0x00000023, 0x0000000c, 0x00050048,
    0x00000057, 0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x00000057, 0x00000001, 0x00000023,
    0x00000004, 0x00050048, 0x00000057, 0x00000002, 0x00000023, 0x00000008, 0x00050048, 0x00000057,
    0x00000003, 0x00000023, 0x0000000c, 0x00050048, 0x00000057, 0x00000004, 0x00000023, 0x00000010,
    0x00040047, 0x00000058, 0x00000006, 0x00000020, 0x00030047, 0x00000059, 0x00000003, 0x00040048,
    0x00000059, 0x00000000, 0x00000018, 0x00050048, 0x00000059, 0x00000000, 0x00000023, 0x00000000,
    0x00030047, 0x0000005b, 0x00000018, 0x00040047, 0x0000005b, 0x00000021, 0x00000000, 0x00040047,
    0x0000005b, 0x00000022, 0x00000000, 0x00040047, 0x0000006e, 0x00000006, 0x00000004, 0x00030047,
    0x0000006f, 0x00000003, 0x00040048, 0x0000006f, 0x00000000, 0x00000018, 0x00050048, 0x0000006f,
    0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x00000071, 0x00000018, 0x00040047, 0x00000071,
    0x00000021, 0x00000001, 0x00040047, 0x00000071, 0x00000022, 0x00000000, 0x00040047, 0x000000d4,
    0x00000006, 0x00000004, 0x00030047, 0x000000d5, 0x00000003, 0x00040048, 0x000000d5, 0x00000000,
    0x00000019, 0x00050048, 0x000000d5, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x000000d7,
    0x00000019, 0x00040047, 0x000000d7, 0x00000021, 0x00000002, 0x00040047, 0x000000d7, 0x00000022,
    0x00000000, 0x00040047, 0x000000ea, 0x0000000b, 0x00000019, 0x00020013, 0x00000002, 0x00030021,
    0x00000003, 0x00000002, 0x00030016, 0x00000006, 0x00000020, 0x00040020, 0x00000007, 0x00000007,
    0x00000006, 0x0004002b, 0x00000006, 0x0000000e, 0x00800000, 0x00020014, 0x0000000f, 0x0004002b,
    0x00000006, 0x00000011, 0x00000000, 0x00040015, 0x00000016, 0x00000020, 0x00000000, 0x00040017,
    0x00000019, 0x00000016, 0x00000003, 0x00040020, 0x0000001a, 0x00000001, 0x00000019, 0x0004003b,
    0x0000001a, 0x0000001b, 0x00000001, 0x0004002b, 0x00000016, 0x0000001c, 0x00000000, 0x00040020,
    0x0000001d, 0x00000001, 0x00000016, 0x0006001e, 0x00000021, 0x00000016, 0x00000016, 0x00000016,
    0x00000016, 0x00040020, 0x00000022, 0x00000009, 0x00000021, 0x0004003b, 0x00000022, 0x00000023,
    0x00000009, 0x00040015, 0x00000024, 0x00000020, 0x00000001, 0x0004002b, 0x00000024, 0x00000025,
    0x00000001, 0x00040020, 0x00000026, 0x00000009, 0x00000016, 0x0004002b, 0x00000024, 0x0000002e,
    0x00000002, 0x0004002b, 0x00000016, 0x00000031, 0x00000004, 0x00040017, 0x0000003b, 0x00000006,
    0x00000002, 0x0004001c, 0x0000003c, 0x0000003b, 0x00000031, 0x00040020, 0x0000003d, 0x00000007,
    0x0000003c, 0x0005002c, 0x0000003b, 0x00000040, 0x00000011, 0x00000011, 0x00040020, 0x00000041,
    0x00000007, 0x0000003b, 0x0004002b, 0x00000024, 0x0000004f, 0x00000000, 0x00040017, 0x00000053,
    0x00000006, 0x00000004, 0x0007001e, 0x00000057, 0x00000016, 0x00000006, 0x00000006, 0x00000006,
    0x00000053, 0x0003001d, 0x00000058, 0x00000057, 0x0003001e, 0x00000059, 0x00000058, 0x00040020,
    0x0000005a, 0x00000002, 0x00000059, 0x0004003b, 0x0000005a, 0x0000005b, 0x00000002, 0x00040020,
    0x0000005d, 0x00000002, 0x00000057, 0x0004002b, 0x00000024, 0x00000067, 0x00000003, 0x0003001d,
    0x0000006e, 0x00000006, 0x0003001e, 0x0000006f, 0x0000006e, 0x00040020, 0x00000070, 0x00000002,
    0x0000006f, 0x0004003b, 0x00000070, 0x00000071, 0x00000002, 0x00040020, 0x00000076, 0x00000002,
    0x00000006, 0x0004002b, 0x00000006, 0x00000084, 0xbf800000, 0x0004002b, 0x00000006, 0x00000085,
    0x3f800000, 0x0004002b, 0x00000006, 0x00000088, 0x3f000000, 0x0004002b, 0x00000016, 0x000000a7,
    0x00000001, 0x0004002b, 0x00000016, 0x000000b0, 0x00000002, 0x0003001d, 0x000000d4, 0x00000006,
    0x0003001e, 0x000000d5, 0x000000d4, 0x00040020, 0x000000d6, 0x00000002, 0x000000d5, 0x0004003b,
    0x000000d6, 0x000000d7, 0x00000002, 0x0004002b, 0x00000016, 0x000000e9, 0x00000040, 0x0006002c,
    0x00000019, 0x000000ea, 0x000000e9, 0x000000a7, 0x000000a7, 0x00050036, 0x00000002, 0x00000004,
    0x00000000, 0x00000003, 0x000200f8, 0x00000005, 0x0004003b, 0x0000003d, 0x0000003e, 0x00000007,
    0x000300f7, 0x000000eb, 0x00000000, 0x000300fb, 0x0000001c, 0x000000ec, 0x000200f8, 0x000000ec,
    0x00050041, 0x0000001d, 0x0000001e, 0x0000001b, 0x0000001c, 0x0004003d, 0x00000016, 0x0000001f,
    0x0000001e, 0x00050041, 0x00000026, 0x00000027, 0x00000023, 0x00000025, 0x0004003d, 0x00000016,
    0x00000028, 0x00000027, 0x000500ae, 0x0000000f, 0x00000029, 0x0000001f, 0x00000028, 0x000300f7,
    0x0000002b, 0x00000000, 0x000400fa, 0x00000029, 0x0000002a, 0x0000002b, 0x000200f8, 0x0000002a,
    0x000200f9, 0x000000eb, 0x000200f8, 0x0000002b, 0x00050041, 0x00000026, 0x0000002f, 0x00000023,
    0x0000002e, 0x0004003d, 0x00000016, 0x00000030, 0x0000002f, 0x0007000c, 0x00000016, 0x00000032,
    0x00000001, 0x00000026, 0x00000030, 0x00000031, 0x000200f9, 0x00000034, 0x000200f8, 0x00000034,
    0x000700f5, 0x00000016, 0x0000010c, 0x0000001c, 0x0000002b, 0x00000044, 0x00000035, 0x000500b0,
    0x0000000f, 0x0000003a, 0x0000010c, 0x00000031, 0x000400f6, 0x00000036, 0x00000035, 0x00000000,
    0x000400fa, 0x0000003a, 0x00000035, 0x00000036, 0x000200f8, 0x00000035, 0x00050041, 0x00000041,
    0x00000042, 0x0000003e, 0x0000010c, 0x0003003e, 0x00000042, 0x00000040, 0x00050080, 0x00000016,
    0x00000044, 0x0000010c, 0x00000025, 0x000200f9, 0x00000034, 0x000200f8, 0x00000036, 0x00040070,
    0x00000006, 0x00000047, 0x0000001f, 0x000200f9, 0x00000049, 0x000200f8, 0x00000049, 0x000700f5,
    0x00000016, 0x0000010d, 0x0000001c, 0x00000036, 0x000000c2, 0x0000004a, 0x00050041, 0x00000026,
    0x00000050, 0x00000023, 0x0000004f, 0x0004003d, 0x00000016, 0x00000051, 0x00000050, 0x000500b0,
    0x0000000f, 0x00000052, 0x0000010d, 0x00000051, 0x000400f6, 0x0000004b, 0x0000004a, 0x00000000,
    0x000400fa, 0x00000052, 0x0000004a, 0x0000004b, 0x000200f8, 0x0000004a, 0x00060041, 0x0000005d,
    0x0000005e, 0x0000005b, 0x0000004f, 0x0000010d, 0x0004003d, 0x00000057, 0x0000005f, 0x0000005e,
    0x00050051, 0x00000016, 0x00000060, 0x0000005f, 0x00000000, 0x00050051, 0x00000006, 0x00000062,
    0x0000005f, 0x00000001, 0x00050051, 0x00000006, 0x00000064, 0x0000005f, 0x00000002, 0x00050051,
    0x00000006, 0x00000066, 0x0000005f, 0x00000003, 0x00050051, 0x00000053, 0x00000069, 0x0000005f,
    0x00000004, 0x00050080, 0x00000016, 0x00000075, 0x00000060, 0x0000001f, 0x00060041, 0x00000076,
    0x00000077, 0x00000071, 0x0000004f, 0x00000075, 0x0004003d, 0x00000006, 0x00000078, 0x00000077,
    0x00050085, 0x00000006, 0x0000007f, 0x00000064, 0x00000047, 0x00050081, 0x00000006, 0x00000080,
    0x00000062, 0x0000007f, 0x0008000c, 0x00000006, 0x00000086, 0x00000001, 0x0000002b, 0x00000066,
    0x00000084, 0x00000085, 0x00050083, 0x00000006, 0x0000008a, 0x00000085, 0x00000086, 0x00050085,
    0x00000006, 0x0000008b, 0x00000088, 0x0000008a, 0x0006000c, 0x00000006, 0x0000008c, 0x00000001,
    0x0000001f, 0x0000008b, 0x00050085, 0x00000006, 0x0000008e, 0x0000008c, 0x00000080, 0x00050081,
    0x00000006, 0x00000091, 0x00000085, 0x00000086, 0x00050085, 0x00000006, 0x00000092, 0x00000088,
    0x00000091, 0x0006000c, 0x00000006, 0x00000093, 0x00000001, 0x0000001f, 0x00000092, 0x00050085,
    0x00000006, 0x00000095, 0x00000093, 0x00000080, 0x00050085, 0x00000006, 0x00000099, 0x00000078,
    0x0000008e, 0x00050085, 0x00000006, 0x0000009c, 0x00000078, 0x00000095, 0x00050050, 0x0000003b,
    0x0000009d, 0x00000099, 0x0000009c, 0x00050051, 0x00000006, 0x000000a0, 0x00000069, 0x00000000,
    0x0005008e, 0x0000003b, 0x000000a1, 0x0000009d, 0x000000a0, 0x00050041, 0x00000041, 0x000000a2,
    0x0000003e, 0x0000004f, 0x0004003d, 0x0000003b, 0x000000a3, 0x000000a2, 0x00050081, 0x0000003b,
    0x000000a4, 0x000000a3, 0x000000a1, 0x0003003e, 0x000000a2, 0x000000a4, 0x00050051, 0x00000006,
    0x000000a9, 0x00000069, 0x00000001, 0x0005008e, 0x0000003b, 0x000000aa, 0x0000009d, 0x000000a9,
    0x00050041, 0x00000041, 0x000000ab, 0x0000003e, 0x00000025, 0x0004003d, 0x0000003b, 0x000000ac,
    0x000000ab, 0x00050081, 0x0000003b, 0x000000ad, 0x000000ac, 0x000000aa, 0x0003003e, 0x000000ab,
    0x000000ad, 0x00050051, 0x00000006, 0x000000b2, 0x00000069, 0x00000002, 0x0005008e, 0x0000003b,
    0x000000b3, 0x0000009d, 0x000000b2, 0x00050041, 0x00000041, 0x000000b4, 0x0000003e, 0x0000002e,
    0x0004003d, 0x0000003b, 0x000000b5, 0x000000b4, 0x00050081, 0x0000003b, 0x000000b6, 0x000000b5,
    0x000000b3, 0x0003003e, 0x000000b4, 0x000000b6, 0x00050051, 0x00000006, 0x000000bb, 0x00000069,
    0x00000003, 0x0005008e, 0x0000003b, 0x000000bc, 0x0000009d, 0x000000bb, 0x00050041, 0x00000041,
    0x000000bd, 0x0000003e, 0x00000067, 0x0004003d, 0x0000003b, 0x000000be, 0x000000bd, 0x00050081,
    0x0000003b, 0x000000bf, 0x000000be, 0x000000bc, 0x0003003e, 0x000000bd, 0x000000bf, 0x00050080,
    0x00000016, 0x000000c2, 0x0000010d, 0x00000025, 0x000200f9, 0x00000049, 0x000200f8, 0x0000004b,
    0x000200f9, 0x000000c4, 0x000200f8, 0x000000c4, 0x000700f5, 0x00000016, 0x0000010e, 0x0000001c,
    0x0000004b, 0x000000e8, 0x000000c5, 0x000500b0, 0x0000000f, 0x000000cb, 0x0000010e, 0x00000032,
    0x000400f6, 0x000000c6, 0x000000c5, 0x00000000, 0x000400fa, 0x000000cb, 0x000000c5, 0x000000c6,
    0x000200f8, 0x000000c5, 0x00050084, 0x00000016, 0x000000d0, 0x0000010e, 0x00000028, 0x00050080,
    0x00000016, 0x000000d2, 0x000000d0, 0x0000001f, 0x00050084, 0x00000016, 0x000000d3, 0x000000d2,
    0x000000b0, 0x00060041, 0x00000007, 0x000000db, 0x0000003e, 0x0000010e, 0x0000001c, 0x0004003d,
    0x00000006, 0x000000dc, 0x000000db, 0x0006000c, 0x00000006, 0x000000f4, 0x00000001, 0x00000004,
    0x000000dc, 0x000500b8, 0x0000000f, 0x000000f5, 0x000000f4, 0x0000000e, 0x000600a9, 0x00000006,
    0x000000f7, 0x000000f5, 0x00000011, 0x000000dc, 0x00060041, 0x00000076, 0x000000de, 0x000000d7,
    0x0000004f, 0x000000d3, 0x0003003e, 0x000000de, 0x000000f7, 0x00050080, 0x00000016, 0x000000e0,
    0x000000d3, 0x000000a7, 0x00060041, 0x00000007, 0x000000e3, 0x0000003e, 0x0000010e, 0x000000a7,
    0x0004003d, 0x00000006, 0x000000e4, 0x000000e3, 0x0006000c, 0x00000006, 0x000000fb, 0x00000001,
    0x00000004, 0x000000e4, 0x000500b8, 0x0000000f, 0x000000fc, 0x000000fb, 0x0000000e, 0x000600a9,
    0x00000006, 0x000000fe, 0x000000fc, 0x00000011, 0x000000e4, 0x00060041, 0x00000076, 0x000000e6,
    0x000000d7, 0x0000004f, 0x000000e0, 0x0003003e, 0x000000e6, 0x000000fe, 0x00050080, 0x00000016,
    0x000000e8, 0x0000010e, 0x00000025, 0x000200f9, 0x000000c4, 0x000200f8, 0x000000c6, 0x000200f9,
    0x000000eb, 0x000200f8, 0x000000eb, 0x000100fd, 0x00010038,
];

pub const FFT_CONVOLVE_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x000d000b, 0x000001d2, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0007000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000004d, 0x00000052, 0x00060010,
    0x00000004, 0x00000011, 0x00000100, 0x00000001, 0x00000001, 0x00040047, 0x0000004d, 0x0000000b,
    0x0000001b, 0x00040047, 0x00000052, 0x0000000b, 0x0000001c, 0x00030047, 0x00000056, 0x00000002,
    0x00050048, 0x00000056, 0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x00000056, 0x00000001,
    0x00000023, 0x00000004, 0x00050048, 0x00000056, 0x00000002, 0x00000023, 0x00000008, 0x00050048,
    0x00000056, 0x00000003, 0x00000023, 0x0000000c, 0x00050048, 0x00000056, 0x00000004, 0x00000023,
    0x00000010, 0x00050048, 0x00000056, 0x00000005, 0x00000023, 0x00000014, 0x00040047, 0x0000008f,
    0x00000006, 0x00000008, 0x00030047, 0x00000090, 0x00000003, 0x00040048, 0x00000090, 0x00000000,
    0x00000018, 0x00050048, 0x00000090, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x00000092,
    0x00000018, 0x00040047, 0x00000092, 0x00000021, 0x00000000, 0x00040047, 0x00000092, 0x00000022,
    0x00000000, 0x00040047, 0x0000009e, 0x00000006, 0x00000008, 0x00030047, 0x0000009f, 0x00000003,
    0x00040048, 0x0000009f, 0x00000000, 0x00000018, 0x00050048, 0x0000009f, 0x00000000, 0x00000023,
    0x00000000, 0x00030047, 0x000000a1, 0x00000018, 0x00040047, 0x000000a1, 0x00000021, 0x00000001,
    0x00040047, 0x000000a1, 0x00000022, 0x00000000, 0x00040047, 0x000000b4, 0x00000006, 0x00000008,
    0x00030047, 0x000000b5, 0x00000003, 0x00040048, 0x000000b5, 0x00000000, 0x00000019, 0x00050048,
    0x000000b5, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x000000b7, 0x00000019, 0x00040047,
    0x000000b7, 0x00000021, 0x00000002, 0x00040047, 0x000000b7, 0x00000022, 0x00000000, 0x00040047,
    0x00000167, 0x0000000b, 0x00000019, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002,
    0x00030016, 0x00000006, 0x00000020, 0x00040017, 0x00000007, 0x00000006, 0x00000002, 0x00040015,
    0x0000000e, 0x00000020, 0x00000000, 0x0004002b, 0x0000000e, 0x00000015, 0x00000000, 0x0004002b,
    0x0000000e, 0x0000001c, 0x00000001, 0x00020014, 0x0000003a, 0x00040015, 0x00000044, 0x00000020,
    0x00000001, 0x0004002b, 0x00000044, 0x00000045, 0x00000001, 0x00040017, 0x0000004b, 0x0000000e,
    0x00000003, 0x00040020, 0x0000004c, 0x00000001, 0x0000004b, 0x0004003b, 0x0000004c, 0x0000004d,
    0x00000001, 0x00040020, 0x0000004e, 0x00000001, 0x0000000e, 0x0004003b, 0x0000004c, 0x00000052,
    0x00000001, 0x0008001e, 0x00000056, 0x0000000e, 0x0000000e, 0x0000000e, 0x0000000e, 0x0000000e,
    0x0000000e, 0x00040020, 0x00000057, 0x00000009, 0x00000056, 0x0004003b, 0x00000057, 0x00000058,
    0x00000009, 0x0004002b, 0x00000044, 0x00000059, 0x00000000, 0x00040020, 0x0000005a, 0x00000009,
    0x0000000e, 0x0004002b, 0x0000000e, 0x0000005d, 0x00000400, 0x0004002b, 0x00000044, 0x0000005f,
    0x00000003, 0x0004002b, 0x00000044, 0x0000006c, 0x00000005, 0x0004002b, 0x00000044, 0x0000006f,
    0x00000002, 0x0004002b, 0x00000006, 0x00000076, 0x00000000, 0x0005002c, 0x00000007, 0x00000077,
    0x00000076, 0x00000076, 0x0004002b, 0x00000044, 0x00000083, 0x00000004, 0x0003001d, 0x0000008f,
    0x00000007, 0x0003001e, 0x00000090, 0x0000008f, 0x00040020, 0x00000091, 0x00000002, 0x00000090,
    0x0004003b, 0x00000091, 0x00000092, 0x00000002, 0x00040020, 0x0000009a, 0x00000002, 0x00000007,
    0x0003001d, 0x0000009e, 0x00000007, 0x0003001e, 0x0000009f, 0x0000009e, 0x00040020, 0x000000a0,
    0x00000002, 0x0000009f, 0x0004003b, 0x000000a0, 0x000000a1, 0x00000002, 0x0003001d, 0x000000b4,
    0x00000007, 0x0003001e, 0x000000b5, 0x000000b4, 0x00040020, 0x000000b6, 0x00000002, 0x000000b5,
    0x0004003b, 0x000000b6, 0x000000b7, 0x00000002, 0x0004001c, 0x000000d7, 0x00000007, 0x0000005d,
    0x00040020, 0x000000d8, 0x00000004, 0x000000d7, 0x0004003b, 0x000000d8, 0x000000d9, 0x00000004,
    0x00040020, 0x000000e0, 0x00000004, 0x00000007, 0x0004002b, 0x0000000e, 0x000000e2, 0x00000100,
    0x0004002b, 0x0000000e, 0x000000e5, 0x00000002, 0x0004002b, 0x0000000e, 0x000000e6, 0x00000108,
    0x0004002b, 0x00000006, 0x000000eb, 0x3f800000, 0x0004002b, 0x00000006, 0x000000ec, 0xbf800000,
    0x0004002b, 0x00000006, 0x0000011e, 0x40c90fdb, 0x0006002c, 0x0000004b, 0x00000167, 0x000000e2,
    0x0000001c, 0x0000001c, 0x00050036, 0x00000002, 0x00000004, 0x00000000, 0x00000003, 0x000200f8,
    0x00000005, 0x000300f7, 0x00000168, 0x00000000, 0x000300fb, 0x00000015, 0x00000169, 0x000200f8,
    0x00000169, 0x00050041, 0x0000004e, 0x0000004f, 0x0000004d, 0x00000015, 0x0004003d, 0x0000000e,
    0x00000050, 0x0000004f, 0x00050041, 0x0000004e, 0x00000053, 0x00000052, 0x00000015, 0x0004003d,
    0x0000000e, 0x00000054, 0x00000053, 0x00050041, 0x0000005a, 0x0000005b, 0x00000058, 0x00000059,
    0x0004003d, 0x0000000e, 0x0000005c, 0x0000005b, 0x0007000c, 0x0000000e, 0x0000005e, 0x00000001,
    0x00000026, 0x0000005c, 0x0000005d, 0x00050041, 0x0000005a, 0x00000060, 0x00000058, 0x0000005f,
    0x0004003d, 0x0000000e, 0x00000061, 0x00000060, 0x000500aa, 0x0000003a, 0x00000062, 0x00000061,
    0x0000001c, 0x000300f7, 0x00000064, 0x00000000, 0x000400fa, 0x00000062, 0x00000063, 0x00000064,
    0x000200f8, 0x00000063, 0x000500ae, 0x0000003a, 0x00000067, 0x00000054, 0x0000005e, 0x000300f7,
    0x00000069, 0x00000000, 0x000400fa, 0x00000067, 0x00000068, 0x00000069, 0x000200f8, 0x00000068,
    0x000200f9, 0x00000168, 0x000200f8, 0x00000069, 0x00050041, 0x0000005a, 0x0000006d, 0x00000058,
    0x0000006c, 0x0004003d, 0x0000000e, 0x0000006e, 0x0000006d, 0x00050041, 0x0000005a, 0x00000070,
    0x00000058, 0x0000006f, 0x0004003d, 0x0000000e, 0x00000071, 0x00000070, 0x00050084, 0x0000000e,
    0x00000072, 0x0000006e, 0x00000071, 0x00050084, 0x0000000e, 0x00000074, 0x00000072, 0x0000005e,
    0x000200f9, 0x00000079, 0x000200f8, 0x00000079, 0x000700f5, 0x00000007, 0x000001d1, 0x00000077,
    0x00000069, 0x000000b1, 0x0000007a, 0x000700f5, 0x0000000e, 0x000001d0, 0x00000015, 0x00000069,
    0x000000b3, 0x0000007a, 0x000500b0, 0x0000003a, 0x00000081, 0x000001d0, 0x00000071, 0x000400f6,
    0x0000007b, 0x0000007a, 0x00000000, 0x000400fa, 0x00000081, 0x0000007a, 0x0000007b, 0x000200f8,
    0x0000007a, 0x00050041, 0x0000005a, 0x00000084, 0x00000058, 0x00000083, 0x0004003d, 0x0000000e,
    0x00000085, 0x00000084, 0x00050080, 0x0000000e, 0x00000088, 0x00000085, 0x00000071, 0x00050082,
    0x0000000e, 0x0000008a, 0x00000088, 0x000001d0, 0x00050089, 0x0000000e, 0x0000008d, 0x0000008a,
    0x00000071, 0x00050084, 0x0000000e, 0x00000096, 0x0000008d, 0x0000005e, 0x00050080, 0x0000000e,
    0x00000097, 0x00000074, 0x00000096, 0x00050080, 0x0000000e, 0x00000099, 0x00000097, 0x00000054,
    0x00060041, 0x0000009a, 0x0000009b, 0x00000092, 0x00000059, 0x00000099, 0x0004003d, 0x00000007,
    0x0000009c, 0x0000009b, 0x00050084, 0x0000000e, 0x000000a5, 0x000001d0, 0x0000005e, 0x00050080,
    0x0000000e, 0x000000a6, 0x00000074, 0x000000a5, 0x00050080, 0x0000000e, 0x000000a8, 0x000000a6,
    0x00000054, 0x00060041, 0x0000009a, 0x000000a9, 0x000000a1, 0x00000059, 0x000000a8, 0x0004003d,
    0x00000007, 0x000000aa, 0x000000a9, 0x00050051, 0x00000006, 0x00000171, 0x0000009c, 0x00000000,
    0x00050051, 0x00000006, 0x00000173, 0x000000aa, 0x00000000, 0x00050085, 0x00000006, 0x00000174,
    0x00000171, 0x00000173, 0x00050051, 0x00000006, 0x00000176, 0x0000009c, 0x00000001, 0x00050051,
    0x00000006, 0x00000178, 0x000000aa, 0x00000001, 0x00050085, 0x00000006, 0x00000179, 0x00000176,
    0x00000178, 0x00050083, 0x00000006, 0x0000017a, 0x00000174, 0x00000179, 0x00050085, 0x00000006,
    0x0000017f, 0x00000171, 0x00000178, 0x00050085, 0x00000006, 0x00000184, 0x00000176, 0x00000173,
    0x00050081, 0x00000006, 0x00000185, 0x0000017f, 0x00000184, 0x00050050, 0x00000007, 0x00000186,
    0x0000017a, 0x00000185, 0x00050081, 0x00000007, 0x000000b1, 0x000001d1, 0x00000186, 0x00050080,
    0x0000000e, 0x000000b3, 0x000001d0, 0x00000045, 0x000200f9, 0x00000079, 0x000200f8, 0x0000007b,
    0x00050084, 0x0000000e, 0x000000bb, 0x0000006e, 0x0000005e, 0x00050080, 0x0000000e, 0x000000bd,
    0x000000bb, 0x00000054, 0x00060041, 0x0000009a, 0x000000bf, 0x000000b7, 0x00000059, 0x000000bd,
    0x0003003e, 0x000000bf, 0x000001d1, 0x000200f9, 0x00000168, 0x000200f8, 0x00000064, 0x00050041,
    0x0000005a, 0x000000c2, 0x00000058, 0x0000006c, 0x0004003d, 0x0000000e, 0x000000c3, 0x000000c2,
    0x00050084, 0x0000000e, 0x000000c5, 0x000000c3, 0x0000005e, 0x000200f9, 0x000000c8, 0x000200f8,
    0x000000c8, 0x000700f5, 0x0000000e, 0x000001c6, 0x00000050, 0x00000064, 0x000000e4, 0x000000cb,
    0x000500b0, 0x0000003a, 0x000000cf, 0x000001c6, 0x0000005e, 0x000400f6, 0x000000ca, 0x000000cb,
    0x00000000, 0x000400fa, 0x000000cf, 0x000000c9, 0x000000ca, 0x000200f8, 0x000000c9, 0x00050041,
    0x0000005a, 0x000000d4, 0x00000058, 0x00000045, 0x0004003d, 0x0000000e, 0x000000d5, 0x000000d4,
    0x000200f9, 0x0000018b, 0x000200f8, 0x0000018b, 0x000700f5, 0x0000000e, 0x000001cf, 0x000001c6,
    0x000000c9, 0x00000197, 0x00000190, 0x000700f5, 0x0000000e, 0x000001cd, 0x00000015, 0x000000c9,
    0x00000195, 0x00000190, 0x000700f5, 0x0000000e, 0x000001cc, 0x00000015, 0x000000c9, 0x0000019a,
    0x00000190, 0x000500b0, 0x0000003a, 0x0000018f, 0x000001cc, 0x000000d5, 0x000400f6, 0x0000019b,
    0x00000190, 0x00000000, 0x000400fa, 0x0000018f, 0x00000190, 0x0000019b, 0x000200f8, 0x00000190,
    0x000500c4, 0x0000000e, 0x00000192, 0x000001cd, 0x0000001c, 0x000500c7, 0x0000000e, 0x00000194,
    0x000001cf, 0x0000001c, 0x000500c5, 0x0000000e, 0x00000195, 0x00000192, 0x00000194, 0x000500c2,
    0x0000000e, 0x00000197, 0x000001cf, 0x0000001c, 0x00050080, 0x0000000e, 0x0000019a, 0x000001cc,
    0x00000045, 0x000200f9, 0x0000018b, 0x000200f8, 0x0000019b, 0x00050080, 0x0000000e, 0x000000dd,
    0x000000c5, 0x000001c6, 0x00060041, 0x0000009a, 0x000000de, 0x00000092, 0x00000059, 0x000000dd,
    0x0004003d, 0x00000007, 0x000000df, 0x000000de, 0x00050041, 0x000000e0, 0x000000e1, 0x000000d9,
    0x000001cd, 0x0003003e, 0x000000e1, 0x000000df, 0x000200f9, 0x000000cb, 0x000200f8, 0x000000cb,
    0x00050080, 0x0000000e, 0x000000e4, 0x000001c6, 0x000000e2, 0x000200f9, 0x000000c8, 0x000200f8,
    0x000000ca, 0x000400e0, 0x000000e5, 0x000000e5, 0x000000e6, 0x000500aa, 0x0000003a, 0x000000ea,
    0x00000061, 0x000000e5, 0x000600a9, 0x00000006, 0x000000ed, 0x000000ea, 0x000000eb, 0x000000ec,
    0x000500c2, 0x0000000e, 0x000000f0, 0x0000005e, 0x0000001c, 0x000200f9, 0x000000f2, 0x000200f8,
    0x000000f2, 0x000700f5, 0x0000000e, 0x000001c7, 0x00000015, 0x000000ca, 0x00000145, 0x000000f5,
    0x00050041, 0x0000005a, 0x000000f8, 0x00000058, 0x00000045, 0x0004003d, 0x0000000e, 0x000000f9,
    0x000000f8, 0x000500b0, 0x0000003a, 0x000000fa, 0x000001c7, 0x000000f9, 0x000400f6, 0x000000f4,
    0x000000f5, 0x00000000, 0x000400fa, 0x000000fa, 0x000000f3, 0x000000f4, 0x000200f8, 0x000000f3,
    0x000500c4, 0x0000000e, 0x000000fd, 0x0000001c, 0x000001c7, 0x000500c4, 0x0000000e, 0x00000100,
    0x000000fd, 0x0000001c, 0x000200f9, 0x00000103, 0x000200f8, 0x00000103, 0x000700f5, 0x0000000e,
    0x000001ca, 0x00000050, 0x000000f3, 0x00000143, 0x00000104, 0x000500b0, 0x0000003a, 0x0000010a,
    0x000001ca, 0x000000f0, 0x000400f6, 0x00000105, 0x00000104, 0x00000000, 0x000400fa, 0x0000010a,
    0x00000104, 0x00000105, 0x000200f8, 0x00000104, 0x00050082, 0x0000000e, 0x0000010e, 0x000000fd,
    0x0000001c, 0x000500c7, 0x0000000e, 0x0000010f, 0x000001ca, 0x0000010e, 0x000500c2, 0x0000000e,
    0x00000113, 0x000001ca, 0x000001c7, 0x00050084, 0x0000000e, 0x00000115, 0x00000113, 0x00000100,
    0x00050080, 0x0000000e, 0x00000117, 0x00000115, 0x0000010f, 0x00050080, 0x0000000e, 0x0000011b,
    0x00000117, 0x000000fd, 0x00050085, 0x00000006, 0x0000011f, 0x000000ed, 0x0000011e, 0x00040070,
    0x00000006, 0x00000121, 0x0000010f, 0x00050085, 0x00000006, 0x00000122, 0x0000011f, 0x00000121,
    0x00040070, 0x00000006, 0x00000124, 0x00000100, 0x00050088, 0x00000006, 0x00000125, 0x00000122,
    0x00000124, 0x0006000c, 0x00000006, 0x00000128, 0x00000001, 0x0000000e, 0x00000125, 0x0006000c,
    0x00000006, 0x0000012a, 0x00000001, 0x0000000d, 0x00000125, 0x00050041, 0x000000e0, 0x0000012e,
    0x000000d9, 0x00000117, 0x0004003d, 0x00000007, 0x0000012f, 0x0000012e, 0x00050041, 0x000000e0,
    0x00000133, 0x000000d9, 0x0000011b, 0x0004003d, 0x00000007, 0x00000134, 0x00000133, 0x00050051,
    0x00000006, 0x000001a0, 0x00000134, 0x00000000, 0x00050085, 0x00000006, 0x000001a3, 0x000001a0,
    0x00000128, 0x00050051, 0x00000006, 0x000001a5, 0x00000134, 0x00000001, 0x00050085, 0x00000006,
    0x000001a8, 0x000001a5, 0x0000012a, 0x00050083, 0x00000006, 0x000001a9, 0x000001a3, 0x000001a8,
    0x00050085, 0x00000006, 0x000001ae, 0x000001a0, 0x0000012a, 0x00050085, 0x00000006, 0x000001b3,
    0x000001a5, 0x00000128, 0x00050081, 0x00000006, 0x000001b4, 0x000001ae, 0x000001b3, 0x00050050,
    0x00000007, 0x000001b5, 0x000001a9, 0x000001b4, 0x00050081, 0x00000007, 0x0000013b, 0x0000012f,
    0x000001b5, 0x0003003e, 0x0000012e, 0x0000013b, 0x00050083, 0x00000007, 0x00000140, 0x0000012f,
    0x000001b5, 0x0003003e, 0x00000133, 0x00000140, 0x00050080, 0x0000000e, 0x00000143, 0x000001ca,
    0x000000e2, 0x000200f9, 0x00000103, 0x000200f8, 0x00000105, 0x000400e0, 0x000000e5, 0x000000e5,
    0x000000e6, 0x000200f9, 0x000000f5, 0x000200f8, 0x000000f5, 0x00050080, 0x0000000e, 0x00000145,
    0x000001c7, 0x00000045, 0x000200f9, 0x000000f2, 0x000200f8, 0x000000f4, 0x000300f7, 0x0000014c,
    0x00000000, 0x000400fa, 0x000000ea, 0x0000014b, 0x00000150, 0x000200f8, 0x0000014b, 0x00040070,
    0x00000006, 0x0000014e, 0x0000005e, 0x00050088, 0x00000006, 0x0000014f, 0x000000eb, 0x0000014e,
    0x000200f9, 0x0000014c, 0x000200f8, 0x00000150, 0x000200f9, 0x0000014c, 0x000200f8, 0x0000014c,
    0x000700f5, 0x00000006, 0x000001c8, 0x0000014f, 0x0000014b, 0x000000eb, 0x00000150, 0x000200f9,
    0x00000154, 0x000200f8, 0x00000154, 0x000700f5, 0x0000000e, 0x000001c9, 0x00000050, 0x0000014c,
    0x00000166, 0x00000155, 0x000500b0, 0x0000003a, 0x0000015b, 0x000001c9, 0x0000005e, 0x000400f6,
    0x00000156, 0x00000155, 0x00000000, 0x000400fa, 0x0000015b, 0x00000155, 0x00000156, 0x000200f8,
    0x00000155, 0x00050080, 0x0000000e, 0x0000015e, 0x000000c5, 0x000001c9, 0x00050041, 0x000000e0,
    0x00000160, 0x000000d9, 0x000001c9, 0x0004003d, 0x00000007, 0x00000161, 0x00000160, 0x0005008e,
    0x00000007, 0x00000163, 0x00000161, 0x000001c8, 0x00060041, 0x0000009a, 0x00000164, 0x000000b7,
    0x00000059, 0x0000015e, 0x0003003e, 0x00000164, 0x00000163, 0x00050080, 0x0000000e, 0x00000166,
    0x000001c9, 0x000000e2, 0x000200f9, 0x00000154, 0x000200f8, 0x00000156, 0x000200f9, 0x00000168,
    0x000200f8, 0x00000168, 0x000100fd, 0x00010038,
];

pub const HRTF_SPATIAL_SPV: &[u32] = &[
    0x07230203, 0x00010000, 0x000d000b, 0x00000178, 0x00000000, 0x00020011, 0x00000001, 0x0006000b,
    0x00000001, 0x4c534c47, 0x6474732e, 0x3035342e, 0x00000000, 0x0003000e, 0x00000000, 0x00000001,
    0x0006000f, 0x00000005, 0x00000004, 0x6e69616d, 0x00000000, 0x0000004c, 0x00060010, 0x00000004,
    0x00000011, 0x00000040, 0x00000001, 0x00000001, 0x00040047, 0x0000002b, 0x00000006, 0x00000004,
    0x00030047, 0x0000002c, 0x00000003, 0x00040048, 0x0000002c, 0x00000000, 0x00000018, 0x00050048,
    0x0000002c, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x0000002e, 0x00000018, 0x00040047,
    0x0000002e, 0x00000021, 0x00000001, 0x00040047, 0x0000002e, 0x00000022, 0x00000000, 0x00040047,
    0x0000004c, 0x0000000b, 0x0000001c, 0x00030047, 0x00000052, 0x00000002, 0x00050048, 0x00000052,
    0x00000000, 0x00000023, 0x00000000, 0x00050048, 0x00000052, 0x00000001, 0x00000023, 0x00000004,
    0x00050048, 0x00000052, 0x00000002, 0x00000023, 0x00000008, 0x00050048, 0x00000052, 0x00000003,
    0x00000023, 0x0000000c, 0x00050048, 0x00000073, 0x00000000, 0x00000023, 0x00000000, 0x00050048,
    0x00000073, 0x00000001, 0x00000023, 0x00000004, 0x00050048, 0x00000073, 0x00000002, 0x00000023,
    0x00000008, 0x00050048, 0x00000073, 0x00000003, 0x00000023, 0x0000000c, 0x00040047, 0x00000074,
    0x00000006, 0x00000010, 0x00030047, 0x00000075, 0x00000003, 0x00040048, 0x00000075, 0x00000000,
    0x00000018, 0x00050048, 0x00000075, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x00000077,
    0x00000018, 0x00040047, 0x00000077, 0x00000021, 0x00000000, 0x00040047, 0x00000077, 0x00000022,
    0x00000000, 0x00040047, 0x000000c9, 0x00000006, 0x00000008, 0x00030047, 0x000000ca, 0x00000003,
    0x00040048, 0x000000ca, 0x00000000, 0x00000018, 0x00050048, 0x000000ca, 0x00000000, 0x00000023,
    0x00000000, 0x00030047, 0x000000cc, 0x00000018, 0x00040047, 0x000000cc, 0x00000021, 0x00000002,
    0x00040047, 0x000000cc, 0x00000022, 0x00000000, 0x00040047, 0x000000f3, 0x00000006, 0x00000008,
    0x00030047, 0x000000f4, 0x00000003, 0x00040048, 0x000000f4, 0x00000000, 0x00000019, 0x00050048,
    0x000000f4, 0x00000000, 0x00000023, 0x00000000, 0x00030047, 0x000000f6, 0x00000019, 0x00040047,
    0x000000f6, 0x00000021, 0x00000003, 0x00040047, 0x000000f6, 0x00000022, 0x00000000, 0x00040047,
    0x00000103, 0x0000000b, 0x00000019, 0x00020013, 0x00000002, 0x00030021, 0x00000003, 0x00000002,
    0x00040015, 0x00000006, 0x00000020, 0x00000000, 0x00030016, 0x00000008, 0x00000020, 0x0004002b,
    0x00000008, 0x00000016, 0x00000000, 0x0004002b, 0x00000006, 0x00000018, 0x00000001, 0x0003001d,
    0x0000002b, 0x00000008, 0x0003001e, 0x0000002c, 0x0000002b, 0x00040020, 0x0000002d, 0x00000002,
    0x0000002c, 0x0004003b, 0x0000002d, 0x0000002e, 0x00000002, 0x00040015, 0x0000002f, 0x00000020,
    0x00000001, 0x0004002b, 0x0000002f, 0x00000030, 0x00000000, 0x00040020, 0x00000034, 0x00000002,
    0x00000008, 0x0004002b, 0x00000008, 0x00000042, 0x00800000, 0x00020014, 0x00000043, 0x00040017,
    0x0000004a, 0x00000006, 0x00000003, 0x00040020, 0x0000004b, 0x00000001, 0x0000004a, 0x0004003b,
    0x0000004b, 0x0000004c, 0x00000001, 0x0004002b, 0x00000006, 0x0000004d, 0x00000000, 0x00040020,
    0x0000004e, 0x00000001, 0x00000006, 0x0006001e, 0x00000052, 0x00000006, 0x00000006, 0x00000006,
    0x00000006, 0x00040020, 0x00000053, 0x00000009, 0x00000052, 0x0004003b, 0x00000053, 0x00000054,
    0x00000009, 0x0004002b, 0x0000002f, 0x00000055, 0x00000001, 0x00040020, 0x00000056, 0x00000009,
    0x00000006, 0x00040017, 0x0000005d, 0x00000008, 0x00000002, 0x0005002c, 0x0000005d, 0x00000060,
    0x00000016, 0x00000016, 0x0004002b, 0x0000002f, 0x00000062, 0x00000002, 0x0006001e, 0x00000073,
    0x00000008, 0x00000008, 0x00000008, 0x00000006, 0x0003001d, 0x00000074, 0x00000073, 0x0003001e,
    0x00000075, 0x00000074, 0x00040020, 0x00000076, 0x00000002, 0x00000075, 0x0004003b, 0x00000076,
    0x00000077, 0x00000002, 0x00040020, 0x00000079, 0x00000002, 0x00000073, 0x0004002b, 0x0000002f,
    0x00000083, 0x00000003, 0x0003001d, 0x000000c9, 0x0000005d, 0x0003001e, 0x000000ca, 0x000000c9,
    0x00040020, 0x000000cb, 0x00000002, 0x000000ca, 0x0004003b, 0x000000cb, 0x000000cc, 0x00000002,
    0x00040020, 0x000000d0, 0x00000002, 0x0000005d, 0x0003001d, 0x000000f3, 0x0000005d, 0x0003001e,
    0x000000f4, 0x000000f3, 0x00040020, 0x000000f5, 0x00000002, 0x000000f4, 0x0004003b, 0x000000f5,
    0x000000f6, 0x00000002, 0x0004002b, 0x00000006, 0x00000102, 0x00000040, 0x0006002c, 0x0000004a,
    0x00000103, 0x00000102, 0x00000018, 0x00000018, 0x00050036, 0x00000002, 0x00000004, 0x00000000,
    0x00000003, 0x000200f8, 0x00000005, 0x000300f7, 0x00000104, 0x00000000, 0x000300fb, 0x0000004d,
    0x00000105, 0x000200f8, 0x00000105, 0x00050041, 0x0000004e, 0x0000004f, 0x0000004c, 0x0000004d,
    0x0004003d, 0x00000006, 0x00000050, 0x0000004f, 0x00050041, 0x00000056, 0x00000057, 0x00000054,
    0x00000055, 0x0004003d, 0x00000006, 0x00000058, 0x00000057, 0x000500ae, 0x00000043, 0x00000059,
    0x00000050, 0x00000058, 0x000300f7, 0x0000005b, 0x00000000, 0x000400fa, 0x00000059, 0x0000005a,
    0x0000005b, 0x000200f8, 0x0000005a, 0x000200f9, 0x00000104, 0x000200f8, 0x0000005b, 0x00050041,
    0x00000056, 0x00000063, 0x00000054, 0x00000062, 0x0004003d, 0x00000006, 0x00000064, 0x00000063,
    0x00050082, 0x00000006, 0x00000065, 0x00000064, 0x00000018, 0x000200f9, 0x00000067, 0x000200f8,
    0x00000067, 0x000700f5, 0x0000005d, 0x0000016d, 0x00000060, 0x0000005b, 0x00000176, 0x0000006a,
    0x000700f5, 0x00000006, 0x0000016c, 0x0000004d, 0x0000005b, 0x000000f2, 0x0000006a, 0x00050041,
    0x00000056, 0x0000006d, 0x00000054, 0x00000030, 0x0004003d, 0x00000006, 0x0000006e, 0x0000006d,
    0x000500b0, 0x00000043, 0x0000006f, 0x0000016c, 0x0000006e, 0x000400f6, 0x00000069, 0x0000006a,
    0x00000000, 0x000400fa, 0x0000006f, 0x00000068, 0x00000069, 0x000200f8, 0x00000068, 0x00060041,
    0x00000079, 0x0000007a, 0x00000077, 0x00000030, 0x0000016c, 0x0004003d, 0x00000073, 0x0000007b,
    0x0000007a, 0x00050051, 0x00000008, 0x0000007c, 0x0000007b, 0x00000000, 0x00050051, 0x00000008,
    0x0000007e, 0x0000007b, 0x00000001, 0x00050051, 0x00000008, 0x00000080, 0x0000007b, 0x00000002,
    0x00050051, 0x00000006, 0x00000082, 0x0000007b, 0x00000003, 0x000500aa, 0x00000043, 0x00000087,
    0x00000082, 0x0000004d, 0x000400a8, 0x00000043, 0x00000088, 0x00000087, 0x000300f7, 0x0000008a,
    0x00000000, 0x000400fa, 0x00000088, 0x00000089, 0x0000008a, 0x000200f8, 0x00000089, 0x000500b4,
    0x00000043, 0x0000008d, 0x0000007c, 0x00000016, 0x000200f9, 0x0000008a, 0x000200f8, 0x0000008a,
    0x000700f5, 0x00000043, 0x0000008e, 0x00000087, 0x00000068, 0x0000008d, 0x00000089, 0x000300f7,
    0x00000090, 0x00000000, 0x000400fa, 0x0000008e, 0x0000008f, 0x00000090, 0x000200f8, 0x0000008f,
    0x000200f9, 0x0000006a, 0x000200f8, 0x00000090, 0x00050041, 0x00000056, 0x00000094, 0x00000054,
    0x00000083, 0x0004003d, 0x00000006, 0x00000095, 0x00000094, 0x00050084, 0x00000006, 0x00000096,
    0x0000016c, 0x00000095, 0x00050084, 0x00000006, 0x0000009b, 0x0000016c, 0x00000064, 0x000200f9,
    0x0000009f, 0x000200f8, 0x0000009f, 0x000700f5, 0x00000008, 0x00000173, 0x00000016, 0x00000090,
    0x000000de, 0x000000a0, 0x000700f5, 0x00000008, 0x00000170, 0x00000016, 0x00000090, 0x000000d8,
    0x000000a0, 0x000700f5, 0x00000006, 0x0000016f, 0x0000004d, 0x00000090, 0x000000e0, 0x000000a0,
    0x000500b0, 0x00000043, 0x000000a7, 0x0000016f, 0x00000064, 0x000400f6, 0x000000a1, 0x000000a0,
    0x00000000, 0x000400fa, 0x000000a7, 0x000000a0, 0x000000a1, 0x000200f8, 0x000000a0, 0x00050080,
    0x00000006, 0x000000ab, 0x00000065, 0x00000050, 0x00040070, 0x00000008, 0x000000ac, 0x000000ab,
    0x00040070, 0x00000008, 0x000000ae, 0x0000016f, 0x00050083, 0x00000008, 0x000000af, 0x000000ac,
    0x000000ae, 0x00050083, 0x00000008, 0x000000b4, 0x000000af, 0x0000007e, 0x00050082, 0x00000006,
    0x00000112, 0x00000095, 0x00000018, 0x00040070, 0x00000008, 0x00000113, 0x00000112, 0x0008000c,
    0x00000008, 0x00000114, 0x00000001, 0x0000002b, 0x000000b4, 0x00000016, 0x00000113, 0x0006000c,
    0x00000008, 0x00000116, 0x00000001, 0x00000008, 0x00000114, 0x0004006d, 0x00000006, 0x00000117,
    0x00000116, 0x00050080, 0x00000006, 0x00000119, 0x00000117, 0x00000018, 0x0007000c, 0x00000006,
    0x0000011c, 0x00000001, 0x00000026, 0x00000119, 0x00000112, 0x00040070, 0x00000008, 0x0000011f,
    0x00000117, 0x00050083, 0x00000008, 0x00000120, 0x00000114, 0x0000011f, 0x00050080, 0x00000006,
    0x00000123, 0x00000096, 0x00000117, 0x00060041, 0x00000034, 0x00000124, 0x0000002e, 0x00000030,
    0x00000123, 0x0004003d, 0x00000008, 0x00000125, 0x00000124, 0x00050080, 0x00000006, 0x00000128,
    0x00000096, 0x0000011c, 0x00060041, 0x00000034, 0x00000129, 0x0000002e, 0x00000030, 0x00000128,
    0x0004003d, 0x00000008, 0x0000012a, 0x00000129, 0x0008000c, 0x00000008, 0x0000012c, 0x00000001,
    0x0000002e, 0x00000125, 0x0000012a, 0x00000120, 0x00050083, 0x00000008, 0x000000c0, 0x000000af,
    0x00000080, 0x0008000c, 0x00000008, 0x00000137, 0x00000001, 0x0000002b, 0x000000c0, 0x00000016,
    0x00000113, 0x0006000c, 0x00000008, 0x00000139, 0x00000001, 0x00000008, 0x00000137, 0x0004006d,
    0x00000006, 0x0000013a, 0x00000139, 0x00050080, 0x00000006, 0x0000013c, 0x0000013a, 0x00000018,
    0x0007000c, 0x00000006, 0x0000013f, 0x00000001, 0x00000026, 0x0000013c, 0x00000112, 0x00040070,
    0x00000008, 0x00000142, 0x0000013a, 0x00050083, 0x00000008, 0x00000143, 0x00000137, 0x00000142,
    0x00050080, 0x00000006, 0x00000146, 0x00000096, 0x0000013a, 0x00060041, 0x00000034, 0x00000147,
    0x0000002e, 0x00000030, 0x00000146, 0x0004003d, 0x00000008, 0x00000148, 0x00000147, 0x00050080,
    0x00000006, 0x0000014b, 0x00000096, 0x0000013f, 0x00060041, 0x00000034, 0x0000014c, 0x0000002e,
    0x00000030, 0x0000014b, 0x0004003d, 0x00000008, 0x0000014d, 0x0000014c, 0x0008000c, 0x00000008,
    0x0000014f, 0x00000001, 0x0000002e, 0x00000148, 0x0000014d, 0x00000143, 0x00050080, 0x00000006,
    0x000000cf, 0x0000009b, 0x0000016f, 0x00060041, 0x000000d0, 0x000000d1, 0x000000cc, 0x00000030,
    0x000000cf, 0x0004003d, 0x0000005d, 0x000000d2, 0x000000d1, 0x00050051, 0x00000008, 0x000000d5,
    0x000000d2, 0x00000000, 0x00050085, 0x00000008, 0x000000d6, 0x0000012c, 0x000000d5, 0x00050081,
    0x00000008, 0x000000d8, 0x00000170, 0x000000d6, 0x00050051, 0x00000008, 0x000000db, 0x000000d2,
    0x00000001, 0x00050085, 0x00000008, 0x000000dc, 0x0000014f, 0x000000db, 0x00050081, 0x00000008,
    0x000000de, 0x00000173, 0x000000dc, 0x00050080, 0x00000006, 0x000000e0, 0x0000016f, 0x00000055,
    0x000200f9, 0x0000009f, 0x000200f8, 0x000000a1, 0x00050085, 0x00000008, 0x000000e4, 0x00000170,
    0x0000007c, 0x00050051, 0x00000008, 0x000000e6, 0x0000016d, 0x00000000, 0x00050081, 0x00000008,
    0x000000e7, 0x000000e6, 0x000000e4, 0x00050085, 0x00000008, 0x000000ec, 0x00000173, 0x0000007c,
    0x00050051, 0x00000008, 0x000000ee, 0x0000016d, 0x00000001, 0x00050081, 0x00000008, 0x000000ef,
    0x000000ee, 0x000000ec, 0x00050050, 0x0000005d, 0x00000177, 0x000000e7, 0x000000ef, 0x000200f9,
    0x0000006a, 0x000200f8, 0x0000006a, 0x000700f5, 0x0000005d, 0x00000176, 0x0000016d, 0x0000008f,
    0x00000177, 0x000000a1, 0x00050080, 0x00000006, 0x000000f2, 0x0000016c, 0x00000055, 0x000200f9,
    0x00000067, 0x000200f8, 0x00000069, 0x00050051, 0x00000008, 0x000000fa, 0x0000016d, 0x00000000,
    0x0006000c, 0x00000008, 0x00000153, 0x00000001, 0x00000004, 0x000000fa, 0x000500b8, 0x00000043,
    0x00000154, 0x00000153, 0x00000042, 0x000600a9, 0x00000008, 0x00000156, 0x00000154, 0x00000016,
    0x000000fa, 0x00050051, 0x00000008, 0x000000fe, 0x0000016d, 0x00000001, 0x0006000c, 0x00000008,
    0x0000015a, 0x00000001, 0x00000004, 0x000000fe, 0x000500b8, 0x00000043, 0x0000015b, 0x0000015a,
    0x00000042, 0x000600a9, 0x00000008, 0x0000015d, 0x0000015b, 0x00000016, 0x000000fe, 0x00050050,
    0x0000005d, 0x00000100, 0x00000156, 0x0000015d, 0x00060041, 0x000000d0, 0x00000101, 0x000000f6,
    0x00000030, 0x00000050, 0x0003003e, 0x00000101, 0x00000100, 0x000200f9, 0x00000104, 0x000200f8,
    0x00000104, 0x000100fd, 0x00010038,
];
