use std::borrow::Cow;

use bevy::app::{App, Plugin, PreUpdate, Startup, Update};
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Camera, ManualTextureViewHandle};
use bevy::ecs::entity::Entity;
use bevy::ecs::message::{MessageReader, MessageWriter};
use bevy::ecs::query::{Or, With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Local, Query, Res, ResMut};
use bevy::math::{Isometry3d, Vec2};
use bevy::render::texture::ManualTextureViews;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_mod_openxr::action_binding::{OxrSendActionBindings, OxrSuggestActionBinding};
use bevy_mod_openxr::action_set_attaching::OxrAttachActionSet;
use bevy_mod_openxr::action_set_syncing::{OxrActionSetSyncSet, OxrSyncActionSet};
use bevy_mod_openxr::openxr_session_running;
use bevy_mod_openxr::render::{XR_TEXTURE_INDEX, insert_texture_views};
use bevy_mod_openxr::resources::{
    OxrCurrentSessionConfig, OxrFrameState, OxrInstance, OxrSessionStarted, OxrViews,
};
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_xr::camera::XrCamera;
use bevy_mod_xr::session::{
    XrCreateSessionMessage, XrFirst, XrHandleEvents, XrPreDestroySession, XrPreSessionEnd,
    XrRenderSystems, XrSessionCreated, XrSessionDestroyedMessage, XrState, XrStateChanged,
    XrTrackingRoot, session_available,
};
use bevy_mod_xr::spaces::{XrSpaceLocationFlags, XrSpaceSyncSet};
use comply_safety::{ComplySet, EmergencyEjectEvent, SafewordInputState};
use openxr::{
    Action, ActionSet, Duration as XrDuration, Haptic, HapticVibration, Path, Posef,
    ReferenceSpaceType, Vector2f,
};
use tracing::{error, info, warn};

use crate::haptics_bridge::{XrHapticCommand, XrHapticOutputQueue};
use crate::input::{HandSide, XrBackendMode, XrInputSnapshot};
use crate::rig::{
    RENDER_LAYER_LEFT_EYE, RENDER_LAYER_RIGHT_EYE, RENDER_LAYER_WORLD, RigHand, RigHead, RigRoot,
    XrEyeCamera, XrMirrorRuntimeState, compute_openxr_optical_center_uv,
};

/// Holds active OpenXR action set and core controller actions for COMPLY // VR.
#[derive(Resource)]
struct ComplyOxrActions {
    action_set: ActionSet,
    left_hand_path: Path,
    right_hand_path: Path,
    hand_pose: Action<Posef>,
    trigger: Action<f32>,
    grip: Action<f32>,
    menu: Action<bool>,
    joystick: Action<Vector2f>,
    haptic: Action<Haptic>,
}

/// OpenXR runtime plugin wired to `bevy_mod_xr` and `bevy_mod_openxr`.
pub struct OpenXrBackendPlugin;

impl Plugin for OpenXrBackendPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(XrBackendMode::OpenXr)
            .add_systems(Startup, create_openxr_actions.run_if(session_available))
            .add_systems(XrSessionCreated, attach_openxr_rig_and_actions)
            .add_systems(XrPreSessionEnd, on_openxr_pre_session_end)
            .add_systems(XrPreDestroySession, cleanup_openxr_on_session_destroy)
            .add_systems(OxrSendActionBindings, suggest_openxr_action_bindings)
            .add_systems(
                XrFirst,
                sync_openxr_camera_activity.after(XrHandleEvents::FrameLoop),
            )
            .add_systems(
                PreUpdate,
                queue_action_set_sync
                    .before(OxrActionSetSyncSet)
                    .run_if(openxr_session_running),
            )
            .add_systems(
                PreUpdate,
                (
                    handle_openxr_session_restart,
                    poll_openxr_keyboard_fallback.before(ComplySet::SafetyWatchdog),
                ),
            )
            .add_systems(
                PreUpdate,
                poll_openxr_input_snapshot
                    .after(OxrActionSetSyncSet)
                    .after(XrSpaceSyncSet)
                    .after(poll_openxr_keyboard_fallback)
                    .before(ComplySet::SafetyWatchdog)
                    .run_if(openxr_session_running),
            )
            .add_systems(
                PreUpdate,
                emergency_stop_openxr_haptics
                    .after(ComplySet::SafetyWatchdog)
                    .run_if(openxr_session_running),
            )
            .add_systems(
                Update,
                (
                    attach_stereo_eye_render_layers,
                    sync_openxr_mirror_runtime_state,
                )
                    .in_set(ComplySet::XrTelemetry),
            )
            .add_systems(
                Update,
                flush_openxr_haptics
                    .after(ComplySet::VisualAndHaptics)
                    .run_if(openxr_session_running),
            );

        info!(target: "comply::xr", "OpenXR backend plugin registered");
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(XrPreDestroySession, reset_openxr_render_session_state)
            .add_systems(
                Render,
                guard_openxr_swapchain_views
                    .in_set(XrRenderSystems::PreRender)
                    .after(insert_texture_views)
                    .before(RenderSystems::PrepareViews),
            );
    }
}

