use std::f32::consts::TAU;

use bevy::app::{App, Plugin, Update};
use bevy::asset::{Asset, Assets, Handle};
use bevy::color::{ColorToComponents, LinearRgba};
use bevy::ecs::component::Component;
use bevy::ecs::entity::Entity;
use bevy::ecs::resource::Resource;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::{Commands, Query, Res, ResMut};
use bevy::math::Vec4;
use bevy::math::primitives::Rectangle;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{Material, MaterialPlugin, MeshMaterial3d};
use bevy::reflect::TypePath;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::time::Time;
use bevy::transform::components::Transform;
use comply_director::{
    ActiveResistanceState, ActiveSidecarState, ConditioningState, LifecycleProgress,
};
use comply_dsp::{AudioTelemetry, WAVEFORM_POINTS};
use comply_safety::{ComfortConfig, ComplySet, HypnoShaderParams, SafetyConfig};
use comply_xr::{DEFAULT_WORLD_EYE_ORIGIN, FocalAnchor};
use tracing::info;

/// Minimum comfortable VR optical convergence distance (meters).
pub const MIN_FOCAL_CONVERGENCE_M: f32 = 1.8;

/// Maximum comfortable VR optical convergence distance (meters).
pub const MAX_FOCAL_CONVERGENCE_M: f32 = 3.0;

/// Selectable procedural audio-reactive visualizer mode.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VisualizerMode {
    #[default]
    LogarithmicSpiral,
    ClassicHypnoticSpiral,
    OpticalPinwheel,
    ConcentricDepthTunnel,
    HypnoticPendulum,
    BreathingMandala,
    AbyssalDrift,
    ClinicalCrtOscilloscope,
}

impl VisualizerMode {
    pub const ALL: [Self; 8] = [
        Self::LogarithmicSpiral,
        Self::ClassicHypnoticSpiral,
        Self::OpticalPinwheel,
        Self::ConcentricDepthTunnel,
        Self::HypnoticPendulum,
        Self::BreathingMandala,
        Self::AbyssalDrift,
        Self::ClinicalCrtOscilloscope,
    ];

    pub const fn next(self) -> Self {
        match self {
            Self::LogarithmicSpiral => Self::ClassicHypnoticSpiral,
            Self::ClassicHypnoticSpiral => Self::OpticalPinwheel,
            Self::OpticalPinwheel => Self::ConcentricDepthTunnel,
            Self::ConcentricDepthTunnel => Self::HypnoticPendulum,
            Self::HypnoticPendulum => Self::BreathingMandala,
            Self::BreathingMandala => Self::AbyssalDrift,
            Self::AbyssalDrift => Self::ClinicalCrtOscilloscope,
            Self::ClinicalCrtOscilloscope => Self::LogarithmicSpiral,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LogarithmicSpiral => "Logarithmic Spiral",
            Self::ClassicHypnoticSpiral => "Classic Hypnotic Spiral",
            Self::OpticalPinwheel => "Optical Pinwheel",
            Self::ConcentricDepthTunnel => "Concentric Depth Tunnel",
            Self::HypnoticPendulum => "Hypnotic Pendulum",
            Self::BreathingMandala => "Breathing Mandala",
            Self::AbyssalDrift => "Abyssal Drift",
            Self::ClinicalCrtOscilloscope => "Clinical CRT Oscilloscope",
        }
    }

    /// Canonical snake_case slug persisted in `profile.toml` and `.comply.toml` sidecars.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::LogarithmicSpiral => "logarithmic_spiral",
            Self::ClassicHypnoticSpiral => "classic_spiral",
            Self::OpticalPinwheel => "optical_pinwheel",
            Self::ConcentricDepthTunnel => "concentric_depth_tunnel",
            Self::HypnoticPendulum => "pendulum",
            Self::BreathingMandala => "breathing_mandala",
            Self::AbyssalDrift => "abyssal_drift",
            Self::ClinicalCrtOscilloscope => "clinical_crt_oscilloscope",
        }
    }

    /// Returns `true` when this mode renders via [`CrtOscilloscopeMaterial`] rather than [`HypnoVisualizerMaterial`].
    pub const fn uses_crt_material(self) -> bool {
        matches!(self, Self::ClinicalCrtOscilloscope)
    }

    /// Numeric shader mode selector packed into `HypnoVisualizerUniform::time_and_mode.y`.
    pub const fn hypno_shader_index(self) -> f32 {
        match self {
            Self::LogarithmicSpiral => 0.0,
            Self::ClassicHypnoticSpiral => 1.0,
            Self::OpticalPinwheel => 2.0,
            Self::ConcentricDepthTunnel => 3.0,
            Self::HypnoticPendulum => 4.0,
            Self::BreathingMandala => 5.0,
            Self::AbyssalDrift => 6.0,
            Self::ClinicalCrtOscilloscope => 0.0,
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "logarithmic_spiral" | "spiral" => Some(Self::LogarithmicSpiral),
            "classic_spiral"
            | "classic_hypnotic_spiral"
            | "traditional_spiral"
            | "archimedean_spiral"
            | "classic" => Some(Self::ClassicHypnoticSpiral),
            "optical_pinwheel" | "pinwheel" | "hypno_wheel" | "vortex" => {
                Some(Self::OpticalPinwheel)
            }
            "concentric_depth_tunnel" | "tunnel" | "depth_tunnel" => {
                Some(Self::ConcentricDepthTunnel)
            }
            "hypnotic_pendulum" | "pendulum" | "pocket_watch" | "metronome" => {
                Some(Self::HypnoticPendulum)
            }
            "breathing_mandala" | "mandala" | "lotus" | "sacred_lotus" => {
                Some(Self::BreathingMandala)
            }
            "abyssal_drift" | "starfield" | "void_drift" | "aurora" => Some(Self::AbyssalDrift),
            "clinical_crt_oscilloscope" | "crt" | "oscilloscope" | "lissajous_spiral" => {
                Some(Self::ClinicalCrtOscilloscope)
            }
            _ => None,
        }
    }
}

