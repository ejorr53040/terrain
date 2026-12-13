//! The gesture file: gestures as small state machines, one per starting
//! Pose (ADR 0001). Guards can only test the Pose and how long it has
//! read, time in the state, and distance moved; a state names the buttons
//! it holds, and leaving it any way releases them.

use std::collections::BTreeMap;

use glam::Vec2;
use serde::Deserialize;

use crate::{Action, Button, Pose};

/// The gestures compiled in: today's desktop control.
const DEFAULT: &str = include_str!("default.ron");

/// Only a file that passes `check` deserializes, so the engine never meets
/// an unchecked one.
#[derive(Clone, Debug, Deserialize)]
#[serde(try_from = "Unchecked")]
pub struct GestureFile {
    pub gestures: Vec<Gesture>,
    pub spreads: Vec<Spread>,
    pub counts: Vec<Count>,
}

/// A gesture file as written, before its checks.
#[derive(Deserialize)]
struct Unchecked {
    gestures: Vec<Gesture>,
    #[serde(default)]
    spreads: Vec<Spread>,
    #[serde(default)]
    counts: Vec<Count>,
}

impl TryFrom<Unchecked> for GestureFile {
    type Error = String;

    fn try_from(file: Unchecked) -> Result<Self, String> {
        let file = GestureFile {
            gestures: file.gestures,
            spreads: file.spreads,
            counts: file.counts,
        };
        file.check()?;
        Ok(file)
    }
}

/// A Spread: two hands brought together, then spread apart quickly.
/// Neither hand needs control, but neither can be in a gesture (ADR 0008).
#[derive(Clone, Debug, Deserialize)]
pub struct Spread {
    /// The Poses each hand may make throughout.
    pub poses: Vec<Pose>,
    /// The palms closer than this (meters)...
    pub together: f32,
    /// ...for at least this long (ms)...
    pub held_ms: u64,
    /// ...then further apart than this (meters)...
    pub apart: f32,
    /// ...within this long (ms) of last being together...
    pub within_ms: u64,
    /// ...and within this long of it with both hands seen: a slow drift
    /// apart isn't a Spread, but a hand flung out of view for a moment is.
    pub parting_ms: u64,
    /// Both hands in `poses` with palms closer than this (meters) are a
    /// Spread getting under way: the hand with control can't start any
    /// gesture, since hands read as pinching as they come together.
    pub near: f32,
    /// The key chord it sends: pressed in order, released in reverse.
    #[serde(deserialize_with = "keys_only")]
    pub keys: Vec<Button>,
}

/// A finger count held by any hand, with control or not (ADR 0010): its
/// chord fires once the Pose has been held `settle_ms`, then again every
/// `every_ms` while it's held.
#[derive(Clone, Debug, Deserialize)]
pub struct Count {
    pub pose: Pose,
    pub settle_ms: u64,
    pub every_ms: u64,
    /// The key chord it sends: pressed in order, released in reverse.
    #[serde(deserialize_with = "keys_only")]
    pub keys: Vec<Button>,
}

/// A Spread's chord can't hold a mouse button: without Engagement, hands at
/// the keyboard must never be able to click (ADR 0008).
fn keys_only<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Button>, D::Error> {
    let keys = Vec::<Button>::deserialize(d)?;
    match keys
        .iter()
        .find(|b| matches!(b, Button::Left | Button::Right))
    {
        Some(b) => Err(serde::de::Error::custom(format!(
            "a Spread sends keys only, not the mouse button {b:?}"
        ))),
        None => Ok(keys),
    }
}