/// Returns `true` only when the OpenXR frame loop is actively running (`OxrSessionStarted(true)`,
/// not `XrState::Stopping`) and `OxrFrameState::should_render` permits acquiring/submitting views.
pub(crate) fn openxr_should_render_frame(
    started: Option<&OxrSessionStarted>,
    xr_state: Option<&XrState>,
    frame_state: Option<&OxrFrameState>,
) -> bool {
    let frame_loop_active =
        started.is_some_and(|s| s.0) && xr_state.is_some_and(|s| *s != XrState::Stopping);
    frame_loop_active && frame_state.is_some_and(|f| f.should_render)
}

/// Unconditionally keeps `XrCamera::is_active` synchronized with OpenXR suspend/resume state so
/// removing the headset (`STOPPING` / `IDLE` / `READY`) immediately halts XR camera extraction
/// even while `bevy_mod_openxr::render::update_cameras` is gated off by `should_run_frame_loop`.
fn sync_openxr_camera_activity(
    started: Option<Res<OxrSessionStarted>>,
    xr_state: Option<Res<XrState>>,
    frame_state: Option<Res<OxrFrameState>>,
    mut cameras: Query<&mut Camera, With<XrCamera>>,
) {
    let should_render = openxr_should_render_frame(
        started.as_deref(),
        xr_state.as_deref(),
        frame_state.as_deref(),
    );
    for mut cam in &mut cameras {
        if cam.is_active != should_render {
            cam.is_active = should_render;
        }
    }
}

/// Deactivates XR eye cameras and clears live session/tracking flags right before `xrEndSession`.
fn on_openxr_pre_session_end(
    mut cameras: Query<&mut Camera, With<XrCamera>>,
    mut snapshot: ResMut<XrInputSnapshot>,
    mut mirror_state: ResMut<XrMirrorRuntimeState>,
) {
    for mut cam in &mut cameras {
        cam.is_active = false;
    }
    snapshot.session_running = false;
    snapshot.head_tracked = false;
    snapshot.left.tracked = false;
    snapshot.right.tracked = false;
    mirror_state.should_render = false;
}

/// Releases main-world rig spaces and resets session state before `destroy_xr_session` runs so a
/// recreated session (`LOSS_PENDING` / headset reconnect) starts cleanly without stale handles.
fn cleanup_openxr_on_session_destroy(
    mut commands: Commands,
    rig_entities: Query<Entity, Or<(With<RigHead>, With<RigHand>)>>,
    started: Option<ResMut<OxrSessionStarted>>,
    views: Option<ResMut<OxrViews>>,
    mut snapshot: ResMut<XrInputSnapshot>,
    mut mirror_state: ResMut<XrMirrorRuntimeState>,
) {
    for entity in &rig_entities {
        commands.entity(entity).despawn();
    }
    if let Some(mut started) = started {
        started.0 = false;
    }
    if let Some(mut views) = views {
        views.0.clear();
    }
    commands.remove_resource::<OxrFrameState>();

    snapshot.session_running = false;
    snapshot.head_tracked = false;
    snapshot.left.tracked = false;
    snapshot.right.tracked = false;
    mirror_state.should_render = false;
}

/// Resets extracted OpenXR session state in the Render World before `destroy_xr_session`.
fn reset_openxr_render_session_state(
    mut commands: Commands,
    started: Option<ResMut<OxrSessionStarted>>,
    views: Option<ResMut<OxrViews>>,
) {
    if let Some(mut started) = started {
        started.0 = false;
    }
    if let Some(mut views) = views {
        views.0.clear();
    }
    commands.remove_resource::<OxrFrameState>();
}

/// Prevents Bevy's renderer from targeting stale or unacquired OpenXR swapchain images in
/// `ManualTextureViews` whenever the frame loop is suspended or `should_render` is false.
fn guard_openxr_swapchain_views(
    started: Option<Res<OxrSessionStarted>>,
    xr_state: Option<Res<XrState>>,
    frame_state: Option<Res<OxrFrameState>>,
    mut manual_texture_views: Option<ResMut<ManualTextureViews>>,
) {
    if openxr_should_render_frame(
        started.as_deref(),
        xr_state.as_deref(),
        frame_state.as_deref(),
    ) {
        return;
    }
    if let Some(views) = manual_texture_views.as_deref_mut() {
        views.remove(&ManualTextureViewHandle(XR_TEXTURE_INDEX));
        views.remove(&ManualTextureViewHandle(XR_TEXTURE_INDEX + 1));
    }
}

/// Automatically requests OpenXR session recreation after `LOSS_PENDING` (`should_restart = true`)
/// completes asynchronous render-world destruction and emits `XrSessionDestroyedMessage`.
fn handle_openxr_session_restart(
    mut pending_restart: Local<bool>,
    mut state_events: MessageReader<XrStateChanged>,
    mut destroyed_events: MessageReader<XrSessionDestroyedMessage>,
    mut create_session: MessageWriter<XrCreateSessionMessage>,
) {
    for XrStateChanged(state) in state_events.read() {
        match *state {
            XrState::Exiting { should_restart } => {
                *pending_restart = should_restart;
            }
            XrState::Running | XrState::Ready => {
                *pending_restart = false;
            }
            _ => {}
        }
    }

    if destroyed_events.read().next().is_some() && *pending_restart {
        *pending_restart = false;
        create_session.write_default();
        info!(
            target: "comply::xr",
            "Re-creating OpenXR session after LOSS_PENDING destruction"
        );
    }
}

