//! The boxes in which the console asks the player something for a title, on top of its picture.
//! While one is open, the pad works the box and the title does not see it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use xenia_core::input::PadInput;
use xenia_core::kernel::MessageBox;
use xenia_vulkan::renderer::backend::Overlay;

const UP: u16 = 0x0001;
const DOWN: u16 = 0x0002;
const LEFT: u16 = 0x0004;
const RIGHT: u16 = 0x0008;
const A: u16 = 0x1000;
const B: u16 = 0x2000;

#[derive(Default)]
pub struct MessageBoxScreen {
    state: Mutex<State>,
    /// See [`Overlay::version`].
    version: AtomicU64,
}

#[derive(Default)]
struct State {
    open: Option<MessageBox>,
    /// What was pressed at the last look, the stick counting as directions.
    held: u16,
    /// The title gets nothing until everything is let go, or it would take the answer for its own.
    wait_for_release: bool,
    answer: Option<Option<usize>>,
    changes: u64,
}

impl MessageBoxScreen {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self, state: &mut State) {
        state.changes += 1;
        let version = if state.open.is_some() {
            state.changes
        } else {
            0
        };
        self.version.store(version, Ordering::Release);
    }

    pub fn is_open(&self) -> bool {
        self.version.load(Ordering::Acquire) != 0
    }

    pub fn open(&self, contents: MessageBox) {
        let mut state = self.state();
        state.open = Some(contents);
        self.changed(&mut state);
    }

    /// The answer, once: the button, or none if the player backed out.
    pub fn take_answer(&self) -> Option<Option<usize>> {
        self.state().answer.take()
    }

    /// Takes what the player does; returns what the title gets to see of it.
    pub fn filter(&self, input: PadInput) -> PadInput {
        const FAR: i16 = 16_000;
        let mut state = self.state();
        let mut held = input.buttons;
        for (pushed, direction) in [
            (input.thumb_ly > FAR, UP),
            (input.thumb_ly < -FAR, DOWN),
            (input.thumb_lx < -FAR, LEFT),
            (input.thumb_lx > FAR, RIGHT),
        ] {
            if pushed {
                held |= direction;
            }
        }
        let pressed = held & !state.held;
        state.held = held;
        let Some(open) = &mut state.open else {
            state.wait_for_release &= held != 0;
            return if state.wait_for_release {
                PadInput::default()
            } else {
                input
            };
        };
        let last = open.buttons.len().saturating_sub(1);
        let mut answer = None;
        let before = open.focus;
        if pressed & (UP | LEFT) != 0 {
            open.focus = open.focus.saturating_sub(1);
        } else if pressed & (DOWN | RIGHT) != 0 {
            open.focus = (open.focus + 1).min(last);
        } else if pressed & A != 0 {
            answer = Some(Some(open.focus));
        } else if pressed & B != 0 {
            answer = Some(None);
        }
        let moved = open.focus != before;
        if answer.is_some() {
            state.answer = answer;
            state.open = None;
            state.wait_for_release = true;
        }
        if moved || answer.is_some() {
            self.changed(&mut state);
        }
        PadInput::default()
    }
}

struct Glyph {
    left: i32,
    top: i32,
    width: usize,
    height: usize,
    advance: i32,
    /// 0 to 15 per pixel.
    coverage: Vec<u8>,
}

struct Face(HashMap<char, Glyph>);

/// The regular face for text and the bold one for titles; see `tools/make_ui_font.py`.
fn faces() -> &'static [Face; 2] {
    static FACES: OnceLock<[Face; 2]> = OnceLock::new();
    FACES.get_or_init(|| {
        let mut data: &[u8] = include_bytes!("../assets/ui-font.bin");
        [(); 2].map(|()| Face::take(&mut data))
    })
}

