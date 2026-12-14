mod input;

use std::{cell::RefCell, rc::Rc, time::Duration};

use gilrs::{EventType, Gilrs};
use input::{command_from_gamepad_event, InputCommand};
use slint::{ComponentHandle, Timer, TimerMode};

slint::include_modules!();

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    if let Err(error) = run() {
        log::error!("Dashboard startup failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), slint::PlatformError> {
    log::info!("Starting Xenia Dashboard");
    let window = MainWindow::new()?;
    let gilrs = match Gilrs::new() {
        Ok(gilrs) => {
            log::info!("Gamepad input initialized");
            Some(gilrs)
        }
        Err(error) => {
            log::warn!("Gamepad input unavailable; keyboard and mouse remain active: {error}");
            None
        }
    };
    let gilrs = Rc::new(RefCell::new(gilrs));
    let connected = Rc::new(RefCell::new(
        gilrs
            .borrow()
            .as_ref()
            .is_some_and(|gamepads| gamepads.gamepads().any(|(_, pad)| pad.is_connected())),
    ));

    window.set_input_status(if *connected.borrow() {
        "CONTROLLER CONNECTED".into()
    } else {
        "KEYBOARD / MOUSE".into()
    });

    let poll_gilrs = gilrs.clone();
    let poll_connected = connected.clone();
    let poll_window = window.as_weak();
    let gamepad_timer = Timer::default();
    gamepad_timer.start(TimerMode::Repeated, Duration::from_millis(8), move || {
        let Some(mut gamepads) = poll_gilrs.borrow_mut().take() else {
            return;
        };
        while let Some(event) = gamepads.next_event() {
            match event.event {
                EventType::Connected => *poll_connected.borrow_mut() = true,
                EventType::Disconnected => {
                    *poll_connected.borrow_mut() =
                        gamepads.gamepads().any(|(_, pad)| pad.is_connected());
                }
                _ => {
                    if let Some(command) = command_from_gamepad_event(&event.event) {
                        if let Some(window) = poll_window.upgrade() {
                            dispatch_command(&window, command);
                        }
                    }
                }
            }
        }
        if let Some(window) = poll_window.upgrade() {
            let status = if *poll_connected.borrow() {
                "CONTROLLER CONNECTED"
            } else {
                "KEYBOARD / MOUSE"
            };
            window.set_input_status(status.into());
        }
        *poll_gilrs.borrow_mut() = Some(gamepads);
    });

    log::info!("Dashboard window initialized");
    window.run()
}

fn dispatch_command(window: &MainWindow, command: InputCommand) {
    let section = window.get_active_section();
    let tile = window.get_selected_tile();
    match command {
        InputCommand::Left if tile > 0 => window.set_selected_tile(tile - 1),
        InputCommand::Right if tile < 4 => window.set_selected_tile(tile + 1),
        InputCommand::Left => window.set_active_section((section + 5) % 6),
        InputCommand::Right => window.set_active_section((section + 1) % 6),
        InputCommand::Up => {
            window.set_selected_tile(match tile {
                0 | 1 | 2 => 0,
                3 | 4 => 1,
                _ => 0,
            });
        }
        InputCommand::Down => {
            window.set_selected_tile(match tile {
                0 => 1,
                1 => 3,
                2 => 4,
                _ => tile,
            });
        }
        InputCommand::Confirm => log::info!("Confirm selected section={} tile={}", section, tile),
        InputCommand::Back => {
            if tile != 0 {
                window.set_selected_tile(0);
            } else {
                window.set_active_section(0);
            }
        }
        InputCommand::Details => log::info!("Details requested for tile={}", tile),
        InputCommand::Search => log::info!("Search requested"),
    }
}
