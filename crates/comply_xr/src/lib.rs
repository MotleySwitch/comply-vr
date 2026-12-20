pub mod calibration;
pub mod desktop;
pub mod haptics_bridge;
pub mod input;
#[cfg(feature = "openxr")]
pub mod openxr_backend;
pub mod rig;
pub mod telemetry;

use bevy::app::{App, Plugin, PluginGroup, PluginGroupBuilder, Update};
use bevy::ecs::schedule::IntoScheduleConfigs;
use comply_safety::ComplySet;
use tracing::info;

pub use calibration::{
    CalibratePostureEvent, DEFAULT_CALIBRATION_BLEND_SECS, DEFAULT_WORLD_EYE_ORIGIN,
    PostureCalibration,
};
pub use desktop::{
    DesktopMonoCamera, DesktopRigState, DesktopSimConfig, DesktopStereoEye, DesktopXrPlugin,
    compute_stereo_eye_aspect, compute_stereo_eye_offset_x, sync_desktop_stereo_eye_rig,
};
pub use haptics_bridge::{XrHapticCommand, XrHapticOutputQueue};
pub use input::{
    ANALOG_PRESS_THRESHOLD, ControllerSnapshot, HandSide, MetaInputSnapshot,
    WRIST_CUFF_LOCAL_OFFSET, XrBackendMode, XrInputSnapshot,
};
pub use rig::{
    RENDER_LAYER_LEFT_EYE, RENDER_LAYER_RIGHT_EYE, RENDER_LAYER_WORLD, RigHand, RigHead, RigRoot,
    XrEyeCamera, XrMirrorRuntimeState, compute_openxr_optical_center_uv,
};
pub use telemetry::{
    DEFAULT_RESTRAINT_MAX_STRETCH_M, ELASTIC_TENSION_EXPONENT, FocalAnchor, MotionWindowTracker,
    RESTRAINT_MAX_PULL_SPAN_M, RESTRAINT_REST_DEADZONE_M, RESTRAINT_SLACK_RADIUS_M,
    STILLNESS_WINDOW_SECS, XrTelemetry, compute_elastic_restraint_tension, compute_gaze_offsets,
    compute_restraint_pull_tension,
};

/// Resolves whether the application should run in OpenXR mode or Desktop Simulator mode.
pub const fn resolve_backend_mode(force_desktop: bool) -> XrBackendMode {
    if force_desktop || !cfg!(feature = "openxr") {
        XrBackendMode::DesktopSimulator
    } else {
        XrBackendMode::OpenXr
    }
}

/// Wraps Bevy's base plugin group (`DefaultPlugins`) with `bevy_mod_openxr::add_xr_plugins`
/// when running in OpenXR mode, or returns it unchanged in Desktop Simulator mode.
pub fn configure_base_plugins<G: PluginGroup>(
    plugins: G,
    force_desktop: bool,
) -> PluginGroupBuilder {
    #[cfg(feature = "openxr")]
    {
        if resolve_backend_mode(force_desktop) == XrBackendMode::OpenXr {
            return bevy_mod_openxr::add_xr_plugins(plugins);
        }
    }
    let _ = force_desktop;
    plugins.build()
}

/// Unified XR rig, posture calibration, telemetry, and desktop flatscreen simulator plugin.
#[derive(Default)]
pub struct ComplyXrPlugin {
    pub force_desktop: bool,
}

