//! The system applications titles send messages to: the music player (XMP) and what of the Live
//! service answers offline. Follows Canary's `xam/apps`.

use super::title_exports::{Guest, broadcast, word_argument};
use super::*;

const XMP: u32 = 0xFA;
const XGI: u32 = 0xFB;
const LIVE: u32 = 0xFC;

const E_FAIL: u64 = 0x8000_4005;
const E_INVALID_ARGUMENT: u64 = 0x8007_0057;
const E_ACCESS_DENIED: u64 = 0x8007_0005;

const STATE_CHANGED: u32 = 0x0A00_0001;
const BEHAVIOUR_CHANGED: u32 = 0x0A00_0002;
const CONTROLLER_CHANGED: u32 = 0x0A00_0003;

const PLAYER_IDLE: u32 = 0;
const PLAYER_PLAYING: u32 = 1;
const PLAYER_PAUSED: u32 = 2;

/// Who holds the player: the title, unless it hands it over.
const CONTROLLED_BY_TITLE: u32 = 0;
const CONTROLLER_RESTORE: u32 = 4;

/// The music player of the console. It keeps its state but does not sound yet.
struct MusicPlayer {
    controller: u32,
    locked: u32,
    state: u32,
    /// Playback mode, repeat mode and flags.
    behaviour: [u32; 3],
    /// Bits of a `float`.
    volume: u32,
    next_song: u32,
}

impl Default for MusicPlayer {
    fn default() -> Self {
        Self {
            controller: CONTROLLED_BY_TITLE,
            locked: 0,
            state: PLAYER_IDLE,
            behaviour: [0; 3],
            // -12 dB.
            volume: 0.251_189_f32.to_bits(),
            next_song: 0,
        }
    }
}

impl MusicPlayer {
    /// Answers one message; `notify` tells the title what changed.
    fn message(
        &mut self,
        guest: &Guest,
        process: u32,
        message: u32,
        buffer: u32,
        notify: &mut dyn FnMut(u32, u32),
    ) -> Result<u64, NtStatus> {
        // The first word of every message says who asks: the title.
        let word = |index: u32| guest.word(process, buffer.wrapping_add(index * 4));
        let put = |address: u32, value: u32| guest.put(process, address, value);
        let may_play = self.controller == CONTROLLED_BY_TITLE && self.locked == 0;
        let next_state = match message {
            0x7_0002 | 0x7_0003 => Some(PLAYER_PLAYING),
            0x7_0004 => Some(PLAYER_IDLE),
            0x7_0005 => Some(PLAYER_PAUSED),
            0x7_0006 | 0x7_0007 => Some(self.state),
            _ => None,
        };
        if let Some(state) = next_state {
            if !may_play {
                return Ok(E_ACCESS_DENIED);
            }
            if message == 0x7_0002 {
                notify(BEHAVIOUR_CHANGED, 1);
            }
            if state != self.state {
                self.state = state;
                notify(STATE_CHANGED, state);
            }
            return Ok(0);
        }
        match message {
            // Set and get the playback behaviour.
            0x7_0008 => {
                let behaviour = [word(1)?, word(2)?, word(3)?];
                if behaviour != self.behaviour {
                    self.behaviour = behaviour;
                    notify(BEHAVIOUR_CHANGED, 0);
                }
            }
            0x7_0029 => {
                for (index, value) in (1..).zip(self.behaviour) {
                    put(word(index)?, value)?;
                }
            }
            0x7_0009 => put(word(1)?, self.state)?,
            0x7_000B => put(word(1)?, self.volume)?,
            0x7_000C => {
                let volume = word(1)?;
                if !(0.0..=1.0).contains(&f32::from_bits(volume)) {
                    return Ok(E_INVALID_ARGUMENT);
                }
                self.volume = volume;
            }
            // Create a playlist: (client, storage, size, songs, count, name, flags, handles*,
            // playlist*). The storage is the handle.
            0x7_000D => {
                let (storage, songs, count) = (word(1)?, word(3)?, word(4)?);
                let handles = word(7)?;
                for index in 0..if songs == 0 || handles == 0 { 0 } else { count } {
                    self.next_song += 1;
                    put(handles.wrapping_add(index * 4), self.next_song)?;
                }
                put(storage, 1)?;
                put(word(8)?, storage)?;
            }
            0x7_0013 => {}
            // Set and get who controls the player.
            0x7_001A => {
                let (controller, locked) = (word(1)?, word(2)?);
                self.controller = if controller == CONTROLLER_RESTORE {
                    CONTROLLED_BY_TITLE
                } else {
                    controller
                };
                self.locked = locked;
                let own = self.controller == CONTROLLED_BY_TITLE || locked != 0;
                notify(CONTROLLER_CHANGED, u32::from(own));
            }
            0x7_001B => {
                put(word(1)?, self.controller)?;
                put(word(2)?, self.locked)?;
            }
            // How much room a playlist needs.
            0x7_002E => {
                let (count, size) = (word(1)?, word(2)?);
                if count == 0 || size == 0 {
                    return Ok(E_INVALID_ARGUMENT);
                }
                put(size, count.wrapping_mul(0x3E8).wrapping_add(0x88))?;
            }
            // Titles take the player's sound to mix it themselves; there is none.
            0x7_003D => {}
            _ => {
                eprintln!("kernel: the music player does not know message 0x{message:X} yet");
                return Ok(E_FAIL);
            }
        }
        Ok(0)
    }
}

