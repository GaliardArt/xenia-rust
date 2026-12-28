//! Records passes and their draws on a thread of its own.
//!
//! Vulkan wants the commands of a buffer in order, from one thread at a time. So what a draw needs
//! is noted as a [`Step`], and steps go to the thread in batches; whoever records anything else
//! into the same buffer calls [`Recorder::finish`] first.

use super::device::whole_barrier;
use super::{DrawState, VertexMode};
use ash::vk;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// Waking the thread costs about as much as recording a few of these.
const BATCH: usize = 64;

pub struct Attachments {
    pub colors: [vk::ImageView; 4],
    pub color_count: usize,
    pub depth: Option<vk::ImageView>,
    pub extent: vk::Extent2D,
}

pub struct Draw {
    pub pipeline: Option<vk::Pipeline>,
    pub layout: vk::PipelineLayout,
    pub sets: [vk::DescriptorSet; 3],
    pub offsets: [u32; 3],
    pub mode: VertexMode,
    pub count: u32,
    pub indices: (vk::Buffer, u64, vk::IndexType),
}

pub enum Step {
    Begin(Box<Attachments>),
    End,
    /// Dynamic state, and the size of the viewport.
    State(DrawState, (u32, u32)),
    Draw(Draw),
}

#[derive(Default)]
struct Queue {
    batches: VecDeque<(vk::CommandBuffer, Vec<Step>)>,
    /// Emptied batches, for their room.
    spare: Vec<Vec<Step>>,
    recording: bool,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    work: Condvar,
    idle: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|error| error.into_inner())
    }
}

pub struct Recorder {
    device: ash::Device,
    /// Steps not handed over yet, and the buffer they belong to.
    pending: Mutex<(vk::CommandBuffer, Vec<Step>)>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn new(device: &ash::Device) -> Self {
        let shared = Arc::new(Shared::default());
        let theirs = (Arc::clone(&shared), device.clone());
        // Without the thread, `finish` records everything itself.
        let thread = std::thread::Builder::new()
            .name("gpu-recorder".to_owned())
            .spawn(move || work(&theirs.0, &theirs.1))
            .ok();
        Self {
            device: device.clone(),
            pending: Mutex::default(),
            shared,
            thread,
        }
    }

    fn pending(&self) -> MutexGuard<'_, (vk::CommandBuffer, Vec<Step>)> {
        self.pending
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    /// Notes a step for `commands`. All steps between two calls of [`Self::finish`] are for the
    /// same buffer.
    pub fn push(&self, commands: vk::CommandBuffer, step: Step) {
        let mut pending = self.pending();
        pending.0 = commands;
        pending.1.push(step);
        if pending.1.len() >= BATCH && self.thread.is_some() {
            let mut queue = self.shared.lock();
            let room = queue.spare.pop().unwrap_or_default();
            let steps = std::mem::replace(&mut pending.1, room);
            queue.batches.push_back((commands, steps));
            drop(queue);
            self.shared.work.notify_one();
        }
    }

