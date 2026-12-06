//! Three fingers up with the thumb tucked zooms in (Ctrl + =); four zooms
//! out (Ctrl + -). Browsers zoom the page and canvas apps (Excalidraw,
//! terrain's cube world) their view on these keys. Zooming only changes the
//! view, so a stray step costs little.

use std::fs;
use std::path::Path;

use terrain_desktop::{Action, Button, DesktopControl};
use terrain_hands::{CameraModel, HandFrame};

fn clip(name: &str) -> Vec<HandFrame> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/clips")
        .join(name)
        .join("frames.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn run(frames: &[HandFrame]) -> Vec<Action> {
    let mut control = DesktopControl::new(CameraModel::default());
    frames.iter().flat_map(|f| control.update(f)).collect()
}

/// The zoom steps in `inputs`, in order: `+` for in, `-` for out.
fn zooms(inputs: &[Action]) -> String {
    inputs
        .iter()
        .filter_map(|i| match i {
            Action::Press(Button::Equal) => Some('+'),
            Action::Press(Button::Minus) => Some('-'),
            _ => None,
        })
        .collect()
}

/// `zooms` with each run of one direction squeezed to one step.
fn directions(zooms: &str) -> String {
    let mut out = String::new();
    for c in zooms.chars() {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

#[test]
fn three_fingers_zoom_in_and_four_zoom_out() {
    let inputs = run(&clip("zoom_fingers"));
    let zooms = zooms(&inputs);
    assert_eq!(directions(&zooms), "+-+-+", "{zooms}");
    // Held for seconds, each pose steps more than once.
    assert!(zooms.len() >= 10, "{zooms}");
}

#[test]
fn a_zoom_step_is_ctrl_with_the_key_tapped() {
    let inputs = run(&clip("zoom_fingers"));
    let presses: Vec<Action> = inputs
        .iter()
        .copied()
        .filter(|i| matches!(i, Action::Press(_) | Action::Release(_)))
        .take(4)
        .collect();
    assert_eq!(
        presses,
        vec![
            Action::Press(Button::Ctrl),
            Action::Press(Button::Equal),
            Action::Release(Button::Equal),
            Action::Release(Button::Ctrl),
        ]
    );
}

#[test]
fn zooming_neither_scrolls_nor_clicks() {
    let inputs = run(&clip("zoom_fingers"));
    assert!(!inputs.iter().any(|i| matches!(i, Action::Scroll(_))));
    // The only button the closing fist may press is its window drag.
    assert!(
        !inputs
            .iter()
            .any(|i| matches!(i, Action::Press(Button::Right))),
    );
    let lefts = inputs
        .iter()
        .filter(|i| matches!(i, Action::Press(Button::Left)))
        .count();
    let drags = inputs
        .iter()
        .filter(|i| matches!(i, Action::Press(Button::Super)))
        .count();
    assert!(lefts <= drags, "a click: {inputs:?}");
}
