//! terrain: a row of cubes you move with your hands, one in each.
//!
//! Hands come from the webcam (`--camera <device>`, default `/dev/video0`),
//! or from a recorded fixture with `--replay <fixture.json>` (looped; the
//! webcam then only feeds the preview).
//!
//! `C` calibrates the camera; the result is kept in `calibration.json` in
//! terrain's config directory (`$XDG_CONFIG_HOME/terrain`, else
//! `~/.config/terrain`) and loaded at start. `R` puts the cubes back, `G`
//! toggles gravity and `V` the webcam preview. The notch at the top has the
//! same four as buttons: rest a hand (or the mouse) there to open it, `O` to pin it.

use bevy::prelude::*;
use terrain_app::{
    Arena, CUBE_STARTS, CursorPlugin, GrabPlugin, Grabbable, Material, Materials, OverlayPlugin,
    PreviewPlugin, SCENE_CAMERA_AT, Shape,
};
use terrain_hands::{CameraModel, HandSource, LiveTracker, ReplaySource, capture};

fn main() -> AppExit {
    terrain_hands::capture::watch_if_asked();
    let args: Vec<String> = std::env::args().collect();
    let option = |name: &str| {
        args.iter().position(|a| a == name).map(|i| {
            args.get(i + 1)
                .unwrap_or_else(|| panic!("{name} needs a value"))
                .clone()
        })
    };
    let device = option("--camera").unwrap_or_else(|| capture::DEFAULT_DEVICE.to_string());
    let tracking = LiveTracker::start(&device);
    let replay = option("--replay");
    let source: Box<dyn HandSource> = match (replay.clone(), &tracking) {
        (Some(fixture), _) => Box::new(
            ReplaySource::from_json_file(&fixture)
                .unwrap_or_else(|e| panic!("can't load replay fixture {fixture}: {e}"))
                .looping(),
        ),
        (None, Ok(tracker)) => Box::new(tracker.hand_source()),
        // No webcam: the overlay says why, and no hands ever arrive.
        (None, Err(_)) => Box::new(ReplaySource::new(Vec::new())),
    };

    let mut grab = GrabPlugin::new(source);
    // A replay was recorded through its own camera: the saved calibration
    // doesn't apply to it, and calibrating on it mustn't overwrite that.
    if replay.is_none()
        && let Some(path) = CameraModel::saved_path()
    {
        grab = grab
            .with_camera(CameraModel::saved())
            .saving_calibration_to(path);
    }

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "terrain".into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(grab)
        .add_plugins((CursorPlugin, PreviewPlugin::new(tracking), OverlayPlugin))
        .add_systems(Startup, spawn_scene)
        .add_systems(Update, (draw_box, paint_shapes, mesh_shapes))
        .run()
}

/// The Arena's walls, as an outline.
fn draw_box(mut gizmos: Gizmos, arena: Res<Arena>) {
    gizmos.cube(
        Transform::from_translation((arena.min + arena.max) / 2.0)
            .with_scale(arena.max - arena.min),
        Color::srgba(0.7, 0.85, 1.0, 0.6),
    );
}

/// Colours each shape by its material, again when it or the presets change.
fn paint_shapes(
    mut commands: Commands,
    presets: Res<Materials>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    shapes: Query<(Entity, Ref<Material>), With<Grabbable>>,
) {
    for (entity, material) in &shapes {
        if let Some(p) = presets.presets.get(material.0)
            && (material.is_changed() || presets.is_changed())
        {
            commands
                .entity(entity)
                .insert(MeshMaterial3d(materials.add(p.color)));
        }
    }
}

/// Draws each shape from its parameters, again whenever they change.
fn mesh_shapes(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    shapes: Query<(Entity, &Shape), Changed<Shape>>,
) {
    for (entity, shape) in &shapes {
        commands
            .entity(entity)
            .insert(Mesh3d(meshes.add(shape.mesh())));
    }
}

fn spawn_scene(mut commands: Commands) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_translation(SCENE_CAMERA_AT).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 8_000.0,
            ..default()
        },
        Transform::from_xyz(1.0, 2.0, 1.5).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    // A row of cubes, one of each material.
    for (i, at) in CUBE_STARTS.into_iter().enumerate() {
        commands.spawn((Material(i), Transform::from_translation(at), Grabbable));
    }
}
