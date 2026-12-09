//! The notch: a black tab hanging from the top centre of the view that opens into four big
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
/// The notch is black, like the hardware notch it hangs from.
const NOTCH: egui::Color32 = egui::Color32::BLACK;
const HOVER: egui::Color32 = egui::Color32::from_rgb(0x17, 0x1B, 0x28);
/// A button's size: big enough for a hand cursor.
const BUTTON_SIZE: egui::Vec2 = egui::vec2(72.0, 56.0);

const OUTFIT: &str = "outfit";

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut open: ResMut<OverlayOpen>) {
    if keys.just_pressed(KeyCode::KeyO) {
        open.toggle();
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

/// The notch's four buttons, each big enough to hit with a hand cursor;
/// `gravity_on` lights the gravity one blue.
pub fn notch_buttons(ui: &mut egui::Ui, gravity_on: bool, requests: &mut Requests) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        notch_row(ui, gravity_on, requests);
    });
}

fn notch_row(ui: &mut egui::Ui, gravity_on: bool, requests: &mut Requests) {
    // An icon (egui's bundled emoji font) over a small label; `on` lights a dot.
    let mut button = |icon: &str, label: &str, key: &str, on: bool| {
        let (rect, response) = ui.allocate_exact_size(BUTTON_SIZE, egui::Sense::click());
        let p = ui.painter();
        if response.hovered() {
            p.rect_filled(rect, 14.0, HOVER);
        }
        let icon_at = rect.center_top() + egui::vec2(0.0, 20.0);
        p.text(
            icon_at,
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(20.0),
            if on { FILL } else { TEXT },
        );
        p.text(
            rect.center_bottom() - egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.0),
            DIM,
        );
        if on {
            p.circle_filled(icon_at + egui::vec2(16.0, -6.0), 3.0, FILL);
        }
        response.on_hover_text(key).clicked()
    };
    let gravity = button("⬇", "gravity", "G", gravity_on);
    let calibrate = button("🎯", "calibrate", "C", false);
    let reset = button("🔄", "reset", "R", false);
    let preview = button("📷", "preview", "V", false);
    requests.gravity |= gravity;
    requests.calibrate |= calibrate;
    requests.reset |= reset;
    requests.preview |= preview;
}

fn show(
    mut contexts: EguiContexts,
    mut fonts_set: Local<bool>,
    open: Res<OverlayOpen>,
    mut requests: ResMut<Requests>,
    physics: Res<PhysicsSettings>,
    mut area: ResMut<OverlayArea>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    // New fonts only take effect next pass, and drawing with an unbound family panics.
    if !std::mem::replace(&mut *fonts_set, true) {
        brand_fonts(ctx);
        return Ok(());
    }
    let shown = egui::Area::new("notch".into())
        // Flush with the top edge: square on top, rounded below.
        .anchor(egui::Align2::CENTER_TOP, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            let round = if open.open { 22 } else { 14 };
            egui::Frame::new()
                .fill(NOTCH)
                .corner_radius(egui::CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: round,
                    se: round,
                })
                .inner_margin(if open.open {
                    egui::Margin {
                        left: 12,
                        right: 12,
                        top: 6,
                        bottom: 8,
                    }
                } else {
                    egui::Margin {
                        left: 24,
                        right: 24,
                        top: 4,
                        bottom: 6,
                    }
                })
                .show(ui, |ui| {
                    if open.open {
                        notch_buttons(ui, physics.gravity_on, &mut requests);
                    } else {
                        ui.label(
                            egui::RichText::new("terrain")
                                .family(egui::FontFamily::Name(OUTFIT.into()))
                                .size(15.0)
                                .color(TEXT),
                        );
                    }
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
