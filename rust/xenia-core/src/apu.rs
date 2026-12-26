//! XAudio render-driver client protocol.
//!
//! Titles register a callback, then hand over one frame per submit: six channels
//! of 256 big-endian f32 samples, one whole channel after the other. The host
//! gets them interleaved. This models the driver side only:
//! clients, submitted frames and what the host can drain. It does not call
//! the guest callback on a timer and does not play anything.

use std::collections::VecDeque;

pub const DRIVER_HANDLE_BASE: u32 = 0x4155_0000;
pub const MAX_CLIENTS: usize = 8;
pub const FRAME_SAMPLES: usize = 256;
pub const FRAME_CHANNELS: usize = 6;
pub const SAMPLE_RATE: u64 = 48_000;
pub const FRAME_BYTES: usize = FRAME_SAMPLES * FRAME_CHANNELS * 4;
/// How many missed frame requests are made up for (about 85 ms).
const CATCH_UP_FRAMES: u64 = 16;
const MAX_BUFFERED_FRAMES: usize = 256;

pub const X_E_SUCCESS: u64 = 0;
pub const X_E_INVALIDARG: u64 = 0x8007_0057;
pub const X_E_FAIL: u64 = 0x8000_4005;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioClient {
    pub callback: u32,
    pub argument: u32,
    /// Guest address of a word holding `argument`: the callback receives a
    /// pointer to its context, not the context itself.
    pub context_address: u32,
    pub process_id: u32,
}

#[derive(Default)]
pub struct AudioDriver {
    clients: [Option<AudioClient>; MAX_CLIENTS],
    next_due: [Option<u64>; MAX_CLIENTS],
    frames: VecDeque<Vec<f32>>,
    submitted: u64,
    dropped: u64,
    /// Fingerprint of every sample ever submitted (not only the frames still queued).
    fingerprint: AudioFingerprint,
}

/// Running summary of submitted PCM: sample count, non-zero samples, peak magnitude and an
/// FNV-1a hash over the little-endian bits of every sample.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFingerprint {
    pub samples: u64,
    pub nonzero_samples: u64,
    pub peak_bits: u32,
    pub fnv1a64: u64,
}

