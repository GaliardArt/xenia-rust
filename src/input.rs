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
        EventType::ButtonPressed {
            button: Button::DPadLeft,
            ..
        } => Some(InputCommand::Left),
        EventType::ButtonPressed {
            button: Button::DPadRight,
            ..
        } => Some(InputCommand::Right),
        EventType::ButtonPressed {
            button: Button::DPadUp,
            ..
        } => Some(InputCommand::Up),
        EventType::ButtonPressed {
            button: Button::DPadDown,
            ..
        } => Some(InputCommand::Down),
        EventType::ButtonPressed {
            button: Button::South,
            ..
        } => Some(InputCommand::Confirm),
        EventType::ButtonPressed {
            button: Button::East,
            ..
        } => Some(InputCommand::Back),
        EventType::ButtonPressed {
            button: Button::West,
            ..
        } => Some(InputCommand::Details),
        EventType::ButtonPressed {
            button: Button::North,
            ..
        } => Some(InputCommand::Search),
        EventType::AxisChanged {
            axis: Axis::LeftStickX,
            value,
            ..
        } if *value < -0.65 => Some(InputCommand::Left),
        EventType::AxisChanged {
            axis: Axis::LeftStickX,
            value,
            ..
        } if *value > 0.65 => Some(InputCommand::Right),
        EventType::AxisChanged {
            axis: Axis::LeftStickY,
            value,
            ..
        } if *value < -0.65 => Some(InputCommand::Up),
        EventType::AxisChanged {
            axis: Axis::LeftStickY,
            value,
            ..
        } if *value > 0.65 => Some(InputCommand::Down),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_standard_gamepad_buttons_to_semantic_commands() {
        assert_eq!(
            command_from_gamepad_event(&EventType::ButtonPressed {
                button: Button::South,
                repeat: false
            }),
            Some(InputCommand::Confirm)
        );
        assert_eq!(
            command_from_gamepad_event(&EventType::ButtonPressed {
                button: Button::East,
                repeat: false
            }),
            Some(InputCommand::Back)
        );
        assert_eq!(
            command_from_gamepad_event(&EventType::ButtonPressed {
                button: Button::DPadLeft,
                repeat: false
            }),
            Some(InputCommand::Left)
        );
    }

    #[test]
    fn ignores_unmapped_gamepad_events() {
        assert_eq!(
            command_from_gamepad_event(&EventType::ButtonReleased {
                button: Button::South,
                repeat: false
            }),
            None
        );
    }
}
