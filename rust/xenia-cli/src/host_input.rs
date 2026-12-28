//! Host controls for guest user 0: a Linux joystick merged with the keyboard.

use crate::message_box::MessageBoxScreen;
use std::fs::File;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenia_core::input::{Gamepad, PadInput};

pub struct HostInput {
    gamepad: Arc<Mutex<Gamepad>>,
    /// Gets the input before the title.
    screen: Arc<MessageBoxScreen>,
    /// Joystick, keyboard, script.
    sources: Mutex<[PadInput; 3]>,
}

#[derive(Clone, Copy)]
pub enum Source {
    Joystick,
    Keyboard,
    Script,
}

impl HostInput {
    pub fn new(gamepad: Arc<Mutex<Gamepad>>, screen: Arc<MessageBoxScreen>) -> Arc<Self> {
        Arc::new(Self {
            gamepad,
            screen,
            sources: Mutex::new([PadInput::default(); 3]),
        })
    }

    pub fn set(&self, source: Source, input: PadInput) {
        let mut sources = self.sources.lock().unwrap_or_else(|e| e.into_inner());
        sources[source as usize] = input;
        self.pass_on(&sources);
    }

    /// Lets the title see what it may see now, after a box opened.
    pub fn refresh(&self) {
        self.pass_on(&self.sources.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn pass_on(&self, sources: &[PadInput; 3]) {
        let merged = sources.iter().copied().reduce(merge).unwrap_or_default();
        self.gamepad
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .update(self.screen.filter(merged));
    }

    /// Follows the first joystick, waiting for one to be plugged in if there is none.
    pub fn watch_joystick(self: &Arc<Self>) -> std::io::Result<()> {
        let input = Arc::clone(self);
        std::thread::Builder::new()
            .name("xenia-joystick".to_owned())
            .spawn(move || {
                loop {
                    let found =
                        (0..8).find_map(|index| File::open(format!("/dev/input/js{index}")).ok());
                    if let Some(mut device) = found {
                        let mut pad = PadInput::default();
                        // `struct js_event`: u32 time, i16 value, u8 type, u8 number.
                        let mut event = [0_u8; 8];
                        while device.read_exact(&mut event).is_ok() {
                            let value = i16::from_ne_bytes([event[4], event[5]]);
                            apply(&mut pad, event[6] & 0x7F, event[7], value);
                            input.set(Source::Joystick, pad);
                        }
                        input.set(Source::Joystick, PadInput::default());
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            })?;
        Ok(())
    }
}

/// One event of the kernel's joystick interface, in the layout of its Xbox pad driver.
fn apply(pad: &mut PadInput, kind: u8, number: u8, value: i16) {
    const BUTTON: u8 = 1;
    const AXIS: u8 = 2;
    const BUTTONS: [u16; 11] = [
        0x1000, 0x2000, 0x4000, 0x8000, 0x0100, 0x0200, 0x0020, 0x0010, 0, 0x0040, 0x0080,
    ];
    let trigger = |value: i16| ((i32::from(value) + 32767) * 255 / 65534).clamp(0, 255) as u8;
    let up_positive = |value: i16| value.saturating_neg();
    let mut hat = |negative: u16, positive: u16| {
        pad.buttons &= !(negative | positive);
        match value {
            i16::MIN..=-1 => pad.buttons |= negative,
            1.. => pad.buttons |= positive,
            0 => {}
        }
    };
    match (kind, number) {
        (BUTTON, number) => {
            if let Some(mask) = BUTTONS.get(usize::from(number)) {
                pad.buttons = pad.buttons & !mask | if value != 0 { *mask } else { 0 };
            }
        }
        (AXIS, 0) => pad.thumb_lx = value,
        (AXIS, 1) => pad.thumb_ly = up_positive(value),
        (AXIS, 2) => pad.left_trigger = trigger(value),
        (AXIS, 3) => pad.thumb_rx = value,
        (AXIS, 4) => pad.thumb_ry = up_positive(value),
        (AXIS, 5) => pad.right_trigger = trigger(value),
        (AXIS, 6) => hat(0x0004, 0x0008),
        (AXIS, 7) => hat(0x0001, 0x0002),
        _ => {}
    }
}

fn merge(a: PadInput, b: PadInput) -> PadInput {
    let stronger = |a: i16, b: i16| {
        if a.unsigned_abs() >= b.unsigned_abs() {
            a
        } else {
            b
        }
    };
    PadInput {
        buttons: a.buttons | b.buttons,
        left_trigger: a.left_trigger.max(b.left_trigger),
        right_trigger: a.right_trigger.max(b.right_trigger),
        thumb_lx: stronger(a.thumb_lx, b.thumb_lx),
        thumb_ly: stronger(a.thumb_ly, b.thumb_ly),
        thumb_rx: stronger(a.thumb_rx, b.thumb_rx),
        thumb_ry: stronger(a.thumb_ry, b.thumb_ry),
    }
}

/// `buttons[:lx:ly:rx:ry[:lt:rt]]`: buttons hexadecimal, sticks -100..100, triggers 0..100.
fn pad(fields: &[&str]) -> Option<PadInput> {
    let percent = |index: usize, least: i16| -> Option<i16> {
        fields.get(index).map_or(Some(0), |field| {
            Some(field.parse::<i16>().ok()?.clamp(least, 100))
        })
    };
    let stick = |index| Some(percent(index, -100)? * 327);
    let trigger = |index| Some((percent(index, 0)? * 255 / 100) as u8);
    Some(PadInput {
        buttons: u16::from_str_radix(fields.first()?, 16).ok()?,
        thumb_lx: stick(1)?,
        thumb_ly: stick(2)?,
        thumb_rx: stick(3)?,
        thumb_ry: stick(4)?,
        left_trigger: trigger(5)?,
        right_trigger: trigger(6)?,
    })
}

/// `XENIA_INPUT_FILE=path`: a file that holds the input of the moment in the form of [`pad`],
/// read again all the time, to play from another program.
pub struct LiveInput {
    path: std::path::PathBuf,
    read: std::time::Instant,
}

impl LiveInput {
    pub fn from_environment() -> Option<Self> {
        Some(Self {
            path: std::env::var_os("XENIA_INPUT_FILE")?.into(),
            read: std::time::Instant::now(),
        })
    }

    /// The input, if it is time to look. A file caught half written counts for nothing.
    pub fn poll(&mut self) -> Option<PadInput> {
        if self.read.elapsed() < Duration::from_millis(10) {
            return None;
        }
        self.read = std::time::Instant::now();
        let text = std::fs::read_to_string(&self.path).ok()?;
        pad(&text.trim().split(':').collect::<Vec<_>>())
    }
}

/// `XENIA_INPUT_SCRIPT=swap:length:buttons[:lx:ly:rx:ry[:lt:rt]],...`: input at given frames, for
/// unattended runs, in the form of [`pad`].
pub struct InputScript(Vec<(u64, u64, PadInput)>);

impl InputScript {
    pub fn from_environment() -> Option<Self> {
        Self::parse(&std::env::var("XENIA_INPUT_SCRIPT").ok()?)
    }

    fn parse(text: &str) -> Option<Self> {
        let entry = |text: &str| {
            let fields: Vec<_> = text.trim().split(':').collect();
            let start = fields.first()?.parse().ok()?;
            let length: u64 = fields.get(1)?.parse().ok()?;
            Some((start, start + length, pad(fields.get(2..)?)?))
        };
        text.split(',').map(entry).collect::<Option<_>>().map(Self)
    }

    pub fn at(&self, swap: u64) -> PadInput {
        self.0
            .iter()
            .filter(|(start, end, _)| (*start..*end).contains(&swap))
            .map(|(_, _, input)| *input)
            .reduce(merge)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joystick_events_follow_the_xbox_layout() {
        let mut pad = PadInput::default();
        apply(&mut pad, 1, 0, 1);
        apply(&mut pad, 1, 7, 1);
        apply(&mut pad, 2, 1, -32767);
        apply(&mut pad, 2, 2, -32767);
        apply(&mut pad, 2, 5, 32767);
        apply(&mut pad, 2, 7, -32767);
        assert_eq!(pad.buttons, 0x1011);
        assert_eq!(
            (pad.thumb_ly, pad.left_trigger, pad.right_trigger),
            (32767, 0, 255)
        );
        apply(&mut pad, 2, 7, 0);
        apply(&mut pad, 1, 0, 0);
        assert_eq!(pad.buttons, 0x0010);
    }

    #[test]
    fn scripts_hold_input_over_a_range_of_frames() {
        let script = InputScript::parse("10:5:1000,12:10:0:0:100").unwrap();
        assert_eq!(script.at(9), PadInput::default());
        assert_eq!(
            (script.at(12).buttons, script.at(12).thumb_ly),
            (0x1000, 32700)
        );
        assert_eq!(script.at(15).buttons, 0);
        assert!(InputScript::parse("nonsense").is_none());
        assert!(InputScript::parse("10:5").is_none());
        let driving = pad(&["0", "-50", "0", "0", "0", "0", "100"]).unwrap();
        assert_eq!((driving.thumb_lx, driving.right_trigger), (-16350, 255));
    }
}
