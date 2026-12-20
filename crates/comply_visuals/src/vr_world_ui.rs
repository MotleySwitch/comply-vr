use bevy::app::{App, Plugin, PreUpdate, Startup, Update};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, Visibility};
use bevy::camera::{Camera, Camera2d, ClearColorConfig, ImageRenderTarget, RenderTarget};
use bevy::color::{Color, LinearRgba};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::{With, Without};
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut, SystemParam};
use bevy::image::{Image, ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::ButtonInput;
use bevy::input::mouse::MouseButton;
use bevy::material::AlphaMode;
use bevy::math::primitives::{Cylinder, Rectangle};
use bevy::math::{Quat, Vec2, Vec3};
use bevy::mesh::{Mesh, Mesh3d, Meshable};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::state::state::State;
use bevy::transform::components::Transform;
use bevy::ui::widget::Button;
use bevy::ui::{
    CalculatedClip, ComputedNode, Interaction, IsDefaultUiCamera, UiGlobalTransform, UiScale,
    UiStack, UiSystems,
};
use comply_director::{LifecycleProgress, SessionState};
use comply_safety::{ComplySet, SafetyConfig};
use comply_xr::{
    DEFAULT_WORLD_EYE_ORIGIN, HandSide, PostureCalibration, RENDER_LAYER_WORLD, RigHand, RigHead,
    RigRoot, XrBackendMode, XrHapticCommand, XrHapticOutputQueue, XrInputSnapshot,
};
use tracing::info;

use crate::reception::clipboard::{
    CLIPBOARD_POKE_TOUCH_DIST_M, CLIPBOARD_SCALE_RATIO, CLIPBOARD_SHEET_HEIGHT_M,
    CLIPBOARD_SHEET_WIDTH_M, CLIPBOARD_STYLUS_ENGAGE_DIST_M, ReceptionClipboardState,
};
use crate::visualizer::{MAX_FOCAL_CONVERGENCE_M, MIN_FOCAL_CONVERGENCE_M};

/// Resolution of the offscreen `bevy_ui` render texture projected into the 3D VR world.
pub const VR_UI_TEX_WIDTH: u32 = 1920;
pub const VR_UI_TEX_HEIGHT: u32 = 1080;

/// Physical width and height (meters, exact 16:9) of the world-space VR UI panel.
pub const VR_UI_PANEL_WIDTH_M: f32 = 2.14;
pub const VR_UI_PANEL_HEIGHT_M: f32 = 1.20375;

/// HiDPI UI scale factor applied while rendering the close-range `ReceptionClipboard` in OpenXR VR.
/// Keeps the offscreen render texture crisp at `1920x1080` physical pixels while giving a `~1164x655`
/// logical canvas so text and buttons sit at comfortable VR angular sizes.
pub const VR_CLIPBOARD_UI_SCALE: f32 = 1.65;

/// Offscreen `Camera2d` rendering all `bevy_ui` screens onto the 3D world-space VR UI texture.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrUiCamera;

/// 3D world-space quad displaying the live `bevy_ui` texture inside the OpenXR VR headset.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrWorldUiPanel {
    pub width_m: f32,
    pub height_m: f32,
}

/// Visual cyan laser pointer beam extending from the active VR controller toward the UI panel.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrLaserBeam;

/// Glowing cursor reticle dot projected directly onto the 3D VR UI panel hit point.
#[derive(Component, Debug, Clone, Copy)]
pub struct VrLaserReticle;

/// Short diegetic close-range stylus nib shown when the pointing hand approaches the intake clipboard (`FEAT-58`).
#[derive(Component, Debug, Clone, Copy)]
pub struct VrClipboardStylus;

/// Tracks active laser hand, previous trigger states (for rising-edge click detection), and hit UV.
#[derive(Resource, Debug, Clone, Copy)]
pub struct VrUiPointerState {
    pub active_hand: HandSide,
    pub prev_left_trigger: bool,
    pub prev_right_trigger: bool,
    pub hit_uv: Option<Vec2>,
    pub hit_world_pos: Option<Vec3>,
    pub hit_panel_rotation: Quat,
    pub ray_origin: Vec3,
    pub ray_dir: Vec3,
    pub hit_distance: f32,
    /// `true` while the laser pointer is hovering a visible, unclipped interactive UI `Button`.
    pub hovering_button: bool,
    /// Button entity currently held down by the VR laser trigger (or fallback mouse button)
    /// without re-triggering single-click `Changed<Interaction>` handlers on subsequent frames.
    pub pressed_button: Option<Entity>,
    /// `true` when close-range stylus nib mode is active near the `ReceptionClipboard`.
    pub stylus_mode: bool,
    /// World-space position of the stylus nib tip (`ray_origin + ray_dir * 0.045`).
    pub stylus_tip_pos: Vec3,
    /// Tracks rising-edge contact on the paper surface for direct poke clicking.
    pub prev_poke_touching: bool,
}

