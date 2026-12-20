use std::f32::consts::TAU;

use bevy::color::{Alpha, Color};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::With;
use bevy::ecs::system::{Commands, Query, Res};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::time::Time;
use bevy::ui::widget::Text;
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, JustifyContent, Node,
    PositionType, UiRect, Val,
};
use comply_director::{
    ActiveSidecarState, ConditioningState, LifecycleProgress, MantraBankPreset, MindDrainState,
    UnreliableRealityState, UserMantraBank,
};
use comply_media::MantraTextStyle;
use comply_safety::{HypnoShaderParams, SafetyConfig, SessionDefaults};

/// Marker for all entities belonging to the focal `MantraTextDisplay` layer.
#[derive(Component, Debug, Clone, Copy)]
pub struct MantraDisplayEntity;

/// Full-viewport focal alignment root whose vertical justification adapts per [`MantraTextStyle`].
#[derive(Component, Debug, Clone, Copy)]
pub struct MantraDisplayRoot;

/// Backdrop container holding the active mantra or sidecar caption.
#[derive(Component, Debug, Clone, Copy)]
pub struct MantraTextContainer;

/// Active mantra/caption text node rendered at comfortable focal depth.
#[derive(Component, Debug, Clone, Copy)]
pub struct MantraTextNode;

pub fn enter_mantra_display(
    mut commands: Commands,
    existing: Query<Entity, With<MantraDisplayEntity>>,
) {
    if !existing.is_empty() {
        return;
    }

    let root = commands
        .spawn((
            MantraDisplayEntity,
            MantraDisplayRoot,
            GlobalZIndex(20),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::all(Val::Px(32.0)),
                flex_direction: FlexDirection::Column,
                ..Default::default()
            },
        ))
        .id();

    let container = commands
        .spawn((
            MantraDisplayEntity,
            MantraTextContainer,
            ChildOf(root),
            Node {
                max_width: Val::Percent(76.0),
                padding: UiRect::axes(Val::Px(24.0), Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.0)),
            BorderColor::all(Color::srgba(0.28, 0.72, 0.90, 0.0)),
        ))
        .id();

    commands.spawn((
        MantraDisplayEntity,
        MantraTextNode,
        ChildOf(container),
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(28.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.92, 0.96, 1.0, 0.0)),
    ));
}