impl Face {
    fn take(data: &mut &[u8]) -> Self {
        let mut bytes = |count: usize| {
            let (taken, rest) = data.split_at(count);
            *data = rest;
            taken
        };
        let count = bytes(2);
        let count = u16::from_le_bytes([count[0], count[1]]);
        let glyphs = (0..count).map(|_| {
            let head = bytes(7);
            let character = u32::from(u16::from_le_bytes([head[0], head[1]]));
            let (width, height) = (usize::from(head[4]), usize::from(head[5]));
            let packed = bytes((width * height).div_ceil(2));
            let glyph = Glyph {
                left: i32::from(head[2] as i8),
                top: i32::from(head[3] as i8),
                width,
                height,
                advance: i32::from(head[6]),
                coverage: packed.iter().flat_map(|two| [two & 15, two >> 4]).collect(),
            };
            (char::from_u32(character).unwrap_or('?'), glyph)
        });
        Self(glyphs.collect())
    }

    fn glyph(&self, character: char) -> &Glyph {
        self.0.get(&character).unwrap_or_else(|| &self.0[&'?'])
    }

    fn width(&self, text: &str) -> i32 {
        text.chars().map(|c| self.glyph(c).advance).sum()
    }

    /// `text` in lines of at most `width`, broken between words.
    fn wrap(&self, text: &str, width: i32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.replace('\r', "").split('\n') {
            let mut line = String::new();
            for word in paragraph.split(' ') {
                let longer = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.width(&longer) > width && !line.is_empty() {
                    lines.push(std::mem::replace(&mut line, word.to_owned()));
                } else {
                    line = longer;
                }
            }
            lines.push(line);
        }
        lines
    }
}

type Color = [u8; 3];

struct Canvas<'a> {
    pixels: &'a mut [u8],
    width: i32,
    height: i32,
    /// Pixels for each unit: everything is laid out for a picture 720 high.
    scale: i32,
}

impl Canvas<'_> {
    /// Mixes in `color`; `share` of 15.
    fn blend(&mut self, x: i32, y: i32, color: Color, share: u16) {
        for (x, y) in (0..self.scale * self.scale).map(|at| {
            (
                x * self.scale + at % self.scale,
                y * self.scale + at / self.scale,
            )
        }) {
            if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
                continue;
            }
            let at = (y * self.width + x) as usize * 4;
            for (old, new) in self.pixels[at..at + 3].iter_mut().zip(color) {
                *old = ((u16::from(*old) * (15 - share) + u16::from(new) * share) / 15) as u8;
            }
        }
    }

    fn fill(&mut self, (x, y): (i32, i32), (width, height): (i32, i32), color: Color) {
        for y in y..y + height {
            for x in x..x + width {
                self.blend(x, y, color, 15);
            }
        }
    }

    fn text(&mut self, face: &Face, mut x: i32, y: i32, text: &str, color: Color) {
        for character in text.chars() {
            let glyph = face.glyph(character);
            for (at, coverage) in glyph.coverage[..glyph.width * glyph.height]
                .iter()
                .enumerate()
            {
                if *coverage != 0 {
                    let (column, row) = ((at % glyph.width) as i32, (at / glyph.width) as i32);
                    let (x, y) = (x + glyph.left + column, y + glyph.top + row);
                    self.blend(x, y, color, u16::from(*coverage));
                }
            }
            x += glyph.advance;
        }
    }
}

impl Overlay for MessageBoxScreen {
    fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn draw(&self, pixels: &mut [u8], width: u32, height: u32) {
        let Some(contents) = self.state().open.clone() else {
            return;
        };
        draw(&contents, pixels, width as i32, height as i32);
    }
}