impl Default for VrUiPointerState {
    fn default() -> Self {
        Self {
            active_hand: HandSide::Right,
            prev_left_trigger: false,
            prev_right_trigger: false,
            hit_uv: None,
            hit_world_pos: None,
            hit_panel_rotation: Quat::IDENTITY,
            ray_origin: Vec3::ZERO,
            ray_dir: Vec3::NEG_Z,
            hit_distance: 2.0,
            hovering_button: false,
            pressed_button: None,
            stylus_mode: false,
            stylus_tip_pos: Vec3::ZERO,
            prev_poke_touching: false,
        }
    }
}

/// Intersects a 3D world ray `(ray_origin, ray_dir)` with a quad centered at `panel_tf` facing
/// local `+Z` with dimensions `(panel_width, panel_height)`.
///
/// Returns `Some((world_hit_pos, ui_uv, hit_distance))` when the ray strikes the front face inside
/// the panel rectangle, where `ui_uv.x ∈ [0..1]` runs left-to-right and `ui_uv.y ∈ [0..1]` runs
/// top-to-bottom (matching `bevy_ui` physical screen coordinates).
pub fn intersect_ray_with_ui_panel(
    ray_origin: Vec3,
    ray_dir: Vec3,
    panel_tf: Transform,
    panel_width: f32,
    panel_height: f32,
) -> Option<(Vec3, Vec2, f32)> {
    let dir = ray_dir.normalize_or_zero();
    if dir.length_squared() < 1e-6 {
        return None;
    }

    let panel_normal = panel_tf.rotation * Vec3::Z;
    let denom = dir.dot(panel_normal);
    // Only intersect rays approaching the front (+Z) face of the panel (not parallel or from behind).
    if denom >= -1e-4 {
        return None;
    }

    let t = (panel_tf.translation - ray_origin).dot(panel_normal) / denom;
    if !(0.015..=8.0).contains(&t) {
        return None;
    }

    let hit_world = ray_origin + dir * t;
    let inv_rot = panel_tf.rotation.inverse();
    let local = inv_rot * (hit_world - panel_tf.translation);

    let hw = (panel_width * 0.5).max(1e-4);
    let hh = (panel_height * 0.5).max(1e-4);
    if local.x.abs() > hw || local.y.abs() > hh {
        return None;
    }

    let u = (local.x / panel_width + 0.5).clamp(0.0, 1.0);
    // In 3D quad local space +Y is top, whereas in `bevy_ui` y=0 is top.
    let v = (0.5 - local.y / panel_height).clamp(0.0, 1.0);
    Some((hit_world, Vec2::new(u, v), t))
}

/// Projects all `bevy_ui` screens onto a world-space 3D diegetic panel in OpenXR VR mode and
/// enables VR controller laser-pointer aiming & trigger clicking across every session state.
///
/// Completely dormant when running in `XrBackendMode::DesktopSimulator`.
#[derive(Default)]
pub struct VrWorldUiPlugin;

impl Plugin for VrWorldUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VrUiPointerState>()
            .add_systems(Startup, setup_vr_world_ui)
            .add_systems(
                PreUpdate,
                update_vr_ui_laser_interactions.after(UiSystems::Focus),
            )
            .add_systems(
                Update,
                (sync_vr_world_ui_panel_pose, update_vr_laser_visuals)
                    .chain()
                    .in_set(ComplySet::VisualAndHaptics),
            );
    }
}

fn create_vr_ui_render_target_image() -> Image {
    #[cfg(target_arch = "wasm32")]
    let target_format = TextureFormat::Rgba8UnormSrgb;
    #[cfg(not(target_arch = "wasm32"))]
    let target_format = TextureFormat::Bgra8UnormSrgb;

    let mut img = Image::new_fill(
        Extent3d {
            width: VR_UI_TEX_WIDTH,
            height: VR_UI_TEX_HEIGHT,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        target_format,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        ..Default::default()
    });
    img
}

