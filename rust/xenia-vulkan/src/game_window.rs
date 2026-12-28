//! The window a title is played in: shows the newest frame without ever making the guest wait,
//! and reports the keyboard as an Xbox 360 pad.

use crate::present_xlib::{WindowEvent, XlibVulkanPresenter, scale_rgba8_to_extent};
use crate::renderer::backend::Overlay;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::Duration;
use xenia_core::GuestSwapFrame;
use xenia_core::input::PadInput;

pub struct GameWindow {
    frames: SyncSender<GuestSwapFrame>,
}

impl GameWindow {
    /// `on_keys` gets the pad state each time it changes, `on_close` the user's request to quit;
    /// both run on the window's thread.
    pub fn open(
        (width, height): (u32, u32),
        title: &str,
        overlay: Arc<dyn Overlay>,
        mut on_keys: impl FnMut(PadInput) + Send + 'static,
        on_close: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let title = title.to_owned();
        let (frames, incoming) = mpsc::sync_channel::<GuestSwapFrame>(1);
        let (ready, started) = mpsc::channel();
        std::thread::Builder::new()
            .name("xenia-window".to_owned())
            .spawn(move || {
                let mut presenter = match XlibVulkanPresenter::new(width, height, &title) {
                    Ok(presenter) => {
                        let _ = ready.send(Ok(()));
                        presenter
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let extent = presenter.extent();
                let mut held = HashSet::new();
                let mut reported = false;
                let mut latest: Option<GuestSwapFrame> = None;
                let mut overlay_shown = 0;
                loop {
                    let fresh = match incoming.recv_timeout(Duration::from_millis(4)) {
                        Ok(frame) => {
                            latest = Some(frame);
                            true
                        }
                        Err(RecvTimeoutError::Timeout) => false,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    let version = overlay.version();
                    if let Some(frame) = &latest
                        && (fresh || version != overlay_shown)
                    {
                        overlay_shown = version;
                        let shown = scale_rgba8_to_extent(
                            &frame.pixels_rgba8,
                            frame.width,
                            frame.height,
                            extent.0,
                            extent.1,
                        )
                        .and_then(|mut pixels| {
                            if version != 0 {
                                overlay.draw(&mut pixels, extent.0, extent.1);
                            }
                            presenter.present_rgba8(&pixels)
                        });
                        if let Err(error) = shown
                            && !reported
                        {
                            eprintln!("window: {error}");
                            reported = true;
                        }
                    }
                    let events = presenter.poll_events();
                    if events.is_empty() {
                        continue;
                    }
                    for event in events {
                        match event {
                            WindowEvent::Key(key, true) => {
                                held.insert(key);
                            }
                            WindowEvent::Key(key, false) => {
                                held.remove(&key);
                            }
                            WindowEvent::FocusLost => held.clear(),
                            WindowEvent::CloseRequested => on_close(),
                        }
                    }
                    on_keys(keyboard_pad(&held));
                }
            })
            .map_err(|error| format!("window thread: {error}"))?;
        started
            .recv()
            .map_err(|error| format!("window startup: {error}"))??;
        Ok(Self { frames })
    }

    /// Queues a frame, or drops it if the previous one is still waiting for the display.
    pub fn show(&self, frame: GuestSwapFrame) {
        let _ = self.frames.try_send(frame);
    }
}

/// Keyboard layout: WASD left stick, arrows right stick, IJKL directional pad, Space A,
/// F or Backspace B, E X, Q Y, 1/3 shoulders, left Shift/R triggers, Enter Start, Tab Back,
/// Z/C stick presses.
fn keyboard_pad(held: &HashSet<u32>) -> PadInput {
    const BUTTONS: [(u32, u16); 16] = [
        (0x20, 0x1000),
        (0x66, 0x2000),
        (0xFF08, 0x2000),
        (0x65, 0x4000),
        (0x71, 0x8000),
        (0x31, 0x0100),
        (0x33, 0x0200),
        (0xFF0D, 0x0010),
        (0xFF8D, 0x0010),
        (0xFF09, 0x0020),
        (0x7A, 0x0040),
        (0x63, 0x0080),
        (0x69, 0x0001),
        (0x6B, 0x0002),
        (0x6A, 0x0004),
        (0x6C, 0x0008),
    ];
    let down = |key: u32| held.contains(&key);
    let axis = |negative, positive| (i16::from(down(positive)) - i16::from(down(negative))) * 32767;
    PadInput {
        buttons: BUTTONS
            .iter()
            .filter(|(key, _)| down(*key))
            .fold(0, |mask, (_, button)| mask | button),
        left_trigger: if down(0xFFE1) { 255 } else { 0 },
        right_trigger: if down(0x72) { 255 } else { 0 },
        thumb_lx: axis(0x61, 0x64),
        thumb_ly: axis(0x73, 0x77),
        thumb_rx: axis(0xFF51, 0xFF53),
        thumb_ry: axis(0xFF54, 0xFF52),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_buttons_sticks_and_triggers() {
        let pad = keyboard_pad(&HashSet::from([0x20, 0xFF0D, 0x77, 0x61, 0x72]));
        assert_eq!(pad.buttons, 0x1010);
        assert_eq!((pad.thumb_lx, pad.thumb_ly), (-32767, 32767));
        assert_eq!((pad.left_trigger, pad.right_trigger), (0, 255));
        // Opposite directions cancel out.
        assert_eq!(keyboard_pad(&HashSet::from([0x61, 0x64])).thumb_lx, 0);
    }
}
