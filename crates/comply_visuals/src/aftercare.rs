use bevy::app::AppExit;
use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::message::MessageWriter;
use bevy::ecs::query::{Changed, With};
use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::input::ButtonInput;
use bevy::input::keyboard::KeyCode;
use bevy::light::DirectionalLight;
use bevy::math::Vec3;
use bevy::math::primitives::Plane3d;
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::time::Time;
use bevy::transform::components::Transform;
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    RequestSessionTransition, SessionState, UnreliableRealityState, format_mm_ss,
};
use comply_dsp::{ChamberSfxEvent, ChamberSfxKind};
use comply_media::MediaSessionHandle;
use comply_safety::SessionDefaults;
use comply_xr::XrInputSnapshot;
use tracing::info;

/// Warm, bright morning-daylight sky color for `SessionState::AftercareRoom`.
pub const AFTERCARE_CLEAR_COLOR: Color = Color::srgb(0.86, 0.90, 0.94);

/// Marker for all 3D and UI entities belonging to `SessionState::AftercareRoom`.
#[derive(Component, Debug, Clone, Copy)]
pub struct AftercareRoomEntity;

/// Interactive actions available in the Aftercare grounding room.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum AftercareAction {
    ConfirmAwareness,
    ReturnToLobby,
    ExitApp,
}

#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum AftercareLabel {
    BreathPrompt,
    AwarenessStatus,
}

/// Tracks the optional post-session grounding breath & awareness check in `AftercareRoom`.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct AftercareGroundingState {
    pub elapsed_secs: f32,
    pub awareness_confirmed: bool,
}

impl AftercareGroundingState {
    /// Slow, non-flashing 10-second grounding breath cycle (4s inhale / 6s exhale).
    pub fn breath_prompt(&self) -> &'static str {
        let cycle = self.elapsed_secs % 10.0;
        if cycle < 4.0 {
            "Grounding Breath: Inhale slowly and deeply through your nose (4s)..."
        } else {
            "Grounding Breath: Exhale gently, wiggle your fingers, and feel your surroundings (6s)..."
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn enter_aftercare_room(
    mut commands: Commands,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut grounding: ResMut<AftercareGroundingState>,
    mut sfx_writer: Option<MessageWriter<ChamberSfxEvent>>,
    media_session: Option<Res<MediaSessionHandle>>,
    session_defaults: Option<Res<SessionDefaults>>,
    reality: Option<Res<UnreliableRealityState>>,
) {
    grounding.elapsed_secs = 0.0;
    grounding.awareness_confirmed = false;

    if let Some(writer) = sfx_writer.as_mut() {
        writer.write(ChamberSfxEvent::new(ChamberSfxKind::AftercareChime));
    }

    if let Some(clear) = clear_color.as_mut() {
        clear.0 = AFTERCARE_CLEAR_COLOR;
    }

    // Warm sunlit static daylight studio environment.
    if let (Some(meshes), Some(materials)) = (meshes.as_deref_mut(), materials.as_deref_mut()) {
        commands.spawn((
            AftercareRoomEntity,
            Mesh3d(meshes.add(Plane3d::default().mesh().size(18.0, 18.0))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(0.84, 0.80, 0.74),
                perceptual_roughness: 0.90,
                metallic: 0.0,
                ..Default::default()
            })),
            Transform::from_xyz(0.0, 0.0, 0.0),
        ));
    }