fn setup_vr_world_ui(
    mut commands: Commands,
    backend: Option<Res<XrBackendMode>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }
    let (Some(images), Some(meshes), Some(materials)) = (
        images.as_deref_mut(),
        meshes.as_deref_mut(),
        materials.as_deref_mut(),
    ) else {
        return;
    };

    let ui_image: Handle<Image> = images.add(create_vr_ui_render_target_image());

    // 1. Offscreen Camera2d capturing all `bevy_ui` screens BEFORE OpenXR eye cameras render (`order: -10`).
    commands.spawn((
        VrUiCamera,
        IsDefaultUiCamera,
        Camera2d,
        Tonemapping::None,
        Camera {
            order: -10,
            is_active: true,
            clear_color: ClearColorConfig::Custom(Color::NONE),
            ..Default::default()
        },
        RenderTarget::Image(ImageRenderTarget::from(ui_image.clone())),
        RenderLayers::none(),
    ));

    // 2. World-space 3D diegetic UI panel visible to BOTH OpenXR eye cameras (`RENDER_LAYER_WORLD`).
    let panel_mat = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(ui_image),
        unlit: true,
        alpha_mode: AlphaMode::Premultiplied,
        double_sided: true,
        cull_mode: None,
        ..Default::default()
    });
    commands.spawn((
        VrWorldUiPanel {
            width_m: VR_UI_PANEL_WIDTH_M,
            height_m: VR_UI_PANEL_HEIGHT_M,
        },
        Mesh3d(meshes.add(Rectangle::new(VR_UI_PANEL_WIDTH_M, VR_UI_PANEL_HEIGHT_M))),
        MeshMaterial3d(panel_mat),
        RenderLayers::layer(RENDER_LAYER_WORLD),
        Transform::from_xyz(0.0, DEFAULT_WORLD_EYE_ORIGIN.y, -2.04),
        Visibility::Inherited,
    ));

    // 3. Sleek VR controller laser pointer beam & glowing cursor reticle dot on the UI panel.
    let laser_mat = materials.add(StandardMaterial {
        base_color: Color::srgba(0.35, 0.92, 1.0, 0.72),
        emissive: LinearRgba::new(0.28, 0.88, 1.0, 1.0),
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        ..Default::default()
    });
    let reticle_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.55, 0.98, 1.0),
        emissive: LinearRgba::new(0.45, 0.96, 1.0, 1.0),
        unlit: true,
        ..Default::default()
    });

    commands.spawn((
        VrLaserBeam,
        Mesh3d(meshes.add(Cylinder::new(0.0022, 1.0).mesh().resolution(8))),
        MeshMaterial3d(laser_mat),
        RenderLayers::layer(RENDER_LAYER_WORLD),
        Transform::IDENTITY,
        Visibility::Hidden,
    ));
    commands.spawn((
        VrLaserReticle,
        Mesh3d(meshes.add(Cylinder::new(0.011, 0.002).mesh().resolution(16))),
        MeshMaterial3d(reticle_mat),
        RenderLayers::layer(RENDER_LAYER_WORLD),
        Transform::IDENTITY,
        Visibility::Hidden,
    ));

    let stylus_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.20, 0.56, 0.60),
        emissive: LinearRgba::new(0.10, 0.36, 0.42, 1.0),
        perceptual_roughness: 0.30,
        metallic: 0.40,
        ..Default::default()
    });
    commands.spawn((
        VrClipboardStylus,
        Mesh3d(meshes.add(Cylinder::new(0.0045, 0.11).mesh().resolution(10))),
        MeshMaterial3d(stylus_mat),
        RenderLayers::layer(RENDER_LAYER_WORLD),
        Transform::IDENTITY,
        Visibility::Hidden,
    ));

    info!(
        target: "comply::visuals",
        tex_w = VR_UI_TEX_WIDTH,
        tex_h = VR_UI_TEX_HEIGHT,
        "Initialized VrWorldUiPlugin (3D diegetic OpenXR UI panel + laser pointer)"
    );
}

/// Positions and scales the world-space VR UI panel cleanly for the active `SessionState`.
///
/// In `IntakeLobby` (`FEAT-58`), aligns flush onto the close-range hand-held `ReceptionClipboard`
/// (`0.66m x 0.37125m`, tilted toward eyes); in all other states, restores full `2.14m x 1.20375m`.
pub fn sync_vr_world_ui_panel_pose(
    backend: Option<Res<XrBackendMode>>,
    state: Option<Res<State<SessionState>>>,
    progress: Option<Res<LifecycleProgress>>,
    calibration: Option<Res<PostureCalibration>>,
    clipboard: Option<Res<ReceptionClipboardState>>,
    mut ui_scale: Option<ResMut<UiScale>>,
    mut panels: Query<(&mut VrWorldUiPanel, &mut Transform, &mut Visibility)>,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }
    let current = state
        .as_deref()
        .map(|s| *s.get())
        .unwrap_or(SessionState::IntakeLobby);
    let visor_dist = calibration
        .as_deref()
        .map(|c| c.visor_distance_m)
        .unwrap_or(2.1)
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let hide_for_sleep = current == SessionState::SleepFadeOut
        && progress.as_deref().is_some_and(|p| p.sleep_low_power_idle);

    let target_ui_scale = match current {
        SessionState::BootCalibration | SessionState::IntakeLobby => VR_CLIPBOARD_UI_SCALE,
        _ => 1.0,
    };

    let (target_pose, target_width, target_height, target_scale) = match current {
        SessionState::BootCalibration | SessionState::IntakeLobby => {
            let clip_pose = clipboard
                .as_deref()
                .map(|c| c.current_pose)
                .unwrap_or_else(ReceptionClipboardState::default_reading_pose);
            (
                clip_pose,
                CLIPBOARD_SHEET_WIDTH_M,
                CLIPBOARD_SHEET_HEIGHT_M,
                Vec3::new(CLIPBOARD_SCALE_RATIO, CLIPBOARD_SCALE_RATIO, 1.0),
            )
        }
        SessionState::EmergencySafeRoom | SessionState::AftercareRoom => (
            Transform::from_xyz(0.0, DEFAULT_WORLD_EYE_ORIGIN.y, -1.95),
            VR_UI_PANEL_WIDTH_M,
            VR_UI_PANEL_HEIGHT_M,
            Vec3::ONE,
        ),
        // Positioned 8 cm in front of the conditioning focal screen so HUD/mantras/pause never Z-fight.
        SessionState::LockInSequence
        | SessionState::ConditioningActive
        | SessionState::PausedSafeOverlay
        | SessionState::AwakeningSequence
        | SessionState::SleepFadeOut => (
            Transform::from_xyz(0.0, DEFAULT_WORLD_EYE_ORIGIN.y, -(visor_dist - 0.08)),
            VR_UI_PANEL_WIDTH_M,
            VR_UI_PANEL_HEIGHT_M,
            Vec3::ONE,
        ),
    };

    for (mut panel, mut tf, mut vis) in &mut panels {
        panel.width_m = target_width;
        panel.height_m = target_height;
        tf.translation = target_pose.translation;
        tf.rotation = target_pose.rotation;
        tf.scale = target_scale;
        let desired_vis = if hide_for_sleep {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *vis != desired_vis {
            *vis = desired_vis;
        }
    }
    if let Some(scale) = ui_scale.as_deref_mut()
        && (scale.0 - target_ui_scale).abs() > 1e-4
    {
        scale.0 = target_ui_scale;
    }
}