/// Assigns stereoscopic Left (`XrCamera(0)`) and Right (`XrCamera(1)`) `RenderLayers` and
/// [`XrEyeCamera`] tags to OpenXR eye cameras so SBS/TB stereo video meshes and desktop mirror
/// capture work per eye without leaking OpenXR types into `comply_visuals`.
fn attach_stereo_eye_render_layers(
    mut commands: Commands,
    cameras: Query<(Entity, &XrCamera), Without<RenderLayers>>,
) {
    for (entity, xr_cam) in &cameras {
        let (hand_side, eye_layer) = if xr_cam.0 == 0 {
            (HandSide::Left, RENDER_LAYER_LEFT_EYE)
        } else {
            (HandSide::Right, RENDER_LAYER_RIGHT_EYE)
        };
        commands.entity(entity).insert((
            RenderLayers::from_layers(&[RENDER_LAYER_WORLD, eye_layer]),
            XrEyeCamera(hand_side),
        ));
    }
}

/// Syncs `OxrFrameState::should_render`, swapchain eye resolution, and per-eye asymmetrical optical
/// center UVs from `OxrViews` into [`XrMirrorRuntimeState`].
fn sync_openxr_mirror_runtime_state(
    started: Option<Res<OxrSessionStarted>>,
    xr_state: Option<Res<XrState>>,
    frame_state: Option<Res<OxrFrameState>>,
    views: Option<Res<OxrViews>>,
    session_cfg: Option<Res<OxrCurrentSessionConfig>>,
    mut mirror_state: ResMut<XrMirrorRuntimeState>,
) {
    mirror_state.should_render = openxr_should_render_frame(
        started.as_deref(),
        xr_state.as_deref(),
        frame_state.as_deref(),
    );
    if let Some(cfg) = session_cfg.as_deref() {
        mirror_state.eye_resolution = cfg.resolution;
    }
    if let Some(xr_views) = views.as_deref() {
        if let Some(left) = xr_views.first() {
            mirror_state.left_optical_center_uv = compute_openxr_optical_center_uv(
                left.fov.angle_left,
                left.fov.angle_right,
                left.fov.angle_down,
                left.fov.angle_up,
            );
        }
        if let Some(right) = xr_views.get(1) {
            mirror_state.right_optical_center_uv = compute_openxr_optical_center_uv(
                right.fov.angle_left,
                right.fov.angle_right,
                right.fov.angle_down,
                right.fov.angle_up,
            );
        }
    }
}

fn create_openxr_actions(mut commands: Commands, instance: Res<OxrInstance>) {
    let action_set = match instance.create_action_set("comply_core", "COMPLY Core Actions", 0) {
        Ok(set) => set,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create OpenXR ActionSet");
            return;
        }
    };

    let (Ok(left_hand_path), Ok(right_hand_path)) = (
        instance.string_to_path("/user/hand/left"),
        instance.string_to_path("/user/hand/right"),
    ) else {
        error!(target: "comply::xr", "Failed to resolve OpenXR hand subaction paths");
        return;
    };

    let subactions = [left_hand_path, right_hand_path];

    let hand_pose = match action_set.create_action::<Posef>("hand_pose", "Hand Pose", &subactions) {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create hand_pose action");
            return;
        }
    };
    let trigger = match action_set.create_action::<f32>("trigger", "Trigger", &subactions) {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create trigger action");
            return;
        }
    };
    let grip = match action_set.create_action::<f32>("grip", "Grip", &subactions) {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create grip action");
            return;
        }
    };
    let menu = match action_set.create_action::<bool>("menu", "Menu", &subactions) {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create menu action");
            return;
        }
    };
    let haptic = match action_set.create_action::<Haptic>("haptic", "Haptic Feedback", &subactions)
    {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create haptic action");
            return;
        }
    };
    let joystick = match action_set.create_action::<Vector2f>("joystick", "Joystick", &subactions) {
        Ok(action) => action,
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create joystick action");
            return;
        }
    };

    commands.insert_resource(ComplyOxrActions {
        action_set,
        left_hand_path,
        right_hand_path,
        hand_pose,
        trigger,
        grip,
        menu,
        joystick,
        haptic,
    });
}