impl Plugin for ComplyXrPlugin {
    fn build(&self, app: &mut App) {
        let mode = resolve_backend_mode(self.force_desktop);

        app.add_message::<CalibratePostureEvent>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<XrHapticOutputQueue>()
            .init_resource::<PostureCalibration>()
            .init_resource::<MotionWindowTracker>()
            .init_resource::<XrTelemetry>()
            .init_resource::<XrMirrorRuntimeState>()
            .add_systems(
                Update,
                (
                    calibration::forward_calibrate_input,
                    calibration::update_posture_calibration,
                    rig::sync_rig_poses_to_snapshot,
                    telemetry::update_xr_telemetry,
                )
                    .chain()
                    .in_set(ComplySet::XrTelemetry),
            );

        match mode {
            XrBackendMode::DesktopSimulator => {
                app.add_plugins(DesktopXrPlugin);
            }
            XrBackendMode::OpenXr => {
                #[cfg(feature = "openxr")]
                app.add_plugins(openxr_backend::OpenXrBackendPlugin);
            }
        }

        info!(
            target: "comply::xr",
            ?mode,
            openxr_compiled = cfg!(feature = "openxr"),
            desktop_compiled = cfg!(feature = "desktop"),
            "Initialized ComplyXrPlugin"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::ButtonInput;
    use bevy::input::keyboard::KeyCode;
    use bevy::input::mouse::{AccumulatedMouseMotion, MouseButton};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use bevy::transform::components::Transform;
    use comply_safety::{ComplySafetyPlugin, ProfilePath};
    use std::time::Duration;

    #[test]
    fn looking_up_75_degrees_and_calibrating_centers_focal_anchor_without_mutating_hmd() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                20,
            )))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseMotion>()
            .add_plugins((
                TimePlugin,
                ComplySafetyPlugin,
                ComplyXrPlugin {
                    force_desktop: true,
                },
            ));

        // Spawn a focal landmark straight ahead at default eye height and visor distance.
        app.world_mut()
            .spawn((FocalAnchor::default(), Transform::from_xyz(0.0, 1.35, -2.1)));

        app.update();

        // Simulate user lying flat looking +75° upward at the ceiling.
        let pitch_75_rad = 75.0_f32.to_radians();
        app.world_mut().resource_mut::<DesktopRigState>().pitch = pitch_75_rad;
        app.update();

        let pre_telemetry = *app.world().resource::<XrTelemetry>();
        assert!(pre_telemetry.has_focal_anchor);
        assert!(
            (pre_telemetry.gaze_deviation_deg - 75.0).abs() < 0.2,
            "expected ~75 deg gaze deviation before calibration, got {}",
            pre_telemetry.gaze_deviation_deg
        );

        let local_rot_before = app
            .world()
            .resource::<XrInputSnapshot>()
            .head_local_pose
            .rotation;

        // Trigger smooth reclined calibration (default mode = Reclined).
        app.world_mut().write_message(CalibratePostureEvent {
            mode: None,
            instant: false,
        });

        // Advance smoothly across 200ms (10 frames * 20ms > 150ms blend duration).
        for _ in 0..10 {
            app.update();
        }

        let calibration = *app.world().resource::<PostureCalibration>();
        let post_telemetry = *app.world().resource::<XrTelemetry>();
        let local_rot_after = app
            .world()
            .resource::<XrInputSnapshot>()
            .head_local_pose
            .rotation;

        assert!(calibration.calibrated);
        assert!(calibration.is_settled());
        // Golden VR rule: local HMD orientation is NEVER overwritten by calibration.
        assert_eq!(local_rot_before, local_rot_after);
        // Focal anchor now sits dead-center in world view.
        assert!(
            post_telemetry.gaze_deviation_deg < 0.05,
            "expected ~0 deg gaze deviation after reclined calibration, got {}",
            post_telemetry.gaze_deviation_deg
        );
    }

    #[test]
    fn openxr_optical_center_uv_handles_symmetric_asymmetric_and_clamped_fovs() {
        use bevy::math::Vec2;

        // Symmetric FOV -> dead center (0.5, 0.5).
        let sym = compute_openxr_optical_center_uv(-0.8, 0.8, -0.7, 0.7);
        assert!((sym - Vec2::splat(0.5)).length() < 1e-5);

        // Typical canted/asymmetrical Quest left eye: narrower nasal (+right), wider temporal (-left),
        // slightly larger down than up -> u > 0.5, v < 0.5.
        let left_asym = compute_openxr_optical_center_uv(-0.92, 0.70, -0.82, 0.68);
        assert!(left_asym.x > 0.52 && left_asym.x <= 0.85);
        assert!(left_asym.y < 0.48 && left_asym.y >= 0.15);

        // Extreme asymmetry clamps strictly inside [0.15, 0.85].
        let extreme = compute_openxr_optical_center_uv(-1.4, 0.02, -0.02, 1.4);
        assert!((0.15..=0.85).contains(&extreme.x));
        assert!((0.15..=0.85).contains(&extreme.y));

        // Non-finite / degenerate inputs fall back safely to (0.5, 0.5).
        assert_eq!(
            compute_openxr_optical_center_uv(f32::NAN, 0.8, -0.7, 0.7),
            Vec2::splat(0.5)
        );
        assert_eq!(
            compute_openxr_optical_center_uv(0.5, 0.5, 0.0, 0.0),
            Vec2::splat(0.5)
        );
    }
}
