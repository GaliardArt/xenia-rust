//! Controller state the guest reads through XamInput*.
//!
//! One virtual pad (user 0) fed by the host side. Button edges are queued as
//! keystrokes so XamInputGetKeystroke reports each press and release once.

use std::collections::VecDeque;

pub const ERROR_DEVICE_NOT_CONNECTED: u32 = 0x48F;
pub const ERROR_EMPTY: u32 = 0x10D2;
const MAX_QUEUED_KEYSTROKES: usize = 64;

pub const KEYSTROKE_KEYDOWN: u16 = 0x0001;
pub const KEYSTROKE_KEYUP: u16 = 0x0002;

/// (button mask, VK_PAD_* code), in XInput order.
const BUTTON_KEYS: [(u16, u16); 14] = [
    (0x1000, 0x5800), // A
    (0x2000, 0x5801), // B
    (0x4000, 0x5802), // X
    (0x8000, 0x5803), // Y
    (0x0200, 0x5804), // right shoulder
    (0x0100, 0x5805), // left shoulder
    (0x0001, 0x5810), // dpad up
    (0x0002, 0x5811), // dpad down
    (0x0004, 0x5812), // dpad left
    (0x0008, 0x5813), // dpad right
    (0x0010, 0x5814), // start
    (0x0020, 0x5815), // back
    (0x0040, 0x5816), // left thumb press
    (0x0080, 0x5817), // right thumb press
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PadInput {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Keystroke {
    pub virtual_key: u16,
    pub flags: u16,
}

/// Diagnostic input driven by the number of `XamInputGetState` polls instead of wall-clock or
/// instruction counts, so two emulators given the same script see identical input: poll `n`
/// (1-based) reports `mask` held when `n >= start` and `(n - start) % period < on`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PollScript {
    pub start: u32,
    pub on: u32,
    pub period: u32,
    pub mask: u16,
}

impl PollScript {
    pub fn buttons_at(&self, poll: u32) -> u16 {
        if self.period != 0 && poll >= self.start && (poll - self.start) % self.period < self.on {
            self.mask
        } else {
            0
        }
    }
}

#[derive(Default)]
pub struct Gamepad {
    script: Option<PollScript>,
    poll_clock_step: Option<u64>,
    polls: u32,
    connected: bool,
    packet: u32,
    input: PadInput,
    vibration: (u16, u16),
    keystrokes: VecDeque<Keystroke>,
}

impl Gamepad {
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn disconnect(&mut self) {
        *self = Self::default();
    }

    /// Connects the pad if needed and applies `next`. The packet number
    /// advances only when something changed; button edges become keystrokes.
    pub fn update(&mut self, next: PadInput) {
        if !self.connected {
            self.connected = true;
            self.packet = 1;
            self.input = next;
            return;
        }
        if next == self.input {
            return;
        }
        let changed = self.input.buttons ^ next.buttons;
        for (mask, virtual_key) in BUTTON_KEYS {
            if changed & mask != 0 {
                let flags = if next.buttons & mask != 0 {
                    KEYSTROKE_KEYDOWN
                } else {
                    KEYSTROKE_KEYUP
                };
                if self.keystrokes.len() == MAX_QUEUED_KEYSTROKES {
                    self.keystrokes.pop_front();
                }
                self.keystrokes.push_back(Keystroke { virtual_key, flags });
            }
        }
        self.packet = self.packet.wrapping_add(1);
        self.input = next;
    }

    pub fn state(&self) -> Option<(u32, PadInput)> {
        self.connected.then_some((self.packet, self.input))
    }

    /// Installs a poll-indexed diagnostic script and connects the pad.
    pub fn set_poll_script(&mut self, script: PollScript) {
        self.script = Some(script);
        self.polls = 0;
        self.update(PadInput::default());
    }

    /// Makes the guest `mftb` advance by `step` ticks per poll and only then (diagnostic): the game's
    /// per-frame time step becomes constant, independent of how fast the emulator renders.
    pub fn enable_poll_clock(&mut self, step: u64) {
        self.poll_clock_step = Some(step);
        crate::cpu::POLL_CLOCK_TICKS.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// The state a `XamInputGetState` call reports: counts the poll and applies the script.
    pub fn poll_state(&mut self) -> Option<(u32, PadInput)> {
        if let Some(script) = self.script {
            self.polls += 1;
            if let Some(step) = self.poll_clock_step {
                crate::cpu::POLL_CLOCK_TICKS.store(
                    u64::from(self.polls) * step,
                    std::sync::atomic::Ordering::Relaxed,
                );
            }
            let buttons = script.buttons_at(self.polls);
            self.update(PadInput {
                buttons,
                ..PadInput::default()
            });
        }
        self.state()
    }

    pub fn next_keystroke(&mut self) -> Option<Keystroke> {
        self.keystrokes.pop_front()
    }

    pub fn set_vibration(&mut self, left: u16, right: u16) {
        self.vibration = (left, right);
    }

    pub fn vibration(&self) -> (u16, u16) {
        self.vibration
    }
}

/// X_INPUT_STATE, 16 bytes big-endian.
pub fn encode_state(packet: u32, input: &PadInput) -> [u8; 16] {
    let mut out = [0_u8; 16];
    out[0..4].copy_from_slice(&packet.to_be_bytes());
    out[4..6].copy_from_slice(&input.buttons.to_be_bytes());
    out[6] = input.left_trigger;
    out[7] = input.right_trigger;
    out[8..10].copy_from_slice(&input.thumb_lx.to_be_bytes());
    out[10..12].copy_from_slice(&input.thumb_ly.to_be_bytes());
    out[12..14].copy_from_slice(&input.thumb_rx.to_be_bytes());
    out[14..16].copy_from_slice(&input.thumb_ry.to_be_bytes());
    out
}

/// X_INPUT_CAPABILITIES for a standard gamepad: the masks say which inputs
/// exist (all buttons, 8-bit triggers, 16-bit sticks, two motors).
pub fn encode_capabilities() -> [u8; 20] {
    let mut out = [0_u8; 20];
    out[0] = 1; // XINPUT_DEVTYPE_GAMEPAD
    out[1] = 1; // XINPUT_DEVSUBTYPE_GAMEPAD
    out[4..6].copy_from_slice(&0xF3FF_u16.to_be_bytes()); // every defined button
    out[6] = 0xFF;
    out[7] = 0xFF;
    for stick in 0..4 {
        out[8 + stick * 2..10 + stick * 2].copy_from_slice(&0xFFFF_u16.to_be_bytes());
    }
    out[16..18].copy_from_slice(&0xFFFF_u16.to_be_bytes());
    out[18..20].copy_from_slice(&0xFFFF_u16.to_be_bytes());
    out
}

/// X_INPUT_KEYSTROKE, 8 bytes big-endian.
pub fn encode_keystroke(keystroke: Keystroke, user_index: u8) -> [u8; 8] {
    let mut out = [0_u8; 8];
    out[0..2].copy_from_slice(&keystroke.virtual_key.to_be_bytes());
    // unicode (2..4) stays 0 for pad keys
    out[4..6].copy_from_slice(&keystroke.flags.to_be_bytes());
    out[6] = user_index;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_script_holds_the_mask_for_on_polls_every_period() {
        let script = PollScript {
            start: 3,
            on: 2,
            period: 5,
            mask: 0x8000,
        };
        let held: Vec<u16> = (1..=11).map(|poll| script.buttons_at(poll)).collect();
        assert_eq!(held, [0, 0, 0x8000, 0x8000, 0, 0, 0, 0x8000, 0x8000, 0, 0]);
        let mut pad = Gamepad::default();
        pad.set_poll_script(script);
        let seen: Vec<u16> = (0..5)
            .map(|_| pad.poll_state().unwrap().1.buttons)
            .collect();
        assert_eq!(seen, [0, 0, 0x8000, 0x8000, 0]);
    }

    #[test]
    fn packets_advance_only_on_change_and_edges_queue_as_keystrokes() {
        let mut pad = Gamepad::default();
        assert_eq!(pad.state(), None);
        pad.update(PadInput::default());
        assert_eq!(pad.state().unwrap().0, 1);
        pad.update(PadInput::default());
        assert_eq!(pad.state().unwrap().0, 1);
        pad.update(PadInput {
            buttons: 0x1020, // A + BACK
            ..PadInput::default()
        });
        assert_eq!(pad.state().unwrap().0, 2);
        assert_eq!(
            pad.next_keystroke(),
            Some(Keystroke {
                virtual_key: 0x5800,
                flags: KEYSTROKE_KEYDOWN
            })
        );
        assert_eq!(pad.next_keystroke().unwrap().virtual_key, 0x5815);
        assert_eq!(pad.next_keystroke(), None);
        pad.update(PadInput {
            buttons: 0x0020,
            left_trigger: 9,
            ..PadInput::default()
        });
        assert_eq!(
            pad.next_keystroke(),
            Some(Keystroke {
                virtual_key: 0x5800,
                flags: KEYSTROKE_KEYUP
            })
        );
        // A trigger change alone moves the packet but adds no keystroke.
        pad.update(PadInput {
            buttons: 0x0020,
            left_trigger: 200,
            ..PadInput::default()
        });
        assert_eq!(pad.next_keystroke(), None);
        assert_eq!(pad.state().unwrap().0, 4);
        pad.disconnect();
        assert_eq!(pad.state(), None);
    }

    #[test]
    fn encodings_are_big_endian_with_xinput_layout() {
        let state = encode_state(
            7,
            &PadInput {
                buttons: 0x1234,
                left_trigger: 1,
                right_trigger: 2,
                thumb_lx: -2,
                thumb_ly: 3,
                thumb_rx: 4,
                thumb_ry: -5,
            },
        );
        assert_eq!(&state[..8], &[0, 0, 0, 7, 0x12, 0x34, 1, 2]);
        assert_eq!(&state[8..10], &[0xFF, 0xFE]);
        assert_eq!(&state[14..16], &[0xFF, 0xFB]);
        let caps = encode_capabilities();
        assert_eq!((caps[0], caps[1]), (1, 1));
        let key = encode_keystroke(
            Keystroke {
                virtual_key: 0x5814,
                flags: KEYSTROKE_KEYDOWN,
            },
            0,
        );
        assert_eq!(key, [0x58, 0x14, 0, 0, 0, 1, 0, 0]);
    }
}