impl Default for AudioFingerprint {
    fn default() -> Self {
        Self {
            samples: 0,
            nonzero_samples: 0,
            peak_bits: 0,
            fnv1a64: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl AudioFingerprint {
    fn add(&mut self, sample: f32) {
        for byte in sample.to_bits().to_le_bytes() {
            self.fnv1a64 = (self.fnv1a64 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        self.samples += 1;
        self.nonzero_samples += u64::from(sample != 0.0);
        if sample.abs() > f32::from_bits(self.peak_bits) {
            self.peak_bits = sample.abs().to_bits();
        }
    }

    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits)
    }
}

impl AudioDriver {
    /// Registers a client and returns its driver handle (`0x4155_000N`).
    pub fn register(&mut self, client: AudioClient) -> Option<u32> {
        let slot = self.clients.iter().position(Option::is_none)?;
        self.clients[slot] = Some(client);
        self.next_due[slot] = None;
        Some(DRIVER_HANDLE_BASE | slot as u32)
    }

    fn slot(handle: u32) -> Option<usize> {
        let slot = (handle & 0xFFFF) as usize;
        (handle & 0xFFFF_0000 == DRIVER_HANDLE_BASE && slot < MAX_CLIENTS).then_some(slot)
    }

    pub fn client(&self, handle: u32) -> Option<AudioClient> {
        Self::slot(handle).and_then(|slot| self.clients[slot])
    }

    /// Removes a client and returns it (so the caller can free its context word).
    pub fn unregister(&mut self, handle: u32) -> Option<AudioClient> {
        let slot = Self::slot(handle)?;
        self.next_due[slot] = None;
        self.clients[slot].take()
    }

    /// The clients whose next frame request is due at `now_ticks`. One frame
    /// is 256 samples at 48 kHz (every 5.33 ms, 187.5 a second); a client that
    /// falls far behind loses the oldest requests.
    pub fn due_clients(&mut self, now_ticks: u64, tick_frequency: u64) -> Vec<AudioClient> {
        let period = (tick_frequency * FRAME_SAMPLES as u64 / SAMPLE_RATE).max(1);
        let mut due = Vec::new();
        for slot in 0..MAX_CLIENTS {
            let Some(client) = self.clients[slot] else {
                continue;
            };
            let next = self.next_due[slot].unwrap_or(now_ticks);
            if now_ticks >= next {
                // Keep the average rate when a request comes late, within reason.
                let behind = now_ticks.saturating_sub(CATCH_UP_FRAMES * period);
                self.next_due[slot] = Some((next + period).max(behind));
                due.push(client);
            }
        }
        due
    }

    /// Accepts one frame of guest bytes (big-endian f32, channel after channel). The
    /// oldest frame is dropped, and counted, if the host is not draining.
    pub fn submit(&mut self, handle: u32, bytes: &[u8]) -> Result<(), u64> {
        if self.client(handle).is_none() || bytes.len() != FRAME_BYTES {
            return Err(X_E_INVALIDARG);
        }
        let mut frame = vec![0.0; FRAME_SAMPLES * FRAME_CHANNELS];
        for (index, word) in bytes.chunks_exact(4).enumerate() {
            let (channel, sample) = (index / FRAME_SAMPLES, index % FRAME_SAMPLES);
            let value = f32::from_bits(u32::from_be_bytes([word[0], word[1], word[2], word[3]]));
            self.fingerprint.add(value);
            frame[sample * FRAME_CHANNELS + channel] = value;
        }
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

    pub fn fingerprint(&self) -> AudioFingerprint {
        self.fingerprint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_covers_every_submitted_sample_even_after_frames_are_dropped() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 0x8200_0000,
            argument: 0,
            context_address: 0x1000,
            process_id: 1,
        };
        let handle = driver.register(client).unwrap();
        for _ in 0..MAX_BUFFERED_FRAMES + 3 {
            driver.submit(handle, &frame(0.5)).unwrap();
        }
        driver.submit(handle, &frame(0.0)).unwrap();
        let fingerprint = driver.fingerprint();
        let frames = (MAX_BUFFERED_FRAMES + 4) as u64;
        assert_eq!(
            fingerprint.samples,
            frames * (FRAME_SAMPLES * FRAME_CHANNELS) as u64
        );
        assert_eq!(
            fingerprint.nonzero_samples,
            (frames - 1) * (FRAME_SAMPLES * FRAME_CHANNELS) as u64
        );
        assert_eq!(fingerprint.peak(), 0.5);
        assert_ne!(fingerprint.fnv1a64, AudioFingerprint::default().fnv1a64);
    }

    fn frame(value: f32) -> Vec<u8> {
        (0..FRAME_SAMPLES * FRAME_CHANNELS)
            .flat_map(|_| value.to_bits().to_be_bytes())
            .collect()
    }

    #[test]
    fn channels_arrive_one_after_the_other_and_leave_interleaved() {
        let mut driver = AudioDriver::default();
        let handle = driver
            .register(AudioClient {
                callback: 1,
                argument: 0,
                context_address: 0,
                process_id: 1,
            })
            .unwrap();
        let bytes: Vec<u8> = (0..FRAME_SAMPLES * FRAME_CHANNELS)
            .flat_map(|index| (index as f32).to_bits().to_be_bytes())
            .collect();
        driver.submit(handle, &bytes).unwrap();
        let frame = &driver.take_frames()[0];
        assert_eq!(
            &frame[..7],
            &[0.0, 256.0, 512.0, 768.0, 1024.0, 1280.0, 1.0]
        );
    }

    #[test]
    fn clients_register_submit_and_unregister() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 0x8200_1000,
            argument: 7,
            context_address: 0xF000_0000,
            process_id: 1,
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
        assert_eq!(driver.unregister(handle), Some(client));
        assert_eq!(driver.unregister(handle), None);
        assert_eq!(driver.submit(handle, &frame(0.0)), Err(X_E_INVALIDARG));
    }

    #[test]
    fn frame_requests_come_every_256_samples_per_client_and_catch_up() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 1,
            argument: 2,
            context_address: 0,
            process_id: 1,
        };
        let first = driver.register(client).unwrap();
        // 50 MHz time base: one frame is 50_000_000 * 256 / 48_000 ticks.
        let period = 50_000_000 * 256 / 48_000;
        assert_eq!(driver.due_clients(1_000, 50_000_000).len(), 1);
        assert!(
            driver
                .due_clients(1_000 + period - 1, 50_000_000)
                .is_empty()
        );
        assert_eq!(driver.due_clients(1_000 + period, 50_000_000).len(), 1);
        // Falling far behind loses the oldest requests; the others are made up for, one a call.
        let late = 1_000 + 100 * period;
        let requests = (0..200)
            .filter(|_| !driver.due_clients(late, 50_000_000).is_empty())
            .count() as u64;
        assert_eq!(requests, CATCH_UP_FRAMES + 2);
        assert!(driver.due_clients(late + 1, 50_000_000).is_empty());
        // A second client starts its own cadence.
        let second = driver.register(client).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            driver
                .due_clients(1_000 + 100 * period + 2, 50_000_000)
                .len(),
            1
        );
        assert!(driver.unregister(first).is_some());
        assert!(driver.due_clients(1_000 + 300 * period, 50_000_000).len() == 1);
    }

    #[test]
    fn a_full_client_table_refuses_and_a_stalled_host_drops_oldest_frames() {
        let mut driver = AudioDriver::default();
        let client = AudioClient {
            callback: 1,
            argument: 2,
            context_address: 0,
            process_id: 1,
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