    /// Returns once every step is recorded: the caller may use the buffer.
    pub fn finish(&self) {
        let mut queue = self.shared.lock();
        while queue.recording || !queue.batches.is_empty() {
            queue = self
                .shared
                .idle
                .wait(queue)
                .unwrap_or_else(|error| error.into_inner());
        }
        drop(queue);
        let mut pending = self.pending();
        let commands = pending.0;
        for step in pending.1.drain(..) {
            record(&self.device, commands, &step);
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.work.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(shared: &Shared, device: &ash::Device) {
    let mut queue = shared.lock();
    loop {
        if let Some((commands, mut steps)) = queue.batches.pop_front() {
            queue.recording = true;
            drop(queue);
            for step in steps.drain(..) {
                record(device, commands, &step);
            }
            queue = shared.lock();
            queue.recording = false;
            queue.spare.push(steps);
            if queue.batches.is_empty() {
                shared.idle.notify_one();
            }
        } else if queue.stop {
            return;
        } else {
            queue = shared
                .work
                .wait(queue)
                .unwrap_or_else(|error| error.into_inner());
        }
    }
}

fn record(device: &ash::Device, commands: vk::CommandBuffer, step: &Step) {
    match step {
        Step::Begin(attachments) => begin(device, commands, attachments),
        Step::End => {
            // SAFETY: a rendering pass is active in this command buffer.
            unsafe { device.cmd_end_rendering(commands) };
            whole_barrier(device, commands);
        }
        Step::State(state, viewport) => set_state(device, commands, state, *viewport),
        Step::Draw(draw) => record_draw(device, commands, draw),
    }
}

fn begin(device: &ash::Device, commands: vk::CommandBuffer, attachments: &Attachments) {
    let attachment = |view| {
        vk::RenderingAttachmentInfo::default()
            .image_view(view)
            .image_layout(vk::ImageLayout::GENERAL)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE)
    };
    let colors = attachments.colors.map(attachment);
    let depth = attachment(attachments.depth.unwrap_or_default());
    let mut info = vk::RenderingInfo::default()
        .render_area(vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: attachments.extent,
        })
        .layer_count(1)
        .color_attachments(&colors[..attachments.color_count]);
    if attachments.depth.is_some() {
        info = info.depth_attachment(&depth).stencil_attachment(&depth);
    }
    // SAFETY: attachments are live general-layout images at least as large as the area.
    unsafe { device.cmd_begin_rendering(commands, &info) };
}

fn record_draw(device: &ash::Device, commands: vk::CommandBuffer, draw: &Draw) {
    let graphics = vk::PipelineBindPoint::GRAPHICS;
    // SAFETY: a pass is active, and every bound object matches `layout` and stays alive until the
    // frame's fence signals.
    unsafe {
        if let Some(pipeline) = draw.pipeline {
            device.cmd_bind_pipeline(commands, graphics, pipeline);
        }
        device.cmd_bind_descriptor_sets(
            commands,
            graphics,
            draw.layout,
            0,
            &draw.sets,
            &draw.offsets,
        );
        match draw.mode {
            VertexMode::Indexed => {
                let (buffer, offset, kind) = draw.indices;
                device.cmd_bind_index_buffer(commands, buffer, offset, kind);
                device.cmd_draw_indexed(commands, draw.count, 1, 0, 0, 0);
            }
            VertexMode::Rectangle => device.cmd_draw(commands, draw.count / 3 * 6, 1, 0, 0),
            VertexMode::Point => device.cmd_draw(commands, draw.count * 6, 1, 0, 0),
        }
    }
}

fn set_state(
    device: &ash::Device,
    commands: vk::CommandBuffer,
    state: &DrawState,
    (width, height): (u32, u32),
) {
    let (raster, depth) = (state.raster, state.depth);
    // Rectangles and points have no back: they are never culled, and what differs by face is
    // for them as for the front. The two host triangles of a rectangle may face either way.
    let cull = if state.class == 2 && state.indexed {
        vk::CullModeFlags::from_raw(raster & 3)
    } else {
        vk::CullModeFlags::NONE
    };
    let front_face = if raster & 4 != 0 {
        vk::FrontFace::CLOCKWISE
    } else {
        vk::FrontFace::COUNTER_CLOCKWISE
    };
    let z_enable = depth & 2 != 0;
    let biased = state.class == 2 && raster >> 11 & if state.indexed { 3 } else { 4 } != 0;
    let [bias_scale, bias_offset] = state.bias.map(f32::from_bits);
    let stencil = |face, shift: u32, reference: u32| {
        let op = |at: u32| vk::StencilOp::from_raw((depth >> (at + shift) & 7) as i32);
        // SAFETY: recording command buffer; Vulkan's enumerations match the console's.
        unsafe {
            device.cmd_set_stencil_op(
                commands,
                face,
                op(11),
                op(14),
                op(17),
                vk::CompareOp::from_raw((depth >> (8 + shift) & 7) as i32),
            );
            device.cmd_set_stencil_reference(commands, face, reference & 0xFF);
            device.cmd_set_stencil_compare_mask(commands, face, reference >> 8 & 0xFF);
            device.cmd_set_stencil_write_mask(commands, face, reference >> 16 & 0xFF);
        }
    };
    let [front, back] = state.stencil;
    if depth >> 7 & 1 != 0 && state.indexed {
        stencil(vk::StencilFaceFlags::FRONT, 0, front);
        stencil(vk::StencilFaceFlags::BACK, 12, back);
    } else {
        stencil(vk::StencilFaceFlags::FRONT_AND_BACK, 0, front);
    }
    // SAFETY: recording command buffer; all of this is dynamic state of every pipeline.
    unsafe {
        device.cmd_set_viewport(
            commands,
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        device.cmd_set_scissor(commands, 0, &[state.scissor]);
        device.cmd_set_cull_mode(commands, cull);
        device.cmd_set_front_face(commands, front_face);
        device.cmd_set_depth_test_enable(commands, z_enable);
        device.cmd_set_depth_write_enable(commands, z_enable && depth & 4 != 0);
        device.cmd_set_depth_compare_op(commands, vk::CompareOp::from_raw((depth >> 4 & 7) as i32));
        device.cmd_set_stencil_test_enable(commands, depth & 1 != 0);
        device.cmd_set_depth_bias_enable(commands, biased);
        // Offsets are in depth units; the constant factor counts float ULPs near one.
        device.cmd_set_depth_bias(commands, bias_offset * 8_388_608.0, 0.0, bias_scale / 16.0);
        device.cmd_set_blend_constants(commands, &state.blend.map(f32::from_bits));
    }
}
