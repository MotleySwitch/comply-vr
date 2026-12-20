//! FEAT-22: Endurance Profiling, PSE Verification & Release Hardening Integration Suite.
//!
//! Automated workspace-wide verification covering:
//! 1. Simulated 90-minute media playback (`MediaClock` drift < 20ms, bounded queue, zero entity leaks).
//! 2. Real GPU `pse_limiter.wgsl` verification across all 3 `PhotosensitivityTier` modes under 15 Hz strobes,
//!    plus CPU-side `SafetyConfig` clamping against malicious 20 Hz sidecar cues.
//! 3. Hardware Safeword 1-frame preemption across all active states, 0ms haptic cutoff, and 150ms audio ramp-down.
//! 4. PCVR stereo frame budget & geometry/draw-call audit across all 3 environments + 4K NV12 upload.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::app::{App, Update};
use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::ecs::entity::Entity;
use bevy::ecs::query::With;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::StandardMaterial;
use bevy::state::app::StatesPlugin;
use bevy::state::state::{OnEnter, OnExit, State};
use bevy::time::{TimePlugin, TimeUpdateStrategy};
use comply_director::{
    AwakeningConfig, CLINICAL_CHAMBER_TRIANGLE_BUDGET, ComplyDirectorPlugin, CueHapticTriggerEvent,
    DOLLHOUSE_SALON_TRIANGLE_BUDGET, DRONE_HIVE_TRIANGLE_BUDGET, ENV_CLINICAL_CHAMBER,
    ENV_DOLLHOUSE_SALON, ENV_DRONE_HIVE, ENV_KENNEL_CAGE, ENV_MASSAGE_PARLOR, ENV_MEDICAL_SUITE,
    ENV_MONOLITH_VOID, ENV_PADDED_CELL, ENV_RETRO_CRT_LAB, KENNEL_CAGE_TRIANGLE_BUDGET,
    LockInConfig, MASSAGE_PARLOR_TRIANGLE_BUDGET, MEDICAL_SUITE_TRIANGLE_BUDGET,
    MONOLITH_VOID_TRIANGLE_BUDGET, PADDED_CELL_TRIANGLE_BUDGET, RETRO_CRT_LAB_TRIANGLE_BUDGET,
    RequestSessionTransition, SessionState, SkipSequenceEvent, SleepFadeConfig,
};
use comply_dsp::AudioTelemetry;
use comply_haptics::{ComplyHapticsPlugin, HapticRouter, RecordingHapticSink};
use comply_media::{
    AV_SYNC_TOLERANCE_SECS, AudioCallbackControl, AudioOutputProcessor, BoundedVideoFrameQueue,
    INTERNAL_CHANNELS, INTERNAL_SAMPLE_RATE, MediaClock, MediaPlaybackEndedEvent,
    MediaSessionHandle, Nv12Frame, PlaybackState, VIDEO_FRAME_QUEUE_CAPACITY, VideoColorRange,
    VideoProjectionSpec, VideoStereoLayout, VideoSyncPop, sample_nv12_border_palette,
};
use comply_safety::{
    ComplySafetyPlugin, ComplySet, EMERGENCY_AUDIO_FADE_MS, EndBehavior, HypnoShaderParams,
    PSE_HISTORY_GRID_SIZE, PhotosensitivityTier, ProfilePath, SafetyConfig, SafewordInputState,
    SessionDefaults,
};
use comply_visuals::{
    AftercareGroundingState, ArmrestCalibrationState, ChamberAnimationState, ChamberEntity,
    CrtOscilloscopeMaterial, DoubleBufferedNv12Surface, EnvironmentRegistry, IntakeConsentState,
    IntakeFormSectionState, IntakeLobbyEntity, LocalFileBrowserState, PSE_LIMITER_WGSL,
    RECEPTION_LOUNGE_MAX_DRAW_CALLS, RECEPTION_LOUNGE_TRIANGLE_BUDGET, ReceptionLoungeEntity,
    ReceptionLoungeState, ReceptionWizardState, VideoBorderColorState, VideoProjectionConfig,
    VisualizerConfig, YuvVideoMaterial, YuvVideoUniform, animate_secondary_environments,
    apply_chamber_pacing_lighting, chamber, create_nv12_plane_pair, reception,
    sync_chamber_audio_and_sfx, upload_nv12_frame_to_back_buffer,
};
use comply_xr::{
    HandSide, PostureCalibration, XrHapticCommand, XrHapticOutputQueue, XrInputSnapshot,
    XrTelemetry,
};
use ringbuf::HeapRb;
use ringbuf::traits::{Producer, Split};