/// Curated color palette presets for procedural audio-only visualizers.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum VisualizerPalette {
    #[default]
    ClinicalCyan,
    ClassicMonochrome,
    VelvetMagenta,
    BubblegumGlow,
    CyberHive,
    SurgicalMint,
    SoftSanctuary,
    WarmCollarAmber,
    WarmLotusAmber,
    AmberTerminal,
    DeepIndigo,
}

impl VisualizerPalette {
    pub const ALL: [Self; 11] = [
        Self::ClinicalCyan,
        Self::ClassicMonochrome,
        Self::VelvetMagenta,
        Self::BubblegumGlow,
        Self::CyberHive,
        Self::SurgicalMint,
        Self::SoftSanctuary,
        Self::WarmCollarAmber,
        Self::WarmLotusAmber,
        Self::AmberTerminal,
        Self::DeepIndigo,
    ];

    pub const fn next(self) -> Self {
        match self {
            Self::ClinicalCyan => Self::ClassicMonochrome,
            Self::ClassicMonochrome => Self::VelvetMagenta,
            Self::VelvetMagenta => Self::BubblegumGlow,
            Self::BubblegumGlow => Self::CyberHive,
            Self::CyberHive => Self::SurgicalMint,
            Self::SurgicalMint => Self::SoftSanctuary,
            Self::SoftSanctuary => Self::WarmCollarAmber,
            Self::WarmCollarAmber => Self::WarmLotusAmber,
            Self::WarmLotusAmber => Self::AmberTerminal,
            Self::AmberTerminal => Self::DeepIndigo,
            Self::DeepIndigo => Self::ClinicalCyan,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ClinicalCyan => "Clinical Cyan",
            Self::ClassicMonochrome => "Classic Monochrome",
            Self::VelvetMagenta => "Velvet Magenta",
            Self::BubblegumGlow => "Bubblegum Glow",
            Self::CyberHive => "Cyber Hive",
            Self::SurgicalMint => "Surgical Mint",
            Self::SoftSanctuary => "Soft Sanctuary",
            Self::WarmCollarAmber => "Warm Collar Amber",
            Self::WarmLotusAmber => "Warm Lotus Amber",
            Self::AmberTerminal => "Amber Terminal",
            Self::DeepIndigo => "Deep Indigo",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::ClinicalCyan => "clinical_cyan",
            Self::ClassicMonochrome => "classic_monochrome",
            Self::VelvetMagenta => "velvet_magenta",
            Self::BubblegumGlow => "bubblegum_glow",
            Self::CyberHive => "cyber_hive",
            Self::SurgicalMint => "surgical_mint",
            Self::SoftSanctuary => "soft_sanctuary",
            Self::WarmCollarAmber => "warm_collar_amber",
            Self::WarmLotusAmber => "warm_lotus_amber",
            Self::AmberTerminal => "amber_terminal",
            Self::DeepIndigo => "deep_indigo",
        }
    }

    pub const fn primary_color(self) -> LinearRgba {
        match self {
            Self::ClinicalCyan => LinearRgba::new(0.0, 0.85, 1.0, 1.0),
            Self::ClassicMonochrome => LinearRgba::new(0.92, 0.93, 0.95, 1.0),
            Self::VelvetMagenta => LinearRgba::new(0.92, 0.24, 0.68, 1.0),
            Self::BubblegumGlow => LinearRgba::new(1.0, 0.30, 0.72, 1.0),
            Self::CyberHive => LinearRgba::new(0.0, 0.94, 0.66, 1.0),
            Self::SurgicalMint => LinearRgba::new(0.32, 0.92, 0.80, 1.0),
            Self::SoftSanctuary => LinearRgba::new(0.74, 0.86, 0.80, 1.0),
            Self::WarmCollarAmber => LinearRgba::new(0.96, 0.72, 0.28, 1.0),
            Self::WarmLotusAmber => LinearRgba::new(0.94, 0.58, 0.34, 1.0),
            Self::AmberTerminal => LinearRgba::new(0.98, 0.66, 0.16, 1.0),
            Self::DeepIndigo => LinearRgba::new(0.36, 0.56, 0.96, 1.0),
        }
    }