    commands.spawn((
        AftercareRoomEntity,
        DirectionalLight {
            color: Color::srgb(1.0, 0.96, 0.88),
            illuminance: 13_500.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(3.0, 6.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let media_name = media_session
        .and_then(|m| m.path.clone())
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "Completed Session".to_string());
    let mode_label = session_defaults
        .as_deref()
        .map(|d| format!("{:?}", d.conditioning_mode))
        .unwrap_or_else(|| "Standard".to_string());
    let drift_used = session_defaults
        .as_deref()
        .is_some_and(|d| d.unreliable_reality.is_active());
    let true_duration = reality
        .as_deref()
        .map(|r| format_mm_ss(r.true_elapsed_secs))
        .unwrap_or_else(|| "00:00".to_string());
    let grounding_note = if drift_used {
        format!(
            "Restraints released and visor retracted. Media: {media_name} ({mode_label}). All in-chamber reality drift effects have ended — true elapsed session time: {true_duration}. Take your time returning to full awareness."
        )
    } else {
        format!(
            "Restraints released and visor retracted. Media: {media_name} ({mode_label}, elapsed {true_duration}). Take your time returning to full awareness."
        )
    };

    let root = commands
        .spawn((
            AftercareRoomEntity,
            GlobalZIndex(100),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    let card = commands
        .spawn((
            AftercareRoomEntity,
            ChildOf(root),
            Node {
                width: Val::Px(640.0),
                max_width: Val::Percent(92.0),
                padding: UiRect::all(Val::Px(28.0)),
                row_gap: Val::Px(14.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.97, 0.96, 0.93, 0.96)),
            BorderColor::all(Color::srgb(0.45, 0.62, 0.54)),
        ))
        .id();

    commands.spawn((
        AftercareRoomEntity,
        ChildOf(card),
        Text::new("SESSION COMPLETE — AWAKENING & AFTERCARE"),
        TextFont {
            font_size: FontSize::Px(22.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.12, 0.22, 0.18)),
    ));

    commands.spawn((
        AftercareRoomEntity,
        ChildOf(card),
        Text::new(grounding_note),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.20, 0.25, 0.24)),
    ));

    commands.spawn((
        AftercareRoomEntity,
        ChildOf(card),
        AftercareLabel::BreathPrompt,
        Text::new(grounding.breath_prompt()),
        TextFont {
            font_size: FontSize::Px(15.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.14, 0.42, 0.36)),
    ));

    let awareness_btn = commands
        .spawn((
            AftercareRoomEntity,
            ChildOf(card),
            Button,
            AftercareAction::ConfirmAwareness,
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(11.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.22, 0.52, 0.44)),
        ))
        .id();
    commands.spawn((
        AftercareRoomEntity,
        ChildOf(awareness_btn),
        AftercareLabel::AwarenessStatus,
        Text::new("Tap Both Triggers, [Space], or Click to Confirm Awareness"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));

    let actions_row = commands
        .spawn((
            AftercareRoomEntity,
            ChildOf(card),
            Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(12.0),
                margin: UiRect::top(Val::Px(6.0)),
                justify_content: JustifyContent::Center,
                flex_direction: FlexDirection::Row,
                ..Default::default()
            },
        ))
        .id();

    let lobby_btn = commands
        .spawn((
            AftercareRoomEntity,
            ChildOf(actions_row),
            Button,
            AftercareAction::ReturnToLobby,
            Node {
                padding: UiRect::axes(Val::Px(20.0), Val::Px(11.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.18, 0.40, 0.56)),
        ))
        .id();
    commands.spawn((
        AftercareRoomEntity,
        ChildOf(lobby_btn),
        Text::new("Return to Intake Lobby [L]"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));

    let exit_btn = commands
        .spawn((
            AftercareRoomEntity,
            ChildOf(actions_row),
            Button,
            AftercareAction::ExitApp,
            Node {
                padding: UiRect::axes(Val::Px(20.0), Val::Px(11.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgb(0.46, 0.30, 0.28)),
        ))
        .id();
    commands.spawn((
        AftercareRoomEntity,
        ChildOf(exit_btn),
        Text::new("Exit Application"),
        TextFont {
            font_size: FontSize::Px(14.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));

    info!(target: "comply::visuals", "Entered warm daylight AftercareRoom");
}

#[allow(clippy::too_many_arguments)]
pub fn update_aftercare_room(
    time: Option<Res<Time>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    xr_input: Option<Res<XrInputSnapshot>>,
    mut grounding: ResMut<AftercareGroundingState>,
    mut interactions: Query<
        (&Interaction, &AftercareAction, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut labels: Query<(&AftercareLabel, &mut Text)>,
    mut transition_writer: MessageWriter<RequestSessionTransition>,
    mut exit_writer: MessageWriter<AppExit>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(0.0)
        .clamp(0.0, 0.1);
    grounding.elapsed_secs += dt;

    // Hands-on VR awareness check: tapping both triggers confirms grounding immediately.
    if xr_input.is_some_and(|xr| xr.left.trigger_pressed && xr.right.trigger_pressed) {
        grounding.awareness_confirmed = true;
    }

    if let Some(k) = keys.as_ref() {
        if k.just_pressed(KeyCode::KeyL) {
            transition_writer.write(RequestSessionTransition::to(SessionState::IntakeLobby));
            return;
        }
        if k.just_pressed(KeyCode::Space) || k.just_pressed(KeyCode::Enter) {
            grounding.awareness_confirmed = true;
        }
    }

    for (interaction, action, mut bg) in &mut interactions {
        match *interaction {
            Interaction::Pressed => match action {
                AftercareAction::ConfirmAwareness => {
                    grounding.awareness_confirmed = true;
                    bg.0 = Color::srgb(0.20, 0.62, 0.50);
                }
                AftercareAction::ReturnToLobby => {
                    bg.0 = Color::srgb(0.24, 0.52, 0.72);
                    transition_writer
                        .write(RequestSessionTransition::to(SessionState::IntakeLobby));
                }
                AftercareAction::ExitApp => {
                    bg.0 = Color::srgb(0.62, 0.38, 0.34);
                    exit_writer.write(AppExit::Success);
                }
            },
            Interaction::Hovered => {
                bg.0 = match action {
                    AftercareAction::ConfirmAwareness => Color::srgb(0.28, 0.62, 0.52),
                    AftercareAction::ReturnToLobby => Color::srgb(0.24, 0.50, 0.68),
                    AftercareAction::ExitApp => Color::srgb(0.56, 0.36, 0.34),
                };
            }
            Interaction::None => {
                bg.0 = match action {
                    AftercareAction::ConfirmAwareness => Color::srgb(0.22, 0.52, 0.44),
                    AftercareAction::ReturnToLobby => Color::srgb(0.18, 0.40, 0.56),
                    AftercareAction::ExitApp => Color::srgb(0.46, 0.30, 0.28),
                };
            }
        }
    }

    for (tag, mut text) in &mut labels {
        let desired = match tag {
            AftercareLabel::BreathPrompt => grounding.breath_prompt(),
            AftercareLabel::AwarenessStatus => {
                if grounding.awareness_confirmed {
                    "[OK] Awareness Confirmed — Welcome Back"
                } else {
                    "Tap Both Triggers, [Space], or Click to Confirm Awareness"
                }
            }
        };
        if text.0 != desired {
            text.0 = desired.to_string();
        }
    }
}

pub fn exit_aftercare_room(
    mut commands: Commands,
    entities: Query<Entity, With<AftercareRoomEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
    info!(target: "comply::visuals", "Exited AftercareRoom");
}