fn in_chamber_lifecycle(state: bevy::ecs::system::Res<State<SessionState>>) -> bool {
    let s = *state.get();
    s.is_active_session() || s == SessionState::PausedSafeOverlay
}

fn build_headless_endurance_app() -> App {
    let mut app = App::new();
    app.insert_resource(ProfilePath(None))
        .insert_resource(ClearColor::default())
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<CrtOscilloscopeMaterial>>()
        .init_resource::<EnvironmentRegistry>()
        .init_resource::<ChamberAnimationState>()
        .init_resource::<AftercareGroundingState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VideoBorderColorState>()
        .init_resource::<VisualizerConfig>()
        .init_resource::<PostureCalibration>()
        .init_resource::<XrInputSnapshot>()
        .init_resource::<XrTelemetry>()
        .init_resource::<MediaSessionHandle>()
        .insert_resource(MediaClock::new(INTERNAL_SAMPLE_RATE))
        .init_resource::<AudioTelemetry>()
        .add_message::<MediaPlaybackEndedEvent>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyDirectorPlugin,
            ComplyHapticsPlugin,
        ))
        .add_systems(
            OnEnter(SessionState::LockInSequence),
            chamber::enter_clinical_chamber,
        )
        .add_systems(
            OnExit(SessionState::LockInSequence),
            chamber::exit_lock_in_hud,
        )
        .add_systems(
            Update,
            (
                sync_chamber_audio_and_sfx,
                chamber::animate_clinical_chamber,
                animate_secondary_environments,
                apply_chamber_pacing_lighting,
            )
                .chain()
                .in_set(ComplySet::VisualAndHaptics)
                .run_if(in_chamber_lifecycle),
        )
        .add_systems(
            OnEnter(SessionState::AftercareRoom),
            (
                chamber::despawn_clinical_chamber,
                comply_visuals::aftercare::enter_aftercare_room,
            )
                .chain(),
        )
        .add_systems(
            OnEnter(SessionState::EmergencySafeRoom),
            chamber::despawn_clinical_chamber,
        )
        .add_systems(
            OnEnter(SessionState::IntakeLobby),
            (
                chamber::despawn_clinical_chamber,
                comply_visuals::aftercare::exit_aftercare_room,
            )
                .chain(),
        );

    app.world_mut().resource_mut::<LockInConfig>().duration_secs = 0.25;
    app.world_mut()
        .resource_mut::<AwakeningConfig>()
        .duration_secs = 0.25;
    app.world_mut()
        .resource_mut::<SleepFadeConfig>()
        .post_media_fade_secs = 0.25;

    // Boot -> IntakeLobby
    app.update();
    app.update();
    app
}