fn attach_openxr_rig_and_actions(
    mut commands: Commands,
    session: Res<OxrSession>,
    actions: Option<Res<ComplyOxrActions>>,
    tracking_root: Query<Entity, With<XrTrackingRoot>>,
    mut attach: MessageWriter<OxrAttachActionSet>,
) {
    // Reuse the single XrTrackingRoot spawned by XrSessionPlugin so late-latching remains valid.
    if let Ok(root_entity) = tracking_root.single() {
        commands.entity(root_entity).insert(RigRoot);
    } else {
        warn!(target: "comply::xr", "Expected existing XrTrackingRoot entity from XrSessionPlugin");
    }

    // XrSpace requires XrTracker, whose on_add hook automatically parents it under XrTrackingRoot.
    match session.create_reference_space(ReferenceSpaceType::VIEW, Isometry3d::IDENTITY) {
        Ok(view_space) => {
            commands.spawn((RigHead, view_space.0));
        }
        Err(err) => {
            error!(target: "comply::xr", error = %err, "Failed to create OpenXR VIEW space");
        }
    }

    let Some(actions) = actions else {
        warn!(target: "comply::xr", "ComplyOxrActions missing during XrSessionCreated");
        return;
    };

    for (side, path) in [
        (HandSide::Left, actions.left_hand_path),
        (HandSide::Right, actions.right_hand_path),
    ] {
        match session.create_action_space(&actions.hand_pose, path, Isometry3d::IDENTITY) {
            Ok(space) => {
                commands.spawn((RigHand(side), space));
            }
            Err(err) => {
                warn!(target: "comply::xr", ?side, error = %err, "Failed to create hand action space");
            }
        }
    }

    attach.write(OxrAttachActionSet(actions.action_set.clone()));
    info!(target: "comply::xr", "OpenXR tracking root linked, VIEW and hand spaces spawned");
}

fn suggest_openxr_action_bindings(
    actions: Option<Res<ComplyOxrActions>>,
    mut suggest: MessageWriter<OxrSuggestActionBinding>,
) {
    let Some(actions) = actions else {
        return;
    };

    // Meta Quest / Oculus Touch controllers
    suggest_profile(
        &mut suggest,
        &actions,
        "/interaction_profiles/oculus/touch_controller",
        &[
            "/user/hand/left/input/aim/pose",
            "/user/hand/right/input/aim/pose",
        ],
        &[
            "/user/hand/left/input/trigger/value",
            "/user/hand/right/input/trigger/value",
        ],
        &[
            "/user/hand/left/input/squeeze/value",
            "/user/hand/right/input/squeeze/value",
        ],
        &[
            "/user/hand/left/input/menu/click",
            "/user/hand/right/input/b/click",
        ],
        &[
            "/user/hand/left/input/thumbstick",
            "/user/hand/right/input/thumbstick",
        ],
    );

    // Valve Index controllers
    suggest_profile(
        &mut suggest,
        &actions,
        "/interaction_profiles/valve/index_controller",
        &[
            "/user/hand/left/input/aim/pose",
            "/user/hand/right/input/aim/pose",
        ],
        &[
            "/user/hand/left/input/trigger/value",
            "/user/hand/right/input/trigger/value",
        ],
        &[
            "/user/hand/left/input/squeeze/value",
            "/user/hand/right/input/squeeze/value",
        ],
        &[
            "/user/hand/left/input/b/click",
            "/user/hand/right/input/b/click",
        ],
        &[
            "/user/hand/left/input/joystick",
            "/user/hand/right/input/joystick",
        ],
    );

    // Universal Khronos Simple Controller fallback (no thumbstick)
    suggest_profile(
        &mut suggest,
        &actions,
        "/interaction_profiles/khr/simple_controller",
        &[
            "/user/hand/left/input/aim/pose",
            "/user/hand/right/input/aim/pose",
        ],
        &[
            "/user/hand/left/input/select/click",
            "/user/hand/right/input/select/click",
        ],
        &[
            "/user/hand/left/input/select/click",
            "/user/hand/right/input/select/click",
        ],
        &[
            "/user/hand/left/input/menu/click",
            "/user/hand/right/input/menu/click",
        ],
        &[],
    );
}

