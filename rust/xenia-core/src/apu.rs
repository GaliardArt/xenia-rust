//! XAudio render-driver client protocol.
//!
//! Titles register a callback, then hand over one frame of 256 samples x 6
//! channels of big-endian f32 per submit. This models the driver side only:
//! clients, submitted frames and what the host can drain. It does not call
//! the guest callback on a timer and does not play anything.

use std::collections::VecDeque;

pub const DRIVER_HANDLE_BASE: u32 = 0x4155_0000;
pub const MAX_CLIENTS: usize = 8;
pub const FRAME_SAMPLES: usize = 256;
pub const FRAME_CHANNELS: usize = 6;
pub const FRAME_BYTES: usize = FRAME_SAMPLES * FRAME_CHANNELS * 4;
const MAX_BUFFERED_FRAMES: usize = 256;

pub const X_E_SUCCESS: u64 = 0;
pub const X_E_INVALIDARG: u64 = 0x8007_0057;
pub const X_E_FAIL: u64 = 0x8000_4005;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioClient {
    pub callback: u32,
    pub argument: u32,
}

#[derive(Default)]
pub struct AudioDriver {
    clients: [Option<AudioClient>; MAX_CLIENTS],
    frames: VecDeque<Vec<f32>>,
    submitted: u64,
    dropped: u64,
}

impl AudioDriver {
    /// Registers a client and returns its driver handle (`0x4155_000N`).
    pub fn register(&mut self, client: AudioClient) -> Option<u32> {
        let slot = self.clients.iter().position(Option::is_none)?;
        self.clients[slot] = Some(client);
        Some(DRIVER_HANDLE_BASE | slot as u32)
    }

    fn slot(handle: u32) -> Option<usize> {
        let slot = (handle & 0xFFFF) as usize;
        (handle & 0xFFFF_0000 == DRIVER_HANDLE_BASE && slot < MAX_CLIENTS).then_some(slot)
    }

    pub fn client(&self, handle: u32) -> Option<AudioClient> {
        Self::slot(handle).and_then(|slot| self.clients[slot])
    }

    pub fn unregister(&mut self, handle: u32) -> bool {
        match Self::slot(handle) {
            Some(slot) if self.clients[slot].is_some() => {
                self.clients[slot] = None;
                true
            }
            _ => false,
        }
    }

    /// Accepts one frame of guest bytes (big-endian f32, interleaved). The
    /// oldest frame is dropped, and counted, if the host is not draining.
    pub fn submit(&mut self, handle: u32, bytes: &[u8]) -> Result<(), u64> {
        if self.client(handle).is_none() || bytes.len() != FRAME_BYTES {
            return Err(X_E_INVALIDARG);
        }
        let frame = bytes
            .chunks_exact(4)
            .map(|word| f32::from_bits(u32::from_be_bytes([word[0], word[1], word[2], word[3]])))
            .collect();
        if self.frames.len() == MAX_BUFFERED_FRAMES {
            self.frames.pop_front();
            self.dropped += 1;
        }
        self.frames.push_back(frame);
        self.submitted += 1;
        Ok(())
    }

    pub fn take_frames(&mut self) -> Vec<Vec<f32>> {
        self.frames.drain(..).collect()
    }

    pub fn submitted_frames(&self) -> u64 {
        self.submitted
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: f32) -> Vec<u8> {
        (0..FRAME_SAMPLES * FRAME_CHANNELS)
            .flat_map(|_| value.to_bits().to_be_bytes())
            .collect()
    }

    #[test]
    fn clients_register_submit_and_unregister() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 0x8200_1000,
            argument: 7,
        };
        let handle = driver.register(client).unwrap();
        assert_eq!(handle, 0x4155_0000);
        assert_eq!(driver.register(client), Some(0x4155_0001));
        assert_eq!(driver.client(handle), Some(client));
        assert_eq!(driver.submit(handle, &frame(0.5)), Ok(()));
        assert_eq!(driver.submit(handle, &[0; 8]), Err(X_E_INVALIDARG));
        assert_eq!(driver.submit(0x1234_0000, &frame(0.5)), Err(X_E_INVALIDARG));
        let drained = driver.take_frames();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].len(), FRAME_SAMPLES * FRAME_CHANNELS);
        assert!(drained[0].iter().all(|sample| *sample == 0.5));
        assert!(driver.unregister(handle));
        assert!(!driver.unregister(handle));
        assert_eq!(driver.submit(handle, &frame(0.0)), Err(X_E_INVALIDARG));
    }

    #[test]
    fn a_full_client_table_refuses_and_a_stalled_host_drops_oldest_frames() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 1,
            argument: 2,
        };
        let handles: Vec<_> = (0..MAX_CLIENTS)
            .map(|_| driver.register(client).unwrap())
            .collect();
        assert_eq!(driver.register(client), None);
        for index in 0..MAX_BUFFERED_FRAMES + 3 {
            driver.submit(handles[0], &frame(index as f32)).unwrap();
        }
        assert_eq!(driver.dropped_frames(), 3);
        assert_eq!(driver.submitted_frames(), MAX_BUFFERED_FRAMES as u64 + 3);
        assert_eq!(driver.take_frames()[0][0], 3.0);
    }
}