#[derive(SystemParam)]
pub struct VrUiClipboardContext<'w> {
    pub clipboard: Option<ResMut<'w, ReceptionClipboardState>>,
    pub safety: Option<Res<'w, SafetyConfig>>,
    pub haptics: Option<Res<'w, XrHapticOutputQueue>>,
}

/// Raycasts the active VR controller (or HMD gaze fallback / close-range stylus tap) onto the
/// 3D `VrWorldUiPanel` and drives `bevy_ui::Interaction` right after `UiSystems::Focus`.
#[allow(clippy::too_many_arguments)]
pub fn update_vr_ui_laser_interactions(
    backend: Option<Res<XrBackendMode>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    root_q: Query<&Transform, With<RigRoot>>,
    head_q: Query<&Transform, (With<RigHead>, Without<RigRoot>, Without<VrWorldUiPanel>)>,
    hand_q: Query<
        (&RigHand, &Transform),
        (Without<RigRoot>, Without<RigHead>, Without<VrWorldUiPanel>),
    >,
    panels: Query<(&VrWorldUiPanel, &Transform, &Visibility)>,
    ui_stack: Option<Res<UiStack>>,
    mut pointer: ResMut<VrUiPointerState>,
    mut ctx: VrUiClipboardContext,
    mut buttons: Query<
        (
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            &mut Interaction,
            Option<&InheritedVisibility>,
            Option<&CalculatedClip>,
        ),
        With<Button>,
    >,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }

    let snap = snapshot.as_deref().copied().unwrap_or_default();
    let left_just_pulled = snap.left.trigger_pressed && !pointer.prev_left_trigger;
    let right_just_pulled = snap.right.trigger_pressed && !pointer.prev_right_trigger;
    pointer.prev_left_trigger = snap.left.trigger_pressed;
    pointer.prev_right_trigger = snap.right.trigger_pressed;

    let Ok((panel, panel_tf, panel_vis)) = panels.single() else {
        return;
    };
    if *panel_vis == Visibility::Hidden {
        pointer.hit_uv = None;
        pointer.hit_world_pos = None;
        pointer.hovering_button = false;
        pointer.pressed_button = None;
        pointer.stylus_mode = false;
        pointer.prev_poke_touching = false;
        if let Some(clip) = ctx.clipboard.as_deref_mut() {
            clip.stylus_active = false;
        }
        return;
    }

    let root_tf = root_q.single().copied().unwrap_or(Transform::IDENTITY);

    // Resolve fresh world-space hand poses from RigRoot * RigHand (falling back to snapshot).
    let mut left_pose = snap.left.world_pose;
    let mut right_pose = snap.right.world_pose;
    for (hand, local_tf) in &hand_q {
        let world_tf = root_tf.mul_transform(*local_tf);
        match hand.0 {
            HandSide::Left => left_pose = world_tf,
            HandSide::Right => right_pose = world_tf,
        }
    }
    let head_pose = head_q
        .single()
        .map(|h| root_tf.mul_transform(*h))
        .unwrap_or(snap.head_world_pose);

    // If one hand is holding the clipboard, route pointing cleanly to the opposite free hand.
    let grabbed_hand = ctx.clipboard.as_deref().and_then(|c| c.grabbed_hand);
    if grabbed_hand == Some(HandSide::Left) && snap.right.tracked {
        pointer.active_hand = HandSide::Right;
    } else if grabbed_hand == Some(HandSide::Right) && snap.left.tracked {
        pointer.active_hand = HandSide::Left;
    } else if right_just_pulled && snap.right.tracked {
        pointer.active_hand = HandSide::Right;
    } else if left_just_pulled && snap.left.tracked {
        pointer.active_hand = HandSide::Left;
    } else if pointer.active_hand == HandSide::Right && !snap.right.tracked && snap.left.tracked {
        pointer.active_hand = HandSide::Left;
    } else if pointer.active_hand == HandSide::Left && !snap.left.tracked && snap.right.tracked {
        pointer.active_hand = HandSide::Right;
    }

    let has_controller = snap.right.tracked || snap.left.tracked;
    let (ray_pose, trigger_click, trigger_held) = if has_controller {
        match pointer.active_hand {
            HandSide::Right => (right_pose, right_just_pulled, snap.right.trigger_pressed),
            HandSide::Left => (left_pose, left_just_pulled, snap.left.trigger_pressed),
        }
    } else {
        // Fallback for controller-less HMD testing: center gaze ray + mouse left-click.
        let mouse_click = mouse
            .as_deref()
            .is_some_and(|m| m.just_pressed(MouseButton::Left));
        let mouse_held = mouse
            .as_deref()
            .is_some_and(|m| m.pressed(MouseButton::Left));
        (head_pose, mouse_click, mouse_held)
    };

    let ray_origin = ray_pose.translation;
    let ray_dir = (ray_pose.rotation * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
    pointer.ray_origin = ray_origin;
    pointer.ray_dir = ray_dir;

    // Close-range stylus tip sits 4.5 cm forward from controller aim origin when using clipboard scale.
    let tip_pos = ray_origin + ray_dir * 0.045;
    pointer.stylus_tip_pos = tip_pos;

    let is_clipboard_size = panel.width_m < 1.0;
    let mut stylus_active = false;
    let mut poke_hit: Option<(Vec3, Vec2, f32)> = None;
    let mut poke_touching = false;

    if is_clipboard_size && has_controller {
        let local_tip = panel_tf.rotation.inverse() * (tip_pos - panel_tf.translation);
        let signed_dist = local_tip.z;
        let hw = (panel.width_m * 0.5).max(1e-4);
        let hh = (panel.height_m * 0.5).max(1e-4);

        if (-0.04..=CLIPBOARD_STYLUS_ENGAGE_DIST_M).contains(&signed_dist)
            && local_tip.x.abs() <= hw + 0.06
            && local_tip.y.abs() <= hh + 0.06
        {
            stylus_active = true;
            if (-0.04..=CLIPBOARD_POKE_TOUCH_DIST_M).contains(&signed_dist)
                && local_tip.x.abs() <= hw
                && local_tip.y.abs() <= hh
            {
                let u = (local_tip.x / panel.width_m + 0.5).clamp(0.0, 1.0);
                let v = (0.5 - local_tip.y / panel.height_m).clamp(0.0, 1.0);
                let hit_w = panel_tf.translation
                    + panel_tf.rotation * Vec3::new(local_tip.x, local_tip.y, 0.0);
                poke_hit = Some((hit_w, Vec2::new(u, v), 0.045));
                poke_touching = true;
            }
        }
    }

    pointer.stylus_mode = stylus_active;
    if let Some(clip) = ctx.clipboard.as_deref_mut() {
        clip.stylus_active = stylus_active;
    }

    let poke_just_touched = poke_touching && !pointer.prev_poke_touching;
    pointer.prev_poke_touching = poke_touching;

    let hit = poke_hit.or_else(|| {
        intersect_ray_with_ui_panel(
            ray_origin,
            ray_dir,
            *panel_tf,
            panel.width_m,
            panel.height_m,
        )
    });

    let Some((hit_world, uv, dist)) = hit else {
        pointer.hit_uv = None;
        pointer.hit_world_pos = None;
        pointer.hit_distance = 2.0;
        pointer.hovering_button = false;
        pointer.pressed_button = None;
        for (_, _, _, mut interaction, _, _) in &mut buttons {
            interaction.set_if_neq(Interaction::None);
        }
        return;
    };

    pointer.hit_uv = Some(uv);
    pointer.hit_world_pos = Some(hit_world);
    pointer.hit_panel_rotation = panel_tf.rotation;
    pointer.hit_distance = dist;

    let ui_pos = Vec2::new(
        uv.x * VR_UI_TEX_WIDTH as f32,
        uv.y * VR_UI_TEX_HEIGHT as f32,
    );

    let mut top_hovered: Option<Entity> = None;
    if let Some(stack) = ui_stack.as_deref() {
        for &entity in stack.uinodes.iter().rev() {
            if let Ok((_, node, tf, _, vis, clip)) = buttons.get(entity)
                && vis.is_none_or(|v| v.get())
                && clip.is_none_or(|c| c.clip.contains(ui_pos))
                && node.contains_point(*tf, ui_pos)
            {
                top_hovered = Some(entity);
                break;
            }
        }
    } else {
        for (entity, node, tf, _, vis, clip) in &buttons {
            if vis.is_none_or(|v| v.get())
                && clip.is_none_or(|c| c.clip.contains(ui_pos))
                && node.contains_point(*tf, ui_pos)
            {
                top_hovered = Some(entity);
                break;
            }
        }
    }
    pointer.hovering_button = top_hovered.is_some();

    let click_fired = trigger_click || poke_just_touched;
    let hold_active = trigger_held || poke_touching;

    if poke_just_touched
        && top_hovered.is_some()
        && !ctx.safety.as_deref().is_some_and(|s| s.emergency_triggered)
        && let Some(queue) = ctx.haptics.as_deref()
    {
        queue.push(XrHapticCommand::Pulse {
            hand: pointer.active_hand,
            amplitude: 0.22,
            frequency_hz: 180.0,
            duration_ns: 25_000_000,
        });
    }

    if click_fired {
        pointer.pressed_button = top_hovered;
    } else if !hold_active || pointer.pressed_button != top_hovered {
        pointer.pressed_button = None;
    }

    for (entity, _, _, mut interaction, vis, _) in &mut buttons {
        let visible = vis.is_none_or(|v| v.get());
        if !visible || top_hovered != Some(entity) {
            interaction.set_if_neq(Interaction::None);
        } else if click_fired {
            interaction.set_if_neq(Interaction::Pressed);
        } else {
            interaction.set_if_neq(Interaction::Hovered);
        }
    }
}

