//! Phantom hands: each tracked hand appears in the cube world as a full
//! hand, true to size, moving one to one with the real one.

use crate::support::*;
use bevy::prelude::*;
use terrain_app::{PHANTOM_ANCHOR, PHANTOM_HOME, PhantomHand, phantom_joint};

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

/// Where the cube world puts a point of the real hand (user's level frame).
fn in_world(real: Vec3) -> Vec3 {
    PHANTOM_ANCHOR + (real - PHANTOM_HOME)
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

fn assert_phantom_matches(phantom: &PhantomHand, pose: Pose) {
    let real = pose.joints();
    for (landmark, joint) in SHARED {
        let at = phantom.joints[joint].translation;
        let want = in_world(real[landmark]);
        assert!(
            at.abs_diff_eq(want, 2e-3),
            "{}: expected {want}, got {at}",
            phantom_joint::NAMES[joint]
        );
    }
}

#[test]
fn a_tracked_hand_appears_in_the_cube_world_true_to_size() {
    let pose = Pose::open(PHANTOM_HOME + Vec3::new(0.1, -0.05, 0.0));
    let mut h = Harness::with_cubes(hold(&[pose], SETTLE), &[Vec3::ZERO]);
    h.run_all();
    assert_phantom_matches(&only_phantom(&mut h), pose);
}

#[test]
fn the_phantom_follows_the_hand_one_to_one() {
    let start = Pose::pinched(PHANTOM_HOME);
    let moved =
        Pose::open(PHANTOM_HOME + Vec3::new(-0.15, 0.1, -0.2)).rotated(Quat::from_rotation_z(0.6));
    let mut h = Harness::with_cubes(
        [hold(&[start], SETTLE), hold(&[moved], SETTLE)].concat(),
        &[Vec3::ZERO],
    );
    h.run_all();
    assert_phantom_matches(&only_phantom(&mut h), moved);
}

#[test]
fn each_hand_has_its_own_phantom_and_it_leaves_with_the_hand() {
    let left = Pose::open(PHANTOM_HOME + Vec3::new(-0.2, 0.0, 0.0)).left();
    let right = Pose::open(PHANTOM_HOME + Vec3::new(0.2, 0.0, 0.0));
    let mut h = Harness::with_cubes(
        [hold(&[left, right], SETTLE), hold(&[right], SETTLE)].concat(),
        &[Vec3::ZERO],
    );
    h.run(SETTLE);
    assert_eq!(phantoms(&mut h).len(), 2);
    h.run_all();
    assert_phantom_matches(&only_phantom(&mut h), right);
}

#[test]
fn finger_joints_point_down_the_finger_with_the_back_of_the_hand_up() {
    // An open right hand, palm to the camera: in the cube world its palm
    // faces into the scene and its back faces the viewer.
    let pose = Pose::open(PHANTOM_HOME);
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
fn h_makes_where_the_hand_is_now_the_middle_of_the_cube_world() {
    let far = Vec3::new(0.3, 0.2, 1.4);
    let mut h = Harness::with_cubes(hold(&[Pose::open(far)], 2 * SETTLE), &[Vec3::ZERO]);
    h.run(SETTLE);
    h.press(KeyCode::KeyH);
    h.run_all();
    let phantom = only_phantom(&mut h);
    let palm = phantom.joints[0]
        .translation
        .lerp(phantom.joints[11].translation, 0.5);
    let real = Pose::open(far).joints();
    let real_palm = real[0].lerp(real[9], 0.5);
    assert!(
        palm.abs_diff_eq(PHANTOM_ANCHOR + (real_palm - far), 2e-3),
        "palm at {palm}"
    );
}
