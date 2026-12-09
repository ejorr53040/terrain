//! Phantom hands: each tracked hand appears in the cube world as a full
//! hand, true to size, as if the user looked in from behind the scene
//! camera: under the hand's pointer on screen, and the nearer the hand gets
//! to the webcam, the deeper into the scene it reaches, one to one.

use avian3d::prelude::*;
use bevy::prelude::*;
use terrain_hands::{HandState, Handedness, landmark};

use crate::{Grab, Hands, SceneCamera, Screen};

/// The WebXR hand joints a phantom is posed by, in order: the joint names of
/// the WebXR Hand Input spec and of the bundled hand models.
pub mod phantom_joint {
    pub const NAMES: [&str; 25] = [
        "wrist",
        "thumb-metacarpal",
        "thumb-phalanx-proximal",
        "thumb-phalanx-distal",
        "thumb-tip",
        "index-finger-metacarpal",
        "index-finger-phalanx-proximal",
        "index-finger-phalanx-intermediate",
        "index-finger-phalanx-distal",
        "index-finger-tip",
        "middle-finger-metacarpal",
        "middle-finger-phalanx-proximal",
        "middle-finger-phalanx-intermediate",
        "middle-finger-phalanx-distal",
        "middle-finger-tip",
        "ring-finger-metacarpal",
        "ring-finger-phalanx-proximal",
        "ring-finger-phalanx-intermediate",
        "ring-finger-phalanx-distal",
        "ring-finger-tip",
        "pinky-finger-metacarpal",
        "pinky-finger-phalanx-proximal",
        "pinky-finger-phalanx-intermediate",
        "pinky-finger-phalanx-distal",
        "pinky-finger-tip",
    ];

    /// The joints at the ends of the fingers: they have no bone of their own.
    pub const TIPS: [usize; 5] = [4, 9, 14, 19, 24];
}

/// One tracked hand in the cube world.
#[derive(Component, Clone, Debug)]
pub struct PhantomHand {
    /// The hand it follows.
    pub id: u32,
    pub handedness: Handedness,
    /// Palm center in the scene.
    pub palm: Vec3,
    /// Each `phantom_joint::NAMES` joint's pose in the scene, WebXR style:
    /// -Z down its bone toward the fingertip, +Y out of the back of the hand.
    pub joints: [Transform; 25],
}

/// How far from the webcam a hand reaches the cube row until `H` says
/// otherwise (meters): a seated hand resting nearer 0.5 m hovers in front of
/// the cubes, and pushes in to touch them.
pub const PHANTOM_REST_M: f32 = 0.4;

/// A phantom always stays at least this far in front of the scene camera (meters).
const PHANTOM_NEAREST_M: f32 = 0.05;

/// How far from the webcam a hand reaches the cube row; nearer reaches in
/// past it, farther pulls back out of it.
#[derive(Resource)]
pub(crate) struct PhantomReach {
    rest: f32,
    /// `H` was pressed: the next frame's first hand moves out to the cubes.
    recentre: bool,
}

impl Default for PhantomReach {
    fn default() -> Self {
        Self {
            rest: PHANTOM_REST_M,
            recentre: false,
        }
    }
}

/// The capsules a phantom shoves things with: (joint, joint, radius in
/// meters) along each bone of `phantom_joint::NAMES`. Each finger's
/// metacarpal runs from the wrist, so the palm is covered too.
const BONES: [(usize, usize, f32); 24] = [
    (0, 1, 0.012),
    (1, 2, 0.011),
    (2, 3, 0.010),
    (3, 4, 0.009),
    (0, 5, 0.012),
    (5, 6, 0.012),
    (6, 7, 0.009),
    (7, 8, 0.008),
    (8, 9, 0.007),
    (0, 10, 0.012),
    (10, 11, 0.012),
    (11, 12, 0.009),
    (12, 13, 0.008),
    (13, 14, 0.007),
    (0, 15, 0.012),
    (15, 16, 0.012),
    (16, 17, 0.009),
    (17, 18, 0.008),
    (18, 19, 0.007),
    (0, 20, 0.012),
    (20, 21, 0.012),
    (21, 22, 0.008),
    (22, 23, 0.007),
    (23, 24, 0.006),
];

/// A bone this far from where its hand now has it jumps there rather than
/// sweeping through everything between (meters).
const BONE_JUMP_M: f32 = 0.2;