fn draw(contents: &MessageBox, pixels: &mut [u8], width: i32, height: i32) {
    const PANEL: Color = [32, 35, 40];
    const BUTTON: Color = [54, 58, 66];
    const SELECTED: Color = [16, 124, 16];
    const WHITE: Color = [255, 255, 255];
    const GREY: Color = [190, 194, 200];
    const RED: Color = [200, 40, 40];
    const MARGIN: i32 = 28;
    const LINE: i32 = 32;
    const ROW: i32 = 48;
    let scale = (height / 720).max(1);
    let (across, down) = (width / scale, height / scale);
    if across < 200 || pixels.len() < (width * height) as usize * 4 {
        return;
    }
    // The picture of the title stays visible, but darker.
    for channel in pixels.iter_mut() {
        *channel = (u16::from(*channel) * 2 / 5) as u8;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    let [regular, bold] = faces();
    let inside = (across - 80).min(720) - 2 * MARGIN;
    let titles = bold.wrap(&contents.title, inside);
    let mut lines = regular.wrap(&contents.text, inside);
    let rows = contents.buttons.len() as i32;
    let around = 2 * MARGIN + titles.len() as i32 * 38 + 12 + 20 + rows * ROW + 44;
    // Whatever does not fit is left out; the buttons always show.
    lines.truncate(((down - around) / LINE).max(1) as usize);
    let size = (inside + 2 * MARGIN, around + lines.len() as i32 * LINE);
    let corner = ((across - size.0) / 2, ((down - size.1) / 2).max(0));
    let mut canvas = Canvas {
        pixels,
        width,
        height,
        scale,
    };
    canvas.fill(corner, size, PANEL);
    canvas.fill(corner, (size.0, 4), SELECTED);
    let left = corner.0 + MARGIN;
    let mut y = corner.1 + MARGIN;
    for line in &titles {
        canvas.text(bold, left, y, line, WHITE);
        y += 38;
    }
    y += 12;
    for line in &lines {
        canvas.text(regular, left, y, line, GREY);
        y += LINE;
    }
    y += 20;
    for (index, label) in contents.buttons.iter().enumerate() {
        let color = if index == contents.focus {
            SELECTED
        } else {
            BUTTON
        };
        canvas.fill((left, y), (inside, ROW - 6), color);
        canvas.text(regular, left + 16, y + 5, label, WHITE);
        y += ROW;
    }
    y += 12;
    let mut x = left;
    for (letter, color, what) in [("A", SELECTED, "Select"), ("B", RED, "Cancel")] {
        canvas.fill((x, y), (28, 32), color);
        canvas.text(regular, x + 6, y, letter, WHITE);
        canvas.text(regular, x + 38, y, what, GREY);
        x += 38 + regular.width(what) + 28;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> MessageBox {
        MessageBox {
            title: "Salvar jogo".to_owned(),
            text: "Tem certeza de que quer salvar por cima da versão anterior? ".repeat(4),
            buttons: vec!["Cancelar".to_owned(), "OK".to_owned()],
            focus: 0,
        }
    }

    fn pad(buttons: u16) -> PadInput {
        PadInput {
            buttons,
            ..PadInput::default()
        }
    }

    #[test]
    fn the_pad_works_the_box_and_the_title_sees_nothing_of_it() {
        let screen = MessageBoxScreen::default();
        assert_eq!(screen.filter(pad(A)), pad(A));
        screen.open(question());
        // Still held from before: no answer.
        assert_eq!(screen.filter(pad(A)), pad(0));
        assert_eq!(screen.take_answer(), None);
        screen.filter(pad(0));
        let down = PadInput {
            thumb_ly: -30_000,
            ..PadInput::default()
        };
        screen.filter(down);
        screen.filter(down);
        assert_eq!(screen.filter(pad(A)), pad(0));
        assert_eq!(screen.take_answer(), Some(Some(1)));
        assert!(!screen.is_open());
        // The title gets the pad back once the button is up.
        assert_eq!(screen.filter(pad(A)), pad(0));
        assert_eq!(screen.filter(pad(0)), pad(0));
        assert_eq!(screen.filter(pad(A)), pad(A));
        screen.open(question());
        screen.filter(pad(0));
        screen.filter(pad(B));
        assert_eq!(screen.take_answer(), Some(None));
    }

    #[test]
    fn boxes_of_any_length_fit_pictures_of_any_size() {
        let mut contents = question();
        for _ in 0..3 {
            for (width, height) in [
                (1280, 720),
                (640, 480),
                (1920, 1080),
                (2560, 1440),
                (64, 64),
            ] {
                let mut pixels = vec![200; (width * height * 4) as usize];
                draw(&contents, &mut pixels, width, height);
            }
            contents.text = contents.text.repeat(5);
            contents.buttons.push("日本".to_owned());
        }
        let lines = faces()[0].wrap(&question().text, 300);
        assert!(lines.iter().all(|line| faces()[0].width(line) <= 300));
    }
}
