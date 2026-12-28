//! Hands finished pictures to the display on a thread of its own: neither turning them into what a
//! window wants nor writing them to files holds up the drawing.

use super::backend::{FrameSink, Overlay};
use super::device::Readback;
use super::select_components;
use std::sync::Arc;
use std::sync::mpsc::{Sender, SyncSender, sync_channel};
use std::thread::JoinHandle;
use xenia_core::GuestSwapFrame;

/// A picture the guest swapped to the screen.
pub enum Picture {
    /// As the GPU left it, and the address it had.
    Host(Readback, u32),
    Guest(GuestSwapFrame),
}

/// `XENIA_RENDER_DUMP=directory,N`: every Nth frame as a PPM file.
struct Dump {
    directory: String,
    every: u64,
}

pub struct Pictures {
    /// Pictures, and how many swaps there were. `None` once no more will come.
    queue: Option<SyncSender<(Picture, u64)>>,
    thread: Option<JoinHandle<()>>,
}

impl Pictures {
    /// Buffers that were shown go to `spare`.
    pub fn start(
        mut sink: Option<FrameSink>,
        overlay: Arc<dyn Overlay>,
        spare: Sender<Readback>,
    ) -> Result<Self, String> {
        let dump = std::env::var("XENIA_RENDER_DUMP").ok().and_then(|value| {
            let (directory, every) = value.rsplit_once(',')?;
            Some(Dump {
                directory: directory.to_owned(),
                every: every.parse().ok().filter(|every| *every > 0)?,
            })
        });
        // More would only make the picture late.
        let (queue, pictures) = sync_channel::<(Picture, u64)>(1);
        let thread = std::thread::Builder::new()
            .name("gpu-pictures".to_owned())
            .spawn(move || {
                for (picture, swaps) in pictures {
                    let frame = match picture {
                        Picture::Host(readback, address) => {
                            let frame = convert(&readback, address);
                            let _ = spare.send(readback);
                            frame
                        }
                        Picture::Guest(frame) => frame,
                    };
                    if let Some(dump) = &dump {
                        dump.write(&frame, &*overlay, swaps);
                    }
                    if let Some(sink) = &mut sink {
                        sink(frame);
                    }
                }
            })
            .map_err(|error| format!("picture thread: {error}"))?;
        Ok(Self {
            queue: Some(queue),
            thread: Some(thread),
        })
    }

    pub fn show(&self, picture: Picture, swaps: u64) {
        if let Some(queue) = &self.queue {
            let _ = queue.send((picture, swaps));
        }
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn convert(readback: &Readback, address: u32) -> GuestSwapFrame {
    GuestSwapFrame {
        physical_base: address,
        width: readback.width,
        height: readback.height,
        pitch_bytes: readback.width * 4,
        pixels_rgba8: select_components(readback.texels(), readback.swizzle),
    }
}

impl Dump {
    fn write(&self, frame: &GuestSwapFrame, overlay: &dyn Overlay, swaps: u64) {
        if swaps % self.every != 0 {
            return;
        }
        let mut pixels = std::borrow::Cow::from(&frame.pixels_rgba8);
        if overlay.version() != 0 {
            overlay.draw(pixels.to_mut(), frame.width, frame.height);
        }
        let mut file = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
        for pixel in pixels.chunks_exact(4) {
            file.extend_from_slice(&pixel[..3]);
        }
        let path = format!("{}/frame_{swaps:06}.ppm", self.directory);
        if let Err(error) = std::fs::write(&path, file) {
            eprintln!("renderer: {path}: {error}");
        }
    }
}
