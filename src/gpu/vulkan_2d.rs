//! Minimal hardware Vulkan 1.0 2D widget renderer (SDF rounded boxes + solid rects +
//! persistent R8 glyph atlas + RGBA image atlas) using precompiled SPIR-V (`vulkan_shaders.rs`).
//! Runs inside a single `VkRenderPass` directly on `VulkanWindow`'s persistent `rgba_image`,
//! preserving pixels outside `list.clip` via `VK_ATTACHMENT_LOAD_OP_LOAD` + dynamic scissor.

#![allow(unsafe_code)]
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use super::scene::{GpuDrawList, GpuDrawOp, QuadPixels};
use super::vulkan::{
    PfnVkGetInstanceProcAddr, VkBuffer, VkBufferCreateInfo, VkBufferImageCopy, VkCommandBuffer,
    VkDevice, VkDeviceMemory, VkDeviceSize, VkExtent2D, VkExtent3D, VkFlags, VkImage,
    VkImageCreateInfo, VkImageMemoryRequirementsInfo2, VkImageSubresource,
    VkImageSubresourceLayers, VkImageSubresourceRange, VkInstance, VkMemoryAllocateInfo,
    VkMemoryDedicatedRequirements, VkMemoryFdPropertiesKHR, VkMemoryRequirements,
    VkMemoryRequirements2, VkOffset3D, VkResult, VkSubresourceLayout, VulkanWindow,
};
use super::vulkan_shaders::{VK2D_FRAG_SPV, VK2D_GLYPH_FRAG_SPV, VK2D_GLYPH_VERT_SPV, VK2D_VERT_SPV};
use super::GpuError;
use crate::geometry::PixelRect;
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::mem::{size_of, zeroed};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::ptr;

type VkImageView = u64;
type VkRenderPass = u64;
type VkFramebuffer = u64;
type VkShaderModule = u64;
type VkDescriptorSetLayout = u64;
type VkPipelineLayout = u64;
type VkPipeline = u64;
type VkPipelineCache = u64;
type VkDescriptorPool = u64;
type VkDescriptorSet = u64;
type VkSampler = u64;

const VK_SUCCESS: VkResult = 0;
const VK_FORMAT_R8_UNORM: u32 = 9;
const VK_FORMAT_R8G8B8A8_UNORM: u32 = 37;
const VK_FORMAT_B8G8R8A8_UNORM: u32 = 44;
const VK_FORMAT_R32G32B32A32_SFLOAT: u32 = 109;
const VK_IMAGE_ASPECT_COLOR_BIT: VkFlags = 1;
const VK_IMAGE_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x1;
const VK_IMAGE_USAGE_TRANSFER_DST_BIT: VkFlags = 0x2;
const VK_IMAGE_USAGE_SAMPLED_BIT: VkFlags = 0x4;
const VK_BUFFER_USAGE_VERTEX_BUFFER_BIT: VkFlags = 0x80;
const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: VkFlags = 0x1;
const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x2;
const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x4;
const VK_VERTEX_INPUT_RATE_INSTANCE: u32 = 1;
const VK_STYPE_BUFFER_CREATE_INFO: u32 = 12;

const VK_IMAGE_LAYOUT_UNDEFINED: u32 = 0;
const VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL: u32 = 2;
const VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL: u32 = 5;
const VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL: u32 = 6;
const VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL: u32 = 7;
const VK_IMAGE_LAYOUT_PREINITIALIZED: u32 = 8;

const VK_IMAGE_TILING_LINEAR: u32 = 1;
const VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT: u32 = 1_000_158_000;
const VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT: u32 = 0x0000_0200;
const VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT: VkFlags = 0x1;

const VK_ACCESS_SHADER_READ_BIT: VkFlags = 0x20;
const VK_ACCESS_COLOR_ATTACHMENT_READ_BIT: VkFlags = 0x80;
const VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT: VkFlags = 0x100;
const VK_ACCESS_TRANSFER_READ_BIT: VkFlags = 0x800;
const VK_ACCESS_TRANSFER_WRITE_BIT: VkFlags = 0x1000;

const VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT: VkFlags = 0x1;
const VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT: VkFlags = 0x80;
const VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT: VkFlags = 0x400;
const VK_PIPELINE_STAGE_TRANSFER_BIT: VkFlags = 0x1000;

const VK_SHADER_STAGE_VERTEX_BIT: VkFlags = 0x1;
const VK_SHADER_STAGE_FRAGMENT_BIT: VkFlags = 0x10;
const VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER: u32 = 1;
const VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP: u32 = 4;
const VK_DYNAMIC_STATE_VIEWPORT: u32 = 0;
const VK_DYNAMIC_STATE_SCISSOR: u32 = 1;
const VK_PIPELINE_BIND_POINT_GRAPHICS: u32 = 0;
const VK_SUBPASS_CONTENTS_INLINE: u32 = 0;

const VK_STYPE_IMAGE_CREATE_INFO: u32 = 14;
const VK_STYPE_IMAGE_VIEW_CREATE_INFO: u32 = 15;
const VK_STYPE_SHADER_MODULE_CREATE_INFO: u32 = 16;
const VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
const VK_STYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO: u32 = 19;
const VK_STYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO: u32 = 20;
const VK_STYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO: u32 = 22;
const VK_STYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO: u32 = 23;
const VK_STYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO: u32 = 24;
const VK_STYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO: u32 = 26;
const VK_STYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO: u32 = 27;
const VK_STYPE_GRAPHICS_PIPELINE_CREATE_INFO: u32 = 28;
const VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO: u32 = 30;
const VK_STYPE_SAMPLER_CREATE_INFO: u32 = 31;
const VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: u32 = 32;
const VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO: u32 = 33;
const VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO: u32 = 34;
const VK_STYPE_WRITE_DESCRIPTOR_SET: u32 = 35;
const VK_STYPE_FRAMEBUFFER_CREATE_INFO: u32 = 37;
const VK_STYPE_RENDER_PASS_CREATE_INFO: u32 = 38;
const VK_STYPE_RENDER_PASS_BEGIN_INFO: u32 = 43;
const VK_STYPE_MEMORY_ALLOCATE_INFO: u32 = 5;
const VK_STYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO: u32 = 1_000_072_001;
const VK_STYPE_IMPORT_MEMORY_FD_INFO_KHR: u32 = 1_000_074_000;
const VK_STYPE_MEMORY_FD_PROPERTIES_KHR: u32 = 1_000_074_001;
const VK_STYPE_MEMORY_DEDICATED_REQUIREMENTS: u32 = 1_000_127_000;
const VK_STYPE_MEMORY_DEDICATED_ALLOCATE_INFO: u32 = 1_000_127_001;
const VK_STYPE_IMAGE_MEMORY_REQUIREMENTS_INFO_2: u32 = 1_000_146_001;
const VK_STYPE_MEMORY_REQUIREMENTS_2: u32 = 1_000_146_003;
const VK_STYPE_IMAGE_DRM_FORMAT_MODIFIER_EXPLICIT_CREATE_INFO_EXT: u32 = 1_000_158_004;

const GLYPH_ATLAS_DIM: u32 = 2048;
const IMAGE_ATLAS_DIM: u32 = 2048;
const MAX_CACHED_DMABUFS: usize = 32;

#[repr(C)]
struct VkExternalMemoryImageCreateInfo { s_type: u32, p_next: *const c_void, handle_types: VkFlags }
#[repr(C)]
struct VkImportMemoryFdInfoKHR { s_type: u32, p_next: *const c_void, handle_type: u32, fd: i32 }
#[repr(C)]
struct VkMemoryDedicatedAllocateInfo { s_type: u32, p_next: *const c_void, image: VkImage, buffer: u64 }
#[repr(C)]
struct VkImageDrmFormatModifierExplicitCreateInfoEXT { s_type: u32, p_next: *const c_void, drm_format_modifier: u64, drm_format_modifier_plane_count: u32, p_plane_layouts: *const VkSubresourceLayout }
#[repr(C)]
#[derive(Clone, Copy)]
struct VkComponentMapping { r: u32, g: u32, b: u32, a: u32 }

#[repr(C)]
struct VkImageViewCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    image: VkImage,
    view_type: u32,
    format: u32,
    components: VkComponentMapping,
    subresource_range: VkImageSubresourceRange,
}
const _: () = assert!(size_of::<VkImageViewCreateInfo>() == 80);

#[repr(C)]
struct VkSamplerCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    mag_filter: u32,
    min_filter: u32,
    mipmap_mode: u32,
    address_mode_u: u32,
    address_mode_v: u32,
    address_mode_w: u32,
    mip_lod_bias: f32,
    anisotropy_enable: u32,
    max_anisotropy: f32,
    compare_enable: u32,
    compare_op: u32,
    min_lod: f32,
    max_lod: f32,
    border_color: u32,
    unnormalized_coordinates: u32,
}
const _: () = assert!(size_of::<VkSamplerCreateInfo>() == 80);

#[repr(C)]
struct VkShaderModuleCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    code_size: usize,
    p_code: *const u32,
}
const _: () = assert!(size_of::<VkShaderModuleCreateInfo>() == 40);

#[repr(C)]
struct VkAttachmentDescription {
    flags: VkFlags,
    format: u32,
    samples: u32,
    load_op: u32,
    store_op: u32,
    stencil_load_op: u32,
    stencil_store_op: u32,
    initial_layout: u32,
    final_layout: u32,
}
const _: () = assert!(size_of::<VkAttachmentDescription>() == 36);

#[repr(C)]
struct VkAttachmentReference {
    attachment: u32,
    layout: u32,
}

#[repr(C)]
struct VkSubpassDescription {
    flags: VkFlags,
    pipeline_bind_point: u32,
    input_attachment_count: u32,
    p_input_attachments: *const VkAttachmentReference,
    color_attachment_count: u32,
    p_color_attachments: *const VkAttachmentReference,
    p_resolve_attachments: *const VkAttachmentReference,
    p_depth_stencil_attachment: *const VkAttachmentReference,
    preserve_attachment_count: u32,
    p_preserve_attachments: *const u32,
}
const _: () = assert!(size_of::<VkSubpassDescription>() == 72);

#[repr(C)]
struct VkSubpassDependency {
    src_subpass: u32,
    dst_subpass: u32,
    src_stage_mask: VkFlags,
    dst_stage_mask: VkFlags,
    src_access_mask: VkFlags,
    dst_access_mask: VkFlags,
    dependency_flags: VkFlags,
}
const _: () = assert!(size_of::<VkSubpassDependency>() == 28);

#[repr(C)]
struct VkRenderPassCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    attachment_count: u32,
    p_attachments: *const VkAttachmentDescription,
    subpass_count: u32,
    p_subpasses: *const VkSubpassDescription,
    dependency_count: u32,
    p_dependencies: *const VkSubpassDependency,
}
const _: () = assert!(size_of::<VkRenderPassCreateInfo>() == 64);

#[repr(C)]
struct VkFramebufferCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    render_pass: VkRenderPass,
    attachment_count: u32,
    p_attachments: *const VkImageView,
    width: u32,
    height: u32,
    layers: u32,
}
const _: () = assert!(size_of::<VkFramebufferCreateInfo>() == 64);

#[repr(C)]
struct VkDescriptorSetLayoutBinding {
    binding: u32,
    descriptor_type: u32,
    descriptor_count: u32,
    stage_flags: VkFlags,
    p_immutable_samplers: *const VkSampler,
}
const _: () = assert!(size_of::<VkDescriptorSetLayoutBinding>() == 24);

#[repr(C)]
struct VkDescriptorSetLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    binding_count: u32,
    p_bindings: *const VkDescriptorSetLayoutBinding,
}
const _: () = assert!(size_of::<VkDescriptorSetLayoutCreateInfo>() == 32);

#[repr(C)]
struct VkPushConstantRange {
    stage_flags: VkFlags,
    offset: u32,
    size: u32,
}

#[repr(C)]
struct VkPipelineLayoutCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    set_layout_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
    push_constant_range_count: u32,
    p_push_constant_ranges: *const VkPushConstantRange,
}
const _: () = assert!(size_of::<VkPipelineLayoutCreateInfo>() == 48);

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    stage: VkFlags,
    module: VkShaderModule,
    p_name: *const c_char,
    p_specialization_info: *const c_void,
}
const _: () = assert!(size_of::<VkPipelineShaderStageCreateInfo>() == 48);

#[repr(C)]
struct VkVertexInputBindingDescription {
    binding: u32,
    stride: u32,
    input_rate: u32,
}
const _: () = assert!(size_of::<VkVertexInputBindingDescription>() == 12);

#[repr(C)]
struct VkVertexInputAttributeDescription {
    location: u32,
    binding: u32,
    format: u32,
    offset: u32,
}
const _: () = assert!(size_of::<VkVertexInputAttributeDescription>() == 16);

#[repr(C)]
#[derive(Clone, Copy)]
struct GlyphInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    color: [f32; 4],
}
const _: () = assert!(size_of::<GlyphInstance>() == 48);

#[repr(C)]
struct VkPipelineVertexInputStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    vertex_binding_description_count: u32,
    p_vertex_binding_descriptions: *const VkVertexInputBindingDescription,
    vertex_attribute_description_count: u32,
    p_vertex_attribute_descriptions: *const VkVertexInputAttributeDescription,
}
const _: () = assert!(size_of::<VkPipelineVertexInputStateCreateInfo>() == 48);