/// One bone of a phantom: a solid capsule that follows its joints and
/// shoves what it meets, as a child of its `PhantomHand`.
#[derive(Component)]
pub(crate) struct PhantomBone {
    /// Which of `BONES`.
    bone: usize,
    /// The capsule's length now; it's rebuilt when the bone's changes.
    length: f32,
}

/// Where bone `bone` of a hand with these joints sits: its middle, turned
/// so its local Y runs along it; and its length.
fn bone_pose(joints: &[Transform; 25], bone: usize) -> (Transform, f32) {
    let (a, b, _) = BONES[bone];
    let (a, b) = (joints[a].translation, joints[b].translation);
    let along = b - a;
    let turn = Quat::from_rotation_arc(Vec3::Y, along.normalize_or(Vec3::Y));
    (
        Transform::from_translation(a.midpoint(b)).with_rotation(turn),
        along.length(),
    )
}

fn bone_body(joints: &[Transform; 25], bone: usize) -> impl Bundle {
    let (at, length) = bone_pose(joints, bone);
    (
        PhantomBone { bone, length },
        RigidBody::Kinematic,
        Collider::capsule(BONES[bone].2, length),
        at,
    )
}

/// Moves each phantom bone to where its hand now has it, by velocity so
/// what it meets is shoved rather than overlapped. A hand holding something
/// by a pinch passes through things, so it doesn't shove what it carries.
pub(crate) fn drive_bones(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    grab: Res<Grab>,
    phantoms: Query<(&PhantomHand, &Children)>,
    mut bones: Query<(
        Entity,
        Has<Sensor>,
        &mut PhantomBone,
        &mut Transform,
        &mut Collider,
        &mut LinearVelocity,
        &mut AngularVelocity,
    )>,
) {
    let dt = time.delta_secs().max(1e-3);
    for (phantom, children) in &phantoms {
        let holding = grab.held.iter().any(|held| held.by(phantom.id));
        for &child in children {
            let Ok((entity, sensor, mut bone, mut at, mut collider, mut linear, mut angular)) =
                bones.get_mut(child)
            else {
                continue;
            };
            if holding && !sensor {
                commands.entity(entity).insert(Sensor);
            } else if !holding && sensor {
                commands.entity(entity).remove::<Sensor>();
            }
            let (target, length) = bone_pose(&phantom.joints, bone.bone);
            if (length - bone.length).abs() > 0.002 {
                bone.length = length;
                *collider = Collider::capsule(BONES[bone.bone].2, length);
            }
            if at.translation.distance(target.translation) > BONE_JUMP_M {
                *at = target;
                linear.0 = Vec3::ZERO;
                angular.0 = Vec3::ZERO;
                continue;
            }
            linear.0 = (target.translation - at.translation) / dt;
            // The short way round to the target's turn.
            let mut turn = target.rotation * at.rotation.inverse();
            if turn.w < 0.0 {
                turn = -turn;
            }
            angular.0 = turn.to_scaled_axis() / dt;
        }
    }
}

/// How far from the wrist to its knuckle a finger's metacarpal joint sits.
/// The tracker has no landmark there; this is where the bundled models have it.
const METACARPAL_AT: f32 = 0.33;

/// Spawns, moves and removes one `PhantomHand` per tracked hand.
pub(crate) fn sync_phantoms(
    mut commands: Commands,
    hands: Res<Hands>,
    keys: Res<ButtonInput<KeyCode>>,
    mut reach: ResMut<PhantomReach>,
    scene_camera: SceneCamera,
    mut phantoms: Query<(Entity, &mut PhantomHand)>,
) {
    if keys.just_pressed(KeyCode::KeyH) {
        reach.recentre = true;
    }
    let Some(frame) = &hands.fresh else {
        return;
    };
    let (Some(screen), Ok((camera, _))) = (Screen::of(&scene_camera), scene_camera.single()) else {
        return;
    };
    let eye = camera.translation;
    if reach.recentre
        && let Some(hand) = frame.hands.first()
    {
        // The cube row is around the point the scene camera looks at.
        reach.rest = hand.position.length();
        reach.recentre = false;
    }
    let phantom_of = |hand: &HandState| {
        let along = screen.sight_line(hand.in_image)?;
        let depth = eye.length() + reach.rest - hand.position.length();
        let palm = eye + along * depth.max(PHANTOM_NEAREST_M);
        let joints = hand.joints.map(|j| palm + (j - hand.position));
        Some(PhantomHand {
            id: hand.id,
            handedness: hand.handedness,
            palm,
            joints: posed(&joints, hand.handedness),
        })
    };
    for (entity, mut phantom) in &mut phantoms {
        match frame.hands.iter().find(|h| h.id == phantom.id) {
            Some(hand) => {
                if let Some(moved) = phantom_of(hand) {
                    *phantom = moved;
                }
            }
            None => commands.entity(entity).despawn(),
        }
    }
    for hand in &frame.hands {
        if phantoms.iter().all(|(_, phantom)| phantom.id != hand.id)
            && let Some(phantom) = phantom_of(hand)
        {
            let bones: Vec<_> = (0..BONES.len())
                .map(|bone| bone_body(&phantom.joints, bone))
                .collect();
            commands
                .spawn((phantom, Transform::IDENTITY, Visibility::default()))
                .with_children(|hand| {
                    for bone in bones {
                        hand.spawn(bone);
                    }
                });
        }
    }
}

