//! Connects [`Renderer`] to the guest command processor.

use super::pictures::Pictures;
use super::{GuestBytes, Renderer};
use ash::vk;
use std::sync::{Arc, Mutex, mpsc};
use xenia_core::gpu::{
    GpuDrawSubmissionOutcome, GpuIndirectBufferSource, GpuSwapRequest, GuestGpuSnapshot,
};
use xenia_core::physical_memory::GuestPhysicalMemory;
use xenia_core::{GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand, GuestSwapFrame};

/// Receives each frame the guest swaps to the screen.
pub type FrameSink = Box<dyn FnMut(GuestSwapFrame) + Send>;

/// What the emulator itself shows on top of the picture of the title.
pub trait Overlay: Send + Sync {
    /// Another number each time there is something else to show; 0 if there is nothing.
    fn version(&self) -> u64;
    /// Draws on tightly packed RGBA8 pixels.
    fn draw(&self, pixels: &mut [u8], width: u32, height: u32);
}

pub struct RendererBackend {
    state: Mutex<State>,
}

struct State {
    /// Before the renderer, to which it returns its buffers when dropped.
    pictures: Pictures,
    renderer: Renderer,
    has_sink: bool,
    failed: bool,
    swaps: u64,
}

impl RendererBackend {
    /// `overlay` also goes on pictures written to files; a window has to draw it itself.
    pub fn new(sink: Option<FrameSink>, overlay: Arc<dyn Overlay>) -> Result<Self, String> {
        let has_sink = sink.is_some();
        let (spare, spare_readbacks) = mpsc::channel();
        Ok(Self {
            state: Mutex::new(State {
                renderer: Renderer::new(spare_readbacks)?,
                pictures: Pictures::start(sink, overlay, spare)?,
                has_sink,
                failed: false,
                swaps: 0,
            }),
        })
    }

    pub fn device_name(&self) -> String {
        self.lock().renderer.device_name().to_owned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn draw(
        &self,
        draw: &GpuDrawCommand,
        shaders: (&[u32], &[u32]),
        indices: &[u32],
        registers: &[u32],
        memory: &GuestPhysicalMemory<'_>,
    ) -> Result<(), GpuDrawBackendError> {
        let mut state = self.lock();
        if state.failed {
            return Err(GpuDrawBackendError::DeviceLost);
        }
        let result = state.renderer.draw(
            draw,
            shaders.0,
            shaders.1,
            indices,
            registers,
            &Physical(memory),
        );
        state.check(result)
    }
}

struct Physical<'a, 'b>(&'a GuestPhysicalMemory<'b>);

impl GuestBytes for Physical<'_, '_> {
    fn read(&self, address: u32, out: &mut [u8]) -> usize {
        self.0.read_bytes(address, out)
    }

    fn hash(&self, address: u32, length: u32) -> u64 {
        self.0.content_hash(address, length)
    }

    fn expect(&self, address: u32, length: u32) {
        self.0.prefetch(address, length);
    }
}

/// Memory read a word at a time.
struct Words<'a>(std::cell::RefCell<&'a mut dyn FnMut(u32) -> Option<u32>>);

impl GuestBytes for Words<'_> {
    fn read(&self, address: u32, out: &mut [u8]) -> usize {
        let mut done = 0;
        for word in out.chunks_exact_mut(4) {
            let Some(value) = (self.0.borrow_mut())(address + done as u32) else {
                break;
            };
            word.copy_from_slice(&value.to_be_bytes());
            done += 4;
        }
        done
    }
}

impl State {
    /// A lost device ends rendering; anything else only costs the operation that hit it.
    fn check<T: Default>(
        &mut self,
        result: Result<T, vk::Result>,
    ) -> Result<T, GpuDrawBackendError> {
        match result {
            Ok(value) => Ok(value),
            Err(vk::Result::ERROR_DEVICE_LOST) => {
                eprintln!("renderer: Vulkan device lost");
                self.failed = true;
                Err(GpuDrawBackendError::DeviceLost)
            }
            Err(error) => {
                eprintln!("renderer: operation skipped: {error}");
                Ok(T::default())
            }
        }
    }
}

impl GpuDrawBackend for RendererBackend {
    fn make_coherent(&self) -> Result<(), GpuDrawBackendError> {
        // Guest memory is read when a draw is recorded, so the CPU side is always coherent.
        Ok(())
    }

    fn reads_indices(&self) -> bool {
        true
    }

    fn execute_draw(
        &self,
        _draw: &GpuDrawCommand,
        _vertex_microcode: &[u32],
        _pixel_microcode: &[u32],
        _indices: &[u32],
        _registers: &[u32],
    ) -> Result<(), GpuDrawBackendError> {
        // Without guest memory there is nothing to draw from.
        Err(GpuDrawBackendError::ResourceUnavailable)
    }

    fn execute_draw_with_physical_memory(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        _snapshot: &GuestGpuSnapshot,
    ) -> Result<(), GpuDrawBackendError> {
        self.draw(
            draw,
            (vertex_microcode, pixel_microcode),
            indices,
            registers,
            memory,
        )
    }

    fn execute_draw_with_physical_memory_and_rptr(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        snapshot: &GuestGpuSnapshot,
        next_read_index: u32,
    ) -> Result<(), GpuDrawBackendError> {
        self.draw(
            draw,
            (vertex_microcode, pixel_microcode),
            indices,
            registers,
            memory,
        )?;
        // The draw writes no guest memory, so the read pointer is the whole transaction.
        let Some(writeback) = snapshot.writeback else {
            return Ok(());
        };
        memory
            .write_u32_be_batch_atomic(&[(writeback.physical_address, next_read_index)])
            .map_err(|_| GpuDrawBackendError::ResourceUnavailable)
    }

    fn execute_indirect_draw(
        &self,
        draw: &GpuDrawCommand,
        vertex_microcode: &[u32],
        pixel_microcode: &[u32],
        indices: &[u32],
        registers: &[u32],
        memory: &mut GuestPhysicalMemory<'_>,
        _snapshot: &GuestGpuSnapshot,
        _indirect_buffer: GpuIndirectBufferSource,
    ) -> GpuDrawSubmissionOutcome {
        match self.draw(
            draw,
            (vertex_microcode, pixel_microcode),
            indices,
            registers,
            memory,
        ) {
            Ok(()) => GpuDrawSubmissionOutcome::Completed,
            Err(error) => GpuDrawSubmissionOutcome::Rejected(error),
        }
    }

    fn present_swap_request(
        &self,
        request: &GpuSwapRequest,
        read_physical: &mut dyn FnMut(u32) -> Option<u32>,
    ) -> Result<bool, GpuDrawBackendError> {
        let mut state = self.lock();
        if state.failed {
            return Err(GpuDrawBackendError::DeviceLost);
        }
        let read = Words(std::cell::RefCell::new(read_physical));
        let result = state.renderer.swap(request, &read);
        let frame = state.check(result)?;
        state.swaps += 1;
        let Some(frame) = frame else {
            return Ok(false);
        };
        state.pictures.show(frame, state.swaps);
        Ok(state.has_sink)
    }
}
