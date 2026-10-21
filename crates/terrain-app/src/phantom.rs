//! Phantom hands: each tracked hand appears in the cube world as a full
//! hand, true to size, moving one to one with the real one, as if the user
//! were reaching in.

use bevy::prelude::*;
use terrain_hands::{HandState, Handedness, landmark};

use crate::Hands;

/// The point in front of the camera (the user's level frame, meters) that
/// puts a hand at `PHANTOM_ANCHOR`; `H` moves it to wherever the hand is.
pub const PHANTOM_HOME: Vec3 = Vec3::new(0.0, 0.0, 0.6);

/// Where a hand at `PHANTOM_HOME` appears in the scene: just in front of the
/// starting row of cubes, so reaching forward reaches them.
pub const PHANTOM_ANCHOR: Vec3 = Vec3::new(0.0, 0.05, 0.15);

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
    /// Each `phantom_joint::NAMES` joint's pose in the scene, WebXR style:
    /// -Z down its bone toward the fingertip, +Y out of the back of the hand.
    pub joints: [Transform; 25],
}

/// The real-world point phantoms are placed relative to; see `PHANTOM_HOME`.
#[derive(Resource)]
pub(crate) struct PhantomHome {
    at: Vec3,
    /// `H` was pressed: the next frame's first hand becomes home.
    recentre: bool,
}

impl Default for PhantomHome {
    fn default() -> Self {
        Self {
            at: PHANTOM_HOME,
            recentre: false,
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
    mut home: ResMut<PhantomHome>,
    mut phantoms: Query<(Entity, &mut PhantomHand)>,
) {
    if keys.just_pressed(KeyCode::KeyH) {
        home.recentre = true;
    }
    let Some(frame) = &hands.fresh else {
        return;
    };
    if home.recentre
        && let Some(hand) = frame.hands.first()
    {
        home.at = hand.position;
        home.recentre = false;
    }
    for (entity, mut phantom) in &mut phantoms {
        match frame.hands.iter().find(|h| h.id == phantom.id) {
            Some(hand) => *phantom = phantom_of(hand, home.at),
            None => commands.entity(entity).despawn(),
        }
    }
    for hand in &frame.hands {
        if phantoms.iter().all(|(_, phantom)| phantom.id != hand.id) {
            commands.spawn((
                phantom_of(hand, home.at),
                Transform::IDENTITY,
                Visibility::default(),
            ));
        }
    }
}

fn phantom_of(hand: &HandState, home: Vec3) -> PhantomHand {
    let joints = hand.joints.map(|j| PHANTOM_ANCHOR + (j - home));
    PhantomHand {
        id: hand.id,
        handedness: hand.handedness,
        joints: posed(&joints, hand.handedness),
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