fn suggest_profile(
    suggest: &mut MessageWriter<OxrSuggestActionBinding>,
    actions: &ComplyOxrActions,
    profile: &'static str,
    pose_paths: &[&'static str],
    trigger_paths: &[&'static str],
    grip_paths: &[&'static str],
    menu_paths: &[&'static str],
    joystick_paths: &[&'static str],
) {
    let to_cows = |paths: &[&'static str]| paths.iter().copied().map(Cow::Borrowed).collect();

    suggest.write(OxrSuggestActionBinding {
        action: actions.hand_pose.as_raw(),
        interaction_profile: Cow::Borrowed(profile),
        bindings: to_cows(pose_paths),
    });
    suggest.write(OxrSuggestActionBinding {
        action: actions.trigger.as_raw(),
        interaction_profile: Cow::Borrowed(profile),
        bindings: to_cows(trigger_paths),
    });
    suggest.write(OxrSuggestActionBinding {
        action: actions.grip.as_raw(),
        interaction_profile: Cow::Borrowed(profile),
        bindings: to_cows(grip_paths),
    });
    suggest.write(OxrSuggestActionBinding {
        action: actions.menu.as_raw(),
        interaction_profile: Cow::Borrowed(profile),
        bindings: to_cows(menu_paths),
    });
    if !joystick_paths.is_empty() {
        suggest.write(OxrSuggestActionBinding {
            action: actions.joystick.as_raw(),
            interaction_profile: Cow::Borrowed(profile),
            bindings: to_cows(joystick_paths),
        });
    }
    suggest.write(OxrSuggestActionBinding {
        action: actions.haptic.as_raw(),
        interaction_profile: Cow::Borrowed(profile),
        bindings: to_cows(&[
            "/user/hand/left/output/haptic",
            "/user/hand/right/output/haptic",
        ]),
    });
}

fn queue_action_set_sync(
    actions: Option<Res<ComplyOxrActions>>,
    mut sync_writer: MessageWriter<OxrSyncActionSet>,
) {
    if let Some(actions) = actions {
        sync_writer.write(OxrSyncActionSet(actions.action_set.clone()));
    }
}

fn poll_openxr_input_snapshot(
    session: Res<OxrSession>,
    actions: Option<Res<ComplyOxrActions>>,
    head_flags: Query<&XrSpaceLocationFlags, With<RigHead>>,
    hand_flags: Query<(&RigHand, &XrSpaceLocationFlags)>,
    mut snapshot: ResMut<XrInputSnapshot>,
    mut safeword_input: ResMut<SafewordInputState>,
) {
    snapshot.mode = XrBackendMode::OpenXr;
    snapshot.session_running = true;

    if let Ok(flags) = head_flags.single() {
        snapshot.head_tracked = flags.position_tracked || flags.rotation_tracked;
    }

    for (hand, flags) in &hand_flags {
        let tracked = flags.position_tracked || flags.rotation_tracked;
        match hand.0 {
            HandSide::Left => snapshot.left.tracked = tracked,
            HandSide::Right => snapshot.right.tracked = tracked,
        }
    }

    let Some(actions) = actions else {
        return;
    };

    let left_trigger = actions
        .trigger
        .state(&session, actions.left_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(0.0);
    let right_trigger = actions
        .trigger
        .state(&session, actions.right_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(0.0);

    let left_grip = actions
        .grip
        .state(&session, actions.left_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(0.0);
    let right_grip = actions
        .grip
        .state(&session, actions.right_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(0.0);

    let left_menu = actions
        .menu
        .state(&session, actions.left_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(false);
    let right_menu = actions
        .menu
        .state(&session, actions.right_hand_path)
        .map(|s| s.current_state)
        .unwrap_or(false);

    let prev_left_menu = snapshot.left.menu_pressed;
    let prev_right_menu = snapshot.right.menu_pressed;

    snapshot.left.set_trigger(left_trigger);
    snapshot.left.set_grip(left_grip);
    snapshot.left.menu_pressed = left_menu;

    snapshot.right.set_trigger(right_trigger);
    snapshot.right.set_grip(right_grip);
    snapshot.right.menu_pressed = right_menu;

    // Poll thumbstick / joystick state for both hands (used for VR menu scrolling).
    let left_joystick = actions
        .joystick
        .state(&session, actions.left_hand_path)
        .map(|s| Vec2::new(s.current_state.x, s.current_state.y))
        .unwrap_or(Vec2::ZERO);
    let right_joystick = actions
        .joystick
        .state(&session, actions.right_hand_path)
        .map(|s| Vec2::new(s.current_state.x, s.current_state.y))
        .unwrap_or(Vec2::ZERO);
    snapshot.left.joystick = left_joystick;
    snapshot.right.joystick = right_joystick;

    // VR controller menu double-tap safeword (mirrors desktop Esc double-tap).
    // A rising edge on either controller's Menu button counts as a tap; the watchdog's
    // existing double-tap window (`DOUBLE_TAP_WINDOW_SECS`) arms on the first tap and
    // triggers `EmergencyEjectEvent` on the second tap within the window.
    let left_menu_rising = left_menu && !prev_left_menu;
    let right_menu_rising = right_menu && !prev_right_menu;
    if left_menu_rising || right_menu_rising {
        safeword_input.quick_tap_pressed = true;
    }

    // VR controller gestures (OR'd with keyboard fallback populated by `poll_openxr_keyboard_fallback`):
    // - Left Menu rising edge (when not holding safeword chord) -> Meta-Pause toggle.
    // - Right Menu rising edge (when not holding safeword chord) -> Posture Calibration.
    let chord_active = snapshot.is_safeword_chord_held();
    let vr_pause = !chord_active && left_menu && !prev_left_menu;
    let vr_calibrate = !chord_active && right_menu && !prev_right_menu;

    snapshot.meta.pause_toggled |= vr_pause;
    snapshot.meta.calibrate_posture_pressed |= vr_calibrate;

    safeword_input.chord_held |= chord_active;
    safeword_input.pause_toggled |= vr_pause;
}

/// Runs unconditionally in `PreUpdate` before `ComplySet::SafetyWatchdog` even if the OpenXR
/// session is paused/unfocused, providing desktop keyboard safeword (`Esc` double-tap /
/// `Shift+Esc`), Pause (`Space`), and Posture Calibration (`C`) fallback in OpenXR VR mode.
fn poll_openxr_keyboard_fallback(
    keys: Option<Res<bevy::input::ButtonInput<bevy::input::keyboard::KeyCode>>>,
    xr_state: Option<Res<XrState>>,
    started: Option<Res<OxrSessionStarted>>,
    mut snapshot: ResMut<XrInputSnapshot>,
    mut safeword_input: ResMut<SafewordInputState>,
) {
    use bevy::input::keyboard::KeyCode;
    if !started.as_deref().is_some_and(|s| s.0)
        || !matches!(xr_state.as_deref(), Some(XrState::Running))
    {
        snapshot.session_running = false;
        snapshot.head_tracked = false;
        snapshot.left.tracked = false;
        snapshot.right.tracked = false;
    }
    let (esc_just, shift_esc_held, space_just, cal_just) = if let Some(k) = keys.as_deref() {
        let shift = k.pressed(KeyCode::ShiftLeft) || k.pressed(KeyCode::ShiftRight);
        (
            k.just_pressed(KeyCode::Escape),
            shift && k.pressed(KeyCode::Escape),
            k.just_pressed(KeyCode::Space),
            k.just_pressed(KeyCode::KeyC),
        )
    } else {
        (false, false, false, false)
    };

    snapshot.meta.safeword_quick_tap = esc_just;
    snapshot.meta.safeword_chord_held = shift_esc_held;
    snapshot.meta.pause_toggled = space_just;
    snapshot.meta.calibrate_posture_pressed = cal_just;

    // Reset per-frame edge/chord state cleanly so pausing the XR session never leaves a stale latch.
    safeword_input.chord_held = shift_esc_held;
    safeword_input.quick_tap_pressed = esc_just;
    safeword_input.pause_toggled = space_just;
}

fn emergency_stop_openxr_haptics(
    mut eject_events: MessageReader<EmergencyEjectEvent>,
    session: Res<OxrSession>,
    actions: Option<Res<ComplyOxrActions>>,
    queue: Res<XrHapticOutputQueue>,
) {
    if eject_events.read().next().is_none() {
        return;
    }
    let _ = queue.drain_all();
    let Some(actions) = actions else {
        return;
    };
    let _ = actions
        .haptic
        .stop_feedback(&session, actions.left_hand_path);
    let _ = actions
        .haptic
        .stop_feedback(&session, actions.right_hand_path);
}

fn flush_openxr_haptics(
    session: Res<OxrSession>,
    actions: Option<Res<ComplyOxrActions>>,
    queue: Res<XrHapticOutputQueue>,
) {
    let commands = queue.drain_all();
    if commands.is_empty() {
        return;
    }
    let Some(actions) = actions else {
        return;
    };

    for cmd in commands {
        match cmd {
            XrHapticCommand::Pulse {
                hand,
                amplitude,
                frequency_hz,
                duration_ns,
            } => {
                let path = match hand {
                    HandSide::Left => actions.left_hand_path,
                    HandSide::Right => actions.right_hand_path,
                };
                let amp = if amplitude.is_finite() {
                    amplitude.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let freq = if frequency_hz.is_finite() {
                    frequency_hz.max(0.0)
                } else {
                    0.0
                };
                let vib = HapticVibration::new()
                    .amplitude(amp)
                    .frequency(freq)
                    .duration(XrDuration::from_nanos(duration_ns.max(1_000_000)));
                let _ = actions.haptic.apply_feedback(&session, path, &vib);
            }
            XrHapticCommand::Stop { hand } => {
                let path = match hand {
                    HandSide::Left => actions.left_hand_path,
                    HandSide::Right => actions.right_hand_path,
                };
                let _ = actions.haptic.stop_feedback(&session, path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::input::{ControllerSnapshot, XrInputSnapshot};
    use bevy::app::App;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{
        ComplySafetyPlugin, ProfilePath, SafetyConfig, SafetyWatchdogState, SafewordInputState,
        SafewordTriggerReason,
    };
    use std::time::Duration;

    /// Minimal app with only the safety watchdog plugin, driving time manually.
    fn vr_safeword_test_app() -> App {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                200,
            )))
            .add_plugins((TimePlugin, ComplySafetyPlugin));
        app
    }

    /// Simulates what `poll_openxr_input_snapshot` does on a controller Menu rising edge:
    /// sets `XrInputSnapshot.left.menu_pressed` and pulses `SafewordInputState.quick_tap_pressed`.
    fn simulate_menu_tap(app: &mut App, pressed: bool) {
        let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
        snap.left.menu_pressed = pressed;
        drop(snap);
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = pressed;
    }

    #[test]
    fn vr_controller_menu_double_tap_within_window_triggers_emergency_eject() {
        let mut app = vr_safeword_test_app();
        app.update(); // boot

        app.insert_resource(XrInputSnapshot {
            left: ControllerSnapshot {
                tracked: true,
                menu_pressed: false,
                ..Default::default()
            },
            ..Default::default()
        });

        // Frame 1: first controller Menu tap (rising edge) -> watchdog arms the double-tap window.
        simulate_menu_tap(&mut app, true);
        app.update();
        assert!(
            !app.world().resource::<SafetyConfig>().emergency_triggered,
            "first tap must not eject"
        );
        assert!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .time_since_last_tap
                .is_some(),
            "first tap must arm the double-tap window"
        );

        // Frame 2: release Menu, no tap this frame -> window stays open.
        simulate_menu_tap(&mut app, false);
        app.update();
        assert!(
            !app.world().resource::<SafetyConfig>().emergency_triggered,
            "release frame must not eject"
        );

        // Frame 3: second controller Menu tap within the 0.50s window -> emergency eject.
        simulate_menu_tap(&mut app, true);
        app.update();
        assert!(
            app.world().resource::<SafetyConfig>().emergency_triggered,
            "VR controller menu double-tap must trigger emergency eject"
        );
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .last_trigger_reason,
            Some(SafewordTriggerReason::DoubleTapEscape),
            "double-tap from controller menu must be recorded as DoubleTapEscape"
        );
    }

    #[test]
    fn vr_controller_menu_double_tap_from_either_hand_triggers_emergency_eject() {
        let mut app = vr_safeword_test_app();
        app.update(); // boot

        app.insert_resource(XrInputSnapshot {
            left: ControllerSnapshot {
                tracked: true,
                menu_pressed: false,
                ..Default::default()
            },
            right: ControllerSnapshot {
                tracked: true,
                menu_pressed: false,
                ..Default::default()
            },
            ..Default::default()
        });

        // First tap on the right hand.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.right.menu_pressed = true;
        }
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        assert!(
            !app.world().resource::<SafetyConfig>().emergency_triggered,
            "first tap must not eject"
        );

        // Release both.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.right.menu_pressed = false;
        }
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = false;
        app.update();

        // Second tap on the left hand (cross-hand double-tap) -> still triggers.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.left.menu_pressed = true;
        }
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        assert!(
            app.world().resource::<SafetyConfig>().emergency_triggered,
            "cross-hand controller menu double-tap must trigger emergency eject"
        );
    }

    #[test]
    fn vr_controller_menu_slow_second_tap_outside_window_does_not_trigger() {
        let mut app = vr_safeword_test_app();
        app.update(); // boot

        app.insert_resource(XrInputSnapshot {
            left: ControllerSnapshot {
                tracked: true,
                menu_pressed: false,
                ..Default::default()
            },
            ..Default::default()
        });

        // First tap.
        simulate_menu_tap(&mut app, true);
        app.update();
        assert!(
            !app.world().resource::<SafetyConfig>().emergency_triggered,
            "first tap must not eject"
        );

        // Release and let the 0.50s double-tap window expire (200ms per frame;
        // window expires once elapsed > 500ms, i.e. after the 3rd idle frame).
        simulate_menu_tap(&mut app, false);
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(
            app.world()
                .resource::<SafetyWatchdogState>()
                .time_since_last_tap,
            None,
            "double-tap window must have expired"
        );

        // Second tap after the window expired -> must NOT trigger.
        simulate_menu_tap(&mut app, true);
        app.update();
        assert!(
            !app.world().resource::<SafetyConfig>().emergency_triggered,
            "slow second tap outside the window must not trigger emergency eject"
        );
    }

    #[test]
    fn attach_stereo_eye_render_layers_tags_xr_cameras_with_hand_and_layers() {
        use super::*;

        let mut app = App::new();
        app.add_systems(Update, attach_stereo_eye_render_layers);

        let cam_l = app.world_mut().spawn(XrCamera(0)).id();
        let cam_r = app.world_mut().spawn(XrCamera(1)).id();
        app.update();

        assert_eq!(
            app.world().get::<XrEyeCamera>(cam_l),
            Some(&XrEyeCamera(HandSide::Left))
        );
        assert_eq!(
            app.world().get::<XrEyeCamera>(cam_r),
            Some(&XrEyeCamera(HandSide::Right))
        );

        let layers_l = app
            .world()
            .get::<RenderLayers>(cam_l)
            .expect("left render layers");
        let layers_r = app
            .world()
            .get::<RenderLayers>(cam_r)
            .expect("right render layers");
        assert!(layers_l.intersects(&RenderLayers::layer(RENDER_LAYER_WORLD)));
        assert!(layers_l.intersects(&RenderLayers::layer(RENDER_LAYER_LEFT_EYE)));
        assert!(!layers_l.intersects(&RenderLayers::layer(RENDER_LAYER_RIGHT_EYE)));
        assert!(layers_r.intersects(&RenderLayers::layer(RENDER_LAYER_WORLD)));
        assert!(layers_r.intersects(&RenderLayers::layer(RENDER_LAYER_RIGHT_EYE)));
        assert!(!layers_r.intersects(&RenderLayers::layer(RENDER_LAYER_LEFT_EYE)));
    }

    #[test]
    fn openxr_suspend_and_resume_deactivates_cameras_and_clears_tracking() {
        use super::*;
        use bevy::app::{Startup, Update};
        use bevy::camera::Camera3d;

        let mut app = App::new();
        app.insert_resource(XrState::Running)
            .insert_resource(OxrSessionStarted(true))
            .insert_resource(OxrFrameState(openxr::FrameState {
                predicted_display_time: openxr::Time::from_nanos(1),
                predicted_display_period: openxr::Duration::from_nanos(11_111_111),
                should_render: true,
            }))
            .init_resource::<XrInputSnapshot>()
            .init_resource::<SafewordInputState>()
            .init_resource::<XrMirrorRuntimeState>()
            .add_systems(Startup, |mut cmds: Commands| {
                cmds.spawn((Camera3d::default(), XrCamera(0)));
                cmds.spawn((Camera3d::default(), XrCamera(1)));
            })
            .add_systems(
                Update,
                (
                    sync_openxr_camera_activity,
                    poll_openxr_keyboard_fallback,
                    sync_openxr_mirror_runtime_state,
                )
                    .chain(),
            );

        app.update();
        let active_cams: Vec<bool> = app
            .world_mut()
            .query_filtered::<&Camera, With<XrCamera>>()
            .iter(app.world())
            .map(|c| c.is_active)
            .collect();
        assert_eq!(active_cams, vec![true, true]);
        assert!(app.world().resource::<XrMirrorRuntimeState>().should_render);

        // Simulate headset removal -> OpenXR sends SessionState::STOPPING (stale should_render=true).
        app.insert_resource(XrState::Stopping);
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .head_tracked = true;
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .session_running = true;
        app.update();

        let stopped_cams: Vec<bool> = app
            .world_mut()
            .query_filtered::<&Camera, With<XrCamera>>()
            .iter(app.world())
            .map(|c| c.is_active)
            .collect();
        assert_eq!(
            stopped_cams,
            vec![false, false],
            "XrCamera must deactivate on STOPPING even if frame_state.should_render is stale"
        );
        assert!(!app.world().resource::<XrMirrorRuntimeState>().should_render);
        assert!(!app.world().resource::<XrInputSnapshot>().session_running);
        assert!(!app.world().resource::<XrInputSnapshot>().head_tracked);

        // end_xr_session sets OxrSessionStarted(false) -> Ready -> cameras stay inactive until session restarts + waits frame.
        app.insert_resource(OxrSessionStarted(false));
        app.insert_resource(XrState::Ready);
        app.update();
        let ready_cams: Vec<bool> = app
            .world_mut()
            .query_filtered::<&Camera, With<XrCamera>>()
            .iter(app.world())
            .map(|c| c.is_active)
            .collect();
        assert_eq!(ready_cams, vec![false, false]);

        // Place headset back on head -> begin_xr_session sets Started(true), XrState::Running, new FrameState(should_render=true).
        app.insert_resource(OxrSessionStarted(true));
        app.insert_resource(XrState::Running);
        app.insert_resource(OxrFrameState(openxr::FrameState {
            predicted_display_time: openxr::Time::from_nanos(2),
            predicted_display_period: openxr::Duration::from_nanos(11_111_111),
            should_render: true,
        }));
        app.update();
        let resumed_cams: Vec<bool> = app
            .world_mut()
            .query_filtered::<&Camera, With<XrCamera>>()
            .iter(app.world())
            .map(|c| c.is_active)
            .collect();
        assert_eq!(resumed_cams, vec![true, true]);
        assert!(app.world().resource::<XrMirrorRuntimeState>().should_render);
    }

    #[test]
    fn openxr_pre_destroy_session_cleans_up_rig_and_recovers_from_loss_pending() {
        use super::*;
        use bevy::app::Update;
        use bevy::ecs::system::RunSystemOnce;

        let mut app = App::new();
        app.init_resource::<XrInputSnapshot>()
            .init_resource::<XrMirrorRuntimeState>()
            .insert_resource(OxrSessionStarted(true))
            .insert_resource(OxrFrameState(openxr::FrameState {
                predicted_display_time: openxr::Time::from_nanos(10),
                predicted_display_period: openxr::Duration::from_nanos(11_111_111),
                should_render: true,
            }))
            .insert_resource(OxrViews(vec![openxr::View {
                pose: openxr::Posef::IDENTITY,
                fov: openxr::Fovf::default(),
            }]))
            .add_message::<XrStateChanged>()
            .add_message::<XrSessionDestroyedMessage>()
            .add_message::<XrCreateSessionMessage>()
            .add_systems(Update, handle_openxr_session_restart);

        let head = app.world_mut().spawn(RigHead).id();
        let left = app.world_mut().spawn(RigHand(HandSide::Left)).id();
        let right = app.world_mut().spawn(RigHand(HandSide::Right)).id();

        app.world_mut()
            .resource_mut::<XrMirrorRuntimeState>()
            .should_render = true;
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.session_running = true;
            snap.head_tracked = true;
            snap.left.tracked = true;
            snap.right.tracked = true;
        }

        // Run XrPreDestroySession cleanup handler.
        app.world_mut()
            .run_system_once(cleanup_openxr_on_session_destroy)
            .expect("cleanup system ran");
        app.update();

        assert!(app.world().get_entity(head).is_err());
        assert!(app.world().get_entity(left).is_err());
        assert!(app.world().get_entity(right).is_err());
        assert!(!app.world().resource::<OxrSessionStarted>().0);
        assert!(app.world().get_resource::<OxrFrameState>().is_none());
        assert!(app.world().resource::<OxrViews>().0.is_empty());
        assert!(!app.world().resource::<XrInputSnapshot>().session_running);
        assert!(!app.world().resource::<XrMirrorRuntimeState>().should_render);

        // Simulate LOSS_PENDING (`should_restart: true`) -> XrSessionDestroyedMessage -> auto XrCreateSessionMessage.
        app.world_mut()
            .write_message(XrStateChanged(XrState::Exiting {
                should_restart: true,
            }));
        app.update();
        app.world_mut().write_message(XrSessionDestroyedMessage);
        app.update();

        let create_msgs: usize = app
            .world()
            .resource::<bevy::ecs::message::Messages<XrCreateSessionMessage>>()
            .len();
        assert_eq!(
            create_msgs, 1,
            "LOSS_PENDING destruction must emit XrCreateSessionMessage to recover cleanly"
        );
    }
}
