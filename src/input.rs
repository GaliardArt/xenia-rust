//! Device-independent input commands and gamepad event translation.

use gilrs::{Axis, Button, EventType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputCommand {
    Left,
    Right,
    Up,
    Down,
    Confirm,
    Back,
    Details,
    Search,
}

pub fn command_from_gamepad_event(event: &EventType) -> Option<InputCommand> {
    match event {
        EventType::ButtonPressed(Button::DPadLeft, _) => Some(InputCommand::Left),
        EventType::ButtonPressed(Button::DPadRight, _) => Some(InputCommand::Right),
        EventType::ButtonPressed(Button::DPadUp, _) => Some(InputCommand::Up),
        EventType::ButtonPressed(Button::DPadDown, _) => Some(InputCommand::Down),
        EventType::ButtonPressed(Button::South, _) => Some(InputCommand::Confirm),
        EventType::ButtonPressed(Button::East, _) => Some(InputCommand::Back),
        EventType::ButtonPressed(Button::West, _) => Some(InputCommand::Details),
        EventType::ButtonPressed(Button::North, _) => Some(InputCommand::Search),
        EventType::AxisChanged(Axis::LeftStickX, value, _) if *value < -0.65 => {
            Some(InputCommand::Left)
        }
        EventType::AxisChanged(Axis::LeftStickX, value, _) if *value > 0.65 => {
            Some(InputCommand::Right)
        }
        EventType::AxisChanged(Axis::LeftStickY, value, _) if *value < -0.65 => {
            Some(InputCommand::Up)
        }
        EventType::AxisChanged(Axis::LeftStickY, value, _) if *value > 0.65 => {
            Some(InputCommand::Down)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button_event(button: Button) -> EventType {
        EventType::ButtonPressed(button, button.to_nec().expect("standard button code"))
    }

    #[test]
    fn maps_standard_gamepad_buttons_to_semantic_commands() {
        assert_eq!(
            command_from_gamepad_event(&button_event(Button::South)),
            Some(InputCommand::Confirm)
        );
        assert_eq!(
            command_from_gamepad_event(&button_event(Button::East)),
            Some(InputCommand::Back)
        );
        assert_eq!(
            command_from_gamepad_event(&button_event(Button::DPadLeft)),
            Some(InputCommand::Left)
        );
    }

    #[test]
    fn ignores_unmapped_gamepad_events() {
        let event = EventType::ButtonReleased(
            Button::South,
            Button::South.to_nec().expect("standard button code"),
        );
        assert_eq!(command_from_gamepad_event(&event), None);
    }
}