#[repr(C)]
struct VkPipelineInputAssemblyStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    topology: u32,
    primitive_restart_enable: u32,
}
const _: () = assert!(size_of::<VkPipelineInputAssemblyStateCreateInfo>() == 32);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkViewport {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    min_depth: f32,
    max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkOffset2D {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkRect2D {
    offset: VkOffset2D,
    extent: VkExtent2D,
}

#[repr(C)]
struct VkPipelineViewportStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    viewport_count: u32,
    p_viewports: *const VkViewport,
    scissor_count: u32,
    p_scissors: *const VkRect2D,
}
const _: () = assert!(size_of::<VkPipelineViewportStateCreateInfo>() == 48);

#[repr(C)]
struct VkPipelineRasterizationStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    depth_clamp_enable: u32,
    rasterizer_discard_enable: u32,
    polygon_mode: u32,
    cull_mode: VkFlags,
    front_face: u32,
    depth_bias_enable: u32,
    depth_bias_constant_factor: f32,
    depth_bias_clamp: f32,
    depth_bias_slope_factor: f32,
    line_width: f32,
}
const _: () = assert!(size_of::<VkPipelineRasterizationStateCreateInfo>() == 64);

#[repr(C)]
struct VkPipelineMultisampleStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    rasterization_samples: u32,
    sample_shading_enable: u32,
    min_sample_shading: f32,
    p_sample_mask: *const u32,
    alpha_to_coverage_enable: u32,
    alpha_to_one_enable: u32,
}
const _: () = assert!(size_of::<VkPipelineMultisampleStateCreateInfo>() == 48);

#[repr(C)]
struct VkPipelineColorBlendAttachmentState {
    blend_enable: u32,
    src_color_blend_factor: u32,
    dst_color_blend_factor: u32,
    color_blend_op: u32,
    src_alpha_blend_factor: u32,
    dst_alpha_blend_factor: u32,
    alpha_blend_op: u32,
    color_write_mask: VkFlags,
}
const _: () = assert!(size_of::<VkPipelineColorBlendAttachmentState>() == 32);

#[repr(C)]
struct VkPipelineColorBlendStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    logic_op_enable: u32,
    logic_op: u32,
    attachment_count: u32,
    p_attachments: *const VkPipelineColorBlendAttachmentState,
    blend_constants: [f32; 4],
}
const _: () = assert!(size_of::<VkPipelineColorBlendStateCreateInfo>() == 56);

#[repr(C)]
struct VkPipelineDynamicStateCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    dynamic_state_count: u32,
    p_dynamic_states: *const u32,
}
const _: () = assert!(size_of::<VkPipelineDynamicStateCreateInfo>() == 32);

#[repr(C)]
struct VkGraphicsPipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    stage_count: u32,
    p_stages: *const VkPipelineShaderStageCreateInfo,
    p_vertex_input_state: *const VkPipelineVertexInputStateCreateInfo,
    p_input_assembly_state: *const VkPipelineInputAssemblyStateCreateInfo,
    p_tessellation_state: *const c_void,
    p_viewport_state: *const VkPipelineViewportStateCreateInfo,
    p_rasterization_state: *const VkPipelineRasterizationStateCreateInfo,
    p_multisample_state: *const VkPipelineMultisampleStateCreateInfo,
    p_depth_stencil_state: *const c_void,
    p_color_blend_state: *const VkPipelineColorBlendStateCreateInfo,
    p_dynamic_state: *const VkPipelineDynamicStateCreateInfo,
    layout: VkPipelineLayout,
    render_pass: VkRenderPass,
    subpass: u32,
    base_pipeline_handle: VkPipeline,
    base_pipeline_index: i32,
}
const _: () = assert!(size_of::<VkGraphicsPipelineCreateInfo>() == 144);

#[repr(C)]
struct VkDescriptorPoolSize {
    ty: u32,
    descriptor_count: u32,
}

#[repr(C)]
struct VkDescriptorPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: VkFlags,
    max_sets: u32,
    pool_size_count: u32,
    p_pool_sizes: *const VkDescriptorPoolSize,
}
const _: () = assert!(size_of::<VkDescriptorPoolCreateInfo>() == 40);

#[repr(C)]
struct VkDescriptorSetAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    descriptor_pool: VkDescriptorPool,
    descriptor_set_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
}
const _: () = assert!(size_of::<VkDescriptorSetAllocateInfo>() == 40);

#[repr(C)]
struct VkDescriptorImageInfo {
    sampler: VkSampler,
    image_view: VkImageView,
    image_layout: u32,
}
const _: () = assert!(size_of::<VkDescriptorImageInfo>() == 24);

#[repr(C)]
struct VkWriteDescriptorSet {
    s_type: u32,
    p_next: *const c_void,
    dst_set: VkDescriptorSet,
    dst_binding: u32,
    dst_array_element: u32,
    descriptor_count: u32,
    descriptor_type: u32,
    p_image_info: *const VkDescriptorImageInfo,
    p_buffer_info: *const c_void,
    p_texel_buffer_view: *const c_void,
}
const _: () = assert!(size_of::<VkWriteDescriptorSet>() == 64);

#[repr(C)]
struct VkRenderPassBeginInfo {
    s_type: u32,
    p_next: *const c_void,
    render_pass: VkRenderPass,
    framebuffer: VkFramebuffer,
    render_area: VkRect2D,
    clear_value_count: u32,
    p_clear_values: *const c_void,
}
const _: () = assert!(size_of::<VkRenderPassBeginInfo>() == 64);

#[repr(C)]
#[derive(Clone, Copy)]
struct PushConstants2D {
    rect: [f32; 4],
    radii: [f32; 4],
    fill: [f32; 4],
    border: [f32; 4],
    uv: [f32; 4],
    params: [f32; 4], // (viewport_w, viewport_h, border_width, mode)
    extra: [f32; 4],  // mid gradient color (mode == 3)
}
const _: () = assert!(size_of::<PushConstants2D>() == 112);

type PfnCreateImageView =
    unsafe extern "C" fn(VkDevice, *const VkImageViewCreateInfo, *const c_void, *mut VkImageView) -> VkResult;
type PfnDestroyImageView = unsafe extern "C" fn(VkDevice, VkImageView, *const c_void);
type PfnCreateSampler =
    unsafe extern "C" fn(VkDevice, *const VkSamplerCreateInfo, *const c_void, *mut VkSampler) -> VkResult;
type PfnDestroySampler = unsafe extern "C" fn(VkDevice, VkSampler, *const c_void);
type PfnCreateShaderModule =
    unsafe extern "C" fn(VkDevice, *const VkShaderModuleCreateInfo, *const c_void, *mut VkShaderModule) -> VkResult;
type PfnDestroyShaderModule = unsafe extern "C" fn(VkDevice, VkShaderModule, *const c_void);
type PfnCreateRenderPass =
    unsafe extern "C" fn(VkDevice, *const VkRenderPassCreateInfo, *const c_void, *mut VkRenderPass) -> VkResult;
type PfnDestroyRenderPass = unsafe extern "C" fn(VkDevice, VkRenderPass, *const c_void);
type PfnCreateFramebuffer =
    unsafe extern "C" fn(VkDevice, *const VkFramebufferCreateInfo, *const c_void, *mut VkFramebuffer) -> VkResult;
type PfnDestroyFramebuffer = unsafe extern "C" fn(VkDevice, VkFramebuffer, *const c_void);
type PfnCreateDescriptorSetLayout = unsafe extern "C" fn(
    VkDevice,
    *const VkDescriptorSetLayoutCreateInfo,
    *const c_void,
    *mut VkDescriptorSetLayout,
) -> VkResult;
type PfnDestroyDescriptorSetLayout =
    unsafe extern "C" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
type PfnCreatePipelineLayout =
    unsafe extern "C" fn(VkDevice, *const VkPipelineLayoutCreateInfo, *const c_void, *mut VkPipelineLayout) -> VkResult;
type PfnDestroyPipelineLayout = unsafe extern "C" fn(VkDevice, VkPipelineLayout, *const c_void);
type PfnCreateGraphicsPipelines = unsafe extern "C" fn(
    VkDevice,
    VkPipelineCache,
    u32,
    *const VkGraphicsPipelineCreateInfo,
    *const c_void,
    *mut VkPipeline,
) -> VkResult;
type PfnDestroyPipeline = unsafe extern "C" fn(VkDevice, VkPipeline, *const c_void);
type PfnCreateDescriptorPool =
    unsafe extern "C" fn(VkDevice, *const VkDescriptorPoolCreateInfo, *const c_void, *mut VkDescriptorPool) -> VkResult;
type PfnDestroyDescriptorPool = unsafe extern "C" fn(VkDevice, VkDescriptorPool, *const c_void);
type PfnAllocateDescriptorSets =
    unsafe extern "C" fn(VkDevice, *const VkDescriptorSetAllocateInfo, *mut VkDescriptorSet) -> VkResult;
type PfnFreeDescriptorSets =
    unsafe extern "C" fn(VkDevice, VkDescriptorPool, u32, *const VkDescriptorSet) -> VkResult;
type PfnUpdateDescriptorSets =
    unsafe extern "C" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
type PfnCmdBeginRenderPass =
    unsafe extern "C" fn(VkCommandBuffer, *const VkRenderPassBeginInfo, u32);
#[repr(C)]
struct VkClearAttachment {
    aspect_mask: VkFlags,
    color_attachment: u32,
    clear_value: [f32; 4],
}

#[repr(C)]
struct VkClearRect {
    rect: VkRect2D,
    base_array_layer: u32,
    layer_count: u32,
}

type PfnCmdClearAttachments = unsafe extern "C" fn(VkCommandBuffer, u32, *const VkClearAttachment, u32, *const VkClearRect);
type PfnCmdEndRenderPass = unsafe extern "C" fn(VkCommandBuffer);
type PfnCmdBindPipeline = unsafe extern "C" fn(VkCommandBuffer, u32, VkPipeline);
type PfnCmdBindDescriptorSets = unsafe extern "C" fn(
    VkCommandBuffer,
    u32,
    VkPipelineLayout,
    u32,
    u32,
    *const VkDescriptorSet,
    u32,
    *const u32,
);
type PfnCmdSetViewport = unsafe extern "C" fn(VkCommandBuffer, u32, u32, *const VkViewport);
type PfnCmdSetScissor = unsafe extern "C" fn(VkCommandBuffer, u32, u32, *const VkRect2D);
type PfnCmdPushConstants =
    unsafe extern "C" fn(VkCommandBuffer, VkPipelineLayout, VkFlags, u32, u32, *const c_void);
type PfnCmdBindVertexBuffers =
    unsafe extern "C" fn(VkCommandBuffer, u32, u32, *const VkBuffer, *const VkDeviceSize);
type PfnCmdDraw = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32, u32);

#[derive(Clone, Copy)]
pub(super) struct Vk2dFns {
    create_image_view: PfnCreateImageView,
    destroy_image_view: PfnDestroyImageView,
    create_sampler: PfnCreateSampler,
    destroy_sampler: PfnDestroySampler,
    create_shader_module: PfnCreateShaderModule,
    destroy_shader_module: PfnDestroyShaderModule,
    create_render_pass: PfnCreateRenderPass,
    destroy_render_pass: PfnDestroyRenderPass,
    create_framebuffer: PfnCreateFramebuffer,
    destroy_framebuffer: PfnDestroyFramebuffer,
    create_desc_set_layout: PfnCreateDescriptorSetLayout,
    destroy_desc_set_layout: PfnDestroyDescriptorSetLayout,
    create_pipeline_layout: PfnCreatePipelineLayout,
    destroy_pipeline_layout: PfnDestroyPipelineLayout,
    create_graphics_pipelines: PfnCreateGraphicsPipelines,
    destroy_pipeline: PfnDestroyPipeline,
    create_desc_pool: PfnCreateDescriptorPool,
    destroy_desc_pool: PfnDestroyDescriptorPool,
    allocate_desc_sets: PfnAllocateDescriptorSets,
    free_desc_sets: PfnFreeDescriptorSets,
    update_desc_sets: PfnUpdateDescriptorSets,
    cmd_begin_render_pass: PfnCmdBeginRenderPass,
    cmd_clear_attachments: PfnCmdClearAttachments,
    cmd_end_render_pass: PfnCmdEndRenderPass,
    cmd_bind_pipeline: PfnCmdBindPipeline,
    cmd_bind_desc_sets: PfnCmdBindDescriptorSets,
    cmd_set_viewport: PfnCmdSetViewport,
    cmd_set_scissor: PfnCmdSetScissor,
    cmd_push_constants: PfnCmdPushConstants,
    cmd_bind_vertex_buffers: PfnCmdBindVertexBuffers,
    cmd_draw: PfnCmdDraw,
}