/// The 25 WebXR joint poses for the tracker's 21 landmarks.
fn posed(landmarks: &[Vec3; 21], handedness: Handedness) -> [Transform; 25] {
    let wrist = landmarks[landmark::WRIST];
    let mut at = [Vec3::ZERO; 25];
    at[..5].copy_from_slice(&landmarks[..5]);
    for (finger, (knuckle, _)) in landmark::FINGERS.iter().enumerate() {
        let joint = 5 + 5 * finger;
        at[joint] = wrist.lerp(landmarks[*knuckle], METACARPAL_AT);
        at[joint + 1..joint + 5].copy_from_slice(&landmarks[*knuckle..*knuckle + 4]);
    }
    let toward_palm =
        (landmarks[landmark::INDEX_MCP] - wrist).cross(landmarks[landmark::PINKY_MCP] - wrist);
    // ponytail: trusts the tracker's handedness label (right on ~97% of
    // recorded right-hand frames); a wrong label shows the palm as the back.
    let back = match handedness {
        Handedness::Right => -toward_palm,
        Handedness::Left => toward_palm,
    };
    // The thumb's joints face sideways: their +Y points away from the
    // fingers, as the bundled models have it.
    let thumbward = landmarks[landmark::INDEX_MCP] - landmarks[landmark::PINKY_MCP];
    std::array::from_fn(|i| {
        let (from, to) = if i == 0 {
            (at[0], at[11])
        } else if phantom_joint::TIPS.contains(&i) {
            (at[i - 1], at[i])
        } else {
            (at[i], at[i + 1])
        };
        let z = (from - to).normalize_or(Vec3::Y);
        let up = if (1..5).contains(&i) { thumbward } else { back };
        let y = up
            .reject_from_normalized(z)
            .normalize_or(z.any_orthonormal_vector());
        Transform::from_translation(at[i]).with_rotation(Quat::from_mat3(&Mat3::from_cols(
            y.cross(z),
            y,
            z,
        )))
    })
}

/// Draws each phantom with the bundled WebXR hand model (MIT, see
/// `assets/hands/LICENSE.md`), its joints posed from the `PhantomHand`.
pub struct PhantomLookPlugin;

impl Plugin for PhantomLookPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (dress_new_phantoms, pose_models).chain());
    }
}

fn dress_new_phantoms(
    mut commands: Commands,
    assets: Res<AssetServer>,
    new: Query<(Entity, &PhantomHand), Added<PhantomHand>>,
) {
    for (entity, phantom) in &new {
        let model = match phantom.handedness {
            Handedness::Left => "hands/left.glb",
            Handedness::Right => "hands/right.glb",
        };
        commands.entity(entity).with_child(WorldAssetRoot(
            assets.load(GltfAssetLabel::Scene(0).from_asset(model)),
        ));
    }
}

/// The model's joints sit flat under its armature, which sits at the
/// phantom's origin, so each joint takes its scene pose as is.
fn pose_models(
    phantoms: Query<(Entity, &PhantomHand)>,
    children: Query<&Children>,
    mut joints: Query<(&Name, &mut Transform), Without<PhantomHand>>,
) {
    for (entity, phantom) in &phantoms {
        for descendant in children.iter_descendants(entity) {
            let Ok((name, mut transform)) = joints.get_mut(descendant) else {
                continue;
            };
            if let Some(i) = phantom_joint::NAMES
                .iter()
                .position(|n| *n == name.as_str())
            {
                *transform = phantom.joints[i];
            }
        }
    }
}
