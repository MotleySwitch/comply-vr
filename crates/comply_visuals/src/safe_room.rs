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
use bevy::light::{DirectionalLight, PointLight};
use bevy::math::Vec3;
use bevy::math::primitives::Plane3d;
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::transform::components::Transform;
use bevy::ui::widget::{Button, Text};
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, Interaction,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{RequestSessionTransition, SessionState};
use comply_safety::SafewordInputState;
use tracing::info;

/// Marker on the always-reachable top-right out-of-fiction Emergency Safeword button (`FEAT-47`).
#[derive(Component, Debug, Clone, Copy)]
pub struct EmergencySafewordButton;

/// Spawns an always-clickable out-of-fiction Emergency Safeword button (`Shift+Bksp` / Double-Tap `Bksp`)
/// visible during active conditioning/lock-in states so desktop & web users never depend on `[Esc]`.
pub fn spawn_emergency_safeword_button(
    mut commands: Commands,
    existing: Query<Entity, With<EmergencySafewordButton>>,
) {
    if !existing.is_empty() {
        return;
    }

    let root = commands
        .spawn((
            EmergencySafewordButton,
            GlobalZIndex(200),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(14.0),
                right: Val::Px(16.0),
                ..Default::default()
            },
        ))
        .id();

    let btn = commands
        .spawn((
            EmergencySafewordButton,
            ChildOf(root),
            Button,
            Node {
                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                border: UiRect::all(Val::Px(1.5)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.62, 0.14, 0.16, 0.90)),
            BorderColor::all(Color::srgb(0.95, 0.78, 0.78)),
        ))
        .id();

    commands.spawn((
        EmergencySafewordButton,
        ChildOf(btn),
        Text::new("SAFEWORD [Shift+Bksp]"),
        TextFont {
            font_size: FontSize::Px(12.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
}

/// Despawns the out-of-fiction Emergency Safeword overlay button upon returning to safe/lobby states.
pub fn despawn_emergency_safeword_button(
    mut commands: Commands,
    buttons: Query<Entity, With<EmergencySafewordButton>>,
) {
    for entity in &buttons {
        commands.entity(entity).try_despawn();
    }
}

/// Polls clicks on `EmergencySafewordButton` in `PreUpdate` before `ComplySet::SafetyWatchdog`
/// so pressing it triggers a 1-frame `EmergencyEjectEvent` and `150ms` audio silence.
pub fn handle_emergency_safeword_button(
    mut interactions: Query<
        (&Interaction, &mut BackgroundColor),
        (
            With<Button>,
            With<EmergencySafewordButton>,
            Changed<Interaction>,
        ),
    >,
    mut safeword_input: ResMut<SafewordInputState>,
) {
    for (interaction, mut bg) in &mut interactions {
        match *interaction {
            Interaction::Pressed => {
                safeword_input.instant_eject_pressed = true;
                *bg = BackgroundColor(Color::srgba(0.85, 0.16, 0.18, 1.0));
            }
            Interaction::Hovered => {
                *bg = BackgroundColor(Color::srgba(0.75, 0.18, 0.20, 0.96));
            }
            Interaction::None => {
                *bg = BackgroundColor(Color::srgba(0.62, 0.14, 0.16, 0.90));
            }
        }
    }
}

/// Warm, bright neutral daylight background for the Emergency Safe Room.
pub const SAFE_ROOM_CLEAR_COLOR: Color = Color::srgb(0.92, 0.91, 0.88);

/// Default neutral dark background restored when leaving the Safe Room.
pub const DEFAULT_LOBBY_CLEAR_COLOR: Color = Color::srgb(0.06, 0.07, 0.09);

/// Marker for all 3D and UI entities belonging to the Emergency Safe Room.
#[derive(Component, Debug, Clone, Copy)]
pub struct SafeRoomEntity;

/// Interactive action buttons presented inside the Emergency Safe Room.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub enum SafeRoomAction {
    ReturnToLobby,
    ExitApp,
}

/// Remembers the previous `ClearColor` so leaving the Safe Room restores it cleanly.
#[derive(Resource, Debug, Clone, Copy)]
pub struct SavedClearColor(pub Color);

impl Default for SavedClearColor {
    fn default() -> Self {
        Self(DEFAULT_LOBBY_CLEAR_COLOR)
    }
}

pub fn enter_safe_room(
    mut commands: Commands,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut saved_clear: ResMut<SavedClearColor>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if let Some(clear) = clear_color.as_mut() {
        saved_clear.0 = clear.0;
        clear.0 = SAFE_ROOM_CLEAR_COLOR;
    }

    // 1. Static, bright, warm 3D grounding environment (zero motion, zero shaders).
    if let (Some(meshes), Some(materials)) = (meshes.as_mut(), materials.as_mut()) {
        commands.spawn((
            SafeRoomEntity,
            Mesh3d(meshes.add(Plane3d::default().mesh().size(18.0, 18.0))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(0.84, 0.81, 0.76),
                perceptual_roughness: 0.92,
                metallic: 0.0,
                ..default_material_tail()
            })),
            Transform::from_xyz(0.0, 0.0, 0.0),
        ));
    }

    commands.spawn((
        SafeRoomEntity,
        DirectionalLight {
            color: Color::srgb(1.0, 0.97, 0.92),
            illuminance: 12_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(2.0, 6.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    commands.spawn((
        SafeRoomEntity,
        PointLight {
            color: Color::srgb(1.0, 0.96, 0.90),
            intensity: 40_000.0,
            shadow_maps_enabled: false,
            ..Default::default()
        },
        Transform::from_xyz(0.0, 3.0, -1.0),
    ));

    // 2. High-contrast neutral white Meta-Safety UI card (visually out-of-fiction).
    let root = commands
        .spawn((
            SafeRoomEntity,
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
            SafeRoomEntity,
            ChildOf(root),
            Node {
                width: Val::Px(540.0),
                padding: UiRect::all(Val::Px(28.0)),
                row_gap: Val::Px(16.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.99, 0.99, 0.98, 0.96)),
            BorderColor::all(Color::srgb(0.20, 0.24, 0.28)),
        ))
        .id();

    commands.spawn((
        SafeRoomEntity,
        ChildOf(card),
        Text::new("SAFE ROOM — SESSION HALTED"),
        TextFont {
            font_size: FontSize::Px(26.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.10, 0.13, 0.17)),
    ));

    commands.spawn((
        SafeRoomEntity,
        ChildOf(card),
        Text::new(
            "All audio, visuals, and haptics have stopped.\n\
             Take a slow breath, feel the floor beneath you, and take all the time you need.",
        ),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..Default::default()
        },
        TextColor(Color::srgb(0.22, 0.26, 0.30)),
    ));

    let button_row = commands
        .spawn((
            SafeRoomEntity,
            ChildOf(card),
            Node {
                column_gap: Val::Px(16.0),
                margin: UiRect::top(Val::Px(8.0)),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
        ))
        .id();

    spawn_safe_room_button(
        &mut commands,
        button_row,
        SafeRoomAction::ReturnToLobby,
        "Return to Lobby [L]",
        Color::srgb(0.15, 0.42, 0.35),
    );
    spawn_safe_room_button(
        &mut commands,
        button_row,
        SafeRoomAction::ExitApp,
        "Exit App [Ctrl+Q]",
        Color::srgb(0.32, 0.35, 0.39),
    );

    info!(
        target: "comply::visuals",
        "Entered EmergencySafeRoom — static warm lighting active, grounding UI visible"
    );
}

fn spawn_safe_room_button(
    commands: &mut Commands,
    parent: Entity,
    action: SafeRoomAction,
    label: &str,
    bg: Color,
) {
    let btn = commands
        .spawn((
            SafeRoomEntity,
            ChildOf(parent),
            Button,
            action,
            Node {
                padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            BackgroundColor(bg),
        ))
        .id();

    commands.spawn((
        SafeRoomEntity,
        ChildOf(btn),
        Text::new(label),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..Default::default()
        },
        TextColor(Color::WHITE),
    ));
}

pub fn handle_safe_room_interactions(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut interactions: Query<
        (&Interaction, &SafeRoomAction, &mut BackgroundColor),
        Changed<Interaction>,
    >,
    mut transitions: MessageWriter<RequestSessionTransition>,
    mut app_exit: MessageWriter<AppExit>,
) {
    for (interaction, action, mut bg) in &mut interactions {
        match *interaction {
            Interaction::Pressed => match action {
                SafeRoomAction::ReturnToLobby => {
                    transitions.write(RequestSessionTransition::to(SessionState::IntakeLobby));
                }
                SafeRoomAction::ExitApp => {
                    app_exit.write(AppExit::Success);
                }
            },
            Interaction::Hovered => {
                *bg = match action {
                    SafeRoomAction::ReturnToLobby => BackgroundColor(Color::srgb(0.20, 0.52, 0.44)),
                    SafeRoomAction::ExitApp => BackgroundColor(Color::srgb(0.42, 0.46, 0.50)),
                };
            }
            Interaction::None => {
                *bg = match action {
                    SafeRoomAction::ReturnToLobby => BackgroundColor(Color::srgb(0.15, 0.42, 0.35)),
                    SafeRoomAction::ExitApp => BackgroundColor(Color::srgb(0.32, 0.35, 0.39)),
                };
            }
        }
    }

    if let Some(keys) = keys {
        let ctrl_held = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
        if keys.just_pressed(KeyCode::KeyL) || keys.just_pressed(KeyCode::Enter) {
            transitions.write(RequestSessionTransition::to(SessionState::IntakeLobby));
        } else if ctrl_held && keys.just_pressed(KeyCode::KeyQ) {
            app_exit.write(AppExit::Success);
        }
    }
}

pub fn exit_safe_room(
    mut commands: Commands,
    entities: Query<Entity, With<SafeRoomEntity>>,
    mut clear_color: Option<ResMut<ClearColor>>,
    saved_clear: Res<SavedClearColor>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }

    if let Some(clear) = clear_color.as_mut() {
        clear.0 = saved_clear.0;
    }

    info!(target: "comply::visuals", "Exited EmergencySafeRoom");
}

fn default_material_tail() -> StandardMaterial {
    StandardMaterial::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::App;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{
        ComplySafetyPlugin, ComplySet, ProfilePath, SafetyConfig, SafetyWatchdogState,
        SafewordTriggerReason,
    };
    use std::time::Duration;

    #[test]
    fn emergency_safeword_button_press_triggers_instant_eject_in_one_frame() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins((TimePlugin, ComplySafetyPlugin))
            .add_systems(
                bevy::app::PreUpdate,
                handle_emergency_safeword_button.before(ComplySet::SafetyWatchdog),
            );

        app.update();
        let _ = app
            .world_mut()
            .run_system_once(spawn_emergency_safeword_button);
        app.update();

        let btn_entity = app
            .world_mut()
            .query_filtered::<Entity, (With<Button>, With<EmergencySafewordButton>)>()
            .single(app.world())
            .expect("EmergencySafewordButton should be spawned");

        *app.world_mut()
            .get_mut::<Interaction>(btn_entity)
            .expect("Interaction on button") = Interaction::Pressed;
        app.update();

        assert!(app.world().resource::<SafetyConfig>().emergency_triggered);
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .last_trigger_reason,
            Some(SafewordTriggerReason::InstantWebChordOrButton)
        );

        let _ = app
            .world_mut()
            .run_system_once(despawn_emergency_safeword_button);
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<EmergencySafewordButton>>()
                .iter(app.world())
                .count(),
            0
        );
    }
}