    pub const fn accent_color(self) -> LinearRgba {
        match self {
            Self::ClinicalCyan => LinearRgba::new(0.58, 0.24, 0.88, 1.0),
            Self::ClassicMonochrome => LinearRgba::new(0.18, 0.19, 0.22, 1.0),
            Self::VelvetMagenta => LinearRgba::new(0.42, 0.10, 0.56, 1.0),
            Self::BubblegumGlow => LinearRgba::new(0.78, 0.43, 1.0, 1.0),
            Self::CyberHive => LinearRgba::new(0.03, 0.25, 0.28, 1.0),
            Self::SurgicalMint => LinearRgba::new(0.08, 0.34, 0.42, 1.0),
            Self::SoftSanctuary => LinearRgba::new(0.24, 0.36, 0.44, 1.0),
            Self::WarmCollarAmber => LinearRgba::new(0.44, 0.22, 0.08, 1.0),
            Self::WarmLotusAmber => LinearRgba::new(0.32, 0.16, 0.18, 1.0),
            Self::AmberTerminal => LinearRgba::new(0.68, 0.28, 0.08, 1.0),
            Self::DeepIndigo => LinearRgba::new(0.16, 0.14, 0.46, 1.0),
        }
    }

    pub const fn is_monochrome(self) -> bool {
        matches!(self, Self::ClassicMonochrome)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "clinical_cyan" | "cyan" => Some(Self::ClinicalCyan),
            "classic_monochrome" | "monochrome" | "bw" | "black_and_white" => {
                Some(Self::ClassicMonochrome)
            }
            "velvet_magenta" | "magenta" | "velvet" => Some(Self::VelvetMagenta),
            "bubblegum_glow" | "bubblegum" | "pink" | "dollhouse" => Some(Self::BubblegumGlow),
            "cyber_hive" | "hive" | "drone" | "emerald" => Some(Self::CyberHive),
            "surgical_mint" | "medical" | "mint" | "sedation" => Some(Self::SurgicalMint),
            "soft_sanctuary" | "sanctuary" | "padded" | "quiet" => Some(Self::SoftSanctuary),
            "warm_collar_amber" | "kennel" | "collar" | "brass" | "pet" => {
                Some(Self::WarmCollarAmber)
            }
            "warm_lotus_amber" | "massage" | "massage_parlor" | "spa" | "lotus" | "sandalwood" => {
                Some(Self::WarmLotusAmber)
            }
            "amber_terminal" | "amber" | "gold" => Some(Self::AmberTerminal),
            "deep_indigo" | "indigo" | "sleep" => Some(Self::DeepIndigo),
            _ => None,
        }
    }
}

/// Live configuration controlling active procedural visualizer appearance and parameters.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct VisualizerConfig {
    pub mode: VisualizerMode,
    pub palette: VisualizerPalette,
    /// `true` = inward radial/spiral draw; `false` = outward expansion.
    pub spiral_inward: bool,
    pub primary_color: LinearRgba,
    pub accent_color: LinearRgba,
    /// Unclamped requested shader parameters (always clamped by `SafetyConfig` before GPU upload).
    pub requested_params: HypnoShaderParams,
    /// Conditioning trance depth visual intensity (`0.0..=1.0`).
    pub depth_intensity: f32,
    /// Virtual optical focal plane distance in meters (strictly clamped to `1.8m..=3.0m`).
    pub focal_distance_m: f32,
    pub focal_width_m: f32,
    pub focal_height_m: f32,
}

impl VisualizerConfig {
    /// Applies a curated [`VisualizerPalette`] to `palette`, `primary_color`, and `accent_color`.
    pub fn apply_palette(&mut self, palette: VisualizerPalette) {
        self.palette = palette;
        self.primary_color = palette.primary_color();
        self.accent_color = palette.accent_color();
    }

    /// Cycles to the next [`VisualizerPalette`] and updates colors accordingly.
    pub fn cycle_palette(&mut self) {
        self.apply_palette(self.palette.next());
    }
}

impl Default for VisualizerConfig {
    fn default() -> Self {
        let palette = VisualizerPalette::ClinicalCyan;
        Self {
            mode: VisualizerMode::LogarithmicSpiral,
            palette,
            spiral_inward: true,
            primary_color: palette.primary_color(),
            accent_color: palette.accent_color(),
            requested_params: HypnoShaderParams {
                pulse_hz: 0.45,
                contrast_amp: 0.30,
                spiral_rad_s: 0.35,
            },
            depth_intensity: 0.50,
            focal_distance_m: 2.1,
            focal_width_m: 1.75,
            focal_height_m: 1.15,
        }
    }
}

/// GPU uniform layout matching `assets/shaders/hypno_spiral.wgsl`.
#[derive(Debug, Clone, Copy, ShaderType, PartialEq)]
pub struct HypnoVisualizerUniform {
    pub primary_color: Vec4,
    pub accent_color: Vec4,
    /// `x = elapsed_secs`, `y = mode_index (0..=6)`, `z = spiral_phase`, `w = pulse_phase`
    pub time_and_mode: Vec4,
    /// `x = clamped_pulse_hz`, `y = clamped_contrast_amp`, `z = clamped_spiral_rad_s`, `w = depth_intensity`
    pub safety_bounds: Vec4,
    /// `x = sub_bass`, `y = bass`, `z = vocal_energy`, `w = highs`
    pub audio_bands: Vec4,
    /// `x = rms_total`, `y = voice_active (0/1)`, `z = stereo_pan (-1..1)`, `w = long_term_energy`
    pub audio_meta: Vec4,
    /// `x = breath_phase_rad`, `y = flow_dir (+1 inward, -1 outward)`, `z = aspect`, `w = mono_mode (0/1)`
    pub extra_params: Vec4,
}

