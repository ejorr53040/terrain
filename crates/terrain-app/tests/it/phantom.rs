//! Phantom hands: each tracked hand appears in the cube world as a full
//! hand, true to size, where the user's hand really is: as far from the
//! scene camera as it is from the webcam, and under its pointer on screen.

use crate::support::*;
use bevy::prelude::*;
use terrain_app::{HandCursor, PhantomHand, SCENE_CAMERA_AT, phantom_joint};
use terrain_hands::HandFrame;

fn phantoms(h: &mut Harness) -> Vec<PhantomHand> {
    let world = h.app.world_mut();
    world.query::<&PhantomHand>().iter(world).cloned().collect()
}

fn only_phantom(h: &mut Harness) -> PhantomHand {
    let [phantom] = &phantoms(h)[..] else {
        panic!("one hand should show one phantom");
    };
    phantom.clone()
}

fn only_cursor(h: &mut Harness) -> Vec2 {
    let world = h.app.world_mut();
    let cursors: Vec<HandCursor> = world.query::<&HandCursor>().iter(world).copied().collect();
    let [cursor] = cursors[..] else {
        panic!("one hand should show one cursor");
    };
    cursor.at
}

/// Where `at` lands in the scene camera's view: 0 to 1 across and down.
fn on_screen(h: &mut Harness, at: Vec3) -> Vec2 {
    let world = h.app.world_mut();
    let (camera, projection) = world
        .query_filtered::<(&Transform, &Projection), With<Camera3d>>()
        .single(world)
        .unwrap();
    let clip = projection.get_clip_from_view() * camera.to_matrix().inverse() * at.extend(1.0);
    let ndc = clip.truncate().truncate() / clip.w;
    Vec2::new((ndc.x + 1.0) / 2.0, (1.0 - ndc.y) / 2.0)
}

/// MediaPipe landmark → WebXR joint, for the joints both have.
const SHARED: [(usize, usize); 21] = [
    (0, 0),
    (1, 1),
    (2, 2),
    (3, 3),
    (4, 4),
    (5, 6),
    (6, 7),
    (7, 8),
    (8, 9),
    (9, 11),
    (10, 12),
    (11, 13),
    (12, 14),
    (13, 16),
    (14, 17),
    (15, 18),
    (16, 19),
    (17, 21),
    (18, 22),
    (19, 23),
    (20, 24),
];

/// The phantom is under the pointer, as far from the scene camera as the
/// real palm is from the webcam, and shaped exactly like the real hand.
fn assert_where_the_hand_is(h: &mut Harness, pose: Pose) {
    let phantom = only_phantom(h);
    let cursor = only_cursor(h);
    let shown = on_screen(h, phantom.palm);
    assert!(
        shown.abs_diff_eq(cursor, 0.01),
        "palm shows at {shown}, pointer at {cursor}"
    );
    let distance = phantom.palm.distance(SCENE_CAMERA_AT);
    assert!(
        (distance - pose.at.length()).abs() < 2e-3,
        "palm {distance} m from the camera, hand {} m",
        pose.at.length()
    );
    let real = pose.joints();
    for (landmark, joint) in SHARED {
        let offset = phantom.joints[joint].translation - phantom.palm;
        let want = real[landmark] - pose.at;
        assert!(
            offset.abs_diff_eq(want, 2e-3),
            "{}: expected {want} from the palm, got {offset}",
            phantom_joint::NAMES[joint]
        );
    }
}

#[test]
fn a_tracked_hand_appears_where_it_really_is() {
    for at in [
        Vec3::new(0.0, 0.0, 1.5),
        Vec3::new(0.25, -0.15, 1.2),
        Vec3::new(-0.2, 0.2, 0.6),
    ] {
        let pose = Pose::open(at);
        let mut h = Harness::with_cubes(hold(&[pose], SETTLE), &[Vec3::ZERO]);
        h.run_all();
        assert_where_the_hand_is(&mut h, pose);
    }
}

#[test]
fn the_phantom_follows_the_hand_up_down_and_turning() {
    let start = Pose::pinched(Vec3::new(0.0, -0.2, 1.4));
    let moved = Pose::open(Vec3::new(-0.1, 0.25, 1.1)).rotated(Quat::from_rotation_z(0.6));
    let mut h = Harness::with_cubes(
        [hold(&[start], SETTLE), hold(&[moved], SETTLE)].concat(),
        &[Vec3::ZERO],
    );
    h.run(SETTLE);
    let low = only_phantom(&mut h).palm;
    h.run_all();
    let high = only_phantom(&mut h).palm;
    assert!(high.y - low.y > 0.3, "raised from {low} to {high}");
    assert_where_the_hand_is(&mut h, moved);
}

