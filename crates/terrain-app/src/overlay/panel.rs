//! The notch: a pill at the top centre of the view that opens into four big
//! buttons (gravity, calibrate, reset, preview) a hand can tap. Its buttons
//! only write the resources the keys write, so they behave exactly as the keys do.

use crate::{OverlayArea, OverlayOpen, OverlayPointer, PhysicsSettings, Requests};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{
    EguiContexts, EguiInput, EguiPlugin, EguiPreUpdateSet, EguiPrimaryContextPass,
    PrimaryEguiContext, egui,
};

pub struct OverlayPlugin;

impl Plugin for OverlayPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(EguiPlugin::default())
            .add_systems(Update, toggle)
            .add_systems(
                PreUpdate,
                feed_pointer
                    .after(EguiPreUpdateSet::ProcessInput)
                    .before(EguiPreUpdateSet::BeginPass),
            )
            .add_systems(EguiPrimaryContextPass, show);
    }
}

/// The brand's dark theme (ejorr tokens.css).
const TEXT: egui::Color32 = egui::Color32::from_rgb(0xEE, 0xF1, 0xF8);
const DIM: egui::Color32 = egui::Color32::from_rgb(0xA3, 0xA8, 0xB8);
/// DeepSeek blue, the one accent.
const FILL: egui::Color32 = egui::Color32::from_rgb(0x6F, 0x88, 0xFF);
/// Glass: egui has no blur, so a little more opaque than the web's 0.45.
const GLASS: egui::Color32 = egui::Color32::from_rgba_premultiplied(8, 10, 16, 200);
const GLASS_EDGE: egui::Color32 = egui::Color32::from_rgba_premultiplied(51, 51, 51, 51);
const BUTTON: egui::Color32 = egui::Color32::from_rgb(0x17, 0x1B, 0x28);

const OUTFIT: &str = "outfit";

/// `O` shows or hides the notch; `G` does what its gravity button does.
fn toggle(
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<OverlayOpen>,
    mut physics: ResMut<PhysicsSettings>,
) {
    if keys.just_pressed(KeyCode::KeyO) {
        open.toggle();
    }
    if keys.just_pressed(KeyCode::KeyG) {
        physics.gravity_on = !physics.gravity_on;
    }
}

/// Hands the Overlay pointer to egui as mouse events, only when it changes,
/// so a real mouse still works alongside it.
fn feed_pointer(
    pointer: Res<OverlayPointer>,
    mut last: Local<OverlayPointer>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut input: Query<&mut EguiInput, With<PrimaryEguiContext>>,
) {
    if *pointer == *last {
        return;
    }
    let (Ok(window), Ok(mut input)) = (window.single(), input.single_mut()) else {
        return;
    };
    input
        .0
        .events
        .extend(pointer.egui_events(&last, window.size()));
    *last = pointer.clone();
}

/// Outfit for the title, Fragment Mono for everything else.
fn brand_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        OUTFIT.into(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/Outfit-Medium.ttf")).into(),
    );
    fonts.font_data.insert(
        "fragment".into(),
        egui::FontData::from_static(include_bytes!(
            "../../assets/fonts/FragmentMono-Regular.ttf"
        ))
        .into(),
    );
    fonts
        .families
        .insert(egui::FontFamily::Name(OUTFIT.into()), vec![OUTFIT.into()]);
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "fragment".into());
    }
    ctx.set_fonts(fonts);
}

/// The notch's four buttons, each big enough to hit with a hand cursor.
pub fn notch_buttons(ui: &mut egui::Ui, physics: &mut PhysicsSettings, requests: &mut Requests) {
    let button = |label: &str, key: &str, on: bool| {
        let text = egui::RichText::new(format!("{label}\n{key}"))
            .size(18.0)
            .color(if on { egui::Color32::BLACK } else { TEXT });
        egui::Button::new(text)
            .min_size(egui::vec2(132.0, 72.0))
            .corner_radius(36.0)
            .fill(if on { FILL } else { BUTTON })
            .stroke(egui::Stroke::new(1.5, FILL))
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let gravity = if physics.gravity_on {
            "gravity on"
        } else {
            "gravity off"
        };
        if ui.add(button(gravity, "G", physics.gravity_on)).clicked() {
            physics.gravity_on = !physics.gravity_on;
        }
        requests.calibrate |= ui.add(button("calibrate", "C", false)).clicked();
        requests.reset |= ui.add(button("reset", "R", false)).clicked();
        requests.preview |= ui.add(button("preview", "V", false)).clicked();
    });
}

fn show(
    mut contexts: EguiContexts,
    mut fonts_set: Local<bool>,
    open: Res<OverlayOpen>,
    mut requests: ResMut<Requests>,
    mut physics: ResMut<PhysicsSettings>,
    mut area: ResMut<OverlayArea>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !std::mem::replace(&mut *fonts_set, true) {
        brand_fonts(ctx);
    }
    let shown = egui::Area::new("notch".into())
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 8.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(GLASS)
                .stroke(egui::Stroke::new(1.0, GLASS_EDGE))
                .corner_radius(if open.open { 44 } else { 255 })
                .inner_margin(if open.open {
                    egui::Margin::same(14)
                } else {
                    egui::Margin::symmetric(28, 6)
                })
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("terrain")
                                .family(egui::FontFamily::Name(OUTFIT.into()))
                                .size(18.0)
                                .color(if open.open { DIM } else { TEXT }),
                        );
                        if open.open {
                            // Edited on a copy, so the settings only count as changed when they are.
                            let mut p = physics.clone();
                            notch_buttons(ui, &mut p, &mut requests);
                            if p != *physics {
                                *physics = p;
                            }
                        }
                    });
                });
        });
    // As fractions of the window, the units hand cursors are in.
    let screen = ctx.content_rect().size();
    let r = shown.response.rect;
    let drawn = Some(Rect::new(
        r.min.x / screen.x,
        r.min.y / screen.y,
        r.max.x / screen.x,
        r.max.y / screen.y,
    ));
    if area.0 != drawn {
        area.0 = drawn;
    }
    Ok(())
}