unsafe fn load<T: Copy>(
    get_proc: PfnVkGetInstanceProcAddr,
    instance: VkInstance,
    name: &'static [u8],
) -> Result<T, GpuError> {
    let ptr = unsafe { get_proc(instance, name.as_ptr().cast()) };
    if ptr.is_null() {
        return Err(GpuError("missing Vulkan 2D function".into()));
    }
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

impl Vk2dFns {
    pub(super) unsafe fn load_all(
        get_proc: PfnVkGetInstanceProcAddr,
        instance: VkInstance,
    ) -> Result<Self, GpuError> {
        unsafe {
            Ok(Self {
                create_image_view: load(get_proc, instance, b"vkCreateImageView\0")?,
                destroy_image_view: load(get_proc, instance, b"vkDestroyImageView\0")?,
                create_sampler: load(get_proc, instance, b"vkCreateSampler\0")?,
                destroy_sampler: load(get_proc, instance, b"vkDestroySampler\0")?,
                create_shader_module: load(get_proc, instance, b"vkCreateShaderModule\0")?,
                destroy_shader_module: load(get_proc, instance, b"vkDestroyShaderModule\0")?,
                create_render_pass: load(get_proc, instance, b"vkCreateRenderPass\0")?,
                destroy_render_pass: load(get_proc, instance, b"vkDestroyRenderPass\0")?,
                create_framebuffer: load(get_proc, instance, b"vkCreateFramebuffer\0")?,
                destroy_framebuffer: load(get_proc, instance, b"vkDestroyFramebuffer\0")?,
                create_desc_set_layout: load(get_proc, instance, b"vkCreateDescriptorSetLayout\0")?,
                destroy_desc_set_layout: load(get_proc, instance, b"vkDestroyDescriptorSetLayout\0")?,
                create_pipeline_layout: load(get_proc, instance, b"vkCreatePipelineLayout\0")?,
                destroy_pipeline_layout: load(get_proc, instance, b"vkDestroyPipelineLayout\0")?,
                create_graphics_pipelines: load(get_proc, instance, b"vkCreateGraphicsPipelines\0")?,
                destroy_pipeline: load(get_proc, instance, b"vkDestroyPipeline\0")?,
                create_desc_pool: load(get_proc, instance, b"vkCreateDescriptorPool\0")?,
                destroy_desc_pool: load(get_proc, instance, b"vkDestroyDescriptorPool\0")?,
                allocate_desc_sets: load(get_proc, instance, b"vkAllocateDescriptorSets\0")?,
                free_desc_sets: load(get_proc, instance, b"vkFreeDescriptorSets\0")?,
                update_desc_sets: load(get_proc, instance, b"vkUpdateDescriptorSets\0")?,
                cmd_begin_render_pass: load(get_proc, instance, b"vkCmdBeginRenderPass\0")?,
                cmd_clear_attachments: load(get_proc, instance, b"vkCmdClearAttachments\0")?,
                cmd_end_render_pass: load(get_proc, instance, b"vkCmdEndRenderPass\0")?,
                cmd_bind_pipeline: load(get_proc, instance, b"vkCmdBindPipeline\0")?,
                cmd_bind_desc_sets: load(get_proc, instance, b"vkCmdBindDescriptorSets\0")?,
                cmd_set_viewport: load(get_proc, instance, b"vkCmdSetViewport\0")?,
                cmd_set_scissor: load(get_proc, instance, b"vkCmdSetScissor\0")?,
                cmd_push_constants: load(get_proc, instance, b"vkCmdPushConstants\0")?,
                cmd_bind_vertex_buffers: load(get_proc, instance, b"vkCmdBindVertexBuffers\0")?,
                cmd_draw: load(get_proc, instance, b"vkCmdDraw\0")?,
            })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AtlasSlot {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

/// Places pictures in rows, one pixel apart, and returns the size that holds them.
/// A picture that does not fit within `limit` gets no place.
fn pack_images(sizes: &[(u32, u32)], start: (u32, u32), limit: u32) -> (Vec<Option<AtlasSlot>>, (u32, u32)) {
    let fits = |side: u32| side > 0 && side <= limit.saturating_sub(2);
    let widest = sizes.iter().filter(|(w, h)| fits(*w) && fits(*h)).map(|(w, _)| w + 2).max();
    let width = start.0.max(widest.unwrap_or(0));
    let (mut x, mut y, mut row, mut height) = (1, 1, 0, start.1);
    let slots = sizes.iter().map(|&(w, h)| {
        if !fits(w) || !fits(h) {
            return None;
        }
        if x + w + 1 > width {
            (x, y, row) = (1, y + row + 1, 0);
        }
        if y + h + 1 > limit {
            return None;
        }
        let slot = AtlasSlot { x, y, w, h };
        x += w + 1;
        row = row.max(h);
        height = height.max(y + h + 1);
        Some(slot)
    }).collect();
    (slots, (width, height))
}

const MAX_CACHED_SHARED_IMAGES: usize = 64;
const SHARED_IMAGE_LIFETIME: u64 = 120;

struct CachedVkImage {
    image_weak: std::sync::Weak<crate::image::ImagePixels>,
    ptr: usize,
    width: u32,
    height: u32,
    image: VkImage,
    memory: VkDeviceMemory,
    view: VkImageView,
    desc_set: VkDescriptorSet,
    used: u64,
}

struct CachedVkDmabuf {
    buffer_id: u64,
    width: u32,
    height: u32,
    fourcc: u32,
    modifier: u64,
    planes_len: usize,
    plane0_offset: u32,
    plane0_stride: u32,
    image: VkImage,
    memory: VkDeviceMemory,
    view: VkImageView,
    desc_nearest: VkDescriptorSet,
    desc_linear: VkDescriptorSet,
    initial_layout: u32,
    transitioned: bool,
    used: u64,
}

fn drm_fourcc_to_vk(fourcc: u32) -> Option<(u32, VkComponentMapping)> {
    use crate::dmabuf::{
        DRM_FORMAT_ABGR8888, DRM_FORMAT_ARGB8888, DRM_FORMAT_BGRA8888, DRM_FORMAT_BGRX8888,
        DRM_FORMAT_RGBA8888, DRM_FORMAT_RGBX8888, DRM_FORMAT_XBGR8888, DRM_FORMAT_XRGB8888,
    };
    const ID: u32 = 0;
    const ONE: u32 = 2;
    const R: u32 = 3;
    const G: u32 = 4;
    const B: u32 = 5;
    const A: u32 = 6;
    match fourcc {
        DRM_FORMAT_ARGB8888 => Some((VK_FORMAT_B8G8R8A8_UNORM, VkComponentMapping { r: ID, g: ID, b: ID, a: ID })),
        DRM_FORMAT_XRGB8888 => Some((VK_FORMAT_B8G8R8A8_UNORM, VkComponentMapping { r: ID, g: ID, b: ID, a: ONE })),
        DRM_FORMAT_ABGR8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: ID, g: ID, b: ID, a: ID })),
        DRM_FORMAT_XBGR8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: ID, g: ID, b: ID, a: ONE })),
        DRM_FORMAT_RGBA8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: A, g: B, b: G, a: R })),
        DRM_FORMAT_RGBX8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: A, g: B, b: G, a: ONE })),
        DRM_FORMAT_BGRA8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: G, g: B, b: A, a: R })),
        DRM_FORMAT_BGRX8888 => Some((VK_FORMAT_R8G8B8A8_UNORM, VkComponentMapping { r: G, g: B, b: A, a: ONE })),
        _ => None,
    }
}

pub(super) struct Vulkan2dState {
    fns: Vk2dFns,
    sampler: VkSampler,
    linear_sampler: VkSampler,
    render_pass: VkRenderPass,
    desc_set_layout: VkDescriptorSetLayout,
    pipeline_layout: VkPipelineLayout,
    pipeline: VkPipeline,
    glyph_pipeline: VkPipeline,
    glyph_vbo: VkBuffer,
    glyph_vbo_mem: VkDeviceMemory,
    glyph_vbo_ptr: *mut u8,
    glyph_vbo_cap: usize,
    desc_pool: VkDescriptorPool,
    desc_set: VkDescriptorSet,
    dmabuf_desc_pool: VkDescriptorPool,
    dmabufs: Vec<CachedVkDmabuf>,
    img_desc_pool: VkDescriptorPool,
    cached_images: Vec<CachedVkImage>,
    frame: u64,
    glyph_image: VkImage,
    glyph_mem: VkDeviceMemory,
    glyph_view: VkImageView,
    glyph_initialized: bool,
    glyph_cursor_x: u32,
    glyph_cursor_y: u32,
    glyph_row_h: u32,
    glyph_slots: HashMap<u64, AtlasSlot>,
    img_image: VkImage,
    img_mem: VkDeviceMemory,
    img_view: VkImageView,
    img_size: (u32, u32),
    img_initialized: bool,
    rgba_view: VkImageView,
    rgba_fb: VkFramebuffer,
    rgba_fb_image: VkImage,
}

fn create_atlas_image(
    win: &VulkanWindow,
    fns2d: &Vk2dFns,
    width: u32,
    height: u32,
    format: u32,
) -> Result<(VkImage, VkDeviceMemory, VkImageView), GpuError> {
    let ici = VkImageCreateInfo {
        s_type: VK_STYPE_IMAGE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        image_type: 1,
        format,
        extent: VkExtent3D { width, height, depth: 1 },
        mip_levels: 1,
        array_layers: 1,
        samples: 1,
        tiling: 0,
        usage: VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT
            | if format == VK_FORMAT_R8G8B8A8_UNORM { VK_IMAGE_USAGE_TRANSFER_SRC_BIT } else { 0 },
        sharing_mode: 0,
        queue_family_index_count: 0,
        p_queue_family_indices: ptr::null(),
        initial_layout: VK_IMAGE_LAYOUT_UNDEFINED,
    };
    let mut img = 0u64;
    let res = unsafe { (win.fns.create_image)(win.device, &ici, ptr::null(), &mut img) };
    if res != VK_SUCCESS {
        return Err(GpuError(format!("vkCreateImage (atlas) failed ({res})")));
    }
    let mut req: VkMemoryRequirements = unsafe { zeroed() };
    unsafe { (win.fns.get_image_mem_req)(win.device, img, &mut req) };
    let mem_type = win
        .find_memory_type(req.memory_type_bits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT)
        .or_else(|_| win.find_memory_type(req.memory_type_bits, 0))?;
    let mai = VkMemoryAllocateInfo {
        s_type: VK_STYPE_MEMORY_ALLOCATE_INFO,
        p_next: ptr::null(),
        allocation_size: req.size,
        memory_type_index: mem_type,
    };
    let mut mem = 0u64;
    let res = unsafe { (win.fns.allocate_memory)(win.device, &mai, ptr::null(), &mut mem) };
    if res != VK_SUCCESS {
        unsafe { (win.fns.destroy_image)(win.device, img, ptr::null()) };
        return Err(GpuError(format!("vkAllocateMemory (atlas) failed ({res})")));
    }
    if unsafe { (win.fns.bind_image_mem)(win.device, img, mem, 0) } != VK_SUCCESS {
        unsafe {
            (win.fns.free_memory)(win.device, mem, ptr::null());
            (win.fns.destroy_image)(win.device, img, ptr::null());
        }
        return Err(GpuError("vkBindImageMemory (atlas) failed".into()));
    }
    let view = create_2d_view(win.device, fns2d, img, format)?;
    Ok((img, mem, view))
}

fn create_2d_view(
    device: VkDevice,
    fns2d: &Vk2dFns,
    image: VkImage,
    format: u32,
) -> Result<VkImageView, GpuError> {
    create_2d_view_swizzled(
        device,
        fns2d,
        image,
        format,
        VkComponentMapping { r: 0, g: 0, b: 0, a: 0 },
    )
}

fn create_2d_view_swizzled(
    device: VkDevice,
    fns2d: &Vk2dFns,
    image: VkImage,
    format: u32,
    components: VkComponentMapping,
) -> Result<VkImageView, GpuError> {
    let ci = VkImageViewCreateInfo {
        s_type: VK_STYPE_IMAGE_VIEW_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        image,
        view_type: 1, // VK_IMAGE_VIEW_TYPE_2D
        format,
        components,
        subresource_range: VkImageSubresourceRange {
            aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        },
    };
    let mut view = 0u64;
    let res = unsafe { (fns2d.create_image_view)(device, &ci, ptr::null(), &mut view) };
    if res != VK_SUCCESS {
        return Err(GpuError(format!("vkCreateImageView failed ({res})")));
    }
    Ok(view)
}

fn write_img_desc(dst_set: VkDescriptorSet, dst_binding: u32, info: &VkDescriptorImageInfo) -> VkWriteDescriptorSet {
    VkWriteDescriptorSet {
        s_type: VK_STYPE_WRITE_DESCRIPTOR_SET, p_next: ptr::null(), dst_set, dst_binding, dst_array_element: 0,
        descriptor_count: 1, descriptor_type: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
        p_image_info: info, p_buffer_info: ptr::null(), p_texel_buffer_view: ptr::null(),
    }
}