/// Updates the visible 3D cyan laser beam, close-range stylus nib, and normal-aligned hit reticle dot.
fn update_vr_laser_visuals(
    backend: Option<Res<XrBackendMode>>,
    snapshot: Option<Res<XrInputSnapshot>>,
    pointer: Res<VrUiPointerState>,
    state: Option<Res<State<SessionState>>>,
    mut beams: Query<
        (&mut Transform, &mut Visibility),
        (
            With<VrLaserBeam>,
            Without<VrLaserReticle>,
            Without<VrClipboardStylus>,
        ),
    >,
    mut reticles: Query<
        (&mut Transform, &mut Visibility),
        (
            With<VrLaserReticle>,
            Without<VrLaserBeam>,
            Without<VrClipboardStylus>,
        ),
    >,
    mut styluses: Query<
        (&mut Transform, &mut Visibility),
        (
            With<VrClipboardStylus>,
            Without<VrLaserBeam>,
            Without<VrLaserReticle>,
        ),
    >,
) {
    if !backend.is_some_and(|b| *b == XrBackendMode::OpenXr) {
        return;
    }

    let snap = snapshot.as_deref().copied().unwrap_or_default();
    let has_controller = snap.left.tracked || snap.right.tracked;
    let in_interactive_menu = state.as_deref().is_none_or(|s| {
        !matches!(
            *s.get(),
            SessionState::ConditioningActive
                | SessionState::SleepFadeOut
                | SessionState::AwakeningSequence
        )
    });
    let show_pointer = has_controller && (in_interactive_menu || pointer.hovering_button);
    let show_beam = show_pointer && !pointer.stylus_mode;
    let show_stylus = show_pointer && pointer.stylus_mode;
    let dir = pointer.ray_dir.normalize_or(Vec3::NEG_Z);

    for (mut tf, mut vis) in &mut beams {
        if !show_beam {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        let len = pointer.hit_distance.clamp(0.015, 4.0);
        let mid = pointer.ray_origin + dir * (len * 0.5);
        tf.translation = mid;
        tf.rotation = Quat::from_rotation_arc(Vec3::Y, dir);
        tf.scale = Vec3::new(1.0, len, 1.0);
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }

    for (mut tf, mut vis) in &mut styluses {
        if !show_stylus {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        tf.translation = pointer.ray_origin + dir * 0.025;
        tf.rotation = Quat::from_rotation_arc(Vec3::Y, dir);
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }

    for (mut tf, mut vis) in &mut reticles {
        if let Some(hit_pos) = pointer.hit_world_pos
            && show_pointer
        {
            let normal = pointer.hit_panel_rotation * Vec3::Z;
            tf.translation = hit_pos + normal * 0.004;
            tf.rotation =
                pointer.hit_panel_rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
            if *vis != Visibility::Inherited {
                *vis = Visibility::Inherited;
            }
        } else if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safe_room::{SafeRoomAction, handle_safe_room_interactions};
    use bevy::app::AppExit;
    use bevy::ecs::message::Messages;
    use bevy::math::Affine2;
    use bevy::ui::BackgroundColor;
    use comply_director::RequestSessionTransition;
    use comply_safety::ComplySet;

    #[test]
    fn ray_panel_intersection_maps_center_and_corners_accurately() {
        let panel_tf = Transform::from_xyz(0.0, 1.35, -2.04);

        // Straight-ahead ray from (0, 1.35, 0) hits exact panel center (u=0.5, v=0.5).
        let (_, uv_center, dist) = intersect_ray_with_ui_panel(
            Vec3::new(0.0, 1.35, 0.0),
            Vec3::NEG_Z,
            panel_tf,
            2.14,
            1.20,
        )
        .expect("center hit");
        assert!((uv_center - Vec2::new(0.5, 0.5)).length() < 1e-4);
        assert!((dist - 2.04).abs() < 1e-4);

        // Ray aimed at top-left quadrant maps to u < 0.5, v < 0.5.
        let target_tl = Vec3::new(-0.535, 1.35 + 0.30, -2.04);
        let dir_tl = (target_tl - Vec3::new(0.0, 1.35, 0.0)).normalize();
        let (_, uv_tl, _) =
            intersect_ray_with_ui_panel(Vec3::new(0.0, 1.35, 0.0), dir_tl, panel_tf, 2.14, 1.20)
                .expect("top-left hit");
        assert!((uv_tl.x - 0.25).abs() < 1e-3);
        assert!((uv_tl.y - 0.25).abs() < 1e-3);

        // Ray pointing away (+Z) must not intersect.
        assert!(
            intersect_ray_with_ui_panel(Vec3::new(0.0, 1.35, 0.0), Vec3::Z, panel_tf, 2.14, 1.20,)
                .is_none()
        );
    }

    #[test]
    fn vr_controller_laser_trigger_clicks_world_ui_button() {
        fn simulate_ui_focus_wipe(mut q: Query<&mut Interaction>) {
            for mut i in &mut q {
                i.set_if_neq(Interaction::None);
            }
        }

        let mut app = App::new();
        app.insert_resource(XrBackendMode::OpenXr)
            .init_resource::<XrInputSnapshot>()
            .init_resource::<VrUiPointerState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_message::<RequestSessionTransition>()
            .add_message::<AppExit>()
            .add_systems(
                PreUpdate,
                (
                    simulate_ui_focus_wipe.in_set(UiSystems::Focus),
                    update_vr_ui_laser_interactions.after(UiSystems::Focus),
                ),
            )
            .add_systems(
                Update,
                handle_safe_room_interactions.before(ComplySet::DirectorLogic),
            );

        // Spawn 3D world UI panel at (0, 1.35, -2.04).
        app.world_mut().spawn((
            VrWorldUiPanel {
                width_m: VR_UI_PANEL_WIDTH_M,
                height_m: VR_UI_PANEL_HEIGHT_M,
            },
            Transform::from_xyz(0.0, 1.35, -2.04),
            Visibility::Inherited,
        ));

        // Spawn a ReturnToLobby button at center (960, 540) of the 1920x1080 VR UI texture.
        let mut computed = ComputedNode::default();
        computed.size = Vec2::new(240.0, 64.0);
        app.world_mut().spawn((
            Button,
            SafeRoomAction::ReturnToLobby,
            BackgroundColor(Color::srgb(0.15, 0.42, 0.35)),
            computed,
            UiGlobalTransform::from(Affine2::from_translation(Vec2::new(960.0, 540.0))),
            InheritedVisibility::VISIBLE,
        ));

        // Frame 1: Right VR controller aimed straight at the panel center (hover only).
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.mode = XrBackendMode::OpenXr;
            snap.right.tracked = true;
            snap.right.world_pose = Transform::from_xyz(0.0, 1.35, -0.4);
            snap.right.set_trigger(0.0);
        }
        app.update();
        assert!(app.world().resource::<VrUiPointerState>().hit_uv.is_some());
        assert_eq!(
            app.world()
                .resource::<Messages<RequestSessionTransition>>()
                .len(),
            0
        );

        // Frame 2: Pull right VR controller trigger -> fires ReturnToLobby immediately!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .right
            .set_trigger(1.0);
        app.update();

        let transitions: Vec<_> = app
            .world()
            .resource::<Messages<RequestSessionTransition>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert_eq!(transitions.len(), 1);
        assert_eq!(transitions[0].target, SessionState::IntakeLobby);
    }

    #[test]
    fn vr_panel_matches_tilted_clipboard_in_lobby_restores_distant_visor_and_supports_stylus_poke()
    {
        use bevy::state::app::{AppExtStates, StatesPlugin};
        use bevy::state::state::NextState;
        use comply_safety::ProfilePath;

        fn simulate_ui_focus_wipe(mut q: Query<&mut Interaction>) {
            for mut i in &mut q {
                i.set_if_neq(Interaction::None);
            }
        }

        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(XrBackendMode::OpenXr)
            .init_resource::<SafetyConfig>()
            .init_resource::<XrInputSnapshot>()
            .init_resource::<XrHapticOutputQueue>()
            .init_resource::<PostureCalibration>()
            .init_resource::<ReceptionClipboardState>()
            .init_resource::<VrUiPointerState>()
            .init_resource::<UiScale>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_message::<RequestSessionTransition>()
            .add_message::<AppExit>()
            .add_plugins(StatesPlugin)
            .init_state::<SessionState>()
            .add_systems(
                PreUpdate,
                (
                    simulate_ui_focus_wipe.in_set(UiSystems::Focus),
                    update_vr_ui_laser_interactions.after(UiSystems::Focus),
                ),
            )
            .add_systems(
                Update,
                (
                    sync_vr_world_ui_panel_pose,
                    update_vr_laser_visuals.after(sync_vr_world_ui_panel_pose),
                    handle_safe_room_interactions.before(ComplySet::DirectorLogic),
                ),
            );

        app.world_mut()
            .resource_mut::<ReceptionClipboardState>()
            .recenter();

        let panel_entity = app
            .world_mut()
            .spawn((
                VrWorldUiPanel {
                    width_m: VR_UI_PANEL_WIDTH_M,
                    height_m: VR_UI_PANEL_HEIGHT_M,
                },
                Transform::from_xyz(0.0, 1.35, -2.04),
                Visibility::Inherited,
            ))
            .id();
        let beam_entity = app
            .world_mut()
            .spawn((VrLaserBeam, Transform::IDENTITY, Visibility::Hidden))
            .id();
        let reticle_entity = app
            .world_mut()
            .spawn((VrLaserReticle, Transform::IDENTITY, Visibility::Hidden))
            .id();
        let stylus_entity = app
            .world_mut()
            .spawn((VrClipboardStylus, Transform::IDENTITY, Visibility::Hidden))
            .id();

        let mut computed = ComputedNode::default();
        computed.size = Vec2::new(260.0, 72.0);
        app.world_mut().spawn((
            Button,
            SafeRoomAction::ReturnToLobby,
            BackgroundColor(Color::srgb(0.15, 0.42, 0.35)),
            computed,
            UiGlobalTransform::from(Affine2::from_translation(Vec2::new(960.0, 540.0))),
            InheritedVisibility::VISIBLE,
        ));

        // 1. In IntakeLobby -> panel adopts compact 0.66m clipboard size & tilted reading pose.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::IntakeLobby);
        app.update();
        app.update();

        let clip_pose = app
            .world()
            .resource::<ReceptionClipboardState>()
            .current_pose;
        let panel_comp = *app
            .world()
            .entity(panel_entity)
            .get::<VrWorldUiPanel>()
            .unwrap();
        let panel_tf = *app.world().entity(panel_entity).get::<Transform>().unwrap();
        assert!((panel_comp.width_m - CLIPBOARD_SHEET_WIDTH_M).abs() < 1e-4);
        assert!((panel_tf.translation - clip_pose.translation).length() < 1e-4);
        assert!((panel_tf.scale.x - CLIPBOARD_SCALE_RATIO).abs() < 1e-4);
        assert!(
            (app.world().resource::<UiScale>().0 - VR_CLIPBOARD_UI_SCALE).abs() < 1e-4,
            "UiScale should scale up for crisp close-range clipboard legibility"
        );

        // Close-range ray at 0.03m succeeds (below prior 0.05m floor) and aligns reticle along panel normal!
        let panel_normal = panel_tf.rotation * Vec3::Z;
        let close_origin = panel_tf.translation + panel_normal * 0.03;
        let (_, uv_close, dist_close) = intersect_ray_with_ui_panel(
            close_origin,
            -panel_normal,
            panel_tf,
            panel_comp.width_m,
            panel_comp.height_m,
        )
        .expect("close 3cm ray must intersect clipboard");
        assert!((dist_close - 0.03).abs() < 1e-4);
        assert!((uv_close - Vec2::splat(0.5)).length() < 1e-4);

        // 2. Move controller tip within <= 0.18m (hover at 10cm) -> stylus nib visible, laser hidden, reticle normal-aligned.
        {
            let mut snap = app.world_mut().resource_mut::<XrInputSnapshot>();
            snap.mode = XrBackendMode::OpenXr;
            snap.right.tracked = true;
            // tip = origin + (-panel_normal)*0.045; so origin = panel + normal*0.145 -> tip at 0.10m from panel
            snap.right.world_pose = Transform {
                translation: panel_tf.translation + panel_normal * 0.145,
                rotation: panel_tf.rotation,
                scale: Vec3::ONE,
            };
        }
        app.update();
        assert!(app.world().resource::<VrUiPointerState>().stylus_mode);
        assert_eq!(
            *app.world().entity(beam_entity).get::<Visibility>().unwrap(),
            Visibility::Hidden
        );
        assert_eq!(
            *app.world()
                .entity(stylus_entity)
                .get::<Visibility>()
                .unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            *app.world()
                .entity(reticle_entity)
                .get::<Visibility>()
                .unwrap(),
            Visibility::Inherited
        );
        let reticle_tf = *app
            .world()
            .entity(reticle_entity)
            .get::<Transform>()
            .unwrap();
        let reticle_offset = reticle_tf.translation - panel_tf.translation;
        assert!(
            reticle_offset.dot(panel_normal) > 0.002 && reticle_offset.length() < 0.01,
            "reticle must offset cleanly along tilted panel normal: {reticle_offset:?}"
        );

        // 3. Bring stylus tip to <= 0.01m of paper surface -> direct poke tap fires button + 25ms haptic tick!
        app.world_mut()
            .resource_mut::<XrInputSnapshot>()
            .right
            .world_pose
            .translation = panel_tf.translation + panel_normal * 0.055;
        app.update();

        let haptics = app.world().resource::<XrHapticOutputQueue>().drain_all();
        assert_eq!(haptics.len(), 1, "expected subtle 25ms poke haptic tick");
        let transitions: Vec<_> = app
            .world()
            .resource::<Messages<RequestSessionTransition>>()
            .iter_current_update_messages()
            .copied()
            .collect();
        assert!(
            transitions
                .iter()
                .any(|t| t.target == SessionState::IntakeLobby),
            "stylus surface poke must click hovered button"
        );

        // 4. Transition to ConditioningActive -> restores distant 2.14m x 1.20375m upright visor panel.
        app.world_mut()
            .resource_mut::<NextState<SessionState>>()
            .set(SessionState::ConditioningActive);
        app.update();
        app.update();
        let restored_comp = *app
            .world()
            .entity(panel_entity)
            .get::<VrWorldUiPanel>()
            .unwrap();
        let restored_tf = *app.world().entity(panel_entity).get::<Transform>().unwrap();
        assert!((restored_comp.width_m - VR_UI_PANEL_WIDTH_M).abs() < 1e-4);
        assert_eq!(restored_tf.rotation, Quat::IDENTITY);
        assert_eq!(restored_tf.scale, Vec3::ONE);
        assert!(
            (app.world().resource::<UiScale>().0 - 1.0).abs() < 1e-4,
            "UiScale must reset to 1.0 outside reception clipboard states"
        );
    }
}