impl Default for HypnoVisualizerUniform {
    fn default() -> Self {
        Self {
            primary_color: Vec4::new(0.0, 0.85, 1.0, 1.0),
            accent_color: Vec4::new(0.58, 0.24, 0.88, 1.0),
            time_and_mode: Vec4::ZERO,
            safety_bounds: Vec4::new(0.45, 0.30, 0.35, 0.50),
            audio_bands: Vec4::ZERO,
            audio_meta: Vec4::ZERO,
            extra_params: Vec4::new(0.0, 1.0, 1.75 / 1.15, 0.0),
        }
    }
}

/// Composable custom Bevy PBR material for Logarithmic Spiral and Concentric Depth Tunnel modes.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct HypnoVisualizerMaterial {
    #[uniform(0)]
    pub uniform: HypnoVisualizerUniform,
}

impl Material for HypnoVisualizerMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path("shaders/hypno_spiral.wgsl".into())
    }
}

/// GPU uniform layout matching `assets/shaders/crt_oscilloscope.wgsl`.
#[derive(Debug, Clone, Copy, ShaderType, PartialEq)]
pub struct CrtOscilloscopeUniform {
    pub phosphor_color: Vec4,
    pub accent_color: Vec4,
    /// `x = elapsed_secs`, `y = clamped_contrast_amp`, `z = clamped_pulse_hz`, `w = depth_intensity`
    pub time_and_safety: Vec4,
    /// `x = sub_bass`, `y = bass`, `z = vocal_energy`, `w = highs`
    pub audio_bands: Vec4,
    /// `x = rms_total`, `y = voice_active (0/1)`, `z = stereo_pan`, `w = stereo_correlation`
    pub audio_meta: Vec4,
    /// 64 vec4s packing 128 stereo pairs: `xy = (L, R)[2i]`, `zw = (L, R)[2i+1]`
    pub waveform_lr: [Vec4; WAVEFORM_POINTS / 2],
}

impl Default for CrtOscilloscopeUniform {
    fn default() -> Self {
        Self {
            phosphor_color: Vec4::new(0.10, 0.95, 0.72, 1.0),
            accent_color: Vec4::new(0.0, 0.78, 1.0, 1.0),
            time_and_safety: Vec4::new(0.0, 0.30, 0.45, 0.50),
            audio_bands: Vec4::ZERO,
            audio_meta: Vec4::ZERO,
            waveform_lr: [Vec4::ZERO; WAVEFORM_POINTS / 2],
        }
    }
}

/// Custom Bevy PBR material rendering live stereo waveforms & Lissajous figures on a CRT display.
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct CrtOscilloscopeMaterial {
    #[uniform(0)]
    pub uniform: CrtOscilloscopeUniform,
}

impl Material for CrtOscilloscopeMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path("shaders/crt_oscilloscope.wgsl".into())
    }
}

/// Marks a focal audio-reactive visualizer display surface placed at comfortable VR convergence.
#[derive(Component, Debug, Clone)]
pub struct FocalVisualizerSurface {
    pub hypno_handle: Handle<HypnoVisualizerMaterial>,
    pub crt_handle: Handle<CrtOscilloscopeMaterial>,
    pub bound_mode: VisualizerMode,
}

#[derive(Resource, Debug, Default, Clone, Copy)]
struct VisualizerPhaseState {
    elapsed_secs: f32,
    spiral_phase: f32,
    pulse_phase: f32,
}

/// Spawns a comfortable focal visualizer surface (`1.8m..=3.0m` virtual distance) wired to
/// both `HypnoVisualizerMaterial` and `CrtOscilloscopeMaterial` with a high-priority [`FocalAnchor`].
pub fn spawn_focal_visualizer_surface(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    hypno_materials: &mut Assets<HypnoVisualizerMaterial>,
    crt_materials: &mut Assets<CrtOscilloscopeMaterial>,
    config: &VisualizerConfig,
) -> Entity {
    let focal_dist = config
        .focal_distance_m
        .clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);
    let mesh_handle = meshes.add(Rectangle::new(config.focal_width_m, config.focal_height_m));
    let hypno_handle = hypno_materials.add(HypnoVisualizerMaterial::default());
    let crt_handle = crt_materials.add(CrtOscilloscopeMaterial::default());

    let surface = FocalVisualizerSurface {
        hypno_handle: hypno_handle.clone(),
        crt_handle: crt_handle.clone(),
        bound_mode: config.mode,
    };

    let transform = Transform::from_xyz(
        DEFAULT_WORLD_EYE_ORIGIN.x,
        DEFAULT_WORLD_EYE_ORIGIN.y,
        DEFAULT_WORLD_EYE_ORIGIN.z - focal_dist,
    );

    if config.mode.uses_crt_material() {
        commands
            .spawn((
                surface,
                FocalAnchor {
                    priority: 10,
                    active: true,
                },
                Mesh3d(mesh_handle),
                MeshMaterial3d(crt_handle),
                transform,
            ))
            .id()
    } else {
        commands
            .spawn((
                surface,
                FocalAnchor {
                    priority: 10,
                    active: true,
                },
                Mesh3d(mesh_handle),
                MeshMaterial3d(hypno_handle),
                transform,
            ))
            .id()
    }
}

/// Packs 128 stereo left/right waveform samples into 64 GPU-friendly `Vec4` registers.
pub fn pack_waveform_lr(
    left: &[f32; WAVEFORM_POINTS],
    right: &[f32; WAVEFORM_POINTS],
) -> [Vec4; WAVEFORM_POINTS / 2] {
    let mut packed = [Vec4::ZERO; WAVEFORM_POINTS / 2];
    for i in 0..(WAVEFORM_POINTS / 2) {
        let i0 = i * 2;
        let i1 = i0 + 1;
        packed[i] = Vec4::new(left[i0], right[i0], left[i1], right[i1]);
    }
    packed
}