impl Vulkan2dState {
    pub(super) fn new(win: &VulkanWindow, fns: Vk2dFns) -> Result<Self, GpuError> {
        let device = win.device;
        let sampler_ci = VkSamplerCreateInfo {
            s_type: VK_STYPE_SAMPLER_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            mag_filter: 0, // NEAREST
            min_filter: 0,
            mipmap_mode: 0,
            address_mode_u: 2, // CLAMP_TO_EDGE
            address_mode_v: 2,
            address_mode_w: 2,
            mip_lod_bias: 0.0,
            anisotropy_enable: 0,
            max_anisotropy: 1.0,
            compare_enable: 0,
            compare_op: 0,
            min_lod: 0.0,
            max_lod: 0.0,
            border_color: 0,
            unnormalized_coordinates: 0,
        };
        let mut sampler = 0u64;
        if unsafe { (fns.create_sampler)(device, &sampler_ci, ptr::null(), &mut sampler) } != VK_SUCCESS {
            return Err(GpuError("vkCreateSampler failed".into()));
        }
        let linear_ci = VkSamplerCreateInfo {
            mag_filter: 1, // VK_FILTER_LINEAR
            min_filter: 1,
            ..sampler_ci
        };
        let mut linear_sampler = 0u64;
        if unsafe { (fns.create_sampler)(device, &linear_ci, ptr::null(), &mut linear_sampler) } != VK_SUCCESS {
            unsafe { (fns.destroy_sampler)(device, sampler, ptr::null()) };
            return Err(GpuError("vkCreateSampler (linear) failed".into()));
        }

        let att = VkAttachmentDescription {
            flags: 0,
            format: VK_FORMAT_R8G8B8A8_UNORM,
            samples: 1,
            load_op: 0, // VK_ATTACHMENT_LOAD_OP_LOAD (preserves undamaged pixels!)
            store_op: 0, // VK_ATTACHMENT_STORE_OP_STORE
            stencil_load_op: 2,
            stencil_store_op: 1,
            initial_layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
            final_layout: VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
        };
        let color_ref = VkAttachmentReference {
            attachment: 0,
            layout: VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
        };
        let subpass = VkSubpassDescription {
            flags: 0,
            pipeline_bind_point: VK_PIPELINE_BIND_POINT_GRAPHICS,
            input_attachment_count: 0,
            p_input_attachments: ptr::null(),
            color_attachment_count: 1,
            p_color_attachments: &color_ref,
            p_resolve_attachments: ptr::null(),
            p_depth_stencil_attachment: ptr::null(),
            preserve_attachment_count: 0,
            p_preserve_attachments: ptr::null(),
        };
        let dep = VkSubpassDependency {
            src_subpass: !0u32, // VK_SUBPASS_EXTERNAL
            dst_subpass: 0,
            src_stage_mask: VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT
                | VK_PIPELINE_STAGE_TRANSFER_BIT,
            dst_stage_mask: VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
            src_access_mask: VK_ACCESS_TRANSFER_WRITE_BIT | VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
            dst_access_mask: VK_ACCESS_COLOR_ATTACHMENT_READ_BIT
                | VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
            dependency_flags: 0,
        };
        let rp_ci = VkRenderPassCreateInfo {
            s_type: VK_STYPE_RENDER_PASS_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            attachment_count: 1,
            p_attachments: &att,
            subpass_count: 1,
            p_subpasses: &subpass,
            dependency_count: 1,
            p_dependencies: &dep,
        };
        let mut render_pass = 0u64;
        if unsafe { (fns.create_render_pass)(device, &rp_ci, ptr::null(), &mut render_pass) } != VK_SUCCESS {
            return Err(GpuError("vkCreateRenderPass failed".into()));
        }

        let bindings = [
            VkDescriptorSetLayoutBinding {
                binding: 0,
                descriptor_type: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
                descriptor_count: 1,
                stage_flags: VK_SHADER_STAGE_FRAGMENT_BIT,
                p_immutable_samplers: ptr::null(),
            },
            VkDescriptorSetLayoutBinding {
                binding: 1,
                descriptor_type: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
                descriptor_count: 1,
                stage_flags: VK_SHADER_STAGE_FRAGMENT_BIT,
                p_immutable_samplers: ptr::null(),
            },
        ];
        let dsl_ci = VkDescriptorSetLayoutCreateInfo {
            s_type: VK_STYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            binding_count: 2,
            p_bindings: bindings.as_ptr(),
        };
        let mut desc_set_layout = 0u64;
        if unsafe { (fns.create_desc_set_layout)(device, &dsl_ci, ptr::null(), &mut desc_set_layout) }
            != VK_SUCCESS
        {
            return Err(GpuError("vkCreateDescriptorSetLayout failed".into()));
        }

        let pc_range = VkPushConstantRange {
            stage_flags: VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT,
            offset: 0,
            size: size_of::<PushConstants2D>() as u32,
        };
        let pl_ci = VkPipelineLayoutCreateInfo {
            s_type: VK_STYPE_PIPELINE_LAYOUT_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            set_layout_count: 1,
            p_set_layouts: &desc_set_layout,
            push_constant_range_count: 1,
            p_push_constant_ranges: &pc_range,
        };
        let mut pipeline_layout = 0u64;
        if unsafe { (fns.create_pipeline_layout)(device, &pl_ci, ptr::null(), &mut pipeline_layout) }
            != VK_SUCCESS
        {
            return Err(GpuError("vkCreatePipelineLayout failed".into()));
        }

        let create_mod = |words: &[u32]| -> Result<VkShaderModule, GpuError> {
            let sm_ci = VkShaderModuleCreateInfo {
                s_type: VK_STYPE_SHADER_MODULE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                code_size: std::mem::size_of_val(words),
                p_code: words.as_ptr(),
            };
            let mut m = 0u64;
            let res = unsafe { (fns.create_shader_module)(device, &sm_ci, ptr::null(), &mut m) };
            if res != VK_SUCCESS {
                return Err(GpuError(format!("vkCreateShaderModule failed ({res})")));
            }
            Ok(m)
        };
        let vs = create_mod(VK2D_VERT_SPV)?;
        let fs = match create_mod(VK2D_FRAG_SPV) {
            Ok(m) => m,
            Err(e) => {
                unsafe { (fns.destroy_shader_module)(device, vs, ptr::null()) };
                return Err(e);
            }
        };

        let entry = b"main\0".as_ptr().cast::<c_char>();
        let stages = [
            VkPipelineShaderStageCreateInfo {
                s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VK_SHADER_STAGE_VERTEX_BIT,
                module: vs,
                p_name: entry,
                p_specialization_info: ptr::null(),
            },
            VkPipelineShaderStageCreateInfo {
                s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VK_SHADER_STAGE_FRAGMENT_BIT,
                module: fs,
                p_name: entry,
                p_specialization_info: ptr::null(),
            },
        ];
        let vi = VkPipelineVertexInputStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            vertex_binding_description_count: 0,
            p_vertex_binding_descriptions: ptr::null(),
            vertex_attribute_description_count: 0,
            p_vertex_attribute_descriptions: ptr::null(),
        };
        let ia = VkPipelineInputAssemblyStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            topology: VK_PRIMITIVE_TOPOLOGY_TRIANGLE_STRIP,
            primitive_restart_enable: 0,
        };
        let vp = VkPipelineViewportStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            viewport_count: 1,
            p_viewports: ptr::null(),
            scissor_count: 1,
            p_scissors: ptr::null(),
        };
        let rast = VkPipelineRasterizationStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            depth_clamp_enable: 0,
            rasterizer_discard_enable: 0,
            polygon_mode: 0,
            cull_mode: 0,
            front_face: 0,
            depth_bias_enable: 0,
            depth_bias_constant_factor: 0.0,
            depth_bias_clamp: 0.0,
            depth_bias_slope_factor: 0.0,
            line_width: 1.0,
        };
        let ms = VkPipelineMultisampleStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            rasterization_samples: 1,
            sample_shading_enable: 0,
            min_sample_shading: 1.0,
            p_sample_mask: ptr::null(),
            alpha_to_coverage_enable: 0,
            alpha_to_one_enable: 0,
        };
        let blend_att = VkPipelineColorBlendAttachmentState {
            blend_enable: 1,
            src_color_blend_factor: 6, // SRC_ALPHA
            dst_color_blend_factor: 7, // ONE_MINUS_SRC_ALPHA
            color_blend_op: 0,         // ADD
            src_alpha_blend_factor: 1, // ONE
            dst_alpha_blend_factor: 7, // ONE_MINUS_SRC_ALPHA
            alpha_blend_op: 0,         // ADD
            color_write_mask: 0xF,
        };
        let cb = VkPipelineColorBlendStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            logic_op_enable: 0,
            logic_op: 0,
            attachment_count: 1,
            p_attachments: &blend_att,
            blend_constants: [0.0; 4],
        };
        let dyn_states = [VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR];
        let ds = VkPipelineDynamicStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            dynamic_state_count: 2,
            p_dynamic_states: dyn_states.as_ptr(),
        };
        let gp_ci = VkGraphicsPipelineCreateInfo {
            s_type: VK_STYPE_GRAPHICS_PIPELINE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage_count: 2,
            p_stages: stages.as_ptr(),
            p_vertex_input_state: &vi,
            p_input_assembly_state: &ia,
            p_tessellation_state: ptr::null(),
            p_viewport_state: &vp,
            p_rasterization_state: &rast,
            p_multisample_state: &ms,
            p_depth_stencil_state: ptr::null(),
            p_color_blend_state: &cb,
            p_dynamic_state: &ds,
            layout: pipeline_layout,
            render_pass,
            subpass: 0,
            base_pipeline_handle: 0,
            base_pipeline_index: -1,
        };
        let mut pipeline = 0u64;
        let res = unsafe {
            (fns.create_graphics_pipelines)(device, 0, 1, &gp_ci, ptr::null(), &mut pipeline)
        };
        unsafe {
            (fns.destroy_shader_module)(device, vs, ptr::null());
            (fns.destroy_shader_module)(device, fs, ptr::null());
        }
        if res != VK_SUCCESS {
            return Err(GpuError(format!("vkCreateGraphicsPipelines failed ({res})")));
        }

        let gvs = create_mod(VK2D_GLYPH_VERT_SPV)?;
        let gfs = match create_mod(VK2D_GLYPH_FRAG_SPV) {
            Ok(m) => m,
            Err(e) => {
                unsafe { (fns.destroy_shader_module)(device, gvs, ptr::null()) };
                return Err(e);
            }
        };
        let glyph_stages = [
            VkPipelineShaderStageCreateInfo {
                s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VK_SHADER_STAGE_VERTEX_BIT,
                module: gvs,
                p_name: entry,
                p_specialization_info: ptr::null(),
            },
            VkPipelineShaderStageCreateInfo {
                s_type: VK_STYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                p_next: ptr::null(),
                flags: 0,
                stage: VK_SHADER_STAGE_FRAGMENT_BIT,
                module: gfs,
                p_name: entry,
                p_specialization_info: ptr::null(),
            },
        ];
        let glyph_binding = VkVertexInputBindingDescription {
            binding: 0,
            stride: size_of::<GlyphInstance>() as u32,
            input_rate: VK_VERTEX_INPUT_RATE_INSTANCE,
        };
        let glyph_attrs = [
            VkVertexInputAttributeDescription { location: 0, binding: 0, format: VK_FORMAT_R32G32B32A32_SFLOAT, offset: 0 },
            VkVertexInputAttributeDescription { location: 1, binding: 0, format: VK_FORMAT_R32G32B32A32_SFLOAT, offset: 16 },
            VkVertexInputAttributeDescription { location: 2, binding: 0, format: VK_FORMAT_R32G32B32A32_SFLOAT, offset: 32 },
        ];
        let glyph_vi = VkPipelineVertexInputStateCreateInfo {
            s_type: VK_STYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            vertex_binding_description_count: 1,
            p_vertex_binding_descriptions: &glyph_binding,
            vertex_attribute_description_count: glyph_attrs.len() as u32,
            p_vertex_attribute_descriptions: glyph_attrs.as_ptr(),
        };
        let glyph_gp_ci = VkGraphicsPipelineCreateInfo {
            p_stages: glyph_stages.as_ptr(),
            p_vertex_input_state: &glyph_vi,
            ..gp_ci
        };
        let mut glyph_pipeline = 0u64;
        let gres = unsafe {
            (fns.create_graphics_pipelines)(device, 0, 1, &glyph_gp_ci, ptr::null(), &mut glyph_pipeline)
        };
        unsafe {
            (fns.destroy_shader_module)(device, gvs, ptr::null());
            (fns.destroy_shader_module)(device, gfs, ptr::null());
        }
        if gres != VK_SUCCESS {
            unsafe { (fns.destroy_pipeline)(device, pipeline, ptr::null()) };
            return Err(GpuError(format!("vkCreateGraphicsPipelines (glyphs) failed ({gres})")));
        }

        let (glyph_image, glyph_mem, glyph_view) =
            create_atlas_image(win, &fns, GLYPH_ATLAS_DIM, GLYPH_ATLAS_DIM, VK_FORMAT_R8_UNORM)?;
        let (img_image, img_mem, img_view) =
            create_atlas_image(win, &fns, IMAGE_ATLAS_DIM, IMAGE_ATLAS_DIM, VK_FORMAT_R8G8B8A8_UNORM)?;

        let pool_size = VkDescriptorPoolSize {
            ty: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            descriptor_count: 2,
        };
        let dp_ci = VkDescriptorPoolCreateInfo {
            s_type: VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            max_sets: 1,
            pool_size_count: 1,
            p_pool_sizes: &pool_size,
        };
        let mut desc_pool = 0u64;
        if unsafe { (fns.create_desc_pool)(device, &dp_ci, ptr::null(), &mut desc_pool) } != VK_SUCCESS {
            return Err(GpuError("vkCreateDescriptorPool failed".into()));
        }
        let dsa = VkDescriptorSetAllocateInfo {
            s_type: VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
            p_next: ptr::null(),
            descriptor_pool: desc_pool,
            descriptor_set_count: 1,
            p_set_layouts: &desc_set_layout,
        };
        let mut desc_set = 0u64;
        if unsafe { (fns.allocate_desc_sets)(device, &dsa, &mut desc_set) } != VK_SUCCESS {
            return Err(GpuError("vkAllocateDescriptorSets failed".into()));
        }
        let glyph_info = VkDescriptorImageInfo { sampler, image_view: glyph_view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let img_info = VkDescriptorImageInfo { sampler, image_view: img_view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let writes = [write_img_desc(desc_set, 0, &glyph_info), write_img_desc(desc_set, 1, &img_info)];
        unsafe { (fns.update_desc_sets)(device, 2, writes.as_ptr(), 0, ptr::null()) };

        let dmabuf_pool_size = VkDescriptorPoolSize { ty: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, descriptor_count: (MAX_CACHED_DMABUFS * 4) as u32 };
        let dmabuf_dp_ci = VkDescriptorPoolCreateInfo {
            s_type: VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO, p_next: ptr::null(),
            flags: VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT, max_sets: (MAX_CACHED_DMABUFS * 2) as u32,
            pool_size_count: 1, p_pool_sizes: &dmabuf_pool_size,
        };
        let mut dmabuf_desc_pool = 0u64;
        let _ = unsafe { (fns.create_desc_pool)(device, &dmabuf_dp_ci, ptr::null(), &mut dmabuf_desc_pool) };

        let img_pool_size = VkDescriptorPoolSize {
            ty: VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,
            descriptor_count: (MAX_CACHED_SHARED_IMAGES * 2) as u32,
        };
        let img_dp_ci = VkDescriptorPoolCreateInfo {
            s_type: VK_STYPE_DESCRIPTOR_POOL_CREATE_INFO,
            p_next: ptr::null(),
            flags: VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT,
            max_sets: MAX_CACHED_SHARED_IMAGES as u32,
            pool_size_count: 1,
            p_pool_sizes: &img_pool_size,
        };
        let mut img_desc_pool = 0u64;
        let _ = unsafe { (fns.create_desc_pool)(device, &img_dp_ci, ptr::null(), &mut img_desc_pool) };

        Ok(Self {
            fns,
            sampler,
            linear_sampler,
            render_pass,
            desc_set_layout,
            pipeline_layout,
            pipeline,
            glyph_pipeline,
            glyph_vbo: 0,
            glyph_vbo_mem: 0,
            glyph_vbo_ptr: ptr::null_mut(),
            glyph_vbo_cap: 0,
            desc_pool,
            desc_set,
            dmabuf_desc_pool,
            dmabufs: Vec::new(),
            img_desc_pool,
            cached_images: Vec::new(),
            frame: 0,
            glyph_image,
            glyph_mem,
            glyph_view,
            glyph_initialized: false,
            glyph_cursor_x: 1,
            glyph_cursor_y: 1,
            glyph_row_h: 0,
            glyph_slots: HashMap::with_capacity(512),
            img_image,
            img_mem,
            img_view,
            img_size: (IMAGE_ATLAS_DIM, IMAGE_ATLAS_DIM),
            img_initialized: false,
            rgba_view: 0,
            rgba_fb: 0,
            rgba_fb_image: 0,
        })
    }

    pub(super) fn destroy(&mut self, win: &VulkanWindow) {
        let device = win.device;
        self.release_framebuffer(device);
        for cached in std::mem::take(&mut self.dmabufs) {
            self.destroy_cached_dmabuf(win, cached);
        }
        for cached in std::mem::take(&mut self.cached_images) {
            self.destroy_cached_image(win, cached);
        }
        unsafe {
            if self.img_desc_pool != 0 {
                (self.fns.destroy_desc_pool)(device, self.img_desc_pool, ptr::null());
                self.img_desc_pool = 0;
            }
            if self.dmabuf_desc_pool != 0 {
                (self.fns.destroy_desc_pool)(device, self.dmabuf_desc_pool, ptr::null());
                self.dmabuf_desc_pool = 0;
            }
            if self.desc_pool != 0 {
                (self.fns.destroy_desc_pool)(device, self.desc_pool, ptr::null());
                self.desc_pool = 0;
            }
            if self.glyph_view != 0 {
                (self.fns.destroy_image_view)(device, self.glyph_view, ptr::null());
            }
            if self.glyph_image != 0 {
                (win.fns.destroy_image)(device, self.glyph_image, ptr::null());
            }
            if self.glyph_mem != 0 {
                (win.fns.free_memory)(device, self.glyph_mem, ptr::null());
            }
            if self.img_view != 0 {
                (self.fns.destroy_image_view)(device, self.img_view, ptr::null());
            }
            if self.img_image != 0 {
                (win.fns.destroy_image)(device, self.img_image, ptr::null());
            }
            if self.img_mem != 0 {
                (win.fns.free_memory)(device, self.img_mem, ptr::null());
            }
            if !self.glyph_vbo_ptr.is_null() && self.glyph_vbo_mem != 0 {
                (win.fns.unmap_memory)(device, self.glyph_vbo_mem);
                self.glyph_vbo_ptr = ptr::null_mut();
            }
            if self.glyph_vbo != 0 {
                (win.fns.destroy_buffer)(device, self.glyph_vbo, ptr::null());
                self.glyph_vbo = 0;
            }
            if self.glyph_vbo_mem != 0 {
                (win.fns.free_memory)(device, self.glyph_vbo_mem, ptr::null());
                self.glyph_vbo_mem = 0;
            }
            if self.glyph_pipeline != 0 {
                (self.fns.destroy_pipeline)(device, self.glyph_pipeline, ptr::null());
            }
            if self.pipeline != 0 {
                (self.fns.destroy_pipeline)(device, self.pipeline, ptr::null());
            }
            if self.pipeline_layout != 0 {
                (self.fns.destroy_pipeline_layout)(device, self.pipeline_layout, ptr::null());
            }
            if self.desc_set_layout != 0 {
                (self.fns.destroy_desc_set_layout)(device, self.desc_set_layout, ptr::null());
            }
            if self.render_pass != 0 {
                (self.fns.destroy_render_pass)(device, self.render_pass, ptr::null());
            }
            if self.linear_sampler != 0 {
                (self.fns.destroy_sampler)(device, self.linear_sampler, ptr::null());
            }
            if self.sampler != 0 {
                (self.fns.destroy_sampler)(device, self.sampler, ptr::null());
            }
        }
    }

    fn ensure_glyph_vbo(&mut self, win: &VulkanWindow, required_bytes: usize) -> Result<(), GpuError> {
        if self.glyph_vbo != 0 && self.glyph_vbo_cap >= required_bytes {
            return Ok(());
        }
        let device = win.device;
        unsafe {
            if !self.glyph_vbo_ptr.is_null() && self.glyph_vbo_mem != 0 {
                (win.fns.unmap_memory)(device, self.glyph_vbo_mem);
                self.glyph_vbo_ptr = ptr::null_mut();
            }
            if self.glyph_vbo != 0 {
                (win.fns.destroy_buffer)(device, self.glyph_vbo, ptr::null());
                self.glyph_vbo = 0;
            }
            if self.glyph_vbo_mem != 0 {
                (win.fns.free_memory)(device, self.glyph_vbo_mem, ptr::null());
                self.glyph_vbo_mem = 0;
            }
        }
        let cap = required_bytes.max(4096 * size_of::<GlyphInstance>()).next_power_of_two();
        let bci = VkBufferCreateInfo {
            s_type: VK_STYPE_BUFFER_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            size: cap as VkDeviceSize,
            usage: VK_BUFFER_USAGE_VERTEX_BUFFER_BIT,
            sharing_mode: 0,
            queue_family_index_count: 0,
            p_queue_family_indices: ptr::null(),
        };
        let mut buf = 0u64;
        let res = unsafe { (win.fns.create_buffer)(device, &bci, ptr::null(), &mut buf) };
        if res != VK_SUCCESS {
            return Err(GpuError(format!("vkCreateBuffer (glyph vbo) failed ({res})")));
        }
        let mut req: VkMemoryRequirements = unsafe { zeroed() };
        unsafe { (win.fns.get_buffer_mem_req)(device, buf, &mut req) };
        let mem_type = win.find_memory_type(
            req.memory_type_bits,
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
        )?;
        let mai = VkMemoryAllocateInfo {
            s_type: VK_STYPE_MEMORY_ALLOCATE_INFO,
            p_next: ptr::null(),
            allocation_size: req.size,
            memory_type_index: mem_type,
        };
        let mut mem = 0u64;
        let res = unsafe { (win.fns.allocate_memory)(device, &mai, ptr::null(), &mut mem) };
        if res != VK_SUCCESS {
            unsafe { (win.fns.destroy_buffer)(device, buf, ptr::null()) };
            return Err(GpuError(format!("vkAllocateMemory (glyph vbo) failed ({res})")));
        }
        if unsafe { (win.fns.bind_buffer_mem)(device, buf, mem, 0) } != VK_SUCCESS {
            unsafe {
                (win.fns.free_memory)(device, mem, ptr::null());
                (win.fns.destroy_buffer)(device, buf, ptr::null());
            }
            return Err(GpuError("vkBindBufferMemory (glyph vbo) failed".into()));
        }
        let mut mapped = ptr::null_mut();
        let res = unsafe { (win.fns.map_memory)(device, mem, 0, cap as VkDeviceSize, 0, &mut mapped) };
        if res != VK_SUCCESS || mapped.is_null() {
            unsafe {
                (win.fns.free_memory)(device, mem, ptr::null());
                (win.fns.destroy_buffer)(device, buf, ptr::null());
            }
            return Err(GpuError(format!("vkMapMemory (glyph vbo) failed ({res})")));
        }
        self.glyph_vbo = buf;
        self.glyph_vbo_mem = mem;
        self.glyph_vbo_ptr = mapped.cast();
        self.glyph_vbo_cap = cap;
        Ok(())
    }

    fn destroy_cached_dmabuf(&self, win: &VulkanWindow, c: CachedVkDmabuf) {
        let d = win.device;
        unsafe {
            if self.dmabuf_desc_pool != 0 && c.desc_nearest != 0 && c.desc_linear != 0 {
                let sets = [c.desc_nearest, c.desc_linear];
                let _ = (self.fns.free_desc_sets)(d, self.dmabuf_desc_pool, 2, sets.as_ptr());
            }
            if c.view != 0 { (self.fns.destroy_image_view)(d, c.view, ptr::null()); }
            if c.image != 0 { (win.fns.destroy_image)(d, c.image, ptr::null()); }
            if c.memory != 0 { (win.fns.free_memory)(d, c.memory, ptr::null()); }
        }
    }

    fn destroy_cached_image(&self, win: &VulkanWindow, c: CachedVkImage) {
        let d = win.device;
        unsafe {
            if self.img_desc_pool != 0 && c.desc_set != 0 {
                let _ = (self.fns.free_desc_sets)(d, self.img_desc_pool, 1, &c.desc_set);
            }
            if c.view != 0 { (self.fns.destroy_image_view)(d, c.view, ptr::null()); }
            if c.image != 0 { (win.fns.destroy_image)(d, c.image, ptr::null()); }
            if c.memory != 0 { (win.fns.free_memory)(d, c.memory, ptr::null()); }
        }
    }

    fn retire_cached_images(&mut self, win: &VulkanWindow) {
        let frame = self.frame;
        let mut i = 0;
        while i < self.cached_images.len() {
            let keep = self.cached_images[i].image_weak.strong_count() > 0
                && frame.saturating_sub(self.cached_images[i].used) < SHARED_IMAGE_LIFETIME;
            if keep {
                i += 1;
            } else {
                let old = self.cached_images.swap_remove(i);
                self.destroy_cached_image(win, old);
            }
        }
    }

    /// Returns `(desc_set, needs_upload, target_vk_image)` for a shared `Arc<ImagePixels>`.
    fn cached_or_alloc_shared_image(
        &mut self,
        win: &VulkanWindow,
        image: &std::sync::Arc<crate::image::ImagePixels>,
    ) -> Option<(VkDescriptorSet, Option<VkImage>)> {
        if self.img_desc_pool == 0 {
            return None;
        }
        let d = image.dimensions();
        let (w, h) = (d.width(), d.height());
        let max_side = win.max_image_side();
        if w == 0 || h == 0 || w > max_side || h > max_side {
            return None;
        }
        let key = std::sync::Arc::as_ptr(image) as usize;
        let frame = self.frame;
        if let Some(entry) = self.cached_images.iter_mut().find(|c| {
            c.ptr == key && c.width == w && c.height == h && c.image_weak.strong_count() > 0
        }) {
            entry.used = frame;
            return Some((entry.desc_set, None));
        }
        if self.cached_images.len() >= MAX_CACHED_SHARED_IMAGES
            && let Some((oldest, _)) = self.cached_images.iter().enumerate().min_by_key(|(_, c)| c.used)
        {
            let old = self.cached_images.swap_remove(oldest);
            self.destroy_cached_image(win, old);
        }
        let (vk_image, memory, view) =
            create_atlas_image(win, &self.fns, w, h, VK_FORMAT_R8G8B8A8_UNORM).ok()?;
        let dsa = VkDescriptorSetAllocateInfo {
            s_type: VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
            p_next: ptr::null(),
            descriptor_pool: self.img_desc_pool,
            descriptor_set_count: 1,
            p_set_layouts: &self.desc_set_layout,
        };
        let mut desc_set = 0u64;
        if unsafe { (self.fns.allocate_desc_sets)(win.device, &dsa, &mut desc_set) } != VK_SUCCESS {
            unsafe {
                (self.fns.destroy_image_view)(win.device, view, ptr::null());
                (win.fns.destroy_image)(win.device, vk_image, ptr::null());
                (win.fns.free_memory)(win.device, memory, ptr::null());
            }
            return None;
        }
        let glyph_info = VkDescriptorImageInfo {
            sampler: self.sampler,
            image_view: self.glyph_view,
            image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        let img_info = VkDescriptorImageInfo {
            sampler: self.sampler,
            image_view: view,
            image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        };
        let writes = [write_img_desc(desc_set, 0, &glyph_info), write_img_desc(desc_set, 1, &img_info)];
        unsafe { (self.fns.update_desc_sets)(win.device, 2, writes.as_ptr(), 0, ptr::null()) };
        self.cached_images.push(CachedVkImage {
            image_weak: std::sync::Arc::downgrade(image),
            ptr: key,
            width: w,
            height: h,
            image: vk_image,
            memory,
            view,
            desc_set,
            used: frame,
        });
        Some((desc_set, Some(vk_image)))
    }

    pub(super) fn try_import_dmabuf(win: &mut VulkanWindow, dmabuf: &crate::dmabuf::DmabufFrame) -> Result<(), GpuError> {
        let mut state = win
            .vk2d
            .take()
            .ok_or_else(|| GpuError("Vulkan 2D renderer unavailable".into()))?;
        win.wait_previous_frame();
        let res = state.cached_or_import_dmabuf(win, dmabuf, true).map(|_| ()).map_err(GpuError);
        win.vk2d = Some(state);
        res
    }

    #[cfg(not(unix))]
    fn cached_or_import_dmabuf(&mut self, _win: &VulkanWindow, _dmabuf: &crate::dmabuf::DmabufFrame, _linear_filter: bool) -> Result<VkDescriptorSet, String> {
        Err("Vulkan DMA-BUF import requires Linux".into())
    }

    #[cfg(unix)]
    fn cached_or_import_dmabuf(&mut self, win: &VulkanWindow, dmabuf: &crate::dmabuf::DmabufFrame, linear_filter: bool) -> Result<VkDescriptorSet, String> {
        if !win.dmabuf_caps.external_memory_dmabuf || self.dmabuf_desc_pool == 0 {
            return Err("VK_EXT_external_memory_dma_buf unavailable on this Vulkan device".into());
        }
        let planes = dmabuf.planes();
        let Some(p0) = planes.first() else {
            return Err("DMA-BUF has no planes".into());
        };
        let Some((vk_format, swizzle)) = drm_fourcc_to_vk(dmabuf.fourcc()) else {
            return Err(format!("unsupported DRM FourCC 0x{:08x}", dmabuf.fourcc()));
        };
        let frame_no = self.frame;
        if let Some(idx) = self.dmabufs.iter().position(|c| c.buffer_id == dmabuf.buffer_id()) {
            let c = &self.dmabufs[idx];
            if (c.width, c.height, c.fourcc, c.modifier, c.planes_len, c.plane0_offset, c.plane0_stride)
                == (dmabuf.width(), dmabuf.height(), dmabuf.fourcc(), dmabuf.modifier(), planes.len(), p0.offset, p0.stride)
            {
                let c = &mut self.dmabufs[idx];
                c.used = frame_no;
                return Ok(if linear_filter { c.desc_linear } else { c.desc_nearest });
            }
            let old = self.dmabufs.swap_remove(idx);
            self.destroy_cached_dmabuf(win, old);
        }
        if self.dmabufs.len() >= MAX_CACHED_DMABUFS && let Some((oldest, _)) = self.dmabufs.iter().enumerate().min_by_key(|(_, c)| c.used) {
            let evicted = self.dmabufs.swap_remove(oldest);
            self.destroy_cached_dmabuf(win, evicted);
        }
        let modifier = dmabuf.modifier();
        let use_mod = win.dmabuf_caps.drm_format_modifier && modifier != crate::dmabuf::DRM_FORMAT_MOD_INVALID;
        if !use_mod && ((modifier != crate::dmabuf::DRM_FORMAT_MOD_LINEAR && modifier != crate::dmabuf::DRM_FORMAT_MOD_INVALID) || planes.len() != 1 || p0.offset != 0) {
            return Err(format!("DRM modifier 0x{modifier:016x} / {} planes requires VK_EXT_image_drm_format_modifier", planes.len()));
        }
        let mut plane_layouts = [VkSubresourceLayout { offset: 0, size: 0, row_pitch: 0, array_pitch: 0, depth_pitch: 0 }; 4];
        for (i, p) in planes.iter().take(4).enumerate() {
            plane_layouts[i].offset = u64::from(p.offset);
            plane_layouts[i].row_pitch = u64::from(p.stride);
        }
        let ext_ci = VkExternalMemoryImageCreateInfo { s_type: VK_STYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO, p_next: ptr::null(), handle_types: VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT };
        let mod_ci = VkImageDrmFormatModifierExplicitCreateInfoEXT {
            s_type: VK_STYPE_IMAGE_DRM_FORMAT_MODIFIER_EXPLICIT_CREATE_INFO_EXT, p_next: ptr::from_ref(&ext_ci).cast(),
            drm_format_modifier: modifier, drm_format_modifier_plane_count: planes.len() as u32, p_plane_layouts: plane_layouts.as_ptr(),
        };
        let (tiling, initial_layout, p_next) = if use_mod {
            (VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT, VK_IMAGE_LAYOUT_UNDEFINED, ptr::from_ref(&mod_ci).cast::<c_void>())
        } else {
            (VK_IMAGE_TILING_LINEAR, VK_IMAGE_LAYOUT_PREINITIALIZED, ptr::from_ref(&ext_ci).cast::<c_void>())
        };
        let ici = VkImageCreateInfo {
            s_type: VK_STYPE_IMAGE_CREATE_INFO, p_next, flags: 0, image_type: 1, format: vk_format,
            extent: VkExtent3D { width: dmabuf.width(), height: dmabuf.height(), depth: 1 },
            mip_levels: 1, array_layers: 1, samples: 1, tiling, usage: VK_IMAGE_USAGE_SAMPLED_BIT,
            sharing_mode: 0, queue_family_index_count: 0, p_queue_family_indices: ptr::null(), initial_layout,
        };
        let mut image = 0u64;
        let create_res = unsafe { (win.fns.create_image)(win.device, &ici, ptr::null(), &mut image) };
        if create_res != VK_SUCCESS || image == 0 {
            return Err(format!("vkCreateImage rejected DMA-BUF format/modifier (VkResult={create_res})"));
        }
        if !use_mod && let Some(get_subres) = win.dmabuf_caps.get_image_subres_layout {
            let sub = VkImageSubresource { aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT, mip_level: 0, array_layer: 0 };
            let mut layout: VkSubresourceLayout = unsafe { zeroed() };
            unsafe { get_subres(win.device, image, &sub, &mut layout) };
            if layout.row_pitch != u64::from(p0.stride) || layout.offset != 0 {
                unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
                return Err(format!("linear VkImage stride mismatch (driver={}, dmabuf={})", layout.row_pitch, p0.stride));
            }
        }
        let (mut req, mut use_dedicated): (VkMemoryRequirements, bool) = (unsafe { zeroed() }, true);
        if let Some(get_req2) = win.dmabuf_caps.get_image_mem_req2 {
            let info2 = VkImageMemoryRequirementsInfo2 { s_type: VK_STYPE_IMAGE_MEMORY_REQUIREMENTS_INFO_2, p_next: ptr::null(), image };
            let mut ded = VkMemoryDedicatedRequirements { s_type: VK_STYPE_MEMORY_DEDICATED_REQUIREMENTS, p_next: ptr::null_mut(), prefers_dedicated_allocation: 0, requires_dedicated_allocation: 0 };
            let mut req2 = VkMemoryRequirements2 { s_type: VK_STYPE_MEMORY_REQUIREMENTS_2, p_next: ptr::from_mut(&mut ded).cast(), memory_requirements: unsafe { zeroed() } };
            unsafe { get_req2(win.device, &info2, &mut req2) };
            req = req2.memory_requirements;
            use_dedicated = ded.prefers_dedicated_allocation != 0 || ded.requires_dedicated_allocation != 0;
        } else {
            unsafe { (win.fns.get_image_mem_req)(win.device, image, &mut req) };
        }
        let mut type_bits = req.memory_type_bits;
        if let Some(get_fd_props) = win.dmabuf_caps.get_mem_fd_props {
            let mut fd_props = VkMemoryFdPropertiesKHR { s_type: VK_STYPE_MEMORY_FD_PROPERTIES_KHR, p_next: ptr::null_mut(), memory_type_bits: 0 };
            let fd_res = unsafe { get_fd_props(win.device, VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT, p0.fd.as_raw_fd(), &mut fd_props) };
            if fd_res != VK_SUCCESS {
                unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
                return Err(format!("vkGetMemoryFdPropertiesKHR rejected DMA-BUF fd (VkResult={fd_res})"));
            }
            if (type_bits & fd_props.memory_type_bits) == 0 {
                unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
                return Err("no compatible Vulkan memory type between VkImage and imported DMA-BUF fd".into());
            }
            type_bits &= fd_props.memory_type_bits;
        }
        let Ok(mem_type) = win.find_memory_type(type_bits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT).or_else(|_| win.find_memory_type(type_bits, 0)) else {
            unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
            return Err("no matching Vulkan memory heap for DMA-BUF".into());
        };
        let cloned_fd = match p0.fd.try_clone() {
            Ok(fd) => fd,
            Err(err) => {
                unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
                return Err(format!("failed to duplicate DMA-BUF fd: {err}"));
            }
        };
        let raw_dup = cloned_fd.into_raw_fd();
        let dedicated = VkMemoryDedicatedAllocateInfo { s_type: VK_STYPE_MEMORY_DEDICATED_ALLOCATE_INFO, p_next: ptr::null(), image, buffer: 0 };
        let import_fd = VkImportMemoryFdInfoKHR {
            s_type: VK_STYPE_IMPORT_MEMORY_FD_INFO_KHR,
            p_next: if use_dedicated { ptr::from_ref(&dedicated).cast() } else { ptr::null() },
            handle_type: VK_EXTERNAL_MEMORY_HANDLE_TYPE_DMA_BUF_BIT_EXT, fd: raw_dup,
        };
        let mai = VkMemoryAllocateInfo { s_type: VK_STYPE_MEMORY_ALLOCATE_INFO, p_next: ptr::from_ref(&import_fd).cast(), allocation_size: req.size, memory_type_index: mem_type };
        let mut memory = 0u64;
        let alloc_res = unsafe { (win.fns.allocate_memory)(win.device, &mai, ptr::null(), &mut memory) };
        if alloc_res != VK_SUCCESS || memory == 0 {
            drop(unsafe { OwnedFd::from_raw_fd(raw_dup) });
            unsafe { (win.fns.destroy_image)(win.device, image, ptr::null()) };
            return Err(format!("vkAllocateMemory DMA-BUF import failed (VkResult={alloc_res})"));
        }
        let bind_res = unsafe { (win.fns.bind_image_mem)(win.device, image, memory, 0) };
        if bind_res != VK_SUCCESS {
            unsafe { (win.fns.free_memory)(win.device, memory, ptr::null()); (win.fns.destroy_image)(win.device, image, ptr::null()); }
            return Err(format!("vkBindImageMemory failed for imported DMA-BUF (VkResult={bind_res})"));
        }
        let view = match create_2d_view_swizzled(win.device, &self.fns, image, vk_format, swizzle) {
            Ok(v) => v,
            Err(err) => {
                unsafe { (win.fns.free_memory)(win.device, memory, ptr::null()); (win.fns.destroy_image)(win.device, image, ptr::null()); }
                return Err(format!("vkCreateImageView failed for DMA-BUF: {err}"));
            }
        };
        let layouts = [self.desc_set_layout, self.desc_set_layout];
        let dsa = VkDescriptorSetAllocateInfo { s_type: VK_STYPE_DESCRIPTOR_SET_ALLOCATE_INFO, p_next: ptr::null(), descriptor_pool: self.dmabuf_desc_pool, descriptor_set_count: 2, p_set_layouts: layouts.as_ptr() };
        let mut sets = [0u64; 2];
        let desc_res = unsafe { (self.fns.allocate_desc_sets)(win.device, &dsa, sets.as_mut_ptr()) };
        if desc_res != VK_SUCCESS {
            unsafe { (self.fns.destroy_image_view)(win.device, view, ptr::null()); (win.fns.free_memory)(win.device, memory, ptr::null()); (win.fns.destroy_image)(win.device, image, ptr::null()); }
            return Err(format!("vkAllocateDescriptorSets failed for DMA-BUF (VkResult={desc_res})"));
        }
        let glyph_info = VkDescriptorImageInfo { sampler: self.sampler, image_view: self.glyph_view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let nearest_info = VkDescriptorImageInfo { sampler: self.sampler, image_view: view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let linear_info = VkDescriptorImageInfo { sampler: self.linear_sampler, image_view: view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let writes = [
            write_img_desc(sets[0], 0, &glyph_info), write_img_desc(sets[0], 1, &nearest_info),
            write_img_desc(sets[1], 0, &glyph_info), write_img_desc(sets[1], 1, &linear_info),
        ];
        unsafe { (self.fns.update_desc_sets)(win.device, 4, writes.as_ptr(), 0, ptr::null()) };
        self.dmabufs.push(CachedVkDmabuf {
            buffer_id: dmabuf.buffer_id(), width: dmabuf.width(), height: dmabuf.height(), fourcc: dmabuf.fourcc(),
            modifier, planes_len: planes.len(), plane0_offset: p0.offset, plane0_stride: p0.stride,
            image, memory, view, desc_nearest: sets[0], desc_linear: sets[1], initial_layout, transitioned: false, used: frame_no,
        });
        Ok(if linear_filter { sets[1] } else { sets[0] })
    }

    /// Replaces the picture atlas with a larger one. No frame may be in flight.
    fn grow_images(&mut self, win: &VulkanWindow, size: (u32, u32)) -> Result<(), GpuError> {
        let (image, mem, view) = create_atlas_image(win, &self.fns, size.0, size.1, VK_FORMAT_R8G8B8A8_UNORM)?;
        let info = VkDescriptorImageInfo { sampler: self.sampler, image_view: view, image_layout: VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL };
        let write = write_img_desc(self.desc_set, 1, &info);
        unsafe {
            (self.fns.update_desc_sets)(win.device, 1, &write, 0, ptr::null());
            (self.fns.destroy_image_view)(win.device, self.img_view, ptr::null());
            (win.fns.destroy_image)(win.device, self.img_image, ptr::null());
            (win.fns.free_memory)(win.device, self.img_mem, ptr::null());
        }
        (self.img_image, self.img_mem, self.img_view) = (image, mem, view);
        self.img_size = size;
        self.img_initialized = false;
        Ok(())
    }

    pub(super) fn release_framebuffer(&mut self, device: VkDevice) {
        unsafe {
            if self.rgba_fb != 0 {
                (self.fns.destroy_framebuffer)(device, self.rgba_fb, ptr::null());
                self.rgba_fb = 0;
            }
            if self.rgba_view != 0 {
                (self.fns.destroy_image_view)(device, self.rgba_view, ptr::null());
                self.rgba_view = 0;
            }
        }
        self.rgba_fb_image = 0;
    }

    fn ensure_framebuffer(
        &mut self,
        device: VkDevice,
        rgba_image: VkImage,
        width: u32,
        height: u32,
    ) -> Result<(), GpuError> {
        if self.rgba_fb != 0 && self.rgba_fb_image == rgba_image {
            return Ok(());
        }
        self.release_framebuffer(device);
        let view = create_2d_view(device, &self.fns, rgba_image, VK_FORMAT_R8G8B8A8_UNORM)?;
        let fb_ci = VkFramebufferCreateInfo {
            s_type: VK_STYPE_FRAMEBUFFER_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            render_pass: self.render_pass,
            attachment_count: 1,
            p_attachments: &view,
            width,
            height,
            layers: 1,
        };
        let mut fb = 0u64;
        let res = unsafe { (self.fns.create_framebuffer)(device, &fb_ci, ptr::null(), &mut fb) };
        if res != VK_SUCCESS {
            unsafe { (self.fns.destroy_image_view)(device, view, ptr::null()) };
            return Err(GpuError(format!("vkCreateFramebuffer failed ({res})")));
        }
        self.rgba_view = view;
        self.rgba_fb = fb;
        self.rgba_fb_image = rgba_image;
        Ok(())
    }

    pub(super) fn render(
        win: &mut VulkanWindow, list: &GpuDrawList, present: bool,
        cuts: Option<&[PixelRect]>, damage: &[PixelRect],
    ) -> Result<(), GpuError> {
        let alpha = cuts.is_some();
        let cuts = cuts.unwrap_or_default();
        let w = list.width.max(1);
        let h = list.height.max(1);
        let wf = w as f32;
        let hf = h as f32;

        win.ensure_rgba_image(w, h)?;
        let mut state = win
            .vk2d
            .take()
            .ok_or_else(|| GpuError("Vulkan 2D pipeline unavailable".into()))?;
        let res = (|| -> Result<(), GpuError> {
            state.frame += 1;
            state.ensure_framebuffer(win.device, win.rgba_image, w, h)?;

            // Wait for any previous frame BEFORE evicting cached DMA-BUFs/images or writing staging!
            win.wait_previous_frame();
            state.retire_cached_images(win);

            // Reset glyph atlas between frames (never mid-frame) if it is nearly full.
            if state.glyph_cursor_y > GLYPH_ATLAS_DIM * 3 / 4 {
                state.glyph_slots.clear();
                state.glyph_cursor_x = 1;
                state.glyph_cursor_y = 1;
                state.glyph_row_h = 0;
            }

            // Collect glyph uploads, cached shared image uploads, per-frame ImageQuad uploads, and zero-copy DMA-BUF imports.
            let mut staging_bytes: usize = 0;
            let mut glyph_copies: Vec<(usize, AtlasSlot, &[u8])> = Vec::new();
            let mut img_copies: Vec<(usize, AtlasSlot, usize)> = Vec::new();
            let mut shared_img_copies: Vec<(usize, VkImage, u32, u32, usize)> = Vec::new();
            let mut op_slots: Vec<Option<AtlasSlot>> = vec![None; list.ops.len()];
            let mut op_cached_img: Vec<Option<(VkDescriptorSet, [f32; 4])>> = vec![None; list.ops.len()];
            let mut op_dmabuf_sets: Vec<Option<VkDescriptorSet>> = vec![None; list.ops.len()];
            let mut dmabuf_fallbacks: HashMap<usize, Vec<crate::surface::RgbaPixel>> = HashMap::new();
            let mut images: Vec<(usize, (u32, u32))> = Vec::new();

            for (idx, op) in list.ops.iter().enumerate() {
                match op {
                    GpuDrawOp::GlyphQuad { key, mask_w, mask_h, coverage, .. } => {
                        if let Some(&slot) = state.glyph_slots.get(key) && slot.w == *mask_w && slot.h == *mask_h {
                            op_slots[idx] = Some(slot);
                            continue;
                        }
                        if *mask_w == 0 || *mask_h == 0 || *mask_w + 2 > GLYPH_ATLAS_DIM || *mask_h + 2 > GLYPH_ATLAS_DIM { continue; }
                        if state.glyph_cursor_x + *mask_w + 1 > GLYPH_ATLAS_DIM {
                            (state.glyph_cursor_x, state.glyph_cursor_y, state.glyph_row_h) = (1, state.glyph_cursor_y + state.glyph_row_h + 1, 0);
                        }
                        if state.glyph_cursor_y + *mask_h + 1 > GLYPH_ATLAS_DIM {
                            state.glyph_slots.clear();
                            (state.glyph_cursor_x, state.glyph_cursor_y, state.glyph_row_h) = (1, 1, 0);
                        }
                        let slot = AtlasSlot { x: state.glyph_cursor_x, y: state.glyph_cursor_y, w: *mask_w, h: *mask_h };
                        state.glyph_cursor_x += *mask_w + 1;
                        state.glyph_row_h = state.glyph_row_h.max(*mask_h);
                        state.glyph_slots.insert(*key, slot);
                        staging_bytes = (staging_bytes + 3) & !3;
                        let (off, len) = (staging_bytes, (*mask_w as usize) * (*mask_h as usize));
                        if coverage.len() >= len {
                            staging_bytes += len;
                            glyph_copies.push((off, slot, &coverage[..len]));
                            op_slots[idx] = Some(slot);
                        }
                    }
                    GpuDrawOp::ImageQuad { src_w, src_h, pixels, .. } => {
                        if !pixels.covers(*src_w, *src_h) {
                            continue;
                        }
                        if let QuadPixels::Shared { image, x, y } = pixels
                            && let Some((ds, upload_img)) = state.cached_or_alloc_shared_image(win, image)
                        {
                            let d = image.dimensions();
                            let (iw, ih) = (d.width() as f32, d.height() as f32);
                            let uv = [
                                *x as f32 / iw,
                                *y as f32 / ih,
                                (*x + *src_w) as f32 / iw,
                                (*y + *src_h) as f32 / ih,
                            ];
                            if let Some(vk_img) = upload_img {
                                staging_bytes = (staging_bytes + 3) & !3;
                                shared_img_copies.push((staging_bytes, vk_img, d.width(), d.height(), idx));
                                staging_bytes += d.width() as usize * d.height() as usize * 4;
                            }
                            op_cached_img[idx] = Some((ds, uv));
                            continue;
                        }
                        images.push((idx, (*src_w, *src_h)));
                    }
                    GpuDrawOp::DmabufQuad { frame, linear_filter, .. } => {
                        let _ = frame.wait_acquire_fence(50);
                        match state.cached_or_import_dmabuf(win, frame, *linear_filter) {
                            Ok(ds) => {
                                frame.record_import_result(Ok(()));
                                op_dmabuf_sets[idx] = Some(ds);
                            }
                            Err(reason) => {
                                frame.record_import_result(Err(crate::error::ToolkitError::message(
                                    crate::error::ErrorDomain::Render,
                                    crate::error::ErrorKind::Unsupported,
                                    format!("vulkan dmabuf import failed: {reason}"),
                                )));
                                if !frame.requires_zero_copy()
                                    && let Ok((cw, ch, px)) = crate::dmabuf::read_dmabuf_rgba_cropped(frame)
                                    && cw > 0
                                    && ch > 0
                                {
                                    images.push((idx, (cw, ch)));
                                    dmabuf_fallbacks.insert(idx, px);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            let sizes: Vec<_> = images.iter().map(|(_, size)| *size).collect();
            let (slots, size) = pack_images(&sizes, state.img_size, win.max_image_side());
            if size != state.img_size { state.grow_images(win, size)?; }
            for ((idx, (w, h)), slot) in images.into_iter().zip(slots) {
                let Some(slot) = slot else { continue };
                staging_bytes = (staging_bytes + 3) & !3;
                img_copies.push((staging_bytes, slot, idx));
                staging_bytes += w as usize * h as usize * 4;
                op_slots[idx] = Some(slot);
            }
            if staging_bytes > 0 {
                win.ensure_staging(staging_bytes as VkDeviceSize)?;
                unsafe {
                    for (off, _, bytes) in &glyph_copies {
                        ptr::copy_nonoverlapping(bytes.as_ptr(), win.staging_ptr.add(*off), bytes.len());
                    }
                    for (off, _, w, h, op_idx) in &shared_img_copies {
                        if let GpuDrawOp::ImageQuad { pixels: QuadPixels::Shared { image, .. }, .. } = &list.ops[*op_idx] {
                            let dst = std::slice::from_raw_parts_mut(
                                win.staging_ptr.add(*off).cast::<u32>(),
                                (*w as usize) * (*h as usize),
                            );
                            for (word, px) in dst.iter_mut().zip(image.surface().pixels().iter()) {
                                *word = u32::from_ne_bytes([px.red, px.green, px.blue, px.alpha]);
                            }
                        }
                    }
                    for (off, slot, op_idx) in &img_copies {
                        let dst = std::slice::from_raw_parts_mut(win.staging_ptr.add(*off).cast::<u32>(), (slot.w as usize) * (slot.h as usize));
                        match &list.ops[*op_idx] {
                            GpuDrawOp::ImageQuad { src_w, src_h, pixels, .. } => {
                                for (word, px) in dst.iter_mut().zip(pixels.rows(*src_w, *src_h).flatten()) {
                                    *word = u32::from_ne_bytes([px.red, px.green, px.blue, px.alpha]);
                                }
                            }
                            GpuDrawOp::DmabufQuad { .. } => if let Some(fb_px) = dmabuf_fallbacks.get(op_idx) {
                                for (word, px) in dst.iter_mut().zip(fb_px.iter()) {
                                    *word = u32::from_ne_bytes([px.red, px.green, px.blue, px.alpha]);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            let swap = present.then(|| win.acquire_swap_image(w, h, alpha)).transpose()?;
            let cmd = win.begin_one_time_command();
            let subres = VkImageSubresourceRange { aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT, base_mip_level: 0, level_count: 1, base_array_layer: 0, layer_count: 1 };
            let layers = VkImageSubresourceLayers { aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT, mip_level: 0, base_array_layer: 0, layer_count: 1 };
            let mk_copy = |off: usize, slot: AtlasSlot| VkBufferImageCopy {
                buffer_offset: off as VkDeviceSize, buffer_row_length: 0, buffer_image_height: 0, image_subresource: layers,
                image_offset: VkOffset3D { x: slot.x as i32, y: slot.y as i32, z: 0 },
                image_extent: VkExtent3D { width: slot.w, height: slot.h, depth: 1 },
            };

            if !glyph_copies.is_empty() || !state.glyph_initialized {
                let (old, src_acc, src_stg) = if state.glyph_initialized {
                    (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT)
                } else { (VK_IMAGE_LAYOUT_UNDEFINED, 0, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT) };
                win.barrier(state.glyph_image, subres, old, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, src_acc, VK_ACCESS_TRANSFER_WRITE_BIT, src_stg, VK_PIPELINE_STAGE_TRANSFER_BIT);
                for (off, slot, _) in &glyph_copies {
                    let copy = mk_copy(*off, *slot);
                    unsafe { (win.fns.cmd_copy_buffer_to_image)(cmd, win.staging_buf, state.glyph_image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy); }
                }
                win.barrier(state.glyph_image, subres, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT);
                state.glyph_initialized = true;
            }

            if !img_copies.is_empty() || !state.img_initialized || !list.scrolls.is_empty() {
                let (old, src_acc, src_stg) = if state.img_initialized {
                    (VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT)
                } else { (VK_IMAGE_LAYOUT_UNDEFINED, 0, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT) };
                win.barrier(state.img_image, subres, old, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, src_acc, VK_ACCESS_TRANSFER_WRITE_BIT, src_stg, VK_PIPELINE_STAGE_TRANSFER_BIT);
                for &(rect, dy) in &list.scrolls { win.scroll_rgba(state.img_image, IMAGE_ATLAS_DIM, rect, dy); }
                for (off, slot, _) in &img_copies {
                    let copy = mk_copy(*off, *slot);
                    unsafe { (win.fns.cmd_copy_buffer_to_image)(cmd, win.staging_buf, state.img_image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy); }
                }
                win.barrier(state.img_image, subres, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT);
                state.img_initialized = true;
            }

            for &(off, vk_img, w, h, _) in &shared_img_copies {
                win.barrier(vk_img, subres, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0, VK_ACCESS_TRANSFER_WRITE_BIT, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT);
                let copy = mk_copy(off, AtlasSlot { x: 0, y: 0, w, h });
                unsafe { (win.fns.cmd_copy_buffer_to_image)(cmd, win.staging_buf, vk_img, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &copy); }
                win.barrier(vk_img, subres, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT);
            }

            for entry in &mut state.dmabufs {
                if !entry.transitioned {
                    win.barrier(entry.image, subres, entry.initial_layout, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, 0, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_FRAGMENT_SHADER_BIT);
                    entry.transitioned = true;
                }
            }

            // 3) Transition persistent rgba_image -> COLOR_ATTACHMENT_OPTIMAL (preserving pixels!).
            let (rgba_old, rgba_acc, rgba_stg) = if win.rgba_image_initialized {
                (
                    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                    VK_ACCESS_TRANSFER_READ_BIT,
                    VK_PIPELINE_STAGE_TRANSFER_BIT,
                )
            } else {
                (VK_IMAGE_LAYOUT_UNDEFINED, 0, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT)
            };
            win.barrier(
                win.rgba_image,
                subres,
                rgba_old,
                VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,
                rgba_acc,
                VK_ACCESS_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
                rgba_stg,
                VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
            );

            // 4) Execute ALL 2D widget ops inside ONE Vulkan render pass!
            let rp_begin = VkRenderPassBeginInfo {
                s_type: VK_STYPE_RENDER_PASS_BEGIN_INFO,
                p_next: ptr::null(),
                render_pass: state.render_pass,
                framebuffer: state.rgba_fb,
                render_area: VkRect2D {
                    offset: VkOffset2D { x: 0, y: 0 },
                    extent: VkExtent2D { width: w, height: h },
                },
                clear_value_count: 0,
                p_clear_values: ptr::null(),
            };
            let viewport = VkViewport {
                x: 0.0,
                y: 0.0,
                width: wf,
                height: hf,
                min_depth: 0.0,
                max_depth: 1.0,
            };
            let to_scissor = |r: PixelRect| VkRect2D {
                offset: VkOffset2D {
                    x: r.x().max(0) as i32,
                    y: r.y().max(0) as i32,
                },
                extent: VkExtent2D {
                    width: r.width(),
                    height: r.height(),
                },
            };
            let inv_glyph = 1.0 / GLYPH_ATLAS_DIM as f32;
            let inv_img = [state.img_size.0, state.img_size.1].map(|side| 1.0 / side as f32);
            let rgba_f = |c: crate::surface::RgbaPixel| {
                [
                    f32::from(c.red) / 255.0,
                    f32::from(c.green) / 255.0,
                    f32::from(c.blue) / 255.0,
                    f32::from(c.alpha) / 255.0,
                ]
            };

            let rect_f = |r: PixelRect| [r.x() as f32, r.y() as f32, r.width() as f32, r.height() as f32];
            let slot_uv = |s: AtlasSlot, inv: [f32; 2]| [s.x as f32 * inv[0], s.y as f32 * inv[1], (s.x + s.w) as f32 * inv[0], (s.y + s.h) as f32 * inv[1]];

            enum DrawStep {
                GlyphRun { scissor: PixelRect, first: u32, count: u32 },
                Single(usize),
            }
            let mut glyph_instances: Vec<GlyphInstance> = Vec::new();
            let mut steps: Vec<DrawStep> = Vec::with_capacity(list.ops.len().min(256));
            for (idx, op) in list.ops.iter().enumerate() {
                if let GpuDrawOp::GlyphQuad { rect, clip, color, .. } = op {
                    let (Some(slot), Some(sc)) = (op_slots[idx], clip.intersection(list.clip)) else { continue };
                    let first = glyph_instances.len() as u32;
                    glyph_instances.push(GlyphInstance {
                        rect: rect_f(*rect),
                        uv: slot_uv(slot, [inv_glyph; 2]),
                        color: rgba_f(*color),
                    });
                    if let Some(DrawStep::GlyphRun { scissor, count, .. }) = steps.last_mut()
                        && *scissor == sc
                    {
                        *count += 1;
                    } else {
                        steps.push(DrawStep::GlyphRun { scissor: sc, first, count: 1 });
                    }
                } else {
                    steps.push(DrawStep::Single(idx));
                }
            }
            if !glyph_instances.is_empty() {
                let bytes = glyph_instances.len() * size_of::<GlyphInstance>();
                state.ensure_glyph_vbo(win, bytes)?;
                unsafe {
                    ptr::copy_nonoverlapping(
                        glyph_instances.as_ptr().cast::<u8>(),
                        state.glyph_vbo_ptr,
                        bytes,
                    );
                }
            }

            let list_bounds = PixelRect::new(0, 0, w, h).unwrap();
            unsafe {
                (state.fns.cmd_begin_render_pass)(cmd, &rp_begin, VK_SUBPASS_CONTENTS_INLINE);
                if list.clear_clip || !win.rgba_image_initialized {
                    let clear_area = if !win.rgba_image_initialized {
                        Some(list_bounds)
                    } else {
                        list.clip.intersection(list_bounds)
                    };
                    if let Some(area) = clear_area {
                        let clear = VkClearAttachment {
                            aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT,
                            color_attachment: 0,
                            clear_value: [0.0; 4],
                        };
                        let rect = VkClearRect {
                            rect: to_scissor(area),
                            base_array_layer: 0,
                            layer_count: 1,
                        };
                        (state.fns.cmd_clear_attachments)(cmd, 1, &clear, 1, &rect);
                    }
                }
                (state.fns.cmd_bind_pipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, state.pipeline);
                (state.fns.cmd_bind_desc_sets)(
                    cmd,
                    VK_PIPELINE_BIND_POINT_GRAPHICS,
                    state.pipeline_layout,
                    0,
                    1,
                    &state.desc_set,
                    0,
                    ptr::null(),
                );
                (state.fns.cmd_set_viewport)(cmd, 0, 1, &viewport);
                let mut active_pipeline = state.pipeline;
                let mut current_desc_set = state.desc_set;
                let mut last_scissor: Option<PixelRect> = None;
                let mut glyph_vbo_bound = false;
                let mut glyph_pc_pushed = false;
                let glyph_viewport_pc = [wf, hf, 0.0f32, 0.0];

                for step in steps {
                    match step {
                        DrawStep::GlyphRun { scissor, first, count } => {
                            if active_pipeline != state.glyph_pipeline {
                                (state.fns.cmd_bind_pipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, state.glyph_pipeline);
                                active_pipeline = state.glyph_pipeline;
                                glyph_pc_pushed = false;
                            }
                            if current_desc_set != state.desc_set {
                                (state.fns.cmd_bind_desc_sets)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, state.pipeline_layout, 0, 1, &state.desc_set, 0, ptr::null());
                                current_desc_set = state.desc_set;
                            }
                            if !glyph_vbo_bound {
                                let offset: VkDeviceSize = 0;
                                (state.fns.cmd_bind_vertex_buffers)(cmd, 0, 1, &state.glyph_vbo, &offset);
                                glyph_vbo_bound = true;
                            }
                            if !glyph_pc_pushed {
                                (state.fns.cmd_push_constants)(
                                    cmd,
                                    state.pipeline_layout,
                                    VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT,
                                    0,
                                    size_of::<[f32; 4]>() as u32,
                                    glyph_viewport_pc.as_ptr().cast(),
                                );
                                glyph_pc_pushed = true;
                            }
                            if last_scissor != Some(scissor) {
                                let sc = to_scissor(scissor);
                                (state.fns.cmd_set_scissor)(cmd, 0, 1, &sc);
                                last_scissor = Some(scissor);
                            }
                            (state.fns.cmd_draw)(cmd, 4, count, 0, first);
                        }
                        DrawStep::Single(idx) => {
                            let (target_set, sc_rect, pc) = match &list.ops[idx] {
                                GpuDrawOp::FillRect { rect, color } => (
                                    None, list.clip,
                                    PushConstants2D { rect: rect_f(*rect), radii: [0.0; 4], fill: rgba_f(*color), border: [0.0; 4], uv: [0.0; 4], params: [wf, hf, 0.0, 0.0], extra: [0.0; 4] },
                                ),
                                GpuDrawOp::RoundedBox { rect, clip, radii, fill, border_width, border_color } => {
                                    let Some(sc) = clip.intersection(list.clip) else { continue };
                                    (None, sc, PushConstants2D { rect: rect_f(*rect), radii: *radii, fill: rgba_f(*fill), border: rgba_f(*border_color), uv: [0.0; 4], params: [wf, hf, *border_width, 0.0], extra: [0.0; 4] })
                                }
                                GpuDrawOp::RoundedVerticalGradient { rect, clip, radii, top, mid, bottom, y_span, mid_stop } => {
                                    let Some(sc) = clip.intersection(list.clip) else { continue };
                                    (None, sc, PushConstants2D { rect: rect_f(*rect), radii: *radii, fill: rgba_f(*top), border: rgba_f(*bottom), uv: [y_span[0], y_span[1], *mid_stop, 0.0], params: [wf, hf, 0.0, 3.0], extra: rgba_f(*mid) })
                                }
                                GpuDrawOp::ImageQuad { rect, clip, .. } => {
                                    let Some(sc) = clip.intersection(list.clip) else { continue };
                                    let (ds, uv) = if let Some((ds, uv)) = op_cached_img[idx] {
                                        (ds, uv)
                                    } else if let Some(slot) = op_slots[idx] {
                                        (state.desc_set, slot_uv(slot, inv_img))
                                    } else {
                                        continue;
                                    };
                                    (Some(ds), sc, PushConstants2D { rect: rect_f(*rect), radii: [0.0; 4], fill: [1.0; 4], border: [0.0; 4], uv, params: [wf, hf, 0.0, 2.0], extra: [0.0; 4] })
                                }
                                GpuDrawOp::DmabufQuad { rect, clip, radii, frame, .. } => {
                                    let Some(sc) = clip.intersection(list.clip) else { continue };
                                    let (ds, uv) = if let Some(ds) = op_dmabuf_sets[idx] { (ds, frame.normalized_uv()) }
                                        else if let Some(slot) = op_slots[idx] { (state.desc_set, slot_uv(slot, inv_img)) }
                                        else { continue };
                                    (Some(ds), sc, PushConstants2D { rect: rect_f(*rect), radii: *radii, fill: [1.0; 4], border: [0.0; 4], uv, params: [wf, hf, 0.0, 2.0], extra: [0.0; 4] })
                                }
                                GpuDrawOp::GlyphQuad { .. } => continue,
                            };
                            if active_pipeline != state.pipeline {
                                (state.fns.cmd_bind_pipeline)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, state.pipeline);
                                active_pipeline = state.pipeline;
                            }
                            if let Some(ds) = target_set && ds != current_desc_set {
                                (state.fns.cmd_bind_desc_sets)(cmd, VK_PIPELINE_BIND_POINT_GRAPHICS, state.pipeline_layout, 0, 1, &ds, 0, ptr::null());
                                current_desc_set = ds;
                            }
                            if last_scissor != Some(sc_rect) {
                                let sc = to_scissor(sc_rect);
                                (state.fns.cmd_set_scissor)(cmd, 0, 1, &sc);
                                last_scissor = Some(sc_rect);
                            }
                            (state.fns.cmd_push_constants)(
                                cmd,
                                state.pipeline_layout,
                                VK_SHADER_STAGE_VERTEX_BIT | VK_SHADER_STAGE_FRAGMENT_BIT,
                                0,
                                size_of::<PushConstants2D>() as u32,
                                (&pc as *const PushConstants2D).cast(),
                            );
                            (state.fns.cmd_draw)(cmd, 4, 1, 0, 0);
                        }
                    }
                }

                if present && !cuts.is_empty() {
                    let clear = VkClearAttachment {
                        aspect_mask: VK_IMAGE_ASPECT_COLOR_BIT,
                        color_attachment: 0,
                        clear_value: [0.0; 4],
                    };
                    let list_bounds = PixelRect::new(0, 0, w, h).unwrap();
                    let rects: Vec<_> = cuts.iter()
                        .filter_map(|r| r.intersection(list_bounds))
                        .map(|r| VkClearRect { rect: to_scissor(r), base_array_layer: 0, layer_count: 1 })
                        .collect();
                    if !rects.is_empty() {
                        (state.fns.cmd_clear_attachments)(cmd, 1, &clear, rects.len() as u32, rects.as_ptr());
                    }
                }
                (state.fns.cmd_end_render_pass)(cmd);
            }

            if list.clip.x() <= 0
                && list.clip.y() <= 0
                && list.clip.right() >= i64::from(w)
                && list.clip.bottom() >= i64::from(h)
            {
                win.rgba_image_initialized = true;
            }

            win.record_damage(damage, cuts);
            if let Some((image_index, swap_image)) = swap {
                win.blit_rgba_and_present(swap_image, image_index, w, h, alpha)
            } else {
                win.submit_offscreen()
            }
        })();
        win.vk2d = Some(state);
        res
    }
}

#[test]
fn image_atlas_grows_for_pictures_larger_than_its_first_size() {
    let first = (IMAGE_ATLAS_DIM, IMAGE_ATLAS_DIM);
    let (slots, size) = pack_images(&[(48, 48), (100, 20)], first, 16384);
    assert!(slots.iter().all(Option::is_some));
    assert_eq!(size, first);

    // Two full-screen pictures of a 4K monitor.
    let (slots, size) = pack_images(&[(3840, 2160), (3840, 2160)], first, 16384);
    assert_eq!(slots[0], Some(AtlasSlot { x: 1, y: 1, w: 3840, h: 2160 }));
    assert_eq!(slots[1], Some(AtlasSlot { x: 1, y: 2162, w: 3840, h: 2160 }));
    assert_eq!(size, (3842, 4323));

    // The device limit is never exceeded, and an empty picture has no place.
    let (slots, size) = pack_images(&[(3840, 2160), (5000, 10), (0, 4), (3840, 2160)], first, 4096);
    assert!(slots[0].is_some() && slots[1..].iter().all(Option::is_none));
    assert_eq!(size, (3842, 2162));
}