#[test]
fn endurance_90_minute_playback_maintains_sub_20ms_av_sync_and_zero_handle_leaks() {
    // Part 1: Simulated 90-minute (5,400s) playback at 60 fps (324,000 frames) & 48 kHz audio clock.
    const TOTAL_SECONDS: usize = 90 * 60;
    const FPS: usize = 60;
    const TOTAL_FRAMES: usize = TOTAL_SECONDS * FPS; // 324,000 frames
    const AUDIO_FRAMES_PER_VIDEO_FRAME: u64 = (INTERNAL_SAMPLE_RATE as u64) / (FPS as u64); // 800

    let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
    clock.set_state(PlaybackState::Playing);
    let queue = BoundedVideoFrameQueue::new(VIDEO_FRAME_QUEUE_CAPACITY);

    let mut generation = clock.generation();
    let mut max_drift_secs = 0.0_f64;
    let mut presented_frames = 0usize;

    // Tiny NV12 payload keeps 324,000 iterations fast (< 150ms) while exercising exact PTS/queue math.
    let reusable_y = vec![128u8; 4];
    let reusable_uv = vec![128u8; 2];

    for frame_idx in 0..TOTAL_FRAMES {
        let pts = (frame_idx as f64) / (FPS as f64);

        // Simulate realistic periodic backward/forward seeks every 15 minutes (54,000 frames).
        if frame_idx > 0 && frame_idx % 54_000 == 0 {
            generation = clock.bump_generation();
            queue.flush();
            clock.set_position_secs(pts);
            assert_eq!(queue.len(), 0, "seek flush must leave zero stale frames");
        }

        let frame = Nv12Frame {
            width: 2,
            height: 2,
            pts_secs: pts,
            generation,
            color_range: VideoColorRange::LimitedBt709,
            y_plane: reusable_y.clone(),
            uv_plane: reusable_uv.clone(),
        };
        assert!(queue.try_push(frame));
        assert!(
            queue.len() <= VIDEO_FRAME_QUEUE_CAPACITY,
            "bounded video queue exceeded capacity ({})",
            VIDEO_FRAME_QUEUE_CAPACITY
        );

        // Advance audio sample counter accurately at 48,000 Hz (800 frames per 1/60s).
        if frame_idx > 0 {
            clock.advance_frames(AUDIO_FRAMES_PER_VIDEO_FRAME);
        }

        let clock_pts = clock.position_secs();
        if let VideoSyncPop::Present { frame, .. } = queue.pop_for_pts(clock_pts, generation) {
            let drift = (clock_pts - frame.pts_secs).abs();
            if drift > max_drift_secs {
                max_drift_secs = drift;
            }
            presented_frames += 1;
        }
    }

    assert!(
        (clock.position_secs() - (TOTAL_SECONDS as f64 - 1.0 / FPS as f64)).abs() < 0.025,
        "90-minute MediaClock final timestamp drifted: {:.6}s",
        clock.position_secs()
    );
    assert!(
        max_drift_secs < AV_SYNC_TOLERANCE_SECS,
        "90-minute max A/V drift ({:.4}ms) exceeded 20ms tolerance",
        max_drift_secs * 1000.0
    );
    assert_eq!(presented_frames, TOTAL_FRAMES);
    assert_eq!(queue.len(), 0);

    // Part 2: 12 repeated full chamber lifecycles across all 3 environments -> zero leaked entities!
    let mut app = build_headless_endurance_app();
    let baseline_entities = app.world_mut().query::<Entity>().iter(app.world()).count();

    let env_cycle = [ENV_CLINICAL_CHAMBER, ENV_RETRO_CRT_LAB, ENV_MONOLITH_VOID];
    for cycle in 0..12 {
        let env_id = env_cycle[cycle % env_cycle.len()];
        {
            let mut defaults = app.world_mut().resource_mut::<SessionDefaults>();
            defaults.environment = env_id.to_string();
            defaults.end_behavior = EndBehavior::Aftercare;
        }

        // IntakeLobby -> LockInSequence -> ConditioningActive -> Awakening -> AftercareRoom -> IntakeLobby
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();
        app.world_mut().write_message(MediaPlaybackEndedEvent);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::AftercareRoom
        );

        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::IntakeLobby));
        app.update();
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::IntakeLobby
        );

        let leaked_chamber = app
            .world_mut()
            .query_filtered::<Entity, With<ChamberEntity>>()
            .iter(app.world())
            .count();
        assert_eq!(
            leaked_chamber, 0,
            "cycle {cycle} ({env_id}) leaked ChamberEntity instances"
        );
    }

    let final_entities = app.world_mut().query::<Entity>().iter(app.world()).count();
    assert_eq!(
        final_entities, baseline_entities,
        "monotonic entity leak detected across 12 full sessions: baseline={baseline_entities}, final={final_entities}"
    );
}

