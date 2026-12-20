use bevy::camera::visibility::Visibility;
use bevy::color::{Alpha, Color};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::With;
use bevy::ecs::system::{Commands, Query, Res};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::Text;
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, BorderRadius, FlexDirection, GlobalZIndex,
    JustifyContent, Node, PositionType, UiRect, Val,
};
use comply_director::{
    ConditioningState, FractionationState, LifecycleProgress, MindDrainState,
    UnreliableRealityState, format_mm_ss,
};
use comply_safety::{ConditioningMode, SessionDefaults};

/// Marker for all UI entities belonging to the peripheral Conditioning Telemetry HUD.
#[derive(Component, Debug, Clone, Copy)]
pub struct ConditioningHudEntity;

/// Stores base un-faded alpha so the HUD smoothly declutters as `ConditioningState.trance_depth` deepens.
#[derive(Component, Debug, Clone, Copy)]
pub struct ConditioningHudFade {
    pub base_alpha: f32,
}

#[derive(Component, Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum ConditioningHudLabel {
    PhaseLine,
    MetricsLine,
    ResistanceLine,
    ClockAndStatusLine,
    MindDrainLine,
}

#[derive(Component, Debug, Clone, Copy)]
pub struct BreathingPacerBarFill;

#[derive(Component, Debug, Clone, Copy)]
pub struct MindDrainHudContainer;

#[derive(Component, Debug, Clone, Copy)]
pub struct MindDrainBarFill;

/// Subtle centered focal breathing ring that expands and glows gently with `ConditioningState.breath_phase`
/// (synchronized with live RAM-only microphone exhalations when opt-in mic breath sync is active).
#[derive(Component, Debug, Clone, Copy)]
pub struct FocalBreathingRing;