#[test]
fn each_hand_has_its_own_phantom_and_it_leaves_with_the_hand() {
    let left = Pose::open(Vec3::new(-0.2, 0.0, 1.3)).left();
    let right = Pose::open(Vec3::new(0.2, 0.0, 1.3));
    let mut h = Harness::with_cubes(
        [hold(&[left, right], SETTLE), hold(&[right], SETTLE)].concat(),
        &[Vec3::ZERO],
    );
    h.run(SETTLE);
    assert_eq!(phantoms(&mut h).len(), 2);
    h.run_all();
    assert_where_the_hand_is(&mut h, right);
}

#[test]
fn finger_joints_point_down_the_finger_with_the_back_of_the_hand_up() {
    // An open right hand, palm to the camera: in the cube world its palm
    // faces into the scene and its back faces the viewer.
    let pose = Pose::open(Vec3::new(0.0, 0.0, 1.3));
    let mut h = Harness::with_cubes(hold(&[pose], SETTLE), &[Vec3::ZERO]);
    h.run_all();
    let phantom = only_phantom(&mut h);
    let proximal = phantom.joints[6];
    let intermediate = phantom.joints[7].translation;
    let along = proximal.rotation * Vec3::NEG_Z;
    let toward = (intermediate - proximal.translation).normalize();
    assert!(
        along.angle_between(toward) < 0.05,
        "-Z {along} vs bone {toward}"
    );
    let back = phantom.joints[0].rotation * Vec3::Y;
    assert!(back.angle_between(Vec3::Z) < 0.2, "back of hand {back}");
    // The thumb's nail faces away from the fingers: the hand models' thumb
    // joints have +Y toward the thumb side (here, to the left).
    for joint in 1..4 {
        let nail = phantom.joints[joint].rotation * Vec3::Y;
        assert!(nail.x < -0.7, "thumb joint {joint} +Y {nail}");
    }
}

#[test]
fn h_brings_a_near_hand_out_to_the_cubes() {
    // Seated, 60 cm from the webcam: H puts the hand at the cube row's
    // distance, under the pointer still, and later moves stay one to one.
    let near = Pose::open(Vec3::new(0.1, 0.0, 0.6));
    let nearer = Pose::open(Vec3::new(0.1, 0.0, 0.5));
    let mut h = Harness::with_cubes(
        [hold(&[near], 2 * SETTLE), hold(&[nearer], SETTLE)].concat(),
        &[Vec3::ZERO],
    );
    h.run(SETTLE);
    // The press takes one update of the near hold.
    h.press(KeyCode::KeyH);
    h.run(SETTLE - 1);
    let palm = only_phantom(&mut h).palm;
    let row = SCENE_CAMERA_AT.length();
    assert!(
        (palm.distance(SCENE_CAMERA_AT) - row).abs() < 2e-3,
        "palm {} m from the camera, the cubes {row} m",
        palm.distance(SCENE_CAMERA_AT)
    );
    h.run_all();
    let moved = only_phantom(&mut h).palm.distance(SCENE_CAMERA_AT);
    assert!(
        (moved - (row - 0.1)).abs() < 3e-3,
        "after 10 cm closer: {moved} m"
    );
    let cursor = only_cursor(&mut h);
    let palm = only_phantom(&mut h).palm;
    assert!(on_screen(&mut h, palm).abs_diff_eq(cursor, 0.01));
}

/// An open hand moved steadily from `from` to `to` over `frames` frames.
fn sweep(from: Vec3, to: Vec3, frames: usize) -> Vec<HandFrame> {
    (0..=frames)
        .map(|i| frame(&[Pose::open(from.lerp(to, i as f32 / frames as f32))]))
        .collect()
}

/// A sideways sweep at the cube row's distance from the camera, at `height`.
fn sweep_across(height: f32) -> Vec<HandFrame> {
    let row = SCENE_CAMERA_AT.length();
    let from = Vec3::new(-0.35, height, row);
    let to = Vec3::new(0.35, height, row);
    [hold(&[Pose::open(from)], SETTLE), sweep(from, to, 70)].concat()
}

#[test]
fn a_hand_swept_through_a_cube_pushes_it_along() {
    let mut h = Harness::with_cubes(sweep_across(0.0), &[Vec3::ZERO]);
    h.run_all();
    let at = h.cube_at(0);
    assert!(at.x > 0.1, "the cube should be shoved right, it's at {at}");
}

#[test]
fn a_hand_that_passes_above_a_cube_leaves_it_be() {
    let mut h = Harness::with_cubes(sweep_across(0.3), &[Vec3::ZERO]);
    h.run_all();
    let at = h.cube_at(0);
    assert!(at.length() < 1e-3, "the cube moved to {at}");
}