#[test]
fn gpu_pse_limiter_verifies_all_three_tiers_against_adversarial_15hz_strobe() {
    // 1. CPU-side shader parameter & adversarial input clamping across all 3 tiers.
    let adversarial = HypnoShaderParams {
        pulse_hz: 60.0,
        contrast_amp: 99.0,
        spiral_rad_s: 999.0,
    };
    let mut prev_max_pulse = 0.0;
    for tier in [
        PhotosensitivityTier::StrictSafe,
        PhotosensitivityTier::GentleEntrainment,
        PhotosensitivityTier::ExpandedHypno,
    ] {
        let cfg = SafetyConfig {
            photosensitivity_tier: tier,
            ..Default::default()
        };
        let clamped = cfg.clamp_shader_params(adversarial);
        assert!(
            clamped.pulse_hz < 3.0,
            "{tier:?} must stay strictly below 3 Hz PSE danger band"
        );
        assert!(clamped.pulse_hz >= prev_max_pulse);
        prev_max_pulse = clamped.pulse_hz;
        assert!(clamped.contrast_amp <= tier.max_contrast_amp() + 1e-5);
        assert!(clamped.spiral_rad_s.abs() <= tier.max_spiral_rad_s() + 1e-5);
    }

    // 2. Real GPU `assets/shaders/pse_limiter.wgsl` readback across ALL 3 tiers under 15 Hz strobe!
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let Some(adapter) =
        futures_lite::future::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok()
    else {
        // CI runners without a GPU/WARP adapter skip GPU readback gracefully while CPU assertions ran above.
        return;
    };

    let (device, queue) =
        futures_lite::future::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("request wgpu device");

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("pse_limiter_feat22"),
        source: wgpu::ShaderSource::Wgsl(PSE_LIMITER_WGSL.into()),
    });

    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("pse_feat22_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pse_feat22_pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let make_pipe = |entry: &str, format: wgpu::TextureFormat| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(entry),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };

    let history_pipe = make_pipe(
        "downsample_and_update_history",
        wgpu::TextureFormat::Rgba16Float,
    );
    let apply_pipe = make_pipe("apply_pse_limiter", wgpu::TextureFormat::Rgba8Unorm);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let scene_size = wgpu::Extent3d {
        width: 64,
        height: 64,
        depth_or_array_layers: 1,
    };
    let hist_size = wgpu::Extent3d {
        width: PSE_HISTORY_GRID_SIZE,
        height: PSE_HISTORY_GRID_SIZE,
        depth_or_array_layers: 1,
    };
    let scene_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene"),
        size: scene_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let output_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("out"),
        size: scene_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let hist_a = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hist_a"),
        size: hist_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let hist_b = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hist_b"),
        size: hist_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let readback_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("uniform"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let scene_view = scene_tex.create_view(&Default::default());
    let output_view = output_tex.create_view(&Default::default());
    let hist_views = [
        hist_a.create_view(&Default::default()),
        hist_b.create_view(&Default::default()),
    ];

    let white_frame = vec![255u8; (64 * 64 * 4) as usize];
    let black_frame = vec![0u8; (64 * 64 * 4) as usize];

    let measure_tier_swing = |tier: PhotosensitivityTier| -> f32 {
        let profile = tier.pse_limiter_profile();
        let dt = 1.0_f32 / 60.0;
        let max_delta = profile.max_luminance_delta_per_sec * dt;
        let alpha = (1.0 - (-dt / profile.history_blend_tau_secs).exp()).clamp(0.01, 0.50);
        // Layout matches `PseLimiterUniform`: [max_delta_per_frame, ema_alpha, bypass, max_contrast_swing]
        let mut uniform_bytes = [0u8; 16];
        uniform_bytes[0..4].copy_from_slice(&max_delta.to_le_bytes());
        uniform_bytes[4..8].copy_from_slice(&alpha.to_le_bytes());
        uniform_bytes[8..12].copy_from_slice(&0.0_f32.to_le_bytes());
        uniform_bytes[12..16].copy_from_slice(&profile.max_contrast_swing.to_le_bytes());
        queue.write_buffer(&uniform_buf, 0, &uniform_bytes);

        let mut min_lum = 1.0_f32;
        let mut max_lum = 0.0_f32;
        let mut read_idx = 0usize;

        // Run 24 frames of adversarial 15 Hz white/black strobe (flipping every 2 frames at 60 Hz).
        for frame in 0..24 {
            let white = (frame / 2) % 2 == 0;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &scene_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                if white { &white_frame } else { &black_frame },
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(64 * 4),
                    rows_per_image: Some(64),
                },
                scene_size,
            );

            let write_idx = 1 - read_idx;
            let bg_hist = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&scene_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&hist_views[read_idx]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: uniform_buf.as_entire_binding(),
                    },
                ],
            });
            let bg_apply = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&scene_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&hist_views[write_idx]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: uniform_buf.as_entire_binding(),
                    },
                ],
            });

            let mut enc = device.create_command_encoder(&Default::default());
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &hist_views[write_idx],
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&history_pipe);
                rp.set_bind_group(0, &bg_hist, &[]);
                rp.draw(0..3, 0..1);
            }
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &output_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(&apply_pipe);
                rp.set_bind_group(0, &bg_apply, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &output_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: 32, y: 32, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback_buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(1),
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(Some(enc.finish()));

            let slice = readback_buf.slice(0..4);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let px = slice.get_mapped_range();
            let lum =
                (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
            drop(px);
            readback_buf.unmap();

            // Measure steady-state swing after initial history warmup (frames 10..24).
            if frame >= 10 {
                min_lum = min_lum.min(lum);
                max_lum = max_lum.max(lum);
            }
            read_idx = write_idx;
        }
        max_lum - min_lum
    };

    let swing_strict = measure_tier_swing(PhotosensitivityTier::StrictSafe);
    let swing_gentle = measure_tier_swing(PhotosensitivityTier::GentleEntrainment);
    let swing_expanded = measure_tier_swing(PhotosensitivityTier::ExpandedHypno);

    assert!(
        swing_strict < 0.06,
        "StrictSafe must strongly damp 15 Hz white/black strobe; swing={swing_strict:.4}"
    );
    assert!(
        swing_gentle > swing_strict && swing_gentle < 0.14,
        "GentleEntrainment must damp 15 Hz strobe more gently than StrictSafe; strict={swing_strict:.4}, gentle={swing_gentle:.4}"
    );
    assert!(
        swing_expanded > swing_gentle && swing_expanded < 0.28,
        "ExpandedHypno must still damp raw 15 Hz full-screen strobe; gentle={swing_gentle:.4}, expanded={swing_expanded:.4}"
    );
}