pub fn exit_mantra_display(
    mut commands: Commands,
    entities: Query<Entity, With<MantraDisplayEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

/// Updates `MantraTextDisplay` from `ActiveSidecarState` across `Teleprompter`, `SoftDrift`,
/// and `RhythmicPulse` styles while strictly honoring `SafetyConfig` PSE bounds and `SleepFadeOut`.
#[allow(clippy::too_many_arguments)]
pub fn update_mantra_display(
    time: Option<Res<Time>>,
    safety: Res<SafetyConfig>,
    defaults: Option<Res<SessionDefaults>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    reality: Option<Res<UnreliableRealityState>>,
    mind_drain: Option<Res<MindDrainState>>,
    mantra_bank: Option<Res<UserMantraBank>>,
    mut roots: Query<&mut Node, With<MantraDisplayRoot>>,
    mut containers: Query<
        (&mut Node, &mut BackgroundColor, &mut BorderColor),
        (
            With<MantraTextContainer>,
            bevy::ecs::query::Without<MantraDisplayRoot>,
        ),
    >,
    mut texts: Query<(&mut Text, &mut TextFont, &mut TextColor), With<MantraTextNode>>,
) {
    let lum = if safety.emergency_triggered {
        0.0
    } else {
        lifecycle
            .as_deref()
            .map(|l| l.luminance_scale.clamp(0.0, 1.0))
            .unwrap_or(1.0)
    };

    // Honor "Mantras: Off" — hide all mantra / sidecar caption / designation /
    // revisionist text entirely. The `UserMantraBank` preset is the single source
    // of truth for whether any mantra text should be rendered at all.
    if mantra_bank
        .as_deref()
        .is_some_and(|b| b.preset == MantraBankPreset::Off)
    {
        for (_, mut bg, mut border) in &mut containers {
            bg.0 = bg.0.with_alpha(0.0);
            *border = BorderColor::all(Color::srgba(0.28, 0.72, 0.90, 0.0));
        }
        for (mut text, _, mut color) in &mut texts {
            if !text.0.is_empty() {
                text.0.clear();
            }
            color.0 = color.0.with_alpha(0.0);
        }
        return;
    }

    let elapsed = time.as_ref().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    let sidecar_state = sidecar.as_deref();
    let active_text = sidecar_state
        .and_then(|s| s.active_text.as_deref())
        .filter(|t| !t.trim().is_empty());

    // When no sidecar caption is active, display either Mind-Drain designation mantras (Intense
    // stage 4-5) or Unreliable Reality breath-paced revisionist word-shift pairs (< 0.2 Hz cadence).
    let env_id = defaults
        .as_deref()
        .map(|d| d.environment.as_str())
        .unwrap_or("clinical_chamber");
    let owned_phrase: String;
    let (phrase, style, age, dur, accent): (&str, MantraTextStyle, f32, f32, [f32; 3]) =
        if let Some(p) = active_text {
            let state = sidecar_state.unwrap();
            (
                p,
                state.active_text_style,
                state.text_age_secs.max(0.0),
                state.text_duration_secs.max(0.5),
                state.accent_color.unwrap_or([0.62, 0.88, 0.98]),
            )
        } else if let Some(d) = mind_drain.as_deref().filter(|d| d.active && lum > 0.01)
            && let Some(desig_line) =
                d.designation_mantra_for(env_id, (elapsed / 10.0).floor() as usize)
        {
            const CYCLE_SECS: f32 = 10.0;
            let in_cycle = elapsed % CYCLE_SECS;
            if in_cycle >= 8.2 {
                for (_, mut bg, mut border) in &mut containers {
                    bg.0 = bg.0.with_alpha(0.0);
                    *border = BorderColor::all(Color::srgba(0.28, 0.72, 0.90, 0.0));
                }
                for (mut text, _, mut color) in &mut texts {
                    if !text.0.is_empty() {
                        text.0.clear();
                    }
                    color.0 = color.0.with_alpha(0.0);
                }
                return;
            }
            owned_phrase = desig_line;
            (
                owned_phrase.as_str(),
                MantraTextStyle::SoftDrift,
                in_cycle,
                8.2,
                [0.88, 0.66, 0.98],
            )
        } else if let Some(r) = reality.as_deref().filter(|r| r.active && lum > 0.01) {
            const CYCLE_SECS: f32 = 12.0;
            const HALF_SECS: f32 = 5.4;
            let cycle_idx = (r.conditioning_secs / CYCLE_SECS).floor() as usize;
            let in_cycle = r.conditioning_secs % CYCLE_SECS;
            let (initial_p, revised_p) = UnreliableRealityState::revisionist_mantra_pair(
                env_id,
                cycle_idx.wrapping_add(r.gaze_revision_index),
            );
            if in_cycle < HALF_SECS {
                (
                    initial_p,
                    MantraTextStyle::SoftDrift,
                    in_cycle,
                    HALF_SECS,
                    [0.76, 0.84, 0.98],
                )
            } else if in_cycle < (HALF_SECS + 0.6) || in_cycle >= 11.4 {
                // Quiet breath trough between original and revised phrases.
                for (_, mut bg, mut border) in &mut containers {
                    bg.0 = bg.0.with_alpha(0.0);
                    *border = BorderColor::all(Color::srgba(0.28, 0.72, 0.90, 0.0));
                }
                for (mut text, _, mut color) in &mut texts {
                    if !text.0.is_empty() {
                        text.0.clear();
                    }
                    color.0 = color.0.with_alpha(0.0);
                }
                return;
            } else {
                let rev_age = in_cycle - (HALF_SECS + 0.6);
                (
                    revised_p,
                    MantraTextStyle::SoftDrift,
                    rev_age,
                    HALF_SECS,
                    [0.88, 0.72, 0.98],
                )
            }
        } else {
            for (_, mut bg, mut border) in &mut containers {
                bg.0 = bg.0.with_alpha(0.0);
                *border = BorderColor::all(Color::srgba(0.28, 0.72, 0.90, 0.0));
            }
            for (mut text, _, mut color) in &mut texts {
                if !text.0.is_empty() {
                    text.0.clear();
                }
                color.0 = color.0.with_alpha(0.0);
            }
            return;
        };

    let progress = (age / dur).clamp(0.0, 1.0);

    // Subtle accent tint blended toward high-legibility pale white so text stays effortless to read.
    let tint_r = (0.72 + accent[0] * 0.28).clamp(0.0, 1.0);
    let tint_g = (0.76 + accent[1] * 0.24).clamp(0.0, 1.0);
    let tint_b = (0.82 + accent[2] * 0.18).clamp(0.0, 1.0);

    let (justify, bottom_pad_px, drift_offset_px, font_px, text_alpha, bg_alpha, border_alpha) =
        match style {
            MantraTextStyle::Teleprompter => {
                let fade_in = (age / 0.20).clamp(0.0, 1.0);
                let fade_out = ((dur - age) / 0.25).clamp(0.0, 1.0);
                let env = fade_in.min(fade_out) * lum;
                (
                    JustifyContent::FlexEnd,
                    44.0,
                    0.0,
                    24.0,
                    0.96 * env,
                    0.66 * env,
                    0.42 * env,
                )
            }
            MantraTextStyle::SoftDrift => {
                let fade_in = smoothstep(0.0, 0.85, age);
                let fade_out = smoothstep(0.0, 0.85, (dur - age).max(0.0));
                let env = fade_in.min(fade_out) * lum;
                // Gentle vertical float across focal center (+18px -> -18px).
                let drift = 18.0 - 36.0 * progress;
                (
                    JustifyContent::Center,
                    32.0,
                    drift,
                    32.0,
                    0.92 * env,
                    0.18 * env,
                    0.0,
                )
            }
            MantraTextStyle::RhythmicPulse => {
                let fade_in = smoothstep(0.0, 0.45, age);
                let fade_out = smoothstep(0.0, 0.45, (dur - age).max(0.0));
                let breath_hz = conditioning
                    .as_deref()
                    .map(|c| c.breathing_pacer_hz * 2.5)
                    .unwrap_or(0.55);
                // Strictly clamp pulse frequency & contrast amplitude against active SafetyConfig PSE tier.
                let clamped = safety.clamp_shader_params(HypnoShaderParams {
                    pulse_hz: breath_hz,
                    contrast_amp: 0.30,
                    spiral_rad_s: 0.0,
                });
                let wave = 0.5 + 0.5 * (elapsed * TAU * clamped.pulse_hz).sin();
                // Keep minimum opacity >= 0.58 so text breathes softly without ever flashing/strobing.
                let pulse_env = 0.58 + (0.40 * clamped.contrast_amp.min(0.75) / 0.75 + 0.14) * wave;
                let env = fade_in.min(fade_out) * pulse_env.clamp(0.0, 1.0) * lum;
                (
                    JustifyContent::Center,
                    32.0,
                    0.0,
                    34.0,
                    0.96 * env,
                    0.26 * env,
                    0.30 * env,
                )
            }
        };

    for mut root_node in &mut roots {
        root_node.justify_content = justify;
        root_node.padding = UiRect {
            left: Val::Px(32.0),
            right: Val::Px(32.0),
            top: Val::Px(32.0),
            bottom: Val::Px(bottom_pad_px),
        };
    }

    for (mut container_node, mut bg, mut border) in &mut containers {
        container_node.margin = UiRect::top(Val::Px(drift_offset_px));
        bg.0 = Color::srgba(0.03, 0.05, 0.09, bg_alpha);
        *border = BorderColor::all(Color::srgba(
            accent[0] * 0.85,
            accent[1] * 0.85,
            accent[2] * 0.85,
            border_alpha,
        ));
    }

    for (mut text, mut font, mut color) in &mut texts {
        if text.0 != phrase {
            text.0 = phrase.to_string();
        }
        font.font_size = FontSize::Px(font_px);
        color.0 = Color::srgba(tint_r, tint_g, tint_b, text_alpha);
    }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::app::App;
    use bevy::ecs::schedule::IntoScheduleConfigs;
    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use comply_director::{
        ComplyDirectorPlugin, MantraBankPreset, RequestSessionTransition, SessionState,
        UserMantraBank,
    };
    use comply_safety::{ComplySafetyPlugin, ProfilePath};

    use super::*;

    #[test]
    fn mantra_display_renders_across_teleprompter_soft_drift_and_rhythmic_pulse() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                50,
            )))
            .add_plugins((
                bevy::time::TimePlugin,
                StatesPlugin,
                ComplySafetyPlugin,
                ComplyDirectorPlugin,
            ));
        app.world_mut().resource_mut::<UserMantraBank>().preset = MantraBankPreset::DeepFocus;
        app.add_systems(
            bevy::state::state::OnEnter(SessionState::ConditioningActive),
            enter_mantra_display,
        )
        .add_systems(
            bevy::app::Update,
            update_mantra_display
                .in_set(comply_safety::ComplySet::VisualAndHaptics)
                .run_if(bevy::state::condition::in_state(
                    SessionState::ConditioningActive,
                )),
        )
        .add_systems(
            bevy::state::state::OnExit(SessionState::ConditioningActive),
            exit_mantra_display,
        );

        // Boot -> IntakeLobby -> LockInSequence -> ConditioningActive.
        app.update();
        app.update();
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(RequestSessionTransition::to(
            SessionState::ConditioningActive,
        ));
        app.update();
        app.update();

        // 1. Teleprompter style -> lower focal FlexEnd strip.
        let timeline = comply_media::parse_srt(
            "1\n00:00:00,000 --> 00:00:10,000\nSYNCED CAPTION LINE\n",
            None,
        );
        app.insert_resource(timeline);
        for _ in 0..5 {
            app.update();
        }

        let mut text_q = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor), With<MantraTextNode>>();
        let (txt, col) = text_q.single(app.world()).expect("mantra text node");
        assert_eq!(txt.0, "SYNCED CAPTION LINE");
        assert!(
            col.0.alpha() > 0.5,
            "teleprompter caption should be visible"
        );

        let mut root_q = app
            .world_mut()
            .query_filtered::<&Node, With<MantraDisplayRoot>>();
        let root_node = root_q.single(app.world()).expect("mantra root");
        assert_eq!(root_node.justify_content, JustifyContent::FlexEnd);

        // 2. SoftDrift style -> centered focal display with gentle vertical drift.
        let toml_drift = comply_media::parse_comply_toml(
            r#"
[[cues]]
time_sec = 0.0
text = "DRIFTING DEEPER"
text_style = "soft_drift"
"#,
            None,
        )
        .unwrap();
        app.insert_resource(toml_drift);
        // Advance beyond StrictSafe anti-strobe dwell (0.50s) so transition applies cleanly.
        for _ in 0..14 {
            app.update();
        }
        let mut text_q = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor), With<MantraTextNode>>();
        let (txt, col) = text_q.single(app.world()).expect("mantra text node");
        assert_eq!(txt.0, "DRIFTING DEEPER");
        assert!(col.0.alpha() > 0.2);

        let mut root_q = app
            .world_mut()
            .query_filtered::<&Node, With<MantraDisplayRoot>>();
        assert_eq!(
            root_q.single(app.world()).unwrap().justify_content,
            JustifyContent::Center
        );

        // 3. RhythmicPulse style -> centered display with calm PSE-clamped opacity >= 0.35.
        let toml_pulse = comply_media::parse_comply_toml(
            r#"
[[cues]]
time_sec = 0.0
text = "BREATHE WITH THE LIGHT"
text_style = "rhythmic_pulse"
"#,
            None,
        )
        .unwrap();
        app.insert_resource(toml_pulse);
        for _ in 0..14 {
            app.update();
        }
        let mut text_q = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor), With<MantraTextNode>>();
        let (txt, col) = text_q.single(app.world()).expect("mantra text node");
        assert_eq!(txt.0, "BREATHE WITH THE LIGHT");
        assert!(col.0.alpha() >= 0.35);
    }
}
