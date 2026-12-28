//! Connects [`Renderer`] to the guest command processor.

use super::{GuestBytes, Renderer};
use ash::vk;
use std::sync::Mutex;
use xenia_core::gpu::{
    GpuDrawSubmissionOutcome, GpuIndirectBufferSource, GpuSwapRequest, GuestGpuSnapshot,
};
use xenia_core::physical_memory::GuestPhysicalMemory;
use xenia_core::{GpuDrawBackend, GpuDrawBackendError, GpuDrawCommand, GuestSwapFrame};

/// Receives each frame the guest swaps to the screen.
pub type FrameSink = Box<dyn FnMut(GuestSwapFrame) + Send>;

pub struct RendererBackend {
    state: Mutex<State>,
}

struct State {
    renderer: Renderer,
    sink: Option<FrameSink>,
    failed: bool,
    dump: Option<Dump>,
    swaps: u64,
}

/// `XENIA_RENDER_DUMP=directory,N`: every Nth frame as a PPM file.
struct Dump {
    directory: String,
    every: u64,
}

impl RendererBackend {
    pub fn new(sink: Option<FrameSink>) -> Result<Self, String> {
        let dump = std::env::var("XENIA_RENDER_DUMP").ok().and_then(|value| {
            let (directory, every) = value.rsplit_once(',')?;
            Some(Dump {
                directory: directory.to_owned(),
                every: every.parse().ok().filter(|every| *every > 0)?,
            })
        });
        Ok(Self {
            state: Mutex::new(State {
                renderer: Renderer::new()?,
                sink,
                failed: false,
                dump,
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

    fn write_dump(&self, frame: &GuestSwapFrame) {
        let Some(dump) = &self.dump else { return };
        if self.swaps % dump.every != 0 {
            return;
        }
        let mut file = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
        for pixel in frame.pixels_rgba8.chunks_exact(4) {
            file.extend_from_slice(&pixel[..3]);
        }
        let path = format!("{}/frame_{:06}.ppm", dump.directory, self.swaps);
        if let Err(error) = std::fs::write(&path, file) {
            eprintln!("renderer: {path}: {error}");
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
        state.write_dump(&frame);
        match state.sink.as_mut() {
            Some(sink) => {
                sink(frame);
                Ok(true)
            }
            None => Ok(false),
        }
    }
}