#[test]
fn safeword_preemption_one_frame_latency_haptic_cutoff_and_150ms_audio_ramp_down() {
    // Part 1: 1-frame Safeword preemption + 0ms haptic cutoff from every active state.
    let active_states = [
        SessionState::LockInSequence,
        SessionState::ConditioningActive,
        SessionState::PausedSafeOverlay,
        SessionState::AwakeningSequence,
        SessionState::SleepFadeOut,
    ];

    for target_state in active_states {
        let mut app = build_headless_endurance_app();
        let (mock_sink, haptic_log) = RecordingHapticSink::new();
        app.world_mut()
            .resource_mut::<HapticRouter>()
            .register_sink(mock_sink);
        app.world_mut()
            .resource_mut::<SafetyConfig>()
            .safeword_hold_ms = 150;

        // Advance cleanly to `target_state`.
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        if target_state != SessionState::LockInSequence {
            app.world_mut().write_message(SkipSequenceEvent);
            app.update();
            app.update();
        }
        if target_state == SessionState::PausedSafeOverlay {
            app.world_mut().write_message(RequestSessionTransition::to(
                SessionState::PausedSafeOverlay,
            ));
            app.update();
            app.update();
        } else if target_state == SessionState::AwakeningSequence {
            app.world_mut()
                .resource_mut::<SessionDefaults>()
                .end_behavior = EndBehavior::Aftercare;
            app.world_mut().write_message(MediaPlaybackEndedEvent);
            app.update();
            app.update();
        } else if target_state == SessionState::SleepFadeOut {
            app.world_mut()
                .resource_mut::<SessionDefaults>()
                .end_behavior = EndBehavior::SleepFade;
            app.world_mut().write_message(MediaPlaybackEndedEvent);
            app.update();
            app.update();
        }
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            target_state
        );

        // Trigger active haptic vibration, then fire quick-tap Esc safeword!
        if target_state == SessionState::ConditioningActive {
            app.world_mut().write_message(CueHapticTriggerEvent {
                intensity: 0.9,
                duration_ms: 800,
            });
            app.update();
            assert!(haptic_log.lock().unwrap().currently_vibrating);
        }

        // Double-tap Escape safeword triggers in PreUpdate and MUST transition within 1 frame.
        app.world_mut()
            .resource_mut::<XrHapticOutputQueue>()
            .drain_all();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();
        app.world_mut()
            .resource_mut::<SafewordInputState>()
            .quick_tap_pressed = true;
        app.update();

        // State transition applies at start of next frame -> EmergencySafeRoom reached immediately!
        app.update();
        assert_eq!(
            *app.world().resource::<State<SessionState>>().get(),
            SessionState::EmergencySafeRoom,
            "failed 1-frame safeword preemption from {target_state:?}"
        );
        assert!(
            !haptic_log.lock().unwrap().currently_vibrating,
            "haptics still vibrating after safeword eject from {target_state:?}"
        );
        let xr_cmds = app.world().resource::<XrHapticOutputQueue>().drain_all();
        assert!(
            xr_cmds.iter().any(|c| matches!(
                c,
                XrHapticCommand::Stop {
                    hand: HandSide::Left
                }
            )) && xr_cmds.iter().any(|c| matches!(
                c,
                XrHapticCommand::Stop {
                    hand: HandSide::Right
                }
            )),
            "OpenXR Stop commands missing after safeword from {target_state:?}"
        );
    }

    // Part 2: AudioOutputProcessor 150ms safety ramp-down latency assertion (exact 0.0 after 150ms).
    let pcm_rb = HeapRb::<f32>::new(48_000 * INTERNAL_CHANNELS);
    let (mut pcm_prod, pcm_cons) = pcm_rb.split();
    let tap_rb = HeapRb::<f32>::new(48_000 * INTERNAL_CHANNELS);
    let (tap_prod, _tap_cons) = tap_rb.split();

    // Fill ring buffer with steady full-scale 0.80 stereo signal.
    for _ in 0..(24_000 * INTERNAL_CHANNELS) {
        let _ = pcm_prod.try_push(0.80);
    }

    let clock = MediaClock::new(INTERNAL_SAMPLE_RATE);
    clock.set_volume_cap(0.85);
    clock.set_user_gain(1.0);
    let control = Arc::new(AudioCallbackControl::new());
    let mut processor = AudioOutputProcessor::new(pcm_cons, tap_prod, clock, Arc::clone(&control));

    // Warm up playback cleanly.
    control.request_play(10);
    let mut warmup = vec![0.0_f32; 2_048 * INTERNAL_CHANNELS];
    processor.render_stereo_48k(&mut warmup);
    assert!(
        warmup.last().copied().unwrap_or(0.0).abs() > 0.50,
        "audio should be at active playback level before emergency eject"
    );

    // Trigger mandatory 150ms safety ramp-down.
    control.request_emergency_fade(EMERGENCY_AUDIO_FADE_MS);
    let fade_frames =
        ((INTERNAL_SAMPLE_RATE as u64 * EMERGENCY_AUDIO_FADE_MS as u64) / 1_000) as usize;
    let mut fade_buf = vec![0.0_f32; (fade_frames + 256) * INTERNAL_CHANNELS];
    processor.render_stereo_48k(&mut fade_buf);

    // Confirm monotonic attenuation and exact 0.0 silence after 150ms (+ tiny buffer margin).
    let first_sample = fade_buf[0].abs();
    let mid_sample = fade_buf[(fade_frames / 2) * INTERNAL_CHANNELS].abs();
    assert!(
        first_sample > mid_sample,
        "fade must ramp down monotonically"
    );

    let post_fade_slice = &fade_buf[(fade_frames + 32) * INTERNAL_CHANNELS..];
    let max_residual = post_fade_slice
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert_eq!(
        max_residual, 0.0,
        "audio must reach exact 0.0 within {EMERGENCY_AUDIO_FADE_MS}ms; residual={max_residual}"
    );
}