impl GestureFile {
    /// The gesture file in `text`, once it passes its checks.
    pub fn parse(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// What the types can't say: every state a gesture names is one of its
    /// own; a move waits out every flick beside it, since the first enabled
    /// transition is taken and a flick starts out as a move; and a state's
    /// entry actions release every button they press (holds are released on
    /// leaving), so no press is left without a release.
    fn check(&self) -> Result<(), String> {
        for gesture in &self.gestures {
            for (name, state) in &gesture.states {
                let mut down = Vec::new();
                for action in &state.enter {
                    match *action {
                        Action::Press(b) => down.push(b),
                        Action::Release(b) => down.retain(|&d| d != b),
                        _ => {}
                    }
                }
                if let Some(b) = down.first() {
                    return Err(format!(
                        "state {name:?} presses {b:?} on entry and never releases it"
                    ));
                }
            }
            let named = std::iter::once(&gesture.start).chain(
                gesture
                    .states
                    .values()
                    .flat_map(|s| s.on.iter().map(|t| &t.to)),
            );
            for name in named {
                if !gesture.states.contains_key(name) {
                    return Err(format!(
                        "the {:?} gesture has no state {name:?}",
                        gesture.pose
                    ));
                }
            }
            for (name, state) in &gesture.states {
                let guards = || state.on.iter().flat_map(|t| &t.when);
                let flick_ms = guards()
                    .filter_map(|g| match g {
                        Guard::Flicked(_, _, ms) => Some(*ms),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                for guard in guards() {
                    if let Guard::MovedFor(_, ms) = guard
                        && *ms < flick_ms
                    {
                        return Err(format!(
                            "state {name:?}: MovedFor waits {ms} ms, less than a Flicked's {flick_ms} ms"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The compiled-in gestures, with this OS's keys.
    pub fn default_gestures() -> Self {
        Self::for_os(std::env::consts::OS)
    }

    /// The compiled-in gestures with `os`'s keys. The file is written for
    /// Linux (Omarchy); Windows and macOS drag a window by its title bar
    /// rather than with Super, and have their own full screen, dictation
    /// and (on macOS, with Command) zoom keys.
    pub fn for_os(os: &str) -> Self {
        use Button::*;
        let mut file = Self::parse(DEFAULT).expect("the built-in gesture file parses");
        if os != "windows" && os != "macos" {
            return file;
        }
        for state in file.gestures.iter_mut().flat_map(|g| g.states.values_mut()) {
            state.holds.retain(|&b| b != Super);
        }
        let mac = os == "macos";
        file.spreads.retain_mut(|spread| {
            spread.keys = match spread.keys[..] {
                [Super, F] if mac => vec![Ctrl, Super, F],
                [Super, F] => vec![F11],
                [Super, Ctrl, X] if mac => return false,
                [Super, Ctrl, X] => vec![Super, H],
                _ => return true,
            };
            true
        });
        if mac {
            for count in &mut file.counts {
                count.keys = count
                    .keys
                    .iter()
                    .map(|&b| if b == Ctrl { Super } else { b })
                    .collect();
            }
        }
        file
    }
}

/// One gesture: what starting it takes, and its states.
#[derive(Clone, Debug, Deserialize)]
pub struct Gesture {
    /// The Pose that starts it...
    pub pose: Pose,
    /// ...once read steadily this long (ms), in the Reach.
    pub settle_ms: u64,
    /// The state it starts in.
    pub start: String,
    pub states: BTreeMap<String, State>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct State {
    /// What the on-screen indicator says while in this state.
    pub label: String,
    pub pointer: Pointer,
    /// Buttons held down while in this state, in the order they're pressed.
    pub holds: Vec<Button>,
    /// Actions on entering, after any holds are pressed.
    pub enter: Vec<Action>,
    /// Scrolling every frame while in this state.
    pub scroll: Option<Scroll>,
    /// Ways out, the first that's enabled taken. A state with none ends
    /// the gesture as soon as it's entered.
    pub on: Vec<Transition>,
}

/// Rate scrolling: the further the hand is from where the gesture started,
/// the faster the page scrolls that way.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Scroll {
    /// How far the hand can stray on each axis (screen widths) without
    /// scrolling.
    pub dead_zone: f32,
    /// Wheel steps a second for each screen width past the dead zone.
    pub rate: f32,
}

impl Scroll {
    /// The wheel steps for `dt_ms` with the hand `offset` from where the
    /// gesture started: y down the page, x to the right.
    pub fn by(&self, offset: Vec2, dt_ms: u64) -> Vec2 {
        let past = (offset.abs() - self.dead_zone).max(Vec2::ZERO) * offset.signum();
        past * self.rate * dt_ms as f32 / 1000.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum Pointer {
    /// The pointer follows the hand.
    #[default]
    Follows,
    /// The pointer stays where it was when the gesture started, so a click
    /// lands where it was aimed; once released, it glides back to the hand.
    Frozen,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Transition {
    /// All of these must hold.
    pub when: Vec<Guard>,
    pub to: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub enum Guard {
    /// The hand has read this Pose for at least this long (ms).
    Pose(Pose, u64),
    /// At least this long (ms) in the state.
    After(u64),
    /// The pointer has moved more than this far (in screens: a width across,
    /// a height down) from where the gesture started.
    Moved(f32),
    /// The pointer has been more than this far (in screens) from where
    /// the gesture started for at least this long (ms): long enough that
    /// a flick would already have fired.
    MovedFor(f32, u64),
    /// The pointer covered more than this far (in screens) in this
    /// direction, more along it than across, within the last this long
    /// (ms), however long the hand was held first: a flick, not a drag.
    Flicked(Direction, f32, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_keys(keys: &str) -> Result<GestureFile, String> {
        GestureFile::parse(&format!(
            "(gestures: [], spreads: [(poses: [Open], together: 0.2, held_ms: 150, \
             near: 0.35, apart: 0.32, within_ms: 450, parting_ms: 250, keys: {keys})])"
        ))
    }

    #[test]
    fn a_spread_can_send_keys_but_never_click() {
        assert!(with_keys("[Super, F]").is_ok());
        let err = with_keys("[Left]").unwrap_err();
        assert!(err.contains("mouse button Left"), "{err}");
    }

    #[test]
    fn a_count_can_send_keys_but_never_click() {
        let count = |keys: &str| {
            GestureFile::parse(&format!(
                "(gestures: [], counts: [(pose: Three, settle_ms: 300, every_ms: 500, keys: {keys})])"
            ))
        };
        assert!(count("[Ctrl, Equal]").is_ok());
        let err = count("[Right]").unwrap_err();
        assert!(err.contains("mouse button Right"), "{err}");
    }

    fn pinch(states: &str) -> Result<GestureFile, String> {
        GestureFile::parse(&format!(
            "(gestures: [(pose: Pinch, settle_ms: 0, start: \"pinch\", states: {{{states}}})])"
        ))
    }

    #[test]
    fn a_gesture_can_only_go_to_its_own_states() {
        let err = pinch("\"pinch\": (on: [(when: [After(10)], to: \"tap\")])").unwrap_err();
        assert!(err.contains("no state \"tap\""), "{err}");
    }

    #[test]
    fn a_move_must_wait_out_the_flicks_beside_it() {
        let state = |moved_ms| {
            pinch(&format!(
                "\"pinch\": (on: [(when: [Flicked(Left, 0.1, 100)], to: \"done\"), \
                 (when: [MovedFor(0.02, {moved_ms})], to: \"done\")]), \"done\": ()"
            ))
        };
        assert!(state(100).is_ok());
        let err = state(50).unwrap_err();
        assert!(err.contains("MovedFor waits 50 ms"), "{err}");
    }

    #[test]
    fn a_state_must_release_what_it_presses_on_entry() {
        let err = pinch("\"pinch\": (enter: [Press(Alt), Press(H), Release(H)])").unwrap_err();
        assert!(err.contains("presses Alt"), "{err}");
        assert!(
            pinch("\"pinch\": (enter: [Press(Alt), Press(H), Release(H), Release(Alt)])").is_ok()
        );
    }

    /// What `os`'s built-in gestures hold for a window drag, and send for
    /// each Spread and each finger count.
    fn bindings(os: &str) -> (Vec<Button>, Vec<Vec<Button>>, Vec<Vec<Button>>) {
        let file = GestureFile::for_os(os);
        file.check().expect("passes its checks");
        let fist = file.gestures.iter().find(|g| g.pose == Pose::Fist).unwrap();
        (
            fist.states["window_drag"].holds.clone(),
            file.spreads.iter().map(|s| s.keys.clone()).collect(),
            file.counts.iter().map(|c| c.keys.clone()).collect(),
        )
    }

    #[test]
    fn linux_drags_windows_with_super_and_uses_omarchys_keys() {
        use Button::*;
        let (drag, spreads, counts) = bindings("linux");
        assert_eq!(drag, [Super, Left]);
        assert_eq!(spreads, [vec![Super, F], vec![Super, Ctrl, X]]);
        assert_eq!(counts, [vec![Ctrl, Equal], vec![Ctrl, Minus]]);
    }

    #[test]
    fn windows_drags_by_the_title_bar_and_full_screens_with_f11() {
        use Button::*;
        let (drag, spreads, counts) = bindings("windows");
        assert_eq!(drag, [Left]);
        // Win + H: Windows' voice typing.
        assert_eq!(spreads, [vec![F11], vec![Super, H]]);
        assert_eq!(counts, [vec![Ctrl, Equal], vec![Ctrl, Minus]]);
    }

    #[test]
    fn macos_drags_by_the_title_bar_and_uses_command() {
        use Button::*;
        let (drag, spreads, counts) = bindings("macos");
        assert_eq!(drag, [Left]);
        // Ctrl + Cmd + F; macOS has no dictation chord to send.
        assert_eq!(spreads, [vec![Ctrl, Super, F]]);
        assert_eq!(counts, [vec![Super, Equal], vec![Super, Minus]]);
    }
}