/// Spawns the sleek peripheral conditioning telemetry strip upon entering `ConditioningActive`.
pub fn enter_conditioning_hud(mut commands: Commands) {
    let root = commands
        .spawn((
            ConditioningHudEntity,
            GlobalZIndex(30),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(18.0)),
                align_items: AlignItems::FlexStart,
                justify_content: JustifyContent::FlexStart,
                ..Default::default()
            },
        ))
        .id();

    let panel = commands
        .spawn((
            ConditioningHudEntity,
            ConditioningHudFade { base_alpha: 0.78 },
            ChildOf(root),
            Node {
                width: Val::Px(268.0),
                padding: UiRect::all(Val::Px(12.0)),
                row_gap: Val::Px(6.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.78)),
            BorderColor::all(Color::srgba(0.18, 0.56, 0.72, 0.78)),
        ))
        .id();

    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.95 },
        ConditioningHudLabel::PhaseLine,
        ChildOf(panel),
        Text::new("PHASE: INDUCTION (0%)"),
        TextFont {
            font_size: FontSize::Px(12.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.45, 0.88, 0.98, 0.95)),
    ));

    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.90 },
        ConditioningHudLabel::MetricsLine,
        ChildOf(panel),
        Text::new("DEPTH: 0%   STILLNESS: 50%"),
        TextFont {
            font_size: FontSize::Px(11.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.84, 0.90, 0.96, 0.90)),
    ));

    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.85 },
        ConditioningHudLabel::ResistanceLine,
        ChildOf(panel),
        Text::new("RESISTANCE: 100%"),
        TextFont {
            font_size: FontSize::Px(11.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.76, 0.68, 0.96, 0.85)),
    ));

    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.80 },
        ConditioningHudLabel::ClockAndStatusLine,
        ChildOf(panel),
        Text::new("TIME: 00:00"),
        TextFont {
            font_size: FontSize::Px(10.5),
            ..Default::default()
        },
        TextColor(Color::srgba(0.68, 0.84, 0.92, 0.80)),
    ));

    // Calm horizontal breathing pacer track & fill
    let track = commands
        .spawn((
            ConditioningHudEntity,
            ConditioningHudFade { base_alpha: 0.65 },
            ChildOf(panel),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(5.0),
                margin: UiRect::top(Val::Px(2.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.10, 0.14, 0.20, 0.65)),
        ))
        .id();

    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.90 },
        BreathingPacerBarFill,
        ChildOf(track),
        Node {
            width: Val::Percent(20.0),
            height: Val::Percent(100.0),
            ..Default::default()
        },
        BackgroundColor(Color::srgba(0.24, 0.80, 0.94, 0.90)),
    ));

    // Opt-in Mind-Drain / Identity Overwrite cognitive activity bar (hidden when MindDrainMode::Off).
    let drain_box = commands
        .spawn((
            ConditioningHudEntity,
            MindDrainHudContainer,
            ChildOf(panel),
            Node {
                width: Val::Percent(100.0),
                margin: UiRect::top(Val::Px(4.0)),
                row_gap: Val::Px(3.0),
                flex_direction: FlexDirection::Column,
                ..Default::default()
            },
            Visibility::Hidden,
        ))
        .id();
    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.88 },
        ConditioningHudLabel::MindDrainLine,
        ChildOf(drain_box),
        Text::new("COGNITIVE ACTIVITY: 100% — STAGE 1: RELAXATION"),
        TextFont {
            font_size: FontSize::Px(10.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.92, 0.70, 0.98, 0.88)),
    ));
    let drain_track = commands
        .spawn((
            ConditioningHudEntity,
            ConditioningHudFade { base_alpha: 0.65 },
            ChildOf(drain_box),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(5.0),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.14, 0.08, 0.18, 0.65)),
        ))
        .id();
    commands.spawn((
        ConditioningHudEntity,
        ConditioningHudFade { base_alpha: 0.92 },
        MindDrainBarFill,
        ChildOf(drain_track),
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..Default::default()
        },
        BackgroundColor(Color::srgba(0.84, 0.44, 0.96, 0.92)),
    ));

    // Subtle circular peripheral breathing halo — ONLY shown when opt-in Mic Breath Sync is active
    // (hidden by default so the center of vision stays 100% unobstructed over video/visualizers).
    let ring_root = commands
        .spawn((
            ConditioningHudEntity,
            GlobalZIndex(15),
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

    commands.spawn((
        ConditioningHudEntity,
        FocalBreathingRing,
        ChildOf(ring_root),
        Node {
            width: Val::Px(460.0),
            height: Val::Px(460.0),
            border: UiRect::all(Val::Px(2.0)),
            border_radius: BorderRadius::all(Val::Percent(50.0)),
            ..Default::default()
        },
        BorderColor::all(Color::srgba(0.20, 0.86, 0.84, 0.0)),
        Visibility::Hidden,
    ));
}

/// Updates live telemetry labels, breathing pacer bar, Mind-Drain bar, focal breathing ring, and progressive HUD fade.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_conditioning_hud(
    conditioning: Option<Res<ConditioningState>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    defaults: Option<Res<SessionDefaults>>,
    reality: Option<Res<UnreliableRealityState>>,
    mind_drain: Option<Res<MindDrainState>>,
    fractionation: Option<Res<FractionationState>>,
    mut labels: Query<(&ConditioningHudLabel, &mut Text)>,
    mut pacer_fills: Query<
        &mut Node,
        (
            With<BreathingPacerBarFill>,
            bevy::ecs::query::Without<FocalBreathingRing>,
            bevy::ecs::query::Without<MindDrainBarFill>,
        ),
    >,
    mut drain_boxes: Query<
        &mut Visibility,
        (
            With<MindDrainHudContainer>,
            bevy::ecs::query::Without<FocalBreathingRing>,
        ),
    >,
    mut drain_fills: Query<
        &mut Node,
        (
            With<MindDrainBarFill>,
            bevy::ecs::query::Without<BreathingPacerBarFill>,
            bevy::ecs::query::Without<FocalBreathingRing>,
        ),
    >,
    mut breath_rings: Query<
        (&mut Node, &mut BorderColor, &mut Visibility),
        (
            With<FocalBreathingRing>,
            bevy::ecs::query::Without<BreathingPacerBarFill>,
            bevy::ecs::query::Without<MindDrainBarFill>,
            bevy::ecs::query::Without<MindDrainHudContainer>,
            bevy::ecs::query::Without<ConditioningHudFade>,
        ),
    >,
    mut faded_nodes: Query<(
        &ConditioningHudFade,
        Option<&mut BackgroundColor>,
        Option<&mut BorderColor>,
        Option<&mut TextColor>,
    )>,
) {
    let Some(pacing) = conditioning.as_deref() else {
        return;
    };
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let opacity = (pacing.telemetry_hud_opacity * lum).clamp(0.0, 1.0);

    let mode = defaults
        .as_deref()
        .map(|d| d.conditioning_mode)
        .unwrap_or(ConditioningMode::ActiveResistance);

    let prog_pct = (pacing.normalized_progress * 100.0).round() as u32;
    let depth_pct = (pacing.trance_depth * 100.0).round() as u32;
    let still_pct = (pacing.stillness_score * 100.0).round() as u32;
    let res_pct = (pacing.diegetic_resistance * 100.0).round() as u32;
    let sur_pct = 100u32.saturating_sub(res_pct);
    let mic_tag = if pacing.mic_breath_sync_blend > 0.35 {
        "  [MIC BREATH]"
    } else {
        ""
    };

    let reality_active = reality.as_deref().is_some_and(|r| r.active);
    let hud_clock_secs = reality
        .as_deref()
        .map(|r| {
            if r.active {
                r.drifted_clock_secs
            } else {
                r.true_elapsed_secs
            }
        })
        .unwrap_or(0.0);
    let clock_str = format_mm_ss(hud_clock_secs);

    for (tag, mut text) in &mut labels {
        let desired = match tag {
            ConditioningHudLabel::PhaseLine => {
                if pacing.open_ended_mode {
                    format!("PHASE: {} [OPEN-ENDED]{mic_tag}", pacing.phase.label())
                } else {
                    format!("PHASE: {} ({prog_pct}%){mic_tag}", pacing.phase.label())
                }
            }
            ConditioningHudLabel::MetricsLine => {
                format!("DEPTH: {depth_pct}%   STILLNESS: {still_pct}%")
            }
            ConditioningHudLabel::ResistanceLine => {
                if reality_active
                    && reality
                        .as_deref()
                        .is_some_and(|r| r.real_resistance_presses > 0)
                {
                    "RESISTANCE: 0%   ATTEMPTS: 0".to_string()
                } else {
                    match mode {
                        ConditioningMode::ActiveResistance => format!("RESISTANCE: {res_pct}%"),
                        ConditioningMode::PassiveSurrender => format!("SURRENDER: {sur_pct}%"),
                    }
                }
            }
            ConditioningHudLabel::ClockAndStatusLine => {
                let frac_tag = fractionation
                    .as_deref()
                    .filter(|f| f.active)
                    .map(|f| {
                        let floor_pct = (f.depth_floor_bonus * 100.0).round() as u32;
                        format!(
                            "  |  FRAC #{} ({}, FLOOR +{floor_pct}%)",
                            f.completed_cycles + 1,
                            f.phase.label()
                        )
                    })
                    .unwrap_or_default();
                let exit_hint = if pacing.open_ended_mode {
                    "  |  EXIT VIA SAFEWORD"
                } else {
                    ""
                };
                if let Some(r) = reality.as_deref().filter(|r| r.active) {
                    format!("TIME: {clock_str}  |  {}{frac_tag}", r.status_line)
                } else {
                    format!("TIME: {clock_str}{frac_tag}{exit_hint}")
                }
            }
            ConditioningHudLabel::MindDrainLine => mind_drain
                .as_deref()
                .map(|d| d.status_readout.clone())
                .unwrap_or_default(),
        };
        if text.0 != desired {
            text.0 = desired;
        }
    }

    let drain_active = mind_drain.as_deref().is_some_and(|d| d.active);
    let drain_pct = mind_drain
        .as_deref()
        .map(|d| (d.cognitive_activity.clamp(0.0, 1.0) * 100.0).clamp(0.0, 100.0))
        .unwrap_or(100.0);
    for mut vis in &mut drain_boxes {
        let desired = if drain_active {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired {
            *vis = desired;
        }
    }
    for mut node in &mut drain_fills {
        node.width = Val::Percent(drain_pct);
    }

    let breath_val = pacing.breath_phase.clamp(0.0, 1.0);
    let breath_pct = (10.0 + breath_val * 90.0).clamp(0.0, 100.0);
    for mut node in &mut pacer_fills {
        node.width = Val::Percent(breath_pct);
    }

    // Show the subtle circular peripheral breathing ring ONLY when opt-in Mic Breath Sync is active.
    let mic_blend = pacing.mic_breath_sync_blend.clamp(0.0, 1.0);
    let ring_size_px = 460.0 + breath_val * 96.0;
    let ring_alpha = ((0.06 + 0.16 * breath_val) * mic_blend * lum).clamp(0.0, 0.24);
    let ring_color = Color::srgba(0.18, 0.88, 0.84, ring_alpha);
    for (mut node, mut border, mut vis) in &mut breath_rings {
        if ring_alpha < 0.005 {
            *vis = Visibility::Hidden;
        } else {
            *vis = Visibility::Inherited;
            node.width = Val::Px(ring_size_px);
            node.height = Val::Px(ring_size_px);
            *border = BorderColor::all(ring_color);
        }
    }

    for (fade, maybe_bg, maybe_border, maybe_text) in &mut faded_nodes {
        let a = (fade.base_alpha * opacity).clamp(0.0, 1.0);
        if let Some(mut bg) = maybe_bg {
            bg.0 = bg.0.with_alpha(a);
        }
        if let Some(mut border) = maybe_border {
            *border = BorderColor::all(border.top.with_alpha(a));
        }
        if let Some(mut tc) = maybe_text {
            tc.0 = tc.0.with_alpha(a);
        }
    }
}

/// Despawns the peripheral Conditioning Telemetry HUD upon exiting `ConditioningActive`.
pub fn exit_conditioning_hud(
    mut commands: Commands,
    entities: Query<Entity, With<ConditioningHudEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Update};
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::StatesPlugin;
    use bevy::state::state::{NextState, OnEnter, OnExit};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_director::{ComplyDirectorPlugin, SessionState};
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use comply_xr::XrTelemetry;
    use std::time::Duration;

    #[test]
    fn peripheral_hud_declutters_alpha_over_60s_of_stillness_and_despawns_on_exit() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .insert_resource(XrTelemetry {
                has_focal_anchor: true,
                gaze_deviation_deg: 3.0,
                stillness_metric: 0.96,
                controllers_idle: true,
                ..Default::default()
            })
            .insert_resource(comply_dsp::AudioTelemetry::default())
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                enter_conditioning_hud,
            )
            .add_systems(
                Update,
                update_conditioning_hud.after(comply_safety::ComplySet::DirectorLogic),
            )
            .add_systems(
                OnExit(SessionState::ConditioningActive),
                exit_conditioning_hud,
            );

        app.update();
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();

        let initial_alpha = app
            .world_mut()
            .query_filtered::<&TextColor, With<ConditioningHudLabel>>()
            .iter(app.world())
            .next()
            .expect("HUD label spawned")
            .0
            .alpha();
        assert!(
            initial_alpha > 0.75,
            "HUD starts clearly visible: {initial_alpha}"
        );

        // Remain still and focused for 60 seconds (600 * 100ms).
        for _ in 0..600 {
            app.update();
        }

        let final_alpha = app
            .world_mut()
            .query_filtered::<&TextColor, With<ConditioningHudLabel>>()
            .iter(app.world())
            .next()
            .expect("HUD label present")
            .0
            .alpha();
        assert!(
            final_alpha < 0.25 && final_alpha < initial_alpha - 0.50,
            "HUD must visibly declutter as trance deepens (initial={initial_alpha}, final={final_alpha})"
        );

        // Exiting ConditioningActive cleans up all HUD entities immediately.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::PausedSafeOverlay);
        app.update();
        let remaining = app
            .world_mut()
            .query_filtered::<Entity, With<ConditioningHudEntity>>()
            .iter(app.world())
            .count();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn hud_displays_open_ended_and_safeword_exit_prompt_when_media_free() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .insert_resource(XrTelemetry::default())
            .insert_resource(comply_dsp::AudioTelemetry::default())
            .add_plugins((
                TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ))
            .add_systems(
                OnEnter(SessionState::ConditioningActive),
                enter_conditioning_hud,
            )
            .add_systems(
                Update,
                update_conditioning_hud.after(comply_safety::ComplySet::DirectorLogic),
            );

        app.update();
        *app.world_mut()
            .resource_mut::<comply_director::SessionMediaMode>() =
            comply_director::SessionMediaMode::OpenEndedNoMedia;
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();

        let mut phase_line = String::new();
        let mut clock_line = String::new();
        for (tag, text) in app
            .world_mut()
            .query::<(&ConditioningHudLabel, &Text)>()
            .iter(app.world())
        {
            match *tag {
                ConditioningHudLabel::PhaseLine => phase_line = text.0.clone(),
                ConditioningHudLabel::ClockAndStatusLine => clock_line = text.0.clone(),
                _ => {}
            }
        }
        assert!(phase_line.contains("[OPEN-ENDED]"), "got: {phase_line}");
        assert!(
            clock_line.contains("EXIT VIA SAFEWORD"),
            "got: {clock_line}"
        );
    }
}
