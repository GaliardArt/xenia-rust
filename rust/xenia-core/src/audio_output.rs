//! Host sound output through ALSA, which PulseAudio and PipeWire also serve. The library is
//! opened at run time, so neither building nor running without sound needs it.

#![allow(unsafe_code)]

use crate::apu::{FRAME_CHANNELS, FRAME_SAMPLES, SAMPLE_RATE};
use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};

/// Frames waiting for the device before new ones are dropped: about 45 ms. After a hiccup the title
/// catches up and fills the queue, which then stays full: its length is a lasting delay.
const QUEUE: usize = 8;
/// What the device itself buffers, in microseconds.
const LATENCY: c_uint = 60_000;

type Open = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
type SetParams =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
type Write = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long;
type Recover = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int;
type Close = unsafe extern "C" fn(*mut c_void) -> c_int;

struct Device {
    handle: *mut c_void,
    write: Write,
    recover: Recover,
    close: Close,
}

// SAFETY: the handle has a single owner, and ALSA handles may move between threads.
unsafe impl Send for Device {}

fn symbol(library: *mut c_void, name: &CStr) -> Result<*mut c_void, String> {
    // SAFETY: `library` is an open handle and `name` a C string.
    let address = unsafe { libc::dlsym(library, name.as_ptr()) };
    if address.is_null() {
        Err(format!("ALSA has no {}", name.to_string_lossy()))
    } else {
        Ok(address)
    }
}

impl Device {
    fn open() -> Result<Self, String> {
        // SAFETY: plain library load; it stays loaded for the life of the process.
        let library = unsafe { libc::dlopen(c"libasound.so.2".as_ptr(), libc::RTLD_NOW) };
        if library.is_null() {
            return Err("libasound.so.2 is not installed".to_owned());
        }
        // SAFETY: the signatures are those of alsa/pcm.h, stable since version 1.0.
        unsafe {
            let open: Open = std::mem::transmute(symbol(library, c"snd_pcm_open")?);
            let set_params: SetParams =
                std::mem::transmute(symbol(library, c"snd_pcm_set_params")?);
            let write: Write = std::mem::transmute(symbol(library, c"snd_pcm_writei")?);
            let recover: Recover = std::mem::transmute(symbol(library, c"snd_pcm_recover")?);
            let close: Close = std::mem::transmute(symbol(library, c"snd_pcm_close")?);
            let mut handle = std::ptr::null_mut();
            // Playback stream, blocking.
            let status = open(&raw mut handle, c"default".as_ptr(), 0, 0);
            if status < 0 {
                return Err(format!("cannot open the default sound device ({status})"));
            }
            let device = Self {
                handle,
                write,
                recover,
                close,
            };
            const FLOAT_LE: c_int = 14;
            const INTERLEAVED: c_int = 3;
            let rate = SAMPLE_RATE as c_uint;
            let status = set_params(handle, FLOAT_LE, INTERLEAVED, 2, rate, 1, LATENCY);
            if status < 0 {
                return Err(format!("the sound device refuses the format ({status})"));
            }
            Ok(device)
        }
    }

    fn play(&mut self, samples: &[f32]) -> bool {
        let mut rest = samples;
        while !rest.is_empty() {
            // SAFETY: `rest` holds `len / 2` stereo samples in the configured format.
            let written = unsafe {
                (self.write)(self.handle, rest.as_ptr().cast(), rest.len() as c_ulong / 2)
            };
            if written < 0 {
                // An underrun, most often: the title was too slow. Resume.
                // SAFETY: the handle is open.
                if unsafe { (self.recover)(self.handle, written as c_int, 1) } < 0 {
                    return false;
                }
            } else {
                rest = &rest[(written as usize * 2).min(rest.len())..];
            }
        }
        true
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the handle is open and not used afterwards.
        unsafe { (self.close)(self.handle) };
    }
}

/// Front left and right, center, bass, back left and right to stereo, without the bass and at a
/// level that cannot clip.
fn mix(frame: &[f32]) -> Vec<f32> {
    const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const LEVEL: f32 = 1.0 / (1.0 + 2.0 * SIDE);
    let mut stereo = Vec::with_capacity(FRAME_SAMPLES * 2);
    for sample in frame.chunks_exact(FRAME_CHANNELS) {
        let shared = sample[2] * SIDE;
        for side in 0..2 {
            let value = (sample[side] + shared + sample[4 + side] * SIDE) * LEVEL;
            stereo.push(if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            });
        }
    }
    stereo
}

fn run(mut device: Device, frames: &Receiver<Vec<f32>>) {
    while let Ok(frame) = frames.recv() {
        if !device.play(&frame) {
            eprintln!("audio: the sound device stopped working");
            return;
        }
    }
}

/// Plays frames of 256 samples by 6 channels, as titles submit them.
pub struct AudioOutput {
    frames: SyncSender<Vec<f32>>,
}

impl AudioOutput {
    pub fn open() -> Result<Self, String> {
        let device = Device::open()?;
        let (frames, receiver) = sync_channel(QUEUE);
        std::thread::Builder::new()
            .name("audio".to_owned())
            .spawn(move || run(device, &receiver))
            .map_err(|error| error.to_string())?;
        Ok(Self { frames })
    }

    /// Queues a frame without waiting; drops it if the device is far behind.
    pub fn play(&self, frame: &[f32]) {
        match self.frames.try_send(mix(frame)) {
            Ok(()) | Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_channels_become_two() {
        let mut frame = vec![0.0; FRAME_SAMPLES * FRAME_CHANNELS];
        frame[0] = 0.25;
        frame[6 + 1] = 3.0;
        frame[12 + 2] = 0.5;
        let stereo = mix(&frame);
        assert_eq!(stereo.len(), FRAME_SAMPLES * 2);
        assert!((stereo[0] - 0.103_553).abs() < 1e-5);
        assert_eq!(&stereo[1..4], &[0.0, 0.0, 1.0]);
        assert!((stereo[4] - 0.146_447).abs() < 1e-5 && stereo[4] == stereo[5]);
    }
}
