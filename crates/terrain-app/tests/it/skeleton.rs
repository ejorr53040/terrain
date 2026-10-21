//! A tracked hand carries its whole skeleton, in the same level, metric
//! space as its palm position.

use std::f32::consts::FRAC_PI_4;

use crate::support::*;
use bevy::prelude::*;
use terrain_hands::{CameraModel, HandFrame, HandStateEstimator};

fn assert_joints_near(actual: &[Vec3; 21], expected: &[Vec3; 21]) {
    for (i, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert!(a.abs_diff_eq(*e, 2e-3), "joint {i}: expected {e}, got {a}");
    }
}

#[test]
fn a_tracked_hand_has_its_joints_where_the_real_hand_has_them() {
    let poses = [
        Pose::open(Vec3::new(0.0, 0.0, 0.5)),
        Pose::pinched(Vec3::new(0.15, -0.1, 0.8)),
        Pose::open(Vec3::new(-0.1, 0.05, 0.4)).rotated(Quat::from_rotation_y(FRAC_PI_4)),
    ];
    for pose in poses {
        let mut estimator = HandStateEstimator::new(CameraModel::default());
        let state = estimator.update(&frame(&[pose])).hands[0];
        assert_joints_near(&state.joints, &pose.joints());
    }
}

#[test]
fn joints_are_level_when_the_camera_is_pitched() {
    let pitch = 15.0_f32;
    let seen_by = TestCamera {
        pitch_deg: pitch,
        ..default()
    };
    let camera = CameraModel {
        tilt: Quat::from_rotation_x(-pitch.to_radians()),
        ..default()
    };
    let pose = Pose::open(Vec3::new(0.05, 0.1, 0.6));
    let state = HandStateEstimator::new(camera)
        .update(&seen_by.frame(&[pose]))
        .hands[0];
    assert_joints_near(&state.joints, &pose.joints());
}

/// A real recorded drag: the skeleton keeps the hand's size from frame to
/// frame rather than stretching with depth noise.
#[test]
fn a_real_hands_bones_keep_their_length() {
    // The desktop crate's recorded clips are the only real multi-frame
    // recordings in the repo.
    let clip = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../terrain-desktop/tests/clips/drag/frames.json"
    );
    let frames: Vec<HandFrame> =
        serde_json::from_str(&std::fs::read_to_string(clip).unwrap()).unwrap();
    let mut estimator = HandStateEstimator::new(CameraModel::default());
    // Wrist to middle knuckle: the palm's length.
    let mut lengths = Vec::new();
    for frame in &frames {
        for hand in estimator.update(frame).hands {
            lengths.push(hand.joints[0].distance(hand.joints[9]));
        }
    }
    assert!(lengths.len() > 100, "only {} hands", lengths.len());
    let (min, max) = lengths
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &l| (lo.min(l), hi.max(l)));
    assert!(
        (0.06..0.12).contains(&min) && max - min < 0.01,
        "palm {min}..{max} m"
    );
}