impl KernelRuntime {
    pub(super) fn register_xam_apps(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        let player = Arc::new(Mutex::new(MusicPlayer::default()));
        let guest = Guest(self.processes.clone());
        let (queues, objects) = (self.notify_queues.clone(), self.objects.clone());
        let send = Arc::new(move |process: u32, app: u32, message: u32, buffer: u32| {
            match (app, message) {
                (XMP, _) => {
                    let mut notify = |id, value| broadcast(&queues, &objects, id, value);
                    player
                        .lock()
                        .map_err(|_| STATUS_INVALID_PARAMETER)?
                        .message(&guest, process, message, buffer, &mut notify)
                }
                // Contexts and properties of the user, for matchmaking and presence.
                (XGI, 0xB_0006 | 0xB_0007) => Ok(0),
                (LIVE, 0x5_8004) => guest.put(process, buffer, 1).map(|()| 0),
                (LIVE, 0x5_8037 | 0x5_8046) => Ok(0),
                _ => Ok(E_FAIL),
            }
        });

        // (app, message, buffer, length)
        let in_process = Arc::clone(&send);
        self.bind_title_export(XAM, "XMsgInProcessCall", move |context, args| {
            in_process(
                context.process_id,
                word_argument(args, 0),
                word_argument(args, 1),
                word_argument(args, 2),
            )
        })?;

        // (app, message, overlapped, buffer, length). There is no Live service here, so every
        // request to the others succeeds; with an overlapped it completes at once and the call
        // reports ERROR_IO_PENDING, exactly as the reference does.
        for name in ["XMsgStartIORequest", "XMsgStartIORequestEx"] {
            let send = Arc::clone(&send);
            let (processes, objects) = (self.processes.clone(), self.objects.clone());
            self.bind_title_export(XAM, name, move |context, args| {
                let (app, overlapped) = (word_argument(args, 0), word_argument(args, 2));
                let result = if app == XMP {
                    let (message, buffer) = (word_argument(args, 1), word_argument(args, 3));
                    send(context.process_id, app, message, buffer)?
                } else {
                    0
                };
                if overlapped == 0 {
                    return Ok(result);
                }
                complete_xam_overlapped(
                    &processes,
                    &objects,
                    context.process_id,
                    overlapped,
                    result as u32,
                    0,
                    result as u32,
                )?;
                Ok(0x3E5) // ERROR_IO_PENDING
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_music_player_answers_who_controls_it() {
        let kernel = KernelRuntime::new().unwrap();
        let process = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let page = GuestAddress(0x4000_0000);
        kernel
            .processes
            .allocate_memory(
                process,
                Some(page),
                0x1000,
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        let guest = Guest(kernel.processes.clone());
        let mut player = MusicPlayer::default();
        let mut told = Vec::new();
        let mut send = |message, words: [u32; 3]| {
            for (address, word) in (page.0..).step_by(4).zip(words) {
                guest.put(process, address, word).unwrap();
            }
            player.message(&guest, process, message, page.0, &mut |id, value| {
                told.push((id, value));
            })
        };
        let (first, second) = (page.0 + 0x100, page.0 + 0x104);
        // The title hands the player to the user, asks, and may not play.
        assert_eq!(send(0x7_001A, [2, 1, 0]), Ok(0));
        assert_eq!(send(0x7_001B, [2, first, second]), Ok(0));
        assert_eq!(guest.word(process, first), Ok(1));
        assert_eq!(guest.word(process, second), Ok(0));
        assert_eq!(send(0x7_0003, [2, 0, 0]), Ok(E_ACCESS_DENIED));
        // It takes the player back.
        assert_eq!(send(0x7_001A, [2, CONTROLLER_RESTORE, 0]), Ok(0));
        assert_eq!(send(0x7_0003, [2, 0, 0]), Ok(0));
        assert_eq!(send(0x7_0009, [2, first, 0]), Ok(0));
        assert_eq!(guest.word(process, first), Ok(PLAYER_PLAYING));
        assert_eq!(
            send(0x7_000C, [2, 2.0_f32.to_bits(), 0]),
            Ok(E_INVALID_ARGUMENT)
        );
        assert_eq!(
            told,
            [
                (CONTROLLER_CHANGED, 0),
                (CONTROLLER_CHANGED, 1),
                (STATE_CHANGED, PLAYER_PLAYING)
            ]
        );
    }
}