/// Plugin registering procedural WGSL visualizer materials and audio-reactive uniform updates.
#[derive(Default)]
pub struct HypnoVisualizerPlugin;

impl Plugin for HypnoVisualizerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VisualizerConfig>()
            .init_resource::<VisualizerPhaseState>()
            .add_plugins((
                MaterialPlugin::<HypnoVisualizerMaterial>::default(),
                MaterialPlugin::<CrtOscilloscopeMaterial>::default(),
            ))
            .add_systems(
                Update,
                sync_hypno_visualizers.in_set(ComplySet::VisualAndHaptics),
            );

        info!(
            target: "comply::visuals",
            "Initialized HypnoVisualizerPlugin (8 variants: Logarithmic / Classic Spiral / Pinwheel / Tunnel / Pendulum / Mandala / Abyssal / CRT)"
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_hypno_visualizers(
    mut commands: Commands,
    time: Option<Res<Time>>,
    safety: Res<SafetyConfig>,
    comfort: Res<ComfortConfig>,
    audio: Option<Res<AudioTelemetry>>,
    lifecycle: Option<Res<LifecycleProgress>>,
    conditioning: Option<Res<ConditioningState>>,
    resistance: Option<Res<ActiveResistanceState>>,
    sidecar: Option<Res<ActiveSidecarState>>,
    mut config: ResMut<VisualizerConfig>,
    mut phase: ResMut<VisualizerPhaseState>,
    mut hypno_materials: Option<ResMut<Assets<HypnoVisualizerMaterial>>>,
    mut crt_materials: Option<ResMut<Assets<CrtOscilloscopeMaterial>>>,
    mut surfaces: Query<(Entity, &mut FocalVisualizerSurface, &mut Transform)>,
) {
    let dt = time
        .map(|t| t.delta_secs())
        .unwrap_or(1.0 / 90.0)
        .clamp(0.0, 0.10);
    let lum = lifecycle
        .as_deref()
        .map(|l| l.luminance_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let vel = lifecycle
        .as_deref()
        .map(|l| l.shader_velocity_scale.clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // Enforce comfortable optical convergence range (1.8m - 3.0m) synced from ComfortConfig
    // or an active sidecar visor distance override.
    let target_visor_dist = sidecar
        .as_deref()
        .and_then(|s| s.clamped_visor_distance_m)
        .unwrap_or(comfort.visor_distance_m);
    config.focal_distance_m =
        target_visor_dist.clamp(MIN_FOCAL_CONVERGENCE_M, MAX_FOCAL_CONVERGENCE_M);

    // Modulate shader depth and tempo smoothly from Session Director macro-phases & trance depth.
    let mut effective_requested = config.requested_params;
    if let Some(pacing) = conditioning.as_deref() {
        config.depth_intensity = pacing.shader_depth.clamp(0.0, 1.0);
        effective_requested.spiral_rad_s *= pacing.spiral_tempo_scale;
        effective_requested.pulse_hz =
            (effective_requested.pulse_hz * 0.65 + pacing.breathing_pacer_hz * 1.4).max(0.05);
    }
    // Apply safety-clamped sidecar spiral speed override when present.
    if let Some(sc_speed) = sidecar.as_deref().and_then(|s| s.clamped_spiral_speed) {
        effective_requested.spiral_rad_s = sc_speed;
    }
    // Brief PSE-clamped theatrical surge during Active Resistance "OVERRIDE DENIED".
    if let Some(res_state) = resistance.as_deref()
        && res_state.surge_intensity > 0.001
    {
        let surge = res_state.surge_intensity.clamp(0.0, 1.0);
        effective_requested.spiral_rad_s *= 1.0 + 0.45 * surge;
        effective_requested.contrast_amp += 0.10 * surge;
    }

    // Clamp procedural shader parameters strictly against active PhotosensitivityTier.
    let clamped = safety.clamp_shader_params(effective_requested);

    phase.elapsed_secs += dt * vel;
    phase.spiral_phase =
        (phase.spiral_phase + clamped.spiral_rad_s * dt * vel).rem_euclid(TAU * 10_000.0);
    phase.pulse_phase =
        (phase.pulse_phase + TAU * clamped.pulse_hz * dt * vel).rem_euclid(TAU * 10_000.0);

    let telemetry = audio.as_deref().copied().unwrap_or_default();
    let voice_flag = if telemetry.voice_active { 1.0 } else { 0.0 };
    let mode_f32 = config.mode.hypno_shader_index();
    let breath_phase_rad = conditioning
        .as_deref()
        .map(|c| c.breath_phase.rem_euclid(1.0) * TAU)
        .unwrap_or(phase.pulse_phase);
    let flow_dir = if config.spiral_inward { 1.0 } else { -1.0 };
    let aspect = (config.focal_width_m / config.focal_height_m.max(0.1)).clamp(0.5, 3.0);

    let mut p_rgb = config.primary_color.to_f32_array();
    let mut a_rgb = config.accent_color.to_f32_array();
    let mut mono_flag = if config.palette.is_monochrome() {
        1.0
    } else {
        0.0
    };
    if let Some(sc) = sidecar.as_deref() {
        if let Some(c) = sc.primary_color {
            p_rgb[0] = c[0];
            p_rgb[1] = c[1];
            p_rgb[2] = c[2];
            mono_flag = 0.0;
        }
        if let Some(c) = sc.accent_color {
            a_rgb[0] = c[0];
            a_rgb[1] = c[1];
            a_rgb[2] = c[2];
            mono_flag = 0.0;
        }
    }
    let hypno_uniform = HypnoVisualizerUniform {
        primary_color: Vec4::new(p_rgb[0] * lum, p_rgb[1] * lum, p_rgb[2] * lum, lum),
        accent_color: Vec4::new(a_rgb[0] * lum, a_rgb[1] * lum, a_rgb[2] * lum, lum),
        time_and_mode: Vec4::new(
            phase.elapsed_secs,
            mode_f32,
            phase.spiral_phase,
            phase.pulse_phase,
        ),
        safety_bounds: Vec4::new(
            clamped.pulse_hz,
            clamped.contrast_amp * lum,
            clamped.spiral_rad_s * vel,
            config.depth_intensity.clamp(0.0, 1.0) * lum,
        ),
        audio_bands: Vec4::new(
            telemetry.sub_bass,
            telemetry.bass,
            telemetry.vocal_energy,
            telemetry.highs,
        ),
        audio_meta: Vec4::new(
            telemetry.rms_total,
            voice_flag,
            telemetry.stereo_pan,
            telemetry.long_term_energy,
        ),
        extra_params: Vec4::new(breath_phase_rad, flow_dir, aspect, mono_flag),
    };

    let uses_crt = config.mode.uses_crt_material();
    let crt_uniform = if uses_crt {
        let mut wf_left = telemetry.waveform_left;
        let mut wf_right = telemetry.waveform_right;
        if telemetry.rms_total < 1e-4 {
            // In media-free open-ended sessions, synthesize a gentle breathing Lissajous carrier
            // so the CRT oscilloscope stays alive instead of flatlining.
            let t = phase.elapsed_secs;
            let amp = (0.18 + 0.22 * (0.5 - 0.5 * breath_phase_rad.cos())).clamp(0.10, 0.45);
            let wf_len = wf_left.len().max(1) as f32;
            for (idx, (l_dst, r_dst)) in wf_left.iter_mut().zip(wf_right.iter_mut()).enumerate() {
                let x = (idx as f32 / wf_len) * TAU;
                *l_dst = (x * 2.0 + t * 1.4).sin() * amp;
                *r_dst = (x * 3.0 - t * 1.1).sin() * amp;
            }
        }
        Some(CrtOscilloscopeUniform {
            phosphor_color: Vec4::new(
                (p_rgb[0] * 0.4 + 0.08).clamp(0.0, 1.0) * lum,
                (p_rgb[1] * 0.65 + 0.35).clamp(0.0, 1.0) * lum,
                (p_rgb[2] * 0.60 + 0.20).clamp(0.0, 1.0) * lum,
                lum,
            ),
            accent_color: Vec4::new(a_rgb[0] * lum, a_rgb[1] * lum, a_rgb[2] * lum, lum),
            time_and_safety: Vec4::new(
                phase.elapsed_secs,
                clamped.contrast_amp * lum,
                clamped.pulse_hz * vel,
                config.depth_intensity.clamp(0.0, 1.0) * lum,
            ),
            audio_bands: Vec4::new(
                telemetry.sub_bass,
                telemetry.bass,
                telemetry.vocal_energy,
                telemetry.highs,
            ),
            audio_meta: Vec4::new(
                telemetry.rms_total,
                voice_flag,
                telemetry.stereo_pan,
                telemetry.stereo_correlation,
            ),
            waveform_lr: pack_waveform_lr(&wf_left, &wf_right),
        })
    } else {
        None
    };

    for (entity, mut surface, mut transform) in &mut surfaces {
        transform.translation.z = DEFAULT_WORLD_EYE_ORIGIN.z - config.focal_distance_m;

        if surface.bound_mode != config.mode {
            let was_crt = surface.bound_mode.uses_crt_material();
            if was_crt != uses_crt {
                let mut entity_cmds = commands.entity(entity);
                if uses_crt {
                    entity_cmds
                        .remove::<MeshMaterial3d<HypnoVisualizerMaterial>>()
                        .insert(MeshMaterial3d(surface.crt_handle.clone()));
                } else {
                    entity_cmds
                        .remove::<MeshMaterial3d<CrtOscilloscopeMaterial>>()
                        .insert(MeshMaterial3d(surface.hypno_handle.clone()));
                }
            }
            surface.bound_mode = config.mode;
        }

        if uses_crt {
            if let Some(u) = crt_uniform
                && let Some(assets) = crt_materials.as_deref_mut()
                && let Some(mut mat) = assets.get_mut(&surface.crt_handle)
            {
                mat.uniform = u;
            }
        } else if let Some(assets) = hypno_materials.as_deref_mut()
            && let Some(mut mat) = assets.get_mut(&surface.hypno_handle)
        {
            mat.uniform = hypno_uniform;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetPlugin;
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use comply_safety::{ComplySafetyPlugin, PhotosensitivityTier, ProfilePath};
    use std::time::Duration;

    #[test]
    fn strict_safe_clamps_extreme_visualizer_uniforms_and_binds_audio_telemetry() {
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<HypnoVisualizerMaterial>>()
            .init_resource::<Assets<CrtOscilloscopeMaterial>>()
            .init_resource::<AudioTelemetry>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<VisualizerPhaseState>()
            .add_plugins((TimePlugin, ComplySafetyPlugin))
            .add_systems(
                Update,
                sync_hypno_visualizers.in_set(ComplySet::VisualAndHaptics),
            );

        // Run Startup boot first so subsequent ComfortConfig overrides are not replaced by defaults.
        app.update();

        // Request dangerously extreme parameters under StrictSafe + out-of-range visor distance.
        app.world_mut()
            .resource_mut::<VisualizerConfig>()
            .requested_params = HypnoShaderParams {
            pulse_hz: 18.0,
            contrast_amp: 1.0,
            spiral_rad_s: 12.0,
        };
        app.world_mut()
            .resource_mut::<ComfortConfig>()
            .visor_distance_m = 1.2;

        // Spawn focal surface.
        let (surface_entity, hypno_handle, crt_handle) = {
            let world = app.world_mut();
            let config = *world.resource::<VisualizerConfig>();
            let mesh = world
                .resource_mut::<Assets<Mesh>>()
                .add(Rectangle::new(1.75, 1.15));
            let hypno = world
                .resource_mut::<Assets<HypnoVisualizerMaterial>>()
                .add(HypnoVisualizerMaterial::default());
            let crt = world
                .resource_mut::<Assets<CrtOscilloscopeMaterial>>()
                .add(CrtOscilloscopeMaterial::default());
            let entity = world
                .spawn((
                    FocalVisualizerSurface {
                        hypno_handle: hypno.clone(),
                        crt_handle: crt.clone(),
                        bound_mode: VisualizerMode::LogarithmicSpiral,
                    },
                    Mesh3d(mesh),
                    MeshMaterial3d(hypno.clone()),
                    Transform::IDENTITY,
                ))
                .id();
            let _ = config;
            (entity, hypno, crt)
        };

        // Feed live speech + bass + stereo waveform telemetry.
        {
            let mut audio = app.world_mut().resource_mut::<AudioTelemetry>();
            audio.sub_bass = 0.65;
            audio.bass = 0.72;
            audio.vocal_energy = 0.84;
            audio.highs = 0.25;
            audio.rms_total = 0.70;
            audio.voice_active = true;
            audio.stereo_pan = -0.5;
            audio.waveform_left[0] = 0.42;
            audio.waveform_right[0] = -0.33;
            audio.waveform_left[1] = 0.15;
            audio.waveform_right[1] = 0.88;
        }

        app.update();

        // Confirm StrictSafe clamping on GPU uniforms.
        let strict = PhotosensitivityTier::StrictSafe;
        let hypno_mat = app
            .world()
            .resource::<Assets<HypnoVisualizerMaterial>>()
            .get(&hypno_handle)
            .unwrap();
        assert_eq!(hypno_mat.uniform.safety_bounds.x, strict.max_pulse_hz());
        assert_eq!(hypno_mat.uniform.safety_bounds.y, strict.max_contrast_amp());
        assert_eq!(hypno_mat.uniform.safety_bounds.z, strict.max_spiral_rad_s());
        assert!((hypno_mat.uniform.audio_bands.y - 0.72).abs() < 1e-5);
        assert!((hypno_mat.uniform.audio_bands.z - 0.84).abs() < 1e-5);
        assert_eq!(hypno_mat.uniform.audio_meta.y, 1.0);

        // Confirm optical convergence distance was clamped to >= 1.8m.
        let z = app
            .world()
            .entity(surface_entity)
            .get::<Transform>()
            .unwrap()
            .translation
            .z;
        assert!((-z - MIN_FOCAL_CONVERGENCE_M).abs() < 1e-4);

        // Confirm CRT oscilloscope waveform packing & mode switch.
        app.world_mut().resource_mut::<VisualizerConfig>().mode =
            VisualizerMode::ClinicalCrtOscilloscope;
        app.update();

        assert!(
            app.world()
                .entity(surface_entity)
                .get::<MeshMaterial3d<CrtOscilloscopeMaterial>>()
                .is_some()
        );
        let crt_mat = app
            .world()
            .resource::<Assets<CrtOscilloscopeMaterial>>()
            .get(&crt_handle)
            .unwrap();
        assert_eq!(
            crt_mat.uniform.waveform_lr[0],
            Vec4::new(0.42, -0.33, 0.15, 0.88)
        );
        assert_eq!(crt_mat.uniform.time_and_safety.y, strict.max_contrast_amp());

        // Silence unused import warning for AssetPlugin check.
        let _ = std::any::type_name::<AssetPlugin>();
    }

    #[test]
    fn all_eight_visualizer_variants_and_five_palettes_cycle_parse_and_pack_uniforms() {
        // Verify full 8-variant cycle and slug / alias parsing.
        let mut cursor = VisualizerMode::LogarithmicSpiral;
        for expected in VisualizerMode::ALL {
            assert_eq!(cursor, expected);
            assert_eq!(VisualizerMode::from_name(expected.slug()), Some(expected));
            cursor = cursor.next();
        }
        assert_eq!(cursor, VisualizerMode::LogarithmicSpiral);

        assert_eq!(
            VisualizerMode::from_name("traditional_spiral"),
            Some(VisualizerMode::ClassicHypnoticSpiral)
        );
        assert_eq!(
            VisualizerMode::from_name("pinwheel"),
            Some(VisualizerMode::OpticalPinwheel)
        );
        assert_eq!(
            VisualizerMode::from_name("pocket_watch"),
            Some(VisualizerMode::HypnoticPendulum)
        );
        assert_eq!(
            VisualizerMode::from_name("lotus"),
            Some(VisualizerMode::BreathingMandala)
        );
        assert_eq!(
            VisualizerMode::from_name("starfield"),
            Some(VisualizerMode::AbyssalDrift)
        );
        assert!(VisualizerMode::ClinicalCrtOscilloscope.uses_crt_material());
        assert!(!VisualizerMode::ClassicHypnoticSpiral.uses_crt_material());
        assert!(!VisualizerMode::HypnoticPendulum.uses_crt_material());

        // Verify all 7 non-CRT shader indices are distinct 0.0..=6.0.
        let mut indices: Vec<u32> = VisualizerMode::ALL
            .into_iter()
            .filter(|m| !m.uses_crt_material())
            .map(|m| m.hypno_shader_index() as u32)
            .collect();
        indices.sort_unstable();
        assert_eq!(indices, vec![0, 1, 2, 3, 4, 5, 6]);

        // Verify full 5-palette cycle & monochrome hint.
        let mut pal = VisualizerPalette::ClinicalCyan;
        for expected in VisualizerPalette::ALL {
            assert_eq!(pal, expected);
            assert_eq!(
                VisualizerPalette::from_name(expected.slug()),
                Some(expected)
            );
            pal = pal.next();
        }
        assert_eq!(pal, VisualizerPalette::ClinicalCyan);
        assert!(VisualizerPalette::ClassicMonochrome.is_monochrome());
        assert!(!VisualizerPalette::ClinicalCyan.is_monochrome());

        // Verify ClassicHypnoticSpiral + ClassicMonochrome + Outward flow pack cleanly into HypnoVisualizerUniform.
        let mut app = App::new();
        app.insert_resource(ProfilePath(None))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<HypnoVisualizerMaterial>>()
            .init_resource::<Assets<CrtOscilloscopeMaterial>>()
            .init_resource::<AudioTelemetry>()
            .init_resource::<VisualizerConfig>()
            .init_resource::<VisualizerPhaseState>()
            .insert_resource(ConditioningState {
                breath_phase: 0.25,
                ..Default::default()
            })
            .add_plugins((TimePlugin, ComplySafetyPlugin))
            .add_systems(
                Update,
                sync_hypno_visualizers.in_set(ComplySet::VisualAndHaptics),
            );
        app.update();

        {
            let mut vis = app.world_mut().resource_mut::<VisualizerConfig>();
            vis.mode = VisualizerMode::ClassicHypnoticSpiral;
            vis.apply_palette(VisualizerPalette::ClassicMonochrome);
            vis.spiral_inward = false;
        }
        let hypno_handle = {
            let world = app.world_mut();
            let mesh = world
                .resource_mut::<Assets<Mesh>>()
                .add(Rectangle::new(1.75, 1.15));
            let hypno = world
                .resource_mut::<Assets<HypnoVisualizerMaterial>>()
                .add(HypnoVisualizerMaterial::default());
            let crt = world
                .resource_mut::<Assets<CrtOscilloscopeMaterial>>()
                .add(CrtOscilloscopeMaterial::default());
            world.spawn((
                FocalVisualizerSurface {
                    hypno_handle: hypno.clone(),
                    crt_handle: crt,
                    bound_mode: VisualizerMode::ClassicHypnoticSpiral,
                },
                Mesh3d(mesh),
                MeshMaterial3d(hypno.clone()),
                Transform::IDENTITY,
            ));
            hypno
        };

        app.update();
        let mat = app
            .world()
            .resource::<Assets<HypnoVisualizerMaterial>>()
            .get(&hypno_handle)
            .unwrap();
        assert_eq!(mat.uniform.time_and_mode.y, 1.0);
        assert!((mat.uniform.extra_params.x - (0.25 * TAU)).abs() < 1e-4);
        assert_eq!(mat.uniform.extra_params.y, -1.0);
        assert!((mat.uniform.extra_params.z - (1.75 / 1.15)).abs() < 1e-4);
        assert_eq!(mat.uniform.extra_params.w, 1.0);
    }

    #[test]
    fn wgsl_visualizer_shaders_compile_cleanly_on_gpu() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = futures_lite::future::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: false,
            },
        )) else {
            return;
        };

        let (device, _queue) = futures_lite::future::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("request wgpu device");

        let stub_vertex_output = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}
"#;

        for (label, raw) in [
            (
                "hypno_spiral.wgsl",
                include_str!("../../../assets/shaders/hypno_spiral.wgsl"),
            ),
            (
                "crt_oscilloscope.wgsl",
                include_str!("../../../assets/shaders/crt_oscilloscope.wgsl"),
            ),
        ] {
            let preprocessed = raw
                .replace(
                    "#import bevy_pbr::forward_io::VertexOutput",
                    stub_vertex_output,
                )
                .replace("#{MATERIAL_BIND_GROUP}", "0");

            let guard = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(preprocessed.into()),
            });
            let validation_err = futures_lite::future::block_on(guard.pop());
            assert!(
                validation_err.is_none(),
                "WGSL validation failed for {label}: {validation_err:?}"
            );
        }
    }
}
