//! Ctrl + = and Ctrl + - (what three and four tucked fingers send, through
//! terrain-desktop) zoom the cube world's view in and out.

use crate::support::*;
use bevy::prelude::*;

fn camera(h: &mut Harness) -> Transform {
    let world = h.app.world_mut();
    let mut cameras = world.query_filtered::<&Transform, With<Camera3d>>();
    *cameras.single(world).unwrap()
}

#[test]
fn equals_zooms_in_and_minus_zooms_back_out() {
    let mut h = Harness::with_cubes(hold(&[], 4), &[Vec3::ZERO]);
    h.run(1);
    let start = camera(&mut h).translation.length();
    h.press(KeyCode::Equal);
    let nearer = camera(&mut h).translation.length();
    assert!(nearer < start * 0.95, "{start} -> {nearer}");
    h.press(KeyCode::Minus);
    let back = camera(&mut h).translation.length();
    assert!((back - start).abs() < 1e-3, "{start} -> {back}");
}

#[test]
fn zoom_stops_short_of_the_scene_and_keeps_looking_at_it() {
    let mut h = Harness::with_cubes(hold(&[], 4), &[Vec3::ZERO]);
    for _ in 0..100 {
        h.press(KeyCode::Equal);
    }
    let t = camera(&mut h);
    assert!(t.translation.length() > 0.2, "{}", t.translation.length());
    assert!(t.forward().dot(-t.translation.normalize()) > 0.999);
}
