use bevy::camera::visibility::Visibility;
use bevy::color::Color;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::query::With;
use bevy::ecs::system::{Commands, Query, Res};
use bevy::text::{FontSize, TextColor, TextFont};
use bevy::ui::widget::Text;
use bevy::ui::{
    AlignItems, BackgroundColor, BorderColor, FlexDirection, GlobalZIndex, JustifyContent, Node,
    PositionType, UiRect, Val,
};
use comply_director::{GazePunishmentState, LifecycleProgress, SLEEP_FADE_SUPPRESS_LUMINANCE};
use comply_safety::SafetyConfig;

/// Marker for all entities belonging to the opt-in FEAT-45 look-away admonishment banner.
#[derive(Component, Debug, Clone, Copy)]
pub struct GazePunishmentBannerEntity;

#[derive(Component, Debug, Clone, Copy)]
pub struct GazePunishmentBannerRoot;

#[derive(Component, Debug, Clone, Copy)]
pub struct GazePunishmentBannerText;

/// Spawns the non-blocking diegetic admonishment banner strictly inside `SessionState::ConditioningActive`.
pub fn enter_gaze_punishment_ui(mut commands: Commands) {
    let container = commands
        .spawn((
            GazePunishmentBannerEntity,
            GlobalZIndex(60),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                top: Val::Px(26.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
        ))
        .id();

    let banner = commands
        .spawn((
            GazePunishmentBannerEntity,
            GazePunishmentBannerRoot,
            ChildOf(container),
            Visibility::Hidden,
            Node {
                padding: UiRect::axes(Val::Px(22.0), Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.08, 0.11, 0.16, 0.0)),
            BorderColor::all(Color::srgba(0.62, 0.72, 0.86, 0.0)),
        ))
        .id();

    commands.spawn((
        GazePunishmentBannerEntity,
        GazePunishmentBannerText,
        ChildOf(banner),
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..Default::default()
        },
        TextColor(Color::srgba(0.92, 0.95, 1.0, 0.0)),
    ));
}

/// Updates chamber-matched admonishment banner visibility and calm alpha from [`GazePunishmentState`].
pub fn update_gaze_punishment_ui(
    safety: Option<Res<SafetyConfig>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    gaze_punishment: Option<Res<GazePunishmentState>>,
    mut roots: Query<
        (&mut Visibility, &mut BackgroundColor, &mut BorderColor),
        With<GazePunishmentBannerRoot>,
    >,
    mut texts: Query<(&mut Text, &mut TextColor), With<GazePunishmentBannerText>>,
) {
    let emergency = safety.as_deref().is_some_and(|s| s.emergency_triggered);
    let lum_ok = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE)
        .unwrap_or(true);
    let gp = gaze_punishment.as_deref();

    let show = !emergency
        && lum_ok
        && gp.is_some_and(|g| {
            g.active
                && g.looking_away
                && g.punishment_level > 0.15
                && !g.admonishment_text.is_empty()
                && g.banner_alpha > 0.01
        });

    let alpha = if show {
        gp.map(|g| g.banner_alpha.clamp(0.0, 1.0)).unwrap_or(0.0)
    } else {
        0.0
    };
    let copy = if show {
        gp.map(|g| g.admonishment_text).unwrap_or("")
    } else {
        ""
    };

    let painful = show && gp.is_some_and(|g| g.mode.is_painful());

    for (mut vis, mut bg, mut border) in &mut roots {
        let desired_vis = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
        if painful {
            *bg = BackgroundColor(Color::srgba(0.10, 0.13, 0.19, 0.94 * alpha));
            *border = BorderColor::all(Color::srgba(0.86, 0.92, 1.0, 0.96 * alpha));
        } else {
            *bg = BackgroundColor(Color::srgba(0.07, 0.10, 0.15, 0.86 * alpha));
            *border = BorderColor::all(Color::srgba(0.68, 0.78, 0.92, 0.90 * alpha));
        }
    }

    for (mut text, mut color) in &mut texts {
        if text.0 != copy {
            text.0 = copy.to_string();
        }
        *color = TextColor(if painful {
            Color::srgba(1.0, 0.98, 0.96, alpha)
        } else {
            Color::srgba(0.94, 0.96, 1.0, alpha)
        });
    }
}

/// Cleanly despawns all admonishment banner entities on leaving `SessionState::ConditioningActive`.
pub fn exit_gaze_punishment_ui(
    mut commands: Commands,
    entities: Query<Entity, With<GazePunishmentBannerEntity>>,
) {
    for entity in &entities {
        commands.entity(entity).try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::{App, Startup, Update};
    use comply_director::chamber_admonishment_banner;

    #[test]
    fn admonishment_banner_shows_above_threshold_hides_on_return_and_despawns_cleanly() {
        let mut app = App::new();
        app.insert_resource(SafetyConfig::default())
            .insert_resource(LifecycleProgress::default())
            .insert_resource(GazePunishmentState::default())
            .add_systems(Startup, enter_gaze_punishment_ui)
            .add_systems(Update, update_gaze_punishment_ui);
        app.update();

        // Hidden initially when punishment_level == 0.0.
        let vis0 = *app
            .world_mut()
            .query_filtered::<&Visibility, With<GazePunishmentBannerRoot>>()
            .single(app.world())
            .expect("banner root exists");
        assert_eq!(vis0, Visibility::Hidden);

        // Activate look-away past threshold -> banner becomes visible with chamber-aware text.
        let expected_copy = chamber_admonishment_banner("kennel_cage", true);
        {
            let mut gp = app.world_mut().resource_mut::<GazePunishmentState>();
            gp.active = true;
            gp.looking_away = true;
            gp.punishment_level = 0.65;
            gp.banner_alpha = 1.0;
            gp.admonishment_text = expected_copy;
        }
        app.update();
        let vis1 = *app
            .world_mut()
            .query_filtered::<&Visibility, With<GazePunishmentBannerRoot>>()
            .single(app.world())
            .expect("banner root");
        assert_eq!(vis1, Visibility::Inherited);
        let text1 = app
            .world_mut()
            .query_filtered::<&Text, With<GazePunishmentBannerText>>()
            .single(app.world())
            .expect("banner text")
            .0
            .clone();
        assert_eq!(text1, expected_copy);

        // Gaze returns -> hidden immediately.
        {
            let mut gp = app.world_mut().resource_mut::<GazePunishmentState>();
            gp.looking_away = false;
            gp.punishment_level = 0.0;
            gp.banner_alpha = 0.0;
            gp.admonishment_text = "";
        }
        app.update();
        let vis2 = *app
            .world_mut()
            .query_filtered::<&Visibility, With<GazePunishmentBannerRoot>>()
            .single(app.world())
            .expect("banner root");
        assert_eq!(vis2, Visibility::Hidden);

        // Clean despawn on exit.
        let mut exit_sched = bevy::ecs::schedule::Schedule::default();
        exit_sched.add_systems(exit_gaze_punishment_ui);
        exit_sched.run(app.world_mut());
        assert_eq!(
            app.world_mut()
                .query::<&GazePunishmentBannerEntity>()
                .iter(app.world())
                .count(),
            0
        );
    }
}