#[test]
fn pcvr_stereo_frame_budget_geometry_and_4k_nv12_upload_audit() {
    // 1. Audit triangle budgets and steady-state CPU ECS tick latency (< 9.5ms PCVR 90 Hz budget)
    // across all 3 conditioning environments.
    for (env_id, tri_budget) in [
        (ENV_CLINICAL_CHAMBER, CLINICAL_CHAMBER_TRIANGLE_BUDGET),
        (ENV_RETRO_CRT_LAB, RETRO_CRT_LAB_TRIANGLE_BUDGET),
        (ENV_MONOLITH_VOID, MONOLITH_VOID_TRIANGLE_BUDGET),
        (ENV_DOLLHOUSE_SALON, DOLLHOUSE_SALON_TRIANGLE_BUDGET),
        (ENV_DRONE_HIVE, DRONE_HIVE_TRIANGLE_BUDGET),
        (ENV_MEDICAL_SUITE, MEDICAL_SUITE_TRIANGLE_BUDGET),
        (ENV_PADDED_CELL, PADDED_CELL_TRIANGLE_BUDGET),
        (ENV_KENNEL_CAGE, KENNEL_CAGE_TRIANGLE_BUDGET),
        (ENV_MASSAGE_PARLOR, MASSAGE_PARLOR_TRIANGLE_BUDGET),
    ] {
        let mut app = build_headless_endurance_app();
        app.world_mut()
            .resource_mut::<SessionDefaults>()
            .environment = env_id.to_string();
        app.world_mut()
            .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
        app.update();
        app.update();
        app.world_mut().write_message(SkipSequenceEvent);
        app.update();
        app.update();

        let (tris, draw_calls) = {
            let mut q = app
                .world_mut()
                .query_filtered::<&Mesh3d, With<ChamberEntity>>();
            let meshes = app.world().resource::<Assets<Mesh>>();
            let mut t = 0usize;
            let mut dc = 0usize;
            for m in q.iter(app.world()) {
                dc += 1;
                if let Some(mesh) = meshes.get(&m.0) {
                    t += mesh
                        .indices()
                        .map(|i| i.len() / 3)
                        .unwrap_or_else(|| mesh.count_vertices() / 3);
                }
            }
            (t, dc)
        };

        assert!(
            tris < tri_budget,
            "{env_id} exceeded triangle budget: {tris} >= {tri_budget}"
        );
        assert!(
            draw_calls <= 80,
            "{env_id} draw calls too high for PCVR stereo: {draw_calls}"
        );

        // Measure 30 steady-state ConditioningActive ECS ticks -> average must stay well below 9.5ms!
        let start = Instant::now();
        for _ in 0..30 {
            app.update();
        }
        let avg_tick_ms = start.elapsed().as_secs_f64() * 1000.0 / 30.0;
        assert!(
            avg_tick_ms < 9.5,
            "{env_id} average ECS frame tick ({avg_tick_ms:.3}ms) exceeded 9.5ms PCVR 90 Hz budget"
        );
    }

    // 2. Audit 4K (3840x2160) NV12 double-buffered upload + 8-zone border sampling path.
    let mut images = Assets::<Image>::default();
    let mut yuv_materials = Assets::<YuvVideoMaterial>::default();
    let mut meshes = Assets::<Mesh>::default();
    let slots = [
        create_nv12_plane_pair(&mut images, 3840, 2160),
        create_nv12_plane_pair(&mut images, 3840, 2160),
    ];
    let mat_handle = yuv_materials.add(YuvVideoMaterial {
        uniform: YuvVideoUniform::default(),
        y_texture: slots[0].y_handle.clone(),
        uv_texture: slots[0].uv_handle.clone(),
    });
    let mesh_handle = meshes.add(Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::MAIN_WORLD,
    ));
    let mut surface = DoubleBufferedNv12Surface {
        slots,
        active_slot: 0,
        material: mat_handle,
        right_eye_material: None,
        mesh_handle,
        applied_spec: VideoProjectionSpec::default(),
        applied_aspect: 16.0 / 9.0,
        last_pts_secs: -1.0,
        uploaded_frames: 0,
        dropped_frames: 0,
        web_rgba_image: None,
        web_rgba_size: (0, 0),
        last_border_seq: 0,
    };
    let frame_4k = Nv12Frame {
        width: 3840,
        height: 2160,
        pts_secs: 1.0,
        generation: 1,
        color_range: VideoColorRange::LimitedBt709,
        y_plane: vec![120u8; 3840 * 2160],
        uv_plane: vec![128u8; 3840 * 1080],
    };

    let palette = sample_nv12_border_palette(&frame_4k, VideoStereoLayout::Mono);
    assert_eq!(palette.zones_srgb.len(), 8);
    assert!(palette.zones_srgb[0][0].is_finite());

    let uploaded =
        upload_nv12_frame_to_back_buffer(&mut surface, &frame_4k, &mut images, &mut yuv_materials);
    assert!(uploaded);
    let front = surface.active_pair();
    assert_eq!(front.width, 3840);
    assert_eq!(front.height, 2160);
    assert_eq!(
        images
            .get(&front.y_handle)
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .len(),
        3840 * 2160
    );
    assert_eq!(
        images
            .get(&front.uv_handle)
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .len(),
        3840 * 1080
    );

    // 3. Audit Reception Lounge 3D geometry, draw calls, PCVR 90 Hz tick latency & clean exit (`FEAT-56`).
    let mut rec_app = App::new();
    rec_app
        .insert_resource(ProfilePath(None))
        .insert_resource(ClearColor::default())
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            50,
        )))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<LocalFileBrowserState>()
        .init_resource::<IntakeConsentState>()
        .init_resource::<IntakeFormSectionState>()
        .init_resource::<ArmrestCalibrationState>()
        .init_resource::<ReceptionWizardState>()
        .init_resource::<ReceptionLoungeState>()
        .init_resource::<VideoProjectionConfig>()
        .init_resource::<VisualizerConfig>()
        .init_resource::<PostureCalibration>()
        .init_resource::<bevy::input::ButtonInput<bevy::input::keyboard::KeyCode>>()
        .add_plugins((
            TimePlugin,
            StatesPlugin,
            ComplySafetyPlugin,
            ComplyDirectorPlugin,
        ))
        .add_systems(
            OnEnter(SessionState::IntakeLobby),
            reception::enter_intake_lobby,
        )
        .add_systems(
            Update,
            (
                reception::handle_reception_wizard_navigation,
                reception::sync_reception_wizard_ui,
                reception::sync_reception_dossier_labels,
                reception::animate_reception_lounge,
            )
                .chain()
                .before(ComplySet::DirectorLogic)
                .run_if(bevy::state::condition::in_state(SessionState::IntakeLobby)),
        )
        .add_systems(
            OnExit(SessionState::IntakeLobby),
            reception::exit_intake_lobby,
        );

    rec_app.update();
    rec_app.update();
    assert_eq!(
        *rec_app.world().resource::<State<SessionState>>().get(),
        SessionState::IntakeLobby
    );

    let (rec_tris, rec_draws) = {
        let mut q = rec_app
            .world_mut()
            .query_filtered::<&Mesh3d, With<ReceptionLoungeEntity>>();
        let meshes = rec_app.world().resource::<Assets<Mesh>>();
        let mut t = 0usize;
        let mut dc = 0usize;
        for m in q.iter(rec_app.world()) {
            dc += 1;
            if let Some(mesh) = meshes.get(&m.0) {
                t += mesh
                    .indices()
                    .map(|i| i.len() / 3)
                    .unwrap_or_else(|| mesh.count_vertices() / 3);
            }
        }
        (t, dc)
    };
    assert!(
        rec_tris > 0 && rec_tris <= RECEPTION_LOUNGE_TRIANGLE_BUDGET,
        "Reception Lounge exceeded triangle budget: {rec_tris} > {RECEPTION_LOUNGE_TRIANGLE_BUDGET}"
    );
    assert!(
        rec_draws <= RECEPTION_LOUNGE_MAX_DRAW_CALLS,
        "Reception Lounge draw calls too high for PCVR stereo: {rec_draws} > {RECEPTION_LOUNGE_MAX_DRAW_CALLS}"
    );

    let rec_start = Instant::now();
    for _ in 0..30 {
        rec_app.update();
    }
    let rec_avg_ms = rec_start.elapsed().as_secs_f64() * 1000.0 / 30.0;
    assert!(
        rec_avg_ms < 9.5,
        "Reception Lounge average ECS tick ({rec_avg_ms:.3}ms) exceeded 9.5ms PCVR 90 Hz budget"
    );

    rec_app
        .world_mut()
        .write_message(RequestSessionTransition::to(SessionState::LockInSequence));
    rec_app.update();
    rec_app.update();
    assert_eq!(
        rec_app
            .world_mut()
            .query_filtered::<Entity, With<ReceptionLoungeEntity>>()
            .iter(rec_app.world())
            .count(),
        0
    );
    assert_eq!(
        rec_app
            .world_mut()
            .query_filtered::<Entity, With<IntakeLobbyEntity>>()
            .iter(rec_app.world())
            .count(),
        0
    );
}
