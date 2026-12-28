//! Copies depth to where titles sample it, as color.
//!
//! Vulkan's own way leads through a buffer, whose two copies took a third of the GPU's time in
//! streets of GTA IV.

use super::device::{Frame, Gpu, GpuResult, whole_barrier};
use super::translator;
use ash::vk;

pub struct DepthCopy {
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    module: vk::ShaderModule,
    pipeline: vk::Pipeline,
}

/// A rectangle in the source, and where it goes.
pub struct Rectangle {
    pub origin: (u32, u32),
    pub position: (u32, u32),
    pub extent: (u32, u32),
}

impl DepthCopy {
    pub fn new(gpu: &Gpu) -> Result<Self, String> {
        let failed = |error: vk::Result| format!("depth copy setup: {error}");
        let spirv = translator::compile(include_str!("depth_copy.wgsl"))
            .map_err(|error| format!("depth copy shader: {error:?}"))?;
        let binding = |index, kind| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(index)
                .descriptor_type(kind)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        };
        let bindings = [
            binding(0, vk::DescriptorType::SAMPLED_IMAGE),
            binding(1, vk::DescriptorType::STORAGE_IMAGE),
        ];
        let constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(24)];
        let device = &gpu.device;
        // SAFETY: plain creation on a live device from borrowed descriptions.
        unsafe {
            let set_layout = device
                .create_descriptor_set_layout(
                    &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                    None,
                )
                .map_err(failed)?;
            let layouts = [set_layout];
            let layout = device
                .create_pipeline_layout(
                    &vk::PipelineLayoutCreateInfo::default()
                        .set_layouts(&layouts)
                        .push_constant_ranges(&constants),
                    None,
                )
                .map_err(failed)?;
            let module = device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spirv), None)
                .map_err(failed)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let pipeline = device
                .create_compute_pipelines(
                    vk::PipelineCache::null(),
                    &[vk::ComputePipelineCreateInfo::default()
                        .stage(stage)
                        .layout(layout)],
                    None,
                )
                .map_err(|(_, error)| failed(error))?[0];
            Ok(Self {
                set_layout,
                layout,
                module,
                pipeline,
            })
        }
    }

    /// Outside a pass. Both views are of general-layout images; `to` is for storage.
    pub fn record(
        &self,
        gpu: &Gpu,
        frame: &mut Frame,
        from: vk::ImageView,
        to: vk::ImageView,
        rectangle: &Rectangle,
    ) -> GpuResult<()> {
        let device = &gpu.device;
        let layouts = [self.set_layout];
        let image = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)]
        };
        let (from, to) = (image(from), image(to));
        let Rectangle {
            origin,
            position,
            extent,
        } = *rectangle;
        let constants = [origin, position, extent].map(|(x, y)| [x, y].map(u32::to_le_bytes));
        let compute = vk::PipelineBindPoint::COMPUTE;
        let commands = frame.draws();
        frame.sets += 1;
        frame.images += 1;
        // SAFETY: the set matches the layout and lives as long as the frame; the callers keep the
        // rectangle inside both images.
        unsafe {
            let set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(frame.descriptors)
                    .set_layouts(&layouts),
            )?[0];
            let write = |binding, kind, info| {
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(binding)
                    .descriptor_type(kind)
                    .image_info(info)
            };
            device.update_descriptor_sets(
                &[
                    write(0, vk::DescriptorType::SAMPLED_IMAGE, &from),
                    write(1, vk::DescriptorType::STORAGE_IMAGE, &to),
                ],
                &[],
            );
            device.cmd_bind_pipeline(commands, compute, self.pipeline);
            device.cmd_bind_descriptor_sets(commands, compute, self.layout, 0, &[set], &[]);
            device.cmd_push_constants(
                commands,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                constants.as_flattened().as_flattened(),
            );
            device.cmd_dispatch(commands, extent.0.div_ceil(8), extent.1.div_ceil(8), 1);
        }
        whole_barrier(device, commands);
        Ok(())
    }

    pub fn destroy(&self, gpu: &Gpu) {
        // SAFETY: called once, with the device idle.
        unsafe {
            gpu.device.destroy_pipeline(self.pipeline, None);
            gpu.device.destroy_shader_module(self.module, None);
            gpu.device.destroy_pipeline_layout(self.layout, None);
            gpu.device
                .destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}
