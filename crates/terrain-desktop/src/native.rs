//! The real desktop on Windows and macOS, reached through enigo: the main
//! display's pointer and the keyboard. macOS needs the Accessibility
//! permission for it.

use std::io;

use enigo::{Axis, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use glam::Vec2;

use crate::{Action, Button};

/// One input sent through enigo.
#[derive(Debug, PartialEq)]
enum Input {
    MoveTo(i32, i32),
    Button(enigo::Button, Direction),
    Key(Key, Direction),
    Scroll(i32, Axis),
}

/// The desktop's pointer and keyboard, driven by `Action`s.
pub struct VirtualDesktop {
    enigo: Enigo,
    /// Scrolling not yet sent: enigo scrolls whole wheel steps (x right, y down).
    wheel: Vec2,
    /// Mouse buttons pressed and not yet released, to let go of on drop (enigo
    /// releases only keys).
    held: Vec<enigo::Button>,
}

impl VirtualDesktop {
    pub fn new() -> io::Result<Self> {
        let enigo = Enigo::new(&Settings::default()).map_err(|e| {
            let hint = if cfg!(target_os = "macos") {
                "; allow it in System Settings > Privacy & Security > Accessibility"
            } else {
                ""
            };
            io::Error::other(format!("{e}{hint}"))
        })?;
        Ok(Self {
            enigo,
            wheel: Vec2::ZERO,
            held: Vec::new(),
        })
    }

    pub fn apply(&mut self, action: Action) -> io::Result<()> {
        // ponytail: enigo knows only the main display, so the hand points
        // across that one; span every monitor if a multi-monitor user asks.
        let screen = self.enigo.main_display().map_err(io::Error::other)?;
        for input in inputs(action, screen, &mut self.wheel) {
            match input {
                Input::MoveTo(x, y) => self.enigo.move_mouse(x, y, Coordinate::Abs),
                Input::Button(button, direction) => {
                    self.held.retain(|&b| b != button);
                    if direction == Direction::Press {
                        self.held.push(button);
                    }
                    self.enigo.button(button, direction)
                }
                Input::Key(key, direction) => self.enigo.key(key, direction),
                Input::Scroll(steps, axis) => self.enigo.scroll(steps, axis),
            }
            .map_err(io::Error::other)?;
        }
        Ok(())
    }
}

impl Drop for VirtualDesktop {
    fn drop(&mut self) {
        for button in self.held.drain(..) {
            let _ = self.enigo.button(button, Direction::Release);
        }
    }
}

/// What `action` sends to a main display `screen` pixels in size; `wheel`
/// keeps the part of a wheel step scrolling hasn't sent yet.
fn inputs(action: Action, screen: (i32, i32), wheel: &mut Vec2) -> Vec<Input> {
    match action {
        Action::PointTo(at) => {
            let last = Vec2::new(screen.0 as f32, screen.1 as f32) - 1.0;
            let at = (at.clamp(Vec2::ZERO, Vec2::ONE) * last).round();
            vec![Input::MoveTo(at.x as i32, at.y as i32)]
        }
        Action::Scroll(by) => {
            *wheel += by;
            let steps = wheel.trunc();
            *wheel -= steps;
            [(steps.x, Axis::Horizontal), (steps.y, Axis::Vertical)]
                .into_iter()
                .filter(|&(n, _)| n != 0.0)
                .map(|(n, axis)| Input::Scroll(n as i32, axis))
                .collect()
        }
        Action::Press(button) => vec![input(button, Direction::Press)],
        Action::Release(button) => vec![input(button, Direction::Release)],
    }
}

fn input(button: Button, direction: Direction) -> Input {
    let key = match button {
        Button::Left => return Input::Button(enigo::Button::Left, direction),
        Button::Right => return Input::Button(enigo::Button::Right, direction),
        // The Windows key, or Command on macOS.
        Button::Super => Key::Meta,
        Button::Ctrl => Key::Control,
        Button::Alt => Key::Alt,
        Button::F => Key::Unicode('f'),
        Button::H => Key::Unicode('h'),
        Button::J => Key::Unicode('j'),
        Button::K => Key::Unicode('k'),
        Button::L => Key::Unicode('l'),
        Button::X => Key::Unicode('x'),
        Button::Equal => Key::Unicode('='),
        Button::Minus => Key::Unicode('-'),
        Button::ArrowLeft => Key::LeftArrow,
        Button::ArrowRight => Key::RightArrow,
        Button::ArrowUp => Key::UpArrow,
        Button::ArrowDown => Key::DownArrow,
        Button::F11 => Key::F11,
    };
    Input::Key(key, direction)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (i32, i32) = (1920, 1080);

    fn point(x: f32, y: f32) -> Vec<Input> {
        inputs(
            Action::PointTo(Vec2::new(x, y)),
            SCREEN,
            &mut Vec2::default(),
        )
    }

    #[test]
    fn pointing_spans_the_main_display_corner_to_corner() {
        assert_eq!(point(0.0, 0.0), [Input::MoveTo(0, 0)]);
        assert_eq!(point(0.5, 0.5), [Input::MoveTo(960, 540)]);
        assert_eq!(point(1.0, 1.0), [Input::MoveTo(1919, 1079)]);
        assert_eq!(point(-0.2, 1.3), [Input::MoveTo(0, 1079)], "clamped");
    }

    #[test]
    fn scrolling_sends_whole_steps_and_keeps_the_rest() {
        let mut wheel = Vec2::ZERO;
        let mut scroll = |x, y| inputs(Action::Scroll(Vec2::new(x, y)), SCREEN, &mut wheel);
        assert_eq!(scroll(0.0, 0.6), []);
        assert_eq!(scroll(0.0, 0.6), [Input::Scroll(1, Axis::Vertical)]);
        assert_eq!(
            scroll(-2.5, 0.0),
            [Input::Scroll(-2, Axis::Horizontal)],
            "up the page and left are negative"
        );
    }

    #[test]
    fn buttons_are_mouse_buttons_and_keys() {
        let press = |b| inputs(Action::Press(b), SCREEN, &mut Vec2::default());
        assert_eq!(
            press(Button::Left),
            [Input::Button(enigo::Button::Left, Direction::Press)]
        );
        assert_eq!(
            press(Button::Super),
            [Input::Key(Key::Meta, Direction::Press)]
        );
        assert_eq!(
            inputs(Action::Release(Button::Equal), SCREEN, &mut Vec2::default()),
            [Input::Key(Key::Unicode('='), Direction::Release)]
        );
    }
}
