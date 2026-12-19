# Sequential Feature Ticket Backlog — COMPLY // VR

This document breaks [DESIGN_SPEC.md](./DESIGN_SPEC.md) into **51 sequential, vertically verifiable feature tickets** (`FEAT-01` through `FEAT-51`). Each ticket builds cleanly on earlier tickets and ends in a compiling, testable state.

## Execution Roadmap Overview

```mermaid
flowchart TD
    M0["Milestone 0: Foundation & Safety\nFEAT-01 → FEAT-05"] --> M1["Milestone 1: BYOM Audio, DSP & Shaders\nFEAT-06 → FEAT-10"]
    M1 --> M2["Milestone 2: Video & Chamber\nFEAT-11 → FEAT-14"]
    M2 --> M3["Milestone 3: Gameplay, Sidecars & Haptics\nFEAT-15 → FEAT-19"]
    M3 --> M4["Milestone 4: Content, Polish & Embodiment\nFEAT-20 → FEAT-46"]
    M4 --> M5["Milestone 5: Web Desktop Port\nFEAT-47 → FEAT-50"]
    M4 --> M6["Milestone 6: Native Platform Backends\nFEAT-51"]
```

| Milestone | Tickets | Deliverable Increment |
| :--- | :--- | :--- |
| **M0: Foundation & Safety** | `FEAT-01` – `FEAT-05` | Compiling Bevy workspace, Desktop/OpenXR rig, reclined calibration, hard-wired Safeword & Safe Room |
| **M1: Audio & Visualizers** | `FEAT-06` – `FEAT-10` | Play any local audio file via Intake Lobby with real-time FFT shaders & mandatory PSE limiter |
| **M2: Video & Chamber** | `FEAT-11` – `FEAT-14` | GPU NV12 flat/180°/360° video inside animated Clinical Conditioning Chamber with spatial SFX & sleep/aftercare ends |
| **M3: Gameplay & Sidecars** | `FEAT-15` – `FEAT-19` | Surrender/Resistance loops, comfort-safe gaze capture, `.comply.toml`/`.srt`/`.lrc` cues, mantras & haptics |
| **M4: Content & Embodiment** | `FEAT-20` – `FEAT-46` | 8 themed chambers (Clinical, Retro-CRT, Monolith, Dollhouse, Drone Hive, Neuro-Sedation Suite, Medical Padded Cell, Pet Play Kennel), Intake Form redesign (`FEAT-42`), opt-in breath sync, 90 Hz profiling, non-VR SBS 3D mode, Intiface Central haptics, expanded visualizers, opt-in conditioning modes (`FEAT-29`–`FEAT-36`, Gaze Enforcement `FEAT-45`), visible VR hands, elastic chair-to-hand restraints, distance-proportional pull-back controller haptics, configurable armrest alignment (`FEAT-38`–`FEAT-41`) & Media-Free Open-Ended Mode (`FEAT-46`) |
| **M5: Web Desktop Port** | `FEAT-47` – `FEAT-50` | Zero-backend WASM/WebGPU & WebGL2 browser desktop port: Open-Ended MVP (`localStorage` + Web Audio synth + web-hardened Safeword), client-side BYOM audio + threadless FFT + manual sidecars, `HtmlVideoElement` Flat/VR180/VR360 projection & browser Intiface `WebSocket` + RAM-only `getUserMedia` breath sync |
| **M6: Native Platform Backends** | `FEAT-51` | Zero-FFmpeg native Windows Media Foundation (`IMFSourceReader`) NV12 video & PCM audio decoder backend with optional FFmpeg CLI fallback |

---

## Milestone 0: Engine Skeleton, XR Rig & Safety Foundation

### FEAT-01: Cargo Workspace & Bevy Application Bootstrap
- **Milestone:** M0 — Foundation & Safety
- **Target Crates:** Workspace root, `crates/comply_app` (plus stub crates `comply_xr`, `comply_safety`, `comply_media`, `comply_dsp`, `comply_director`, `comply_visuals`, `comply_haptics`)
- **Depends On:** None
- **Goal:** Establish a clean, pinned Rust/Bevy workspace with feature flags separating desktop simulation from OpenXR and pure-Rust audio from native FFmpeg video.
- **Scope & Technical Tasks:**
  - Create root `Cargo.toml` workspace pinning compatible `bevy` (`0.19`/`0.20`), `bevy_mod_xr`, and `bevy_mod_openxr` (`0.6.x`) versions.
  - Scaffold all 8 workspace crates with empty Bevy `Plugin` stubs (`ComplyXrPlugin`, `ComplySafetyPlugin`, etc.) registered by `comply_app`.
  - Add Cargo features: `openxr`, `desktop`, `audio-symphonia` (default), and `video-ffmpeg`.
  - Implement CLI flag parsing (`--desktop`, `--media <path>`, `--env <name>`) and structured logging (`tracing`).
- **Acceptance Criteria:**
  - `cargo check --workspace` passes with `--no-default-features --features desktop,audio-symphonia`.
  - Running `cargo run -- --desktop` opens a Bevy window cleanly at 60+ FPS with zero runtime warnings.

---

### FEAT-02: Session State Machine & Persistent Offline Profile
- **Milestone:** M0 — Foundation & Safety
- **Target Crates:** `crates/comply_director`, `crates/comply_safety`
- **Depends On:** `FEAT-01`
- **Goal:** Define the core application lifecycle states, deterministic ECS execution ordering, and privacy-first local user configuration.
- **Scope & Technical Tasks:**
  - Define `SessionState` (`BootCalibration`, `IntakeLobby`, `LockInSequence`, `ConditioningActive`, `PausedSafeOverlay`, `AwakeningSequence`, `AftercareRoom`, `SleepFadeOut`, `EmergencySafeRoom`).
  - Define `ComplySet` (`SafetyWatchdog`, `XrTelemetry`, `MediaSync`, `DirectorLogic`, `VisualAndHaptics`) with strict ordering rules ensuring `SafetyWatchdog` executes first in `PreUpdate`.
  - Define `serde` structs for `SafetyConfig`, `ComfortConfig`, `SessionDefaults`, and `PrivacyConfig` matching the `profile.toml` schema.
  - Load/save `profile.toml` in the OS config directory (`directories` crate); default `photosensitivity_tier = StrictSafe` and `remember_recent_files = false`.
- **Acceptance Criteria:**
  - Unit tests verify `profile.toml` round-trip serialization, missing-file fallback to safe defaults, and valid state transition guards.
  - App launches into `BootCalibration`, loads or generates `profile.toml`, and transitions cleanly to `IntakeLobby`.

---

### FEAT-03: Unified OpenXR Rig & Desktop Flatscreen Simulator
- **Milestone:** M0 — Foundation & Safety
- **Target Crates:** `crates/comply_xr`
- **Depends On:** `FEAT-02`
- **Goal:** Provide a unified tracking and input abstraction that runs identically on OpenXR headsets and in flatscreen desktop dev mode.
- **Scope & Technical Tasks:**
  - Wire `bevy_mod_xr` and `bevy_mod_openxr` when launched in XR mode (stereo cameras, left/right hand transforms, trigger/grip/menu action bindings).
  - Build `--desktop` simulator rig: `Right-Click + Drag` camera pitch/yaw look, `W/A/S/D` debug nudge, virtual left/right controller proxies (`Q`/`E` triggers, `1`/`2` grips), and `Esc` / `Space` meta-keys.
  - Publish a hardware-agnostic `XrInputSnapshot` resource consumed by all downstream crates so no gameplay code depends directly on OpenXR types.
- **Acceptance Criteria:**
  - In `--desktop` mode, mouse look smoothly rotates the camera and key bindings update `XrInputSnapshot`.
  - In OpenXR mode (with a connected HMD or OpenXR runtime), stereoscopic rendering and tracked hands appear with accurate 6DoF poses.

---

### FEAT-04: Reclined Posture Calibration & Gaze/Stillness Telemetry
- **Milestone:** M0 — Foundation & Safety
- **Target Crates:** `crates/comply_xr`
- **Depends On:** `FEAT-03`
- **Goal:** Support seated and lying-down hypnosis postures cleanly while computing comfort-safe gaze deviation and physical stillness metrics.
- **Scope & Technical Tasks:**
  - Create `PostureCalibration` resource (`recline_quat`, `origin_offset`, `visor_distance_m`) and a `CalibratePostureEvent` handler that captures the user's current HMD orientation (including lying flat looking upward) and aligns the chamber root so forward = comfortable straight ahead.
  - Add `FocalAnchor` component and compute `gaze_deviation_deg` every frame between HMD forward and the active `FocalAnchor`.
  - Implement rolling 5-second RMS angular/positional HMD velocity and controller idle detection to emit raw `stillness_metric` (`0.0..1.0`).
  - Enforce architectural rule: never mutate or override HMD camera orientation.
- **Acceptance Criteria:**
  - Looking upward (`+75°` pitch) in desktop simulator or HMD and triggering calibration smoothly reorients the virtual horizon so the focal cube sits dead-center (`gaze_deviation_deg ≈ 0°`).
  - Unit tests validate gaze-angle math and stillness decay/rise curves under synthetic jitter vs. calm input.

---

### FEAT-05: Hard-Wired Safeword Watchdog & Emergency Safe Room
- **Milestone:** M0 — Foundation & Safety
- **Target Crates:** `crates/comply_safety`, `crates/comply_visuals`
- **Depends On:** `FEAT-03`, `FEAT-04`
- **Goal:** Build the unbypassable real-world safety layer that instantly halts any session state and places the user in a calm grounding environment.
- **Scope & Technical Tasks:**
  - Implement `SafetyWatchdogPlugin` in `PreUpdate` (`ComplySet::SafetyWatchdog`) monitoring the hardware safeword chord (hold both Menu + Triggers for `safeword_hold_ms`, or double-tap `Esc` in desktop mode).
  - On trigger, emit `EmergencyEjectEvent`, set `SafetyConfig.emergency_triggered = true`, force immediate transition to `SessionState::EmergencySafeRoom`, and emit a `150ms` audio ramp-to-zero command.
  - Build the `EmergencySafeRoom` scene: bright, warm, static neutral lighting, calm grounding prompt text, zero hypnotic motion, and simple "Return to Lobby" / "Exit App" buttons.
  - Add a subtle meta-pause overlay (`SessionState::PausedSafeOverlay`) visually distinct from diegetic UI.
- **Acceptance Criteria:**
  - Triggering the safeword from *any* state switches to `EmergencySafeRoom` within 1 frame (`< 16ms` desktop / `< 11ms` VR).
  - Automated test confirms `SafetyWatchdog` preempts queued director state transitions on the same frame.

---

## Milestone 1: BYOM Audio Engine, Real-Time DSP & Hypno Visualizers

### FEAT-06: Pure-Rust Audio Playback, CPAL Output & Master Media Clock
- **Milestone:** M1 — Audio & Visualizers
- **Target Crates:** `crates/comply_media`
- **Depends On:** `FEAT-05`
- **Goal:** Play user-selected audio files cleanly with zero-stutter off-thread decoding and a sample-accurate hardware clock.
- **Scope & Technical Tasks:**
  - Build a dedicated decoder worker thread using `symphonia` supporting `.mp3`, `.flac`, `.ogg`, `.wav`, and `.m4a` (resampled to `48 kHz` stereo `f32` PCM).
  - Stream decoded PCM through a lock-free SPSC `ringbuf` into a `cpal` output callback; enforce `SafetyConfig.master_volume_cap` and `150ms` smooth fade ramps on pause/stop/safeword.
  - Expose an atomic `MediaClock` resource driven by `cpal` played-sample count (reporting exact PTS, duration, play/pause/seek state).
  - Mirror output PCM chunks into a second lock-free `dsp_tap` ring buffer for real-time visualization.
  - Pass stereo/binaural audio straight through untouched (no forced room reverb).
- **Acceptance Criteria:**
  - Passing `--desktop --media test.mp3` plays audio cleanly without crackles, supports play/pause/seek, and ramps cleanly to silence on Safeword eject.
  - `MediaClock` reports monotonic, sample-accurate timestamps over a 10-minute playback test.

---

### FEAT-07: Real-Time Audio DSP & FFT Telemetry Pipeline
- **Milestone:** M1 — Audio & Visualizers
- **Target Crates:** `crates/comply_dsp`
- **Depends On:** `FEAT-06`
- **Goal:** Extract meaningful speech, rhythm, and stereo-spatial features from any audio track in real time so unscripted files feel choreographed.
- **Scope & Technical Tasks:**
  - Spawn a background DSP worker consuming `dsp_tap` PCM chunks (`1024`-sample Hann-windowed `realfft` / `rustfft`).
  - Compute frequency band energies: `sub_bass` (`20–80 Hz`), `bass` (`80–150 Hz`), `vocal_energy` (`300–3400 Hz`), `highs` (`4–16 kHz`).
  - Implement simple speech Voice Activity Detection (`voice_active: bool`) using vocal-to-total energy ratio with hysteresis, stereo pan balance (`L - R` correlation), `30s` rolling energy envelope, and a downsampled `128`-sample stereo waveform buffer.
  - Publish updates via a lock-free triple-buffer into Bevy's `AudioTelemetry` resource every frame with configurable smoothing.
- **Acceptance Criteria:**
  - Unit tests feeding synthetic sine waves (`50 Hz`, `1 kHz` speech tone, hard-left/right stereo tones) verify accurate band separation, `voice_active` flagging, and `stereo_pan` sign.
  - DSP thread adds `< 0.2ms` overhead to Bevy's main thread.

---

### FEAT-08: Mandatory Photosensitivity Limiter Post-Process
- **Milestone:** M1 — Audio & Visualizers
- **Target Crates:** `crates/comply_safety`, `crates/comply_visuals`
- **Depends On:** `FEAT-05`
- **Goal:** Enforce hardware-level temporal luminance and flash-rate safety across *all* rendered visuals (both procedural shaders and user videos).
- **Scope & Technical Tasks:**
  - Implement a Bevy render-graph post-process pass (`assets/shaders/pse_limiter.wgsl`) that computes a downsampled `16x16` frame luminance grid and compares it against a persistent previous-frame luminance texture.
  - When frame-to-frame luminance delta exceeds the active `PhotosensitivityTier` threshold (`StrictSafe`, `GentleEntrainment`, `ExpandedHypno`), temporally damp brightness transitions smoothly to eliminate hard `3–65 Hz` flashes.
  - Provide a CPU helper `SafetyConfig::clamp_shader_params(...)` that clamps `pulse_hz`, `contrast_amp`, and `spiral_rad_s` before writing material uniforms.
  - Bypass limiter automatically in `EmergencySafeRoom` (which is statically lit) while enforcing it across `LockInSequence` and `ConditioningActive`.
- **Acceptance Criteria:**
  - Rendering a test 15 Hz black-to-white strobe quad with `StrictSafe` enabled results in damped, non-flashing output verified via render-target luminance readback test.
  - Switching tiers immediately adjusts clamping bounds without restarting the app.

---

### FEAT-09: Procedural Audio-Reactive Hypno Visualizers (WGSL)
- **Milestone:** M1 — Audio & Visualizers
- **Target Crates:** `crates/comply_visuals`
- **Depends On:** `FEAT-07`, `FEAT-08`
- **Goal:** Deliver striking, comfortable audio-only hypnotic visuals driven live by `AudioTelemetry`.
- **Scope & Technical Tasks:**
  - Implement a composable `HypnoVisualizerMaterial` (Bevy custom `Material` / WGSL) supporting 3 selectable modes:
    1. **Logarithmic Spiral (`hypno_spiral.wgsl`):** Counter-rotating multi-arm spiral with smooth chromatic drift and vocal-band focal aperture core.
    2. **Concentric Depth Tunnel:** Infinite geometric rings receding along Z, paced by `bass` and `vocal_energy`.
    3. **Clinical CRT Oscilloscope (`crt_oscilloscope.wgsl`):** Phosphor waveform & stereo Lissajous curve rendered directly from `AudioTelemetry.waveform_samples`.
  - Bind `AudioTelemetry` and clamped `SafetyConfig` parameters into shader uniforms each frame in `ComplySet::VisualAndHaptics`.
  - Place the focal surface at comfortable optical convergence (`1.8m – 3.0m`).
- **Acceptance Criteria:**
  - Playing an audio file visibly modulates the central focal core on spoken words and pulses outer geometry smoothly with bass.
  - All 3 visualizer modes maintain `>= 90 FPS` in stereo VR and pass `StrictSafe` uniform clamping checks.

---

### FEAT-10: Neutral Intake Lobby UI & Local File Picker
- **Milestone:** M1 — Audio & Visualizers
- **Target Crates:** `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-06`, `FEAT-09`
- **Goal:** Create a clear, grounded, non-hypnotic starting lounge where users select their media and configure safety/session options before entering trance.
- **Scope & Technical Tasks:**
  - Build the `IntakeLobby` 3D environment (calm, well-lit neutral studio) and curved world-space Bevy UI terminal interactable via VR ray-pointer or desktop mouse.
  - Add file selection via native OS picker (`rfd`) on desktop mirror plus an in-VR folder/file browser (filtering supported audio/video extensions; respecting `remember_recent_files`).
  - Expose UI controls for: Visualizer selector, Environment selector, Conditioning Mode (`PassiveSurrender` / `ActiveResistance`), End Behavior (`Aftercare` / `SleepFadeOut`), Photosensitivity Tier (with clear PSE disclaimer for Tier 3), and **Calibrate Posture** button.
  - Add a **Consent & Start Gate** summarizing the active Safeword chord before transitioning to `LockInSequence` (or directly into `ConditioningActive` until `FEAT-13` lands).
- **Acceptance Criteria:**
  - A user can launch the app with no CLI arguments, pick an `.mp3` file, calibrate reclined posture, select a visualizer and safety tier, and start playback entirely through the UI.

---

## Milestone 2: Video Pipeline & Conditioning Chamber Environment

### FEAT-11: Threaded FFmpeg Video Decoder & GPU NV12 Shader
- **Milestone:** M2 — Video & Chamber
- **Target Crates:** `crates/comply_media`, `crates/comply_visuals`
- **Depends On:** `FEAT-06`, `FEAT-08`
- **Goal:** Decode local video files smoothly off-thread with hardware-friendly GPU YUV conversion and tight audio-clock A/V sync.
- **Scope & Technical Tasks:**
  - Behind the `video-ffmpeg` Cargo feature, implement a threaded `ffmpeg-next` demuxer/decoder supporting `.mp4`, `.mkv`, `.webm`, and `.mov` (H.264, HEVC, VP9, AV1) alongside synchronized audio extraction into the `FEAT-06` CPAL ring buffer.
  - Push decoded `NV12` (or `YUV420P`) frames with PTS into a bounded frame queue (capacity 3) with automatic frame-drop catchup if behind `MediaClock`.
  - In `ComplySet::MediaSync`, upload `Y` (`R8Unorm`) and `UV` (`Rg8Unorm`) planes into double-buffered Bevy `Assets<Image>` handles.
  - Write `assets/shaders/yuv_video.wgsl` performing BT.709 `NV12 → RGBA` conversion on the GPU.
- **Acceptance Criteria:**
  - Playing a 1080p/4K 60fps MP4 maintains `< 20ms` A/V sync drift over 15 minutes with zero main-thread stutter.
  - Seeking forward/backward flushes queues cleanly without visual corruption or audio pops.

---

### FEAT-12: VR Video Projections & Edge-Color Ambient Chamber Lighting
- **Milestone:** M2 — Video & Chamber
- **Target Crates:** `crates/comply_visuals`, `crates/comply_media`
- **Depends On:** `FEAT-11`
- **Goal:** Present flat and VR-native videos comfortably while tying video colors directly into the surrounding chamber lighting.
- **Scope & Technical Tasks:**
  - Extend `yuv_video.wgsl` and projection mesh builders to support:
    - Curved Monolith Screen & Close Optical Visor (flat 16:9 / ultrawide).
    - 180° Hemisphere & 360° Equirectangular Sphere domes with Mono, Side-by-Side (`SBS`), and Top-Bottom (`TB`) stereo eye UV selection via Bevy view/eye index.
  - Auto-detect projection hints from filename conventions (`_180_SBS`, `_360_TB`) with manual override buttons in Intake Lobby.
  - Add lightweight 8-zone border-color sampling on decoded video frames to tint `ReactiveChamberLight` emissives and point lights around the chamber walls.
- **Acceptance Criteria:**
  - Flat, 180° SBS, and 360° videos render with correct aspect ratio and stereoscopic left/right eye separation in VR.
  - Chamber accent lights smoothly shift color to mirror dominant edge colors of the playing video.

---

### FEAT-13: Flagship Clinical Conditioning Chamber & Lifecycle Sequences
- **Milestone:** M2 — Video & Chamber
- **Target Crates:** `crates/comply_visuals`, `crates/comply_director`
- **Depends On:** `FEAT-10`, `FEAT-12`
- **Goal:** Build the primary sci-fi conditioning chamber and animate the full theatrical entry (Lock-In) and exit (Aftercare or Sleep Fade-Out) sequences.
- **Scope & Technical Tasks:**
  - Construct the **Clinical Conditioning Chamber** scene (procedural/glTF greybox-to-stylized geometry): matte dark structural ribs, recessed `ReactiveChamberLight` strips, reclining chair silhouette, animated `RestraintPart` latches, and descending `ConditioningVisorRig`.
  - Implement `LockInSequence` (`10s–25s`, skippable): lobby dims, restraints latch sequentially, optical visor lowers to `PostureCalibration.visor_distance_m`, diegetic status display cycles (`SUBJECT DETECTED -> NEURAL LOCK ENGAGED`), and media begins.
  - For 180°/360° dome videos, smoothly retract chamber walls while keeping optional translucent visor framing.
  - Implement `AwakeningSequence` → `AftercareRoom` (restraints unlock, visor retracts, warm daylight fades in, optional grounding breath/trigger check).
  - Implement `SleepFadeOut` (over final 30s / post-media 15s, smoothly dim luminance and shader velocity to `#000000` OLED black and drop render workload to low-power idle).
- **Acceptance Criteria:**
  - Full session plays end-to-end from Intake → Lock-In → Media Playback → Aftercare (or Sleep Fade-Out) without visual pops or stuck states.
  - Chamber geometry stays within PCVR budget (`< 80k` triangles, `< 9.5ms` stereo frame time).

---

### FEAT-14: Spatial Chamber Ambience & Speech-Ducking Audio Mixer
- **Milestone:** M2 — Video & Chamber
- **Target Crates:** `crates/comply_dsp`, `crates/comply_media`
- **Depends On:** `FEAT-07`, `FEAT-13`
- **Goal:** Layer atmospheric chamber sound effects and optional meditative noise/binaural beds without ever competing with the user's hypnosis voice track.
- **Scope & Technical Tasks:**
  - Mix a secondary non-intrusive chamber SFX bus (hydraulic lock-in/release clicks, soft ventilation hum, aftercare chime) into the `cpal` audio graph.
  - Implement automatic `-6 dB` sidechain ducking on ambient chamber hum whenever `AudioTelemetry.voice_active == true`.
  - Add an optional pure-Rust `fundsp` entrainment synthesizer layer (selectable Pink/Brown noise + gentle Alpha `10 Hz` / Theta `5.5 Hz` binaural carrier) configurable in Intake Lobby with independent gain slider.
- **Acceptance Criteria:**
  - Lock-in and release animations play synced mechanical SFX; ambient hum audibly ducks during speech and swells softly during pauses.
  - Enabling/disabling the binaural/noise synth bed works cleanly alongside plain spoken-word audio files.

---

## Milestone 3: Gameplay Mechanics, Sidecar Cues & Haptics

### FEAT-15: Session Director Pacing & Passive Surrender Loop
- **Milestone:** M3 — Gameplay, Sidecars & Haptics
- **Target Crates:** `crates/comply_director`, `crates/comply_visuals`
- **Depends On:** `FEAT-04`, `FEAT-07`, `FEAT-13`
- **Goal:** Drive automatic macro-level progression across any media duration and reward physical stillness with deeper visual immersion.
- **Scope & Technical Tasks:**
  - Implement `ConditioningState` resource tracking `normalized_progress`, `stillness_score`, `trance_depth`, and `diegetic_resistance`.
  - Divide playback automatically into 4 macro-phases (`Induction` 0–20%, `Deepening` 20–65%, `Peak` 65–90%, `Transition` 90–100%) modulating shader depth, lighting warmth, and breathing-pacer tempo.
  - Smoothly integrate HMD/controller stillness and low gaze deviation into `trance_depth`, progressively fading technical telemetry HUD clutter away as trance deepens.
- **Acceptance Criteria:**
  - Remaining still and focused for 60 seconds steadily raises `trance_depth` and visibly declutters peripheral UI while deepening spiral/chamber layering.
  - Unit tests verify smooth interpolation across phase boundaries and clean reset on new session start.

---

### FEAT-16: Comfort-Safe Gaze Capture & Recapture Visor
- **Milestone:** M3 — Gameplay, Sidecars & Haptics
- **Target Crates:** `crates/comply_director`, `crates/comply_visuals`
- **Depends On:** `FEAT-04`, `FEAT-15`
- **Goal:** Deliver the signature *"can't look away"* conditioning fantasy using VR-safe visual and spatial audio cues rather than camera hijacking.
- **Scope & Technical Tasks:**
  - Write `assets/shaders/chamber_vignette.wgsl` implementing a comfort-safe peripheral mechanical shutter vignette driven by `gaze_deviation_deg` (deadzone `< 12°`, drift `12°–32°`, look-away `>= 32°`).
  - Add soft directional center-guide chevrons and subtle peripheral ambient attenuation when looking away.
  - Implement toggleable **Recapture Visor** behavior: after `> 1.5s` in the Look-Away Zone, smoothly glide a translucent holographic focal projection into the user's current line of sight along a critically damped spring curve.
- **Acceptance Criteria:**
  - Turning head `> 35°` away smoothly narrows vignette (never exceeding `ComfortConfig.max_vignette_strength`) and drifts the holographic focal projection into view without snapping or causing camera rotation.
  - Returning gaze to center immediately restores 100% clarity.

---

### FEAT-17: Active Resistance Mechanics ("Override Denied" Loop)
- **Milestone:** M3 — Gameplay, Sidecars & Haptics
- **Target Crates:** `crates/comply_director`, `crates/comply_xr`, `crates/comply_visuals`
- **Depends On:** `FEAT-13`, `FEAT-15`
- **Goal:** Provide playful consensual non-consent (CNC) interactivity for users who choose `ActiveResistance` mode.
- **Scope & Technical Tasks:**
  - Place a glowing diegetic **"RELEASE / ABORT"** button on the chamber armrest (visually distinct from the white Meta-Safety overlay).
  - Pressing it triggers a theatrical response: volume-capped warning chirp, diegetic display flash (`"OVERRIDE DENIED — INCREASING CONDITIONING GAIN"`), brief spiral/light surge (still PSE-clamped), and accelerated drain of the diegetic **Resistance Bar**.
  - Detect outward controller pulls past virtual wrist-restraint bounds; emit subtle metallic strain SFX and restraint pull tension events (consumed by haptics in `FEAT-19`).
  - Guarantee resistance events never pause, duck, or obscure the user's media audio.
- **Acceptance Criteria:**
  - In `ActiveResistance` mode, interacting with the armrest control or pulling against restraints triggers responsive theater while the media track continues uninterrupted.
  - In `PassiveSurrender` mode, armrest resistance controls are hidden/inactive so hands can rest freely.

---

### FEAT-18: Sidecar Choreography Engine (`.comply.toml`, `.srt`, `.lrc`) & Mantra Layer
- **Milestone:** M3 — Gameplay, Sidecars & Haptics
- **Target Crates:** `crates/comply_media`, `crates/comply_director`, `crates/comply_visuals`
- **Depends On:** `FEAT-15`
- **Goal:** Enable timed mantras, captions, color shifts, and custom choreography via optional sidecar files or user-entered affirmation lists.
- **Scope & Technical Tasks:**
  - Auto-discover sibling files matching the loaded media stem (`<stem>.comply.toml`, `<stem>.srt`, `<stem>.lrc`) and parse them into a sorted `CueTimeline` resource.
  - Execute timeline cues accurately against `MediaClock` PTS (including proper state reconstruction on seek!).
  - Build world-space `MantraTextDisplay` at focal depth with 3 styles (`Teleprompter`, `SoftDrift`, `RhythmicPulse`) and support an optional user mantra bank entered in Intake Lobby for files without sidecars.
  - Enforce hard invariant: sidecar cues are always clamped by `SafetyConfig` and cannot disable Safeword or exceed master volume/PSE caps.
- **Acceptance Criteria:**
  - Loading `demo.mp3` alongside `demo.comply.toml` or `demo.srt` displays synced text, transitions colors/spiral speed at exact timestamps, and stays accurate after seeking backward/forward.
  - Unit tests confirm malicious/extreme sidecar values (`spiral_speed = 999.0`, rapid 20 Hz cues) are safely clamped.

---

### FEAT-19: OpenXR Haptics & Extensible `HapticSink` Architecture
- **Milestone:** M3 — Gameplay, Sidecars & Haptics
- **Target Crates:** `crates/comply_haptics`
- **Depends On:** `FEAT-17`, `FEAT-18`
- **Goal:** Add tactile reinforcement through VR controllers while designing a clean trait boundary for optional external haptic bridges.
- **Scope & Technical Tasks:**
  - Define normalized `HapticEvent { channel, intensity, frequency_hz, duration_ms }` and a `HapticSink` trait (`send(&mut self, event: HapticEvent)`, `stop_all(&mut self)`).
  - Implement `OpenXrHapticSink` routing events to left/right controllers, scaled by `SessionDefaults.haptic_gain`.
  - Wire haptic triggers from: sub-bass peaks (`AudioTelemetry`), mechanical restraint latches (`LockInSequence`), virtual restraint pull tension (`FEAT-17`), and sidecar `haptic_pulse` cues (`FEAT-18`).
  - Wire `EmergencyEjectEvent` directly to `stop_all()` immediately on safeword activation.
- **Acceptance Criteria:**
  - Controller pulses fire rhythmically with sub-bass and crisp thuds on restraint lock-in, and stop immediately (`0ms` residual vibration) on pause or Safeword.
  - Mock `HapticSink` unit tests confirm event routing, gain scaling, and immediate emergency cutoff.

---

## Milestone 4: Content Polish, Bio-Sync & Release Hardening

### FEAT-20: Secondary Environments — Retro-CRT Mind Lab & Monolith Void
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_visuals`, `crates/comply_director`
- **Depends On:** `FEAT-13`, `FEAT-18`
- **Goal:** Expand visual variety with two distinct environments optimized for analog nostalgia and ultra-lightweight meditation.
- **Scope & Technical Tasks:**
  - Create an `EnvironmentRegistry` trait/plugin pattern so chambers load cleanly from `SessionDefaults.environment`.
  - Build **Retro-CRT Mind Lab:** Stacked curved CRT monitor wall (with scanline/phosphor curvature shader), spinning reel-to-reel tape wheels driven by `MediaClock` playback state, and live FFT analog VU meters.
  - Build **Monolith Void:** Minimalist obsidian dark void with a floating luminous monolith (or seamless 180°/360° dome), delicate acoustic rings, and minimal draw calls (`< 15k` tris) suited for standalone/low-spec headsets.
- **Acceptance Criteria:**
  - All 3 environments (`clinical_chamber`, `retro_crt_lab`, `monolith_void`) are selectable in Intake Lobby and support full Lock-In, Audio/Video playback, Gaze Capture, Aftercare, and Sleep Fade-Out.

---

### FEAT-21: Opt-In Local Microphone Breath-Pacer Sync (Experimental)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_dsp`, `crates/comply_director`
- **Depends On:** `FEAT-15`
- **Goal:** Optionally synchronize the chamber's ambient breathing glow with the listener's real breathing rhythm while preserving total privacy.
- **Scope & Technical Tasks:**
  - Add an off-by-default `enable_mic_breath_sync` toggle in Intake Lobby with an explicit privacy note (*"Processed strictly in RAM; never recorded or transmitted"*).
  - Open `cpal` input stream on demand, apply a low-pass breath-envelope filter tuned to slow meditative cadence (`4–8` breaths/min), and emit a normalized `breath_phase: f32` into `ConditioningState`.
  - Blend chamber ambient rib glow and subtle focal breathing ring gently with `breath_phase`, gracefully falling back to timed pacing if mic signal is quiet or noisy.
- **Acceptance Criteria:**
  - Mic stream is never initialized unless explicitly toggled on, closes immediately on session exit/Safeword, and visibly synchronizes the breathing ring with slow microphone exhalations.

---

### FEAT-22: Endurance Profiling, PSE Verification & Release Packaging
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_app`, CI & Packaging Scripts
- **Depends On:** `FEAT-19`, `FEAT-20`, `FEAT-21`
- **Goal:** Verify long-session stability, VR frame budgets, and safety invariants, and produce clean distributable builds.
- **Scope & Technical Tasks:**
  - Build automated verification test suite:
    - Simulated 90-minute media playback checking `MediaClock` drift (`< 20ms`) and zero monotonic memory/handle leaks.
    - Automated GPU/shader verification for all 3 `PhotosensitivityTier` modes against adversarial strobe inputs.
    - Safeword preemption and audio ramp-down latency assertions.
  - Profile PCVR stereo frame times (`< 9.5ms` at 90 Hz) across all 3 environments + 4K video playback; tune MSAA/draw calls as needed.
  - Create Windows & Linux release packaging scripts bundling required LGPL FFmpeg shared libraries (plus a standalone pure-Rust audio-only build target) and README setup docs.
- **Acceptance Criteria:**
  - All unit and integration tests pass in CI.
  - Release archive launches out-of-the-box on a clean Windows PCVR machine without requiring manual FFmpeg/GStreamer installation.

---

### FEAT-23: Non-VR Side-by-Side (SBS) 3D Desktop Mode (AR Glasses / RayNeo)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_xr`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-12`, `FEAT-16`, `FEAT-22`
- **Goal:** Support non-VR 3D external displays (specifically `3840×1080` Full-SBS USB-C AR glasses such as RayNeo, plus Half-SBS/Top-Bottom 3D displays) with full stereoscopic 3D chambers, 3D video, per-eye PSE limiting, and duplicated stereo UI with remapped cursor input—without requiring OpenXR or external head trackers.
- **Scope & Technical Tasks:**
  - **Configuration & CLI (`comply_safety`, `comply_app`):**
    - Add `StereoDesktopMode` (`Off` [default], `FullSbs`, `HalfSbs`, `TopBottom`) and persisted fields in `ComfortConfig` (`stereo_desktop_mode`, `ipd_mm` default `63.0`, `stereo_fov_deg` default `46.0` for birdbath AR optics, `swap_stereo_eyes`, `stereo_ui_disparity_px` default `8.0`).
    - Add CLI flags `--stereo-desktop <off|full-sbs|half-sbs|top-bottom>`, `--sbs` shorthand (`full-sbs`), `--monitor <INDEX>` (borderless fullscreen on the AR glasses display), `--ipd-mm <MM>`, and `--swap-eyes`.
    - Add runtime hotkeys (`F9` cycle stereo mode, `[` / `]` adjust IPD ±1mm, `F10` swap eyes, `F11` toggle borderless fullscreen).
  - **Dual-Eye Offscreen Desktop Stereo Rig (`comply_xr`, `comply_visuals`):**
    - Decouple `RigHead` from `Camera3d` in desktop stereo mode and spawn two strictly parallel child `Camera3d` cameras (`±ipd_m * 0.5`, zero toe-in): `DesktopStereoEye(Left)` on `RenderLayers([WORLD, LEFT_EYE])` targeting `left_eye_rt`, and `DesktopStereoEye(Right)` on `RenderLayers([WORLD, RIGHT_EYE])` targeting `right_eye_rt` (applying 2× anamorphic aspect ratio in `HalfSbs`).
    - Ensure existing 3D SBS/TB video (`FocalVideoSurface` + `RightEyeVideoSurface`), per-eye `chamber_vignette.wgsl`, and per-eye `pse_limiter.wgsl` run cleanly on each eye's offscreen target with zero seam bleed.
    - Add a right-eye mirror quad on `RENDER_LAYER_RIGHT_EYE` inside `RecaptureVisorEntity` so stereo video remains 3D in the Recapture Visor.
  - **Duplicated SBS UI, Compositor & Cursor Remapping (`comply_visuals`):**
    - Render all existing `bevy_ui` screens (`IntakeLobby`, `LockInHud`, `ConditioningHud`, `MantraTextDisplay`, `ActiveResistance`, `PauseOverlay`, `AftercareRoom`, `EmergencySafeRoom`) untouched into a transparent offscreen `ui_rt` (`ClearColorConfig::Custom(Color::NONE)`).
    - Implement `assets/shaders/sbs_compositor.wgsl` blitting `left_eye_rt` + `ui_rt` (`+disparity`) to the left half and `right_eye_rt` + `ui_rt` (`-disparity`) to the right half (supporting `FullSbs`, `HalfSbs`, `TopBottom`, and `swap_eyes`).
    - Remap physical window cursor `(x, y)` from either half (`x % (win_w / 2)`) into `ui_rt` picking/button coordinates, hide the OS hardware cursor in SBS mode, and draw a crisp stereoscopic software cursor reticle on `ui_rt`.
    - In `IntakeLobby`, disable/warn on the native `rfd` OS file dialog while SBS mode is active and direct users to the built-in stereo-rendered file browser (`file_browser.rs`).
- **Acceptance Criteria:**
  - Launching with `--sbs --monitor <INDEX>` opens borderless fullscreen on a `3840×1080` RayNeo display with true stereoscopic 3D chambers, 3D SBS/TB video, centered per-eye vignette & PSE limiting, and fully legible, clickable stereo UI with cursor reticle.
  - Unit tests verify dual-eye `±ipd/2` offsets, `LEFT_EYE`/`RIGHT_EYE` layer separation, Full-SBS vs Half-SBS aspect math, and left/right half cursor coordinate remapping.
  - Headless `wgpu` readback test verifies `sbs_compositor.wgsl` outputs distinct left/right eye targets, respects `swap_eyes` and UI parallax disparity, and preserves per-eye PSE damping.

---

### FEAT-24: Procedural Hard-Surface Model & Material Detail Pass
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_visuals`
- **Depends On:** `FEAT-13`, `FEAT-15`, `FEAT-16`, `FEAT-20`, `FEAT-23`
- **Goal:** Replace solid-block `Cuboid` placeholders across all three conditioning environments—prioritizing the close-up mechanical restraints, chair/armrest hardware, and visor gantry—with detailed, beveled procedural hard-surface assemblies and RAM-generated PBR micro-surface textures while preserving zero external binary dependencies and strict PCVR triangle/frame budgets.
- **Scope & Technical Tasks:**
  - **Procedural Hard-Surface Mesh & PBR Micro-Texture Kit (`crates/comply_visuals/src/mesh_kit.rs`, `procedural_materials.rs`):**
    - Implement reusable procedural mesh generators with clean normals, UVs, and CCW winding: `build_beveled_cuboid`, `build_clamshell_cuff_half`, `build_swept_profile` (parallel-transport tube/ribbon sweeper), `build_contoured_cushion`, and `build_flanged_cylinder` / `build_knurled_collar`.
    - Generate lightweight in-RAM PBR detail textures (`256×256`–`512×512`) for brushed anodized gunmetal, perforated silicone/matte leather cushion grain, and ribbed acoustic paneling.
  - **Hero Articulated Restraint Assemblies (`chamber.rs`, `environments.rs`):**
    - Upgrade `RestraintPart` `0 & 1` (wrist restraints) into multi-part assemblies: recessed concave lower armrest wrist cradles with silicone liners, articulated beveled C-shaped upper clamshell arches with machined hinge knuckles, steel pivot pins, dual-stage hydraulic micro-pistons, inner padding liners, and recessed PSE-safe lock-status LED strips shifting smoothly during `LockInSequence` / `AwakeningSequence`.
    - Upgrade `RestraintPart` `2 & 3` (shoulder harnesses) from vertical cuboids into swept S-curved ergonomic over-the-shoulder yokes with outer chamfered exoskeleton spines, padded inner chest bolsters, rotary backrest servo drums, and tapered chest-latch clasps.
    - Style restraints per environment: brushed gunmetal + cyan status pips in `clinical_chamber`, machined olive-steel + brass pins + amber LEDs in `retro_crt_lab`, and sleek chamfered obsidian arc shells with luminous seam inlays in `monolith_void`.
  - **Ergonomic Chair, Tactile Armrest Release Button & Visor Gantries (`chamber.rs`, `resistance.rs`, `gaze_capture.rs`):**
    - Replace the 5-cuboid chair with bolstered segmented seat/backrest cushions, rigid chamfered composite backing shell, curved temple-cradle headrest wings, sculpted armrests with wrist recesses, and a grounded hydraulic pedestal base.
    - Upgrade `ArmrestReleaseButton3d` to a beveled angled plinth, knurled steel collar, translucent domed crimson-amber cap that physically depresses on press, and protective side shroud guards.
    - Upgrade `ConditioningVisorRig` with a dual-rail telescoping hydraulic gantry (outer sleeve, polished inner chrome piston rods, clevis yoke), beveled curved optical brow/side shrouds, and corner sensor pods; upgrade `RecaptureVisorEntity` bezel bars to chamfered corner-bracket framing.
  - **Environment Architecture & Secondary Props (`chamber.rs`, `environments.rs`):**
    - Clinical Chamber: tapered chamfered portal arch ribs with angled knee gussets, recessed `ReactiveChamberLight` channels, vertical acoustic wall slat baffles, and floor trim rails.
    - Retro-CRT Lab: beveled CRT monitor shrouds with tapered rear cathode housings & ventilation louvers, tape-guide rollers / tension arms / magnetic read head block on the reel-to-reel decks, and chamfered VU meter bezels with metallic toggle switches & rotary knobs.
    - Monolith Void: stepped chamfered obsidian plinth and beveled obelisk with a recessed luminous vertical seam channel.
- **Acceptance Criteria:**
  - All three environments remain well within their strict triangle budgets (`clinical_chamber < 80,000`, `retro_crt_lab < 45,000`, `monolith_void < 15,000`) using shared instanced `Handle<Mesh>` / `Handle<StandardMaterial>` assets.
  - Unit tests validate zero degenerate triangles, unit-length normals, and finite UVs across all `mesh_kit` procedural builders, as well as Lock-In / Awakening restraint animation, cuff LED state updates, and dome wall-retraction behavior.
  - Live 2D and `--sbs` rendering runs cleanly with zero WGPU/ECS warnings and maintains PCVR frame budget targets.

---

### FEAT-25: Intiface Central Haptics Support (Phase 1 — Audio, Breath & Chamber Haptics)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-18`, `FEAT-19`
- **Goal:** Add opt-in, localhost-only **Intiface Central** external haptic device support via a zero-dependency pure-Rust **Buttplug v3 WebSocket client** integrated into `HapticRouter`, driving smooth audio sub-bass/envelope, breathing-wave, Lock-In, Active Resistance, and `.comply.toml` sidecar haptics with instant `0ms` `StopAllDevices` Safeword cutoff. *(Note: `.funscript` file playback is intentionally deferred to a follow-up ticket.)*
- **Scope & Technical Tasks:**
  - **Configuration, Privacy & CLI (`comply_safety`, `comply_app`):**
    - Add opt-in `[intiface]` (`IntifaceConfig`) to `UserProfile` / `profile.toml`: `enabled` (default `false`), `endpoint` (default `"ws://127.0.0.1:12345"`), `allow_non_loopback` (default `false`), `max_intensity_cap` (default `0.75`, clamped `0.05..=1.0`), `max_slew_rate_per_sec` (default `1.5`), `drive_mode` (`AudioAndBreath` [default], `SubBassEnvelope`, `BreathingWave`, `SidecarOnly`), and `enable_linear_actuators` (default `true`).
    - Enforce loopback-only endpoints (`127.0.0.1`, `localhost`, `[::1]`) unless `allow_non_loopback = true` is explicitly configured; keep discovered device names strictly in RAM (never persisted to disk).
    - Add CLI flags `--intiface` and `--intiface-url <WS_URL>`.
  - **Zero-Dependency Buttplug v3 Client & `IntifaceHapticSink` (`comply_haptics`):**
    - Implement a minimal pure-Rust RFC 6455 WebSocket client (`std::net::TcpStream`) + Buttplug v3 JSON protocol codec supporting `RequestServerInfo`/`ServerInfo`, `RequestDeviceList`/`StartScanning`/`StopScanning`/`DeviceList`/`DeviceAdded`/`DeviceRemoved`, `ScalarCmd`, `LinearCmd`, and `StopAllDevices` (zero new external crate dependencies).
    - Run networking on a dedicated non-blocking background worker thread (`IntifaceWorker`) with BLE-safe `<= 20 Hz` (`50 ms`) command throttling and deadband filtering (`Δ < 0.015`), while giving `StopAllDevices` an unthrottled priority fast-path on `EmergencyEjectEvent`, `PausedSafeOverlay`, `EmergencySafeRoom`, `SleepFadeOut`, `IntakeLobby`, disable toggle, and `Drop`.
    - Implement `IntifaceHapticSink: HapticSink` registered alongside `OpenXrHapticSink` in `HapticRouter`, plus a smooth `IntifaceEnvelopeDriver` mapping `AudioTelemetry` (sub-bass + RMS), `ConditioningState` (`breath_phase`, `surrender_depth`), Lock-In latches, Active Resistance pull tension, and sidecar `CueHapticTriggerEvent`s to slew-rate-limited `ScalarCmd` and breathing-synced `LinearCmd` outputs.
  - **Intake Lobby & Pause Controls (`comply_visuals`):**
    - Add Intake Lobby controls (usable across Desktop, SBS 3D, and VR laser pointer): `Intiface: Off / Connecting / Connected (N)` toggle, `Scan` button + RAM-only connected device summary, safe `Test Pulse (25%)` button, `Haptic Drive` mode selector, and `Cap −` / `Cap +` intensity ceiling buttons.
    - Add a quick `Mute External Haptics` toggle in `PausedSafeOverlay` to silence external devices without ending the session.
- **Acceptance Criteria:**
  - In-process localhost mock Buttplug v3 WebSocket server tests verify handshake, device discovery, `ScalarCmd` & `LinearCmd` output, `<= 20 Hz` BLE throttling, `max_intensity_cap` clamping, and slew-rate smoothing with zero external dependencies or hardware required.
  - Safety tests verify non-loopback URLs are rejected by default, zero sockets open while `enabled == false`, and `EmergencyEjectEvent`, `PausedSafeOverlay`, `SleepFadeOut`, and `Drop` bypass throttling to transmit `StopAllDevices` immediately.
  - Workspace builds and passes all tests offline with zero warnings.

---

### FEAT-26: Expanded Audio-Only Visualizer Variants & Color Palettes
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_visuals`, `crates/comply_app` (plus `assets/shaders/hypno_spiral.wgsl`)
- **Depends On:** `FEAT-08`, `FEAT-09`, `FEAT-16`, `FEAT-18`
- **Goal:** Expand the audio-only focal display beyond the initial 3 modes (`LogarithmicSpiral`, `ConcentricDepthTunnel`, `ClinicalCrtOscilloscope`) with **5 new curated procedural visual variants**—headlined by a classic, unmistakable **Archimedean Hypnotic Spiral**—plus **5 color palette presets**, inward/outward flow control, profile/CLI persistence, and mid-session switching from `PausedSafeOverlay`, all with VR-clean analytic anti-aliasing and strict PSE tier compliance.
- **Scope & Technical Tasks:**
  - **5 New `VisualizerMode` Variants (`crates/comply_visuals/src/visualizer.rs`, `assets/shaders/hypno_spiral.wgsl`):**
    - **`ClassicHypnoticSpiral` (`classic_spiral` / `traditional_spiral`):** Traditional single-layer Archimedean hypnotic spiral (`arms * angle + r * tightness - phase`) with crisp, derivative-antialiased (`fwidth`-smoothed) alternating ribbons drawing cleanly into a calm central pinhole focal point (no counter-rotating interference clutter). Contrast and band edge sharpness scale strictly within `safety_bounds.y` (`contrast_amp`); sub-bass softly accelerates inward draw while `vocal_energy` warms the central pinhole.
    - **`OpticalPinwheel` (`optical_pinwheel` / `pinwheel`):** Vintage mechanical hypnosis disc / swirling optical vortex combining smoothly curved rotating spokes with slow inward-drifting concentric depth rings and soft anti-aliased edges to prevent VR aliasing shimmer.
    - **`HypnoticPendulum` (`pendulum` / `pocket_watch`):** Zero-rotation smooth-pursuit focal display rendering a luminous suspended pendulum fob swinging along an arc locked strictly to `pulse_phase` (guaranteed `< 3 Hz`), with silky phosphor afterglow trails, gentle extrema glow, and vocal-reactive halo—ideal for users sensitive to rotational optic flow in VR.
    - **`BreathingMandala` (`breathing_mandala` / `lotus`):** Symmetrical multi-petal sacred-geometry lotus (`cos(k * angle)` harmonic layers) that expands and contracts smoothly with `ConditioningState.breath_phase` (and Mic Breath Sync when enabled), accented by soft high-frequency shimmer along petal rims.
    - **`AbyssalDrift` (`abyssal_drift` / `starfield`):** Ultra-low-luminance OLED-friendly deep-void focal drift with misty concentric aurora bands and gentle soft-bokeh particles drawn toward a tranquil central horizon, modulated by sub-bass and stereo pan.
  - **Color Palettes, Direction & Uniforms (`comply_safety`, `comply_visuals`):**
    - Add `VisualizerPalette` presets (`ClinicalCyan`, `ClassicMonochrome`, `VelvetMagenta`, `AmberTerminal`, `DeepIndigo`) with `primary_color` / `accent_color` mappings (still overridable at runtime by `.comply.toml` sidecar cues).
    - Add a `VisualizerMode::uses_crt_material()` helper used across `visualizer.rs` and `gaze_capture.rs` so all new variants automatically mirror cleanly onto the Gaze Recapture Visor (`RecaptureVisorEntity`) without duplicate material matching.
    - Persist default `visualizer_mode`, `visualizer_palette`, and `spiral_inward` direction in `SessionDefaults` (`profile.toml`), and add optional `--visualizer <NAME>` CLI override in `comply_app`.
  - **Intake Lobby, Sidecar & Pause Controls (`comply_visuals`):**
    - Update Intake Lobby's `Visualizer` selector to cycle all 8 modes, and add `Palette` and `Direction (Inward / Outward)` toggles (usable on Desktop, SBS 3D, and VR laser pointer).
    - Add a quick `Cycle Visualizer` / `Cycle Palette` control to `PausedSafeOverlay` so users can change audio-only visuals mid-session without restarting playback.
    - Support all new variant names and aliases in `VisualizerMode::from_name` for `.comply.toml` sidecar `visualizer_preset` cues.
- **Acceptance Criteria:**
  - `assets/shaders/hypno_spiral.wgsl` compiles cleanly on GPU (`naga`/WGPU) and renders all 7 `HypnoVisualizerMaterial` modes with analytic anti-aliasing, zero NaNs, and final emissive luminance bounded cleanly within comfortable VR limits (`<= 0.92`).
  - Unit tests verify `VisualizerMode::from_name` / `next` cycling across all 8 variants, `VisualizerPalette` presets, `profile.toml` round-trip persistence, `gaze_capture.rs` Recapture Visor mirroring for every mode, and `StrictSafe` / `GentleEntrainment` / `ExpandedHypno` parameter clamping.
  - GPU PSE limiter audit (`gpu_pse_limiter_verifies_all_three_tiers_against_adversarial_15hz_strobe`) and PCVR stereo frame budget audit continue to pass with zero warnings.

---

### FEAT-27: Dollhouse Salon Chamber (Bimbofication Theme)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-20`, `FEAT-24`, `FEAT-26`
- **Goal:** Add a procedural **Dollhouse Salon** (`dollhouse_salon`) conditioning chamber option featuring glossy rose-gold & pearl vanity architecture, diamond-quilted velvet restraints, audio/breath-reactive vanity globes and floating heart sconces, plus optional paired *Bubblegum Glow* palette, *Pink Drift* mantra bank, and playful Active Resistance banner styling—built with zero external assets and full PCVR/PSE compliance.
- **Scope & Technical Tasks:**
  - **Environment Registry & Optional Mantra Preset (`comply_director`):**
    - Register `ENV_DOLLHOUSE_SALON = "dollhouse_salon"` (`DOLLHOUSE_SALON_TRIANGLE_BUDGET = 55_000`, `supports_dome_retraction = true`) in `BUILTIN_ENVIRONMENTS` (`crates/comply_director/src/environment.rs`).
    - Add optional `MantraBankPreset::PinkDrift` to `crates/comply_director/src/sidecar_director.rs` (light, dreamy, consensual affirmations; remains off by default unless chosen in Intake Lobby).
  - **Materials, Restraint Theme & Procedural Architecture (`comply_visuals`):**
    - Add a RAM-generated diamond-quilted velvet normal/roughness micro-texture and `RestraintTheme::VelvetRoseGold` (plush blush/deep-rose cushions, pearl-white & brushed rose-gold shells, champagne-gold pins, and `RestraintStatusLed` transitions *soft lavender → warm rose-gold → bubblegum-pink*) in `procedural_materials.rs`.
    - Implement `DollhouseSalonEnvironment` (`EnvironmentFactory`) in `environments.rs` using batched `merge_meshes` geometry:
      - Curved chamfered pearl-lacquer & rose-gold scalloped vanity portal arches with recessed blush-pink `ReactiveChamberLight` strips (`ChamberWallSegment` tagged for VR180/360 dome retraction).
      - Flanking angled Hollywood vanity mirror frames bordered with frosted warm-pink globe bulbs that softly pulse on `AudioTelemetry` (`bass` / `vocal_energy`, strictly non-strobing and clamped by `LifecycleProgress::luminance_scale` & `pse_limiter.wgsl`).
      - Levitating chamfered translucent-pink neon heart/gem sconces bobbing smoothly with `ConditioningState.breath_phase`, above a glossy berry-pearl floor and stepped rose-gold dais.
      - Ergonomic chair, articulated clamshell restraints, and curved pearl/rose-gold optical brow gantry built via `restraint_models.rs`.
  - **Paired Palette, Resistance Styling & Intake Lobby Convenience (`comply_visuals`, `comply_app`):**
    - Add `VisualizerPalette::BubblegumGlow` (hot pink + soft lavender/rose-gold) in `visualizer.rs`.
    - Add optional chamber-themed Active Resistance banner phrasing (`"NO THINKING NEEDED — JUST RELAX"` with rose-gold/pink framing) in `resistance.rs` when `dollhouse_salon` is active.
    - Add a one-click **"Match Chamber Theme"** button in `intake_lobby.rs` (optional, never forced) that pairs the selected environment with its matching visualizer palette and mantra preset.
- **Acceptance Criteria:**
  - `dollhouse_salon` spawns cleanly via `EnvironmentRegistry` and `--env dollhouse_salon`, stays strictly within `< 55,000` triangles and `<= 80` PCVR stereo draw calls (`endurance_and_safety.rs` audit passes), and retracts walls cleanly for 180°/360° dome video.
  - All vanity globes, heart sconces, and restraint LEDs scale cleanly to true OLED black on `SleepFadeOut`, obey `SafetyConfig::photosensitivity_tier`, and exit cleanly on `EmergencyEjectEvent`.
  - Unit tests verify registry resolution, triangle budget, animation systems, `BubblegumGlow` palette, `PinkDrift` mantra bank, and dome retraction with zero compiler warnings.

---

### FEAT-28: Drone Assembly Hive Chamber (Dronification Theme)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-20`, `FEAT-24`, `FEAT-26`, `FEAT-27`
- **Goal:** Add a procedural **Drone Assembly Hive** (`drone_hive`) conditioning chamber option featuring matte-carbon hexagonal honeycomb bulkheads, wet-gloss jet-black latex restraints & chair cushions, articulated overhead calibration arms, audio-reactive unit-sync telemetry pylons, plus optional paired *Cyber Hive* palette, *Drone Protocol* mantra bank, and telemetry Active Resistance banner styling—built with zero external assets and full PCVR/PSE compliance.
- **Scope & Technical Tasks:**
  - **Environment Registry & Optional Mantra Preset (`comply_director`):**
    - Register `ENV_DRONE_HIVE = "drone_hive"` (`DRONE_HIVE_TRIANGLE_BUDGET = 65_000`, `supports_dome_retraction = true`) in `BUILTIN_ENVIRONMENTS` (`crates/comply_director/src/environment.rs`).
    - Add optional `MantraBankPreset::DroneProtocol` to `crates/comply_director/src/sidecar_director.rs` (rhythmic, clinical consensual protocol cues; remains off by default unless chosen in Intake Lobby).
  - **Materials, Restraint Theme & Procedural Architecture (`comply_visuals`):**
    - Add a RAM-generated wet-gloss molded latex/rubber micro-surface map (`roughness ~0.10–0.14`) and `RestraintTheme::LatexHiveChrome` (glossy jet-black latex padding, matte-carbon hexagonal exoskeleton shells, surgical-chrome hex-bolt collars, and crisp `RestraintStatusLed` transitions *cold slate → amber lock → electric cyber-cyan/emerald*) in `procedural_materials.rs`.
    - Implement `DroneHiveEnvironment` (`EnvironmentFactory`) in `environments.rs` using batched `merge_meshes` geometry:
      - Interlocking 6-sided chamfered matte-carbon hexagonal bulkhead ribs with recessed glowing hex-cells rippling smoothly with `ConditioningState.shader_depth` and `sub_bass` (`ChamberWallSegment` tagged for VR180/360 dome retraction).
      - Dual articulated matte-black & surgical-chrome overhead calibration arms with subtle optical scanner emitters that smoothly pivot into alignment during `LockInSequence` and hold steady during `ConditioningActive` without occluding the focal screen.
      - Flanking dark-glass Unit-Sync telemetry pylons with segmented emissive sync bars tracking `shader_depth` and `rms_total`, above a wet-gloss obsidian hex-tile deck with luminous seam inlays.
      - Ergonomic chair, heavy stealth-black & chrome clamshell restraints, and wrap-around smoked-obsidian drone-visor brow gantry built via `restraint_models.rs`.
  - **Paired Palette, Resistance Styling & Theme Matcher (`comply_visuals`, `comply_app`):**
    - Add `VisualizerPalette::CyberHive` (electric cyan-emerald + deep obsidian-teal) in `visualizer.rs`.
    - Add optional chamber-themed Active Resistance banner phrasing (`"UNIT OVERRIDE DENIED — MAINTAINING LOCK"` with crisp cyber-telemetry styling) in `resistance.rs` when `drone_hive` is active.
    - Wire `drone_hive` into Intake Lobby's optional **"Match Chamber Theme"** helper and extend `endurance_and_safety.rs` PCVR stereo draw-call/frame-budget audit to cover all 5 built-in environments.
- **Acceptance Criteria:**
  - `drone_hive` spawns cleanly via `EnvironmentRegistry` and `--env drone_hive`, stays strictly within `< 65,000` triangles and `<= 80` PCVR stereo draw calls (`endurance_and_safety.rs` audit passes across all 5 chambers), and retracts walls cleanly for 180°/360° dome video.
  - Calibration arm Lock-In/Awakening kinematics, hex-cell depth ripples, and telemetry pylon bars scale cleanly to true OLED black on `SleepFadeOut`, obey `SafetyConfig::photosensitivity_tier`, and exit cleanly on `EmergencyEjectEvent`.
  - Unit tests verify registry resolution, triangle budget, animation systems, `CyberHive` palette, `DroneProtocol` mantra bank, and dome retraction with zero compiler warnings.

---

### FEAT-29: Opt-In Unreliable Reality Engine (HUD Drift, Serene Denial & Revisionist Mantras)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-15`, `FEAT-16`, `FEAT-17`, `FEAT-18`, `FEAT-27`, `FEAT-28`
- **Goal:** Add a strictly opt-in, consensual **Unreliable Reality / Perceptual Gaslighting** mode (`UnreliableRealityMode::Off` by default) that subtly warps *in-fiction* conditioning telemetry, Active Resistance denial responses, and breath-paced mantra revisions during `ConditioningActive`, while preserving an ironclad, 100% honest out-of-fiction boundary across `IntakeLobby`, `PausedSafeOverlay`, `AftercareRoom`, `EmergencySafeRoom`, and the hardware Safeword.
- **Scope & Technical Tasks:**
  - **Opt-In Configuration & Safety Invariants (`comply_safety`, `comply_app`):**
    - Add `UnreliableRealityMode` (`Off` [default], `Subtle`, `Playful`) to `SessionDefaults` in `profile.toml` (with CLI `--reality-drift <off|subtle|playful>` override).
    - Enforce a strict non-negotiable boundary: all drift effects execute ONLY during `SessionState::ConditioningActive` when `safety.emergency_triggered == false`, immediately reset to ground truth on `PausedSafeOverlay`, `AwakeningSequence`, `AftercareRoom`, `EmergencySafeRoom`, and `IntakeLobby`, and NEVER alter or mimic the white Meta-Pause overlay, Safeword UI, or PSE tier limits.
  - **Director State & Elastic Telemetry (`comply_director`):**
    - Add `UnreliableRealityState` resource driven by `ConditioningState.shader_depth`, `GazeCaptureState`, and `MediaClock`:
      - **Elastic Diegetic Clock:** Computes a drifted display timestamp (`0.65×–0.88×` perceptual tempo scaling plus subtle `2–5s` step-backs strictly when the peripheral HUD is decluttered or out of direct gaze), while `PausedSafeOverlay` always displays the true `MediaClock` elapsed time.
      - **Revisionist Telemetry Counter & Gaze-Swap Log:** Tracks real vs. displayed resistance attempts (`0` displayed even after pressing the armrest release button) and rotates chamber-aware status lines (`"MODE: ALWAYS VOLUNTARY"`, `"CALIBRATION PASS 2 OF 3"`, `"COMPLIANCE: 99%"`) whenever `GazeCaptureState` transitions out of and back to centered gaze.
  - **Serene Gaslighting Resistance & Diegetic Choice Prompt (`comply_visuals/src/resistance.rs`, `conditioning_hud.rs`):**
    - When `UnreliableRealityMode != Off`, pressing the in-fiction armrest `"RELEASE / ABORT"` trigger switches from crimson alarm feedback to calm, matter-of-fact **Serene Denial** banners (`"NO RELEASE INPUT DETECTED — COMPLIANCE 99%"`, `"BUTTON CONFIRMED: DEEPEN CONDITIONING"`, `"YOU ALREADY CHOSE TO STAY"`, or chamber-flavored Dollhouse/Drone variants) and resets the visible resistance attempt readout to `0`.
    - In `Playful` mode, occasionally present a clearly dark/themed *in-fiction* floating visor prompt (`[ Sink Deeper ]` vs `[ Resist ]`) where hovering over `[ Resist ]` smoothly morphs its label to `[ Sink Deeper ]` before selection (styled strictly inside the chamber palette so it can never be mistaken for the white `PausedSafeOverlay`).
  - **Revisionist Mantras & Grounded Aftercare (`comply_visuals/src/mantra.rs`, `aftercare.rs`, `intake_lobby.rs`):**
    - Extend `MantraDisplay` (`SoftDrift`) with breath-paced word-shift pairs (e.g., `"YOU CHOSE TO LISTEN"` → `"YOU ALWAYS WANTED TO LISTEN"`; plus *Dollhouse Salon*, *Drone Assembly Hive*, and *Clinical* chamber sets) crossfading strictly on slow breath cadence (`< 0.5 Hz`, zero strobing).
    - Add an Intake Lobby opt-in selector (`Reality Drift: Off / Subtle / Playful`) with clear plain-language consent copy, and display the true elapsed session time + a warm grounding confirmation in `AftercareRoom` and `PausedSafeOverlay`.
- **Acceptance Criteria:**
  - `UnreliableRealityMode::Off` is strictly the default in `UserProfile::default()`, producing zero perceptual drift when disabled.
  - Unit tests verify elastic clock divergence during `ConditioningActive` vs. exact true `MediaClock` readout in `PausedSafeOverlay` / `AftercareRoom`, serene denial counter reset, gaze-triggered status revision, breath-paced mantra morphing, and 1-frame reset on `EmergencyEjectEvent`.
  - GPU PSE limiter audit and all 5-chamber PCVR stereo tests continue to pass with zero warnings.

---

### FEAT-30: Gaze-Triggered Spatial Creep, Phantom Restraint Clicks & Whispered Voice Echoes
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_dsp`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_director`
- **Depends On:** `FEAT-16`, `FEAT-19`, `FEAT-25`, `FEAT-29`
- **Goal:** Layer subtle, comfort-safe sensory perceptual drift onto `UnreliableRealityMode` (`Subtle` / `Playful`)—including sub-perceptual peripheral prop approach, slow ambient hue creep, phantom restraint latch clicks with light haptic taps, and low-volume binaural whispered voice-tail echoes derived from the user's own BYOM audio—while keeping zero VR motion sickness, strict PSE compliance, and instant `0ms` Safeword cutoff.
- **Scope & Technical Tasks:**
  - **Gaze-Gated Sub-Perceptual Spatial Creep (`comply_visuals/src/environments.rs`, `chamber.rs`):**
    - While `UnreliableRealityMode != Off`, `ConditioningActive` is running, dome retraction is inactive, and `GazeCaptureState.zone == GazeZone::Centered`, allow flanking peripheral props (`ChamberWallSegment` vanity mirrors, telemetry pylons, portal arches) to inch up to `0.18m–0.25m` inward over 5–10 minutes (`<= 0.0008 m/s`, completely imperceptible in real time with zero camera movement or FOV distortion).
    - Smoothly restore original prop positions on `AwakeningSequence`, `AftercareRoom`, `PausedSafeOverlay`, or VR180/360 dome video retraction.
  - **Slow Multi-Minute Ambient Hue Drift (`comply_visuals/src/visualizer.rs`, `chamber.rs`):**
    - Gradually shift peripheral reactive strip base tints and visualizer secondary accents by up to `15–25%` toward the active chamber's signature mood (e.g., *Clinical* cyan warming subtly toward *Dollhouse* rose or *Drone* emerald as `shader_depth` approaches `1.0`), strictly rate-limited (`< 0.02 / sec`) and guarded by `pse_limiter.wgsl`.
  - **Phantom Restraint Clicks & Subtle Haptic Taps (`comply_director`, `comply_haptics`, `comply_dsp`):**
    - At randomized long intervals (`45s–90s`) during deep conditioning (`shader_depth > 0.45`, never during `SleepFadeOut`), emit a quiet spatialized metallic latch click SFX (`-14 dB`) paired with a gentle `15%` (`65ms`) wrist haptic tap (`OpenXrHapticSink` + `IntifaceHapticSink`), while restraint LEDs serenely report unchanged locked status.
  - **Binaural Whispered Voice-Tail Echoes (`comply_dsp`):**
    - Add an opt-in lightweight ring-buffer voice-tail echo bus inside `comply_dsp`: when `AudioTelemetry.voice_active` transitions `true -> false` after a spoken phrase (`>= 0.8s`), replay the captured `1.2s–1.8s` audio tail through a warm band-pass/low-pass filter (`350 Hz–2.4 kHz`) at `-20 dB` to `-18 dB` with slow stereo pan drift behind one ear—strictly non-destructive to the source file, RAM-only, and instantly muted on `PausedSafeOverlay`, `SleepFadeOut`, and `EmergencyEjectEvent` (`<= 150ms` ramp).
- **Acceptance Criteria:**
  - Unit tests verify spatial creep remains strictly bounded (`<= 0.25m` max offset, `<= 0.001 m/s` velocity), pauses whenever gaze is off-center or dome video is active, and snaps cleanly back on `AwakeningSequence` / `EmergencyEjectEvent`.
  - DSP unit tests verify the voice-tail echo buffer triggers only on `voice_active` falling edges, stays strictly `<= -18 dB` peak gain, allocates zero heap memory on the audio thread, and zeroes cleanly within `150ms` on emergency eject.
  - Phantom latch cues respect `SleepFadeOut` silence, `IntifaceConfig.max_intensity_cap`, and `0ms` Safeword `StopAllDevices` preemption; workspace builds and passes all tests offline with zero warnings.

---

### FEAT-31: Opt-In Flashing Entrainment Headset (AVE Photic Visor & Session-Scoped PSE Waiver)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_dsp`, `crates/comply_visuals` (plus `assets/shaders/photic_visor.wgsl`)
- **Depends On:** `FEAT-09`, `FEAT-14`, `FEAT-23`, `FEAT-24`, `FEAT-26`
- **Goal:** Add a strictly opt-in, session-scoped **Audio-Visual Entrainment (AVE) Flashing Headset / Photic Visor** mode (modeled after commercial mind-machine light-and-sound goggles) with a mandatory two-step medical seizure waiver, surgical post-PSE isolation so external BYOM videos remain protected by `pse_limiter.wgsl`, 3 optical display modes (including stereo bilateral alternating eye pulsing), binaural beat phase-lock, and instant `0ms` Safeword disarm.
- **Scope & Technical Tasks:**
  - **Session-Scoped RAM-Only Safety Waiver & Config (`comply_safety`):**
    - Add strictly RAM-only `EntrainmentHeadsetConfig` & `EntrainmentUnlockState` (NEVER persisted as unlocked to `profile.toml`, NEVER unlockable via CLI flags or `.comply.toml` sidecars—every launch starts locked `Off`).
    - Define `PhoticDisplayMode` (`PeripheralRing` [default], `GanzfeldWash`, `DualHemisphereAlternating`), `EntrainmentProgram` (`ThetaTrance` `8.0 → 5.5 Hz`, `AlphaCalm` `11.5 → 10.0 Hz`, `DeltaDrift` `2.5 → 1.5 Hz`, `CustomHz` clamped `1.0..=20.0 Hz`), and `PhoticWaveform` (`Sinusoidal` [default], `SoftTrapezoid` with `>= 25%` rise/fall edges—never raw `0→1` square strobes).
    - Enforce brightness cap (`0.10..=0.65`, default `0.30`), a **Saturated-Red Guard** limiting high-saturation pure-red flash contrast (`R − max(G, B)` bounded), an **8-second soft ramp-in** upon entering `ConditioningActive`, and immediate `PreUpdate` disarm + waiver re-lock on `EmergencyEjectEvent`.
  - **Surgical Post-PSE Render Pass & 3D Diegetic Goggle Hardware (`comply_visuals`, `assets/shaders/photic_visor.wgsl`):**
    - Keep `pse_limiter.wgsl` **100% active** on the 3D chamber and BYOM video pass; schedule `PhoticVisorNode` strictly in `Core3d` **after `PseLimiterNode` and before `UiPass`** so only the controlled, brightness-capped photic visor pulses bypass temporal damping while `PausedSafeOverlay`, `EmergencySafeRoom`, and external videos stay fully protected.
    - Support per-eye `180°` phase inversion in `DualHemisphereAlternating` across both OpenXR stereo views and `--sbs` AR glasses desktop output.
    - Add an optional diegetic 3D LED goggle bezel (`EntrainmentHeadsetRig`) mounted onto `ConditioningVisorRig` (matching the active `RestraintTheme`) that descends during `LockInSequence` with recessed perimeter diffuser lenses.
  - **Binaural Phase-Lock, Intake Waiver Gate & Pause Kill Switch (`comply_dsp`, `comply_visuals`):**
    - Expose optional frequency/phase sync from `BinauralBeatPreset` (`Alpha10Hz` / `Theta5_5Hz`) in `comply_dsp` when **Lock to Binaural Beat** is enabled.
    - Add a two-step medical consent flow in `intake_lobby.rs`: plain-language PSE seizure warning + explicit checkbox + deliberate `1.5s` **Hold to Unlock for This Session** gate, followed by program, optical mode, waveform, brightness, and custom Hz controls (with an amber caution indicator in `14–20 Hz`).
    - Add an instant **"Disable Flashing Headset"** kill switch and brightness `− / +` controls to `pause_overlay.rs`, plus `0ms` frame-1 shutoff on `PausedSafeOverlay`, `AwakeningSequence`, `SleepFadeOut`, and `EmergencyEjectEvent`.
- **Acceptance Criteria:**
  - Serialization tests verify `UserProfile` / `profile.toml` NEVER persists an unlocked PSE bypass and fresh boots always start strictly locked (`unlocked_for_session == false`).
  - Render-graph & GPU tests verify `PseLimiterNode → PhoticVisorNode → UiPass` ordering, WGSL compilation + GPU readback across `PeripheralRing`, `GanzfeldWash`, and `DualHemisphereAlternating`, saturated-red clamping, 8s ramp-in, and exact `0.0` output on frame 1 of `EmergencyEjectEvent`, `PausedSafeOverlay`, and `SleepFadeOut`.
  - Existing GPU PSE limiter audit (`gpu_pse_limiter_verifies_all_three_tiers_against_adversarial_15hz_strobe`) and 5-chamber PCVR stereo frame budget audit continue to pass with zero warnings.

---

### FEAT-32: Opt-In Forced Focus Lock (Gaze-Tracked Target Ring, Comfort-Safe Correction & Conditioning Reward Loop)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_dsp`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-06`, `FEAT-14`, `FEAT-17`, `FEAT-25`, `FEAT-26`, `FEAT-29`
- **Goal:** Add an opt-in **Forced Focus Lock** active-conditioning drill where a slow, hypnotic 3D target ring drifts across the focal display; keeping your gaze locked inside the ring rewards you with deeper trance pacing, glowing harmonic audio/haptic purrs, and compliance streaks, while drifting off-target smoothly narrows the mechanical shutter vignette, dampens clarity, and nudges your attention back to center—strictly honoring VR comfort rules and `0ms` Safeword preemption.
- **Scope & Technical Tasks:**
  - **Safety Opt-In & Config (`comply_safety`, `comply_app`):**
    - Add `ForcedFocusLockMode` (`Off` [default], `Gentle` — wide `9°` capture cone + subtle feedback, `Strict` — tighter `5.5°` capture cone + stronger shutter narrowing & directional haptic nudges) to `SessionDefaults` (serialized cleanly in `profile.toml`, default `Off`), plus `--focus-lock <off|gentle|strict>` CLI flag.
    - Expose a cycle control in `IntakeLobby` (`Focus Lock: Off / Gentle / Strict`) and an instant one-click **"Disable Focus Lock"** toggle in `PausedSafeOverlay`.
  - **Bounded Target Trajectory & Gaze-Alignment Engine (`comply_director`):**
    - Add `ForcedFocusLockState` resource driven strictly during `SessionState::ConditioningActive` (automatically suspended to `0.0` in `SleepFadeOut`, `AwakeningSequence`, `PausedSafeOverlay`, `IntakeLobby`, and on frame 1 of `EmergencyEjectEvent`).
    - Drive a smooth, eye-strain-safe target path across the focal screen alternating between slow figure-8 / pendulum sweeps (strictly bounded within comfortable neck angles `<= ±12°` yaw, `<= ±8°` pitch, angular velocity `<= 6°/s`) and calm center-hold rest windows (`8–12s`).
    - Measure angular error between `RigHead` forward gaze vector and the 3D target position on the focal plane (`locked_on`, `lock_streak_secs`, `off_target_secs`, `compliance_score: 0.0..=1.0`, `correction_intensity: 0.0..=1.0`, `directional_pull_pan: -1.0..=1.0`).
  - **Reward & Comfort-Safe Correction Loops (`comply_director`, `comply_dsp`, `comply_haptics`):**
    - **On-Target Reward:** Sustained gaze lock (`>= 1.5s`) boosts `ConditioningState` deepening rate (up to `+25%`), emits a soft harmonic lock-milestone chime (`ChamberSfxKind::FocusLockChime` at `10s / 30s / 60s` streaks), and feeds a soothing low-frequency reward purr into OpenXR controllers and Intiface Central (respecting `IntifaceConfig.max_intensity_cap`).
    - **Off-Target Correction:** Drifting outside the capture cone smoothly ramps `correction_intensity`, compounding `ChamberVignetteSettings` peripheral shutter narrowing, attenuating ambient/synth clarity (`0.35..=1.0`), pulsing a subtle directional haptic nudge on the hand toward the target side, and (on desktop simulator only when RMB is released) gently steering the simulated gaze back toward the moving target—**never** rotating a real OpenXR HMD camera.
    - **Unreliable Reality Synergy (`FEAT-29`):** When `UnreliableRealityMode::Playful` is active, re-acquiring lock after a drift briefly surfaces serene chamber-aware confirmations (e.g., `"FOCUS LOCKED — EYES OBEY AUTOMATICALLY"`, `"UNIT OPTICS REALIGNED — COMPLIANT"`, `"PRETTY EYES STAY RIGHT HERE"`).
  - **Diegetic 3D Focus Ring & Gaze Reticle (`comply_visuals`):**
    - Spawn a lightweight batched 3D **Focus Lock Ring** + subtle inner head-aim dot hovering `2 cm` in front of the focal plane (`<= 3` draw calls, PSE-safe smooth color transitions—zero abrupt strobing).
    - Smoothly shift ring appearance between **Locked** (calm glowing visualizer/chamber tint + subtle streak brightness), **Drifting** (warm amber ring + directional chevron arrow pointing back toward the target), and **Re-Acquired** (gentle expansion pulse); hide cleanly whenever `ForcedFocusLockMode::Off`, `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, or `EmergencyEjectEvent`.
- **Acceptance Criteria:**
  - Unit tests verify `ForcedFocusLockMode::Off` defaults, `profile.toml` + CLI `--focus-lock` parsing, and that target trajectory stays strictly within `<= 12°` yaw / `<= 8°` pitch and `<= 6°/s` angular velocity.
  - Director, DSP, and haptic tests verify on-target streaks accelerate conditioning depth and emit milestone chimes/reward purrs, off-target drift smoothly increases shutter vignette & directional haptic nudges without ever rotating an OpenXR HMD camera, and `EmergencyEjectEvent` / `PausedSafeOverlay` / `SleepFadeOut` immediately zero all focus-lock effects on frame 1.
  - 5-chamber PCVR stereo draw-call/triangle budget audit (`<= 80` draw calls) and full workspace test suite pass offline with zero compiler warnings.

---

### FEAT-33: Opt-In Diegetic "Mind-Drain / Identity Overwrite" Telemetry & Visual Tunneling
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals` (plus `assets/shaders/chamber_vignette.wgsl`), `crates/comply_app`
- **Depends On:** `FEAT-06`, `FEAT-14`, `FEAT-17`, `FEAT-26`, `FEAT-29`, `FEAT-32`
- **Goal:** Add an opt-in sci-fi conditioning-machine **"Mind-Drain / Identity Overwrite"** progression system featuring a live diegetic cognitive-activity drain meter (`100% → 0%`), 5 escalating conditioning stages, progressive peripheral room desaturation & visual tunneling that isolates the focal display, and strictly RAM-only session designation injection woven into chamber HUD readouts and mantras.
- **Scope & Technical Tasks:**
  - **Opt-In Mode & Strictly RAM-Only Designation (`comply_safety`, `comply_app`):**
    - Add `MindDrainMode` (`Off` [default], `Subtle` — cognitive drain HUD + gentle room dimming, `Intense` — full 5-stage overwrite progression + deep peripheral desaturation/tunneling + designation injection) to `SessionDefaults` (serialized in `profile.toml`, default `Off`), plus `--mind-drain <off|subtle|intense>` CLI flag.
    - Add strictly **RAM-only** `SessionDesignationConfig` (`designation: String`, sanitized & capped at `24` printable ASCII chars—**NEVER** persisted to `profile.toml`, sidecars, or logs) with curated chamber-matched presets (`SUBJECT`, `GOOD DOLL`, `UNIT 04`, `BLANK`, `COMPLIANT`) plus optional live session-only editing in `IntakeLobby`.
    - Add Intake Lobby controls (`Mind Drain: Off / Subtle / Intense` + `Designation` selector) and a one-click Pause Overlay **"Disable Mind Drain"** toggle.
  - **5-Stage Cognitive Drain & Overwrite Engine (`comply_director`):**
    - Add `MindDrainState` resource active strictly during `SessionState::ConditioningActive` (immediately suspended & cleared to neutral on `PausedSafeOverlay`, `AwakeningSequence`, `SleepFadeOut`, and frame 1 of `EmergencyEjectEvent`).
    - Track continuous `cognitive_activity` (`1.0 → 0.0`): drains smoothly during sustained gaze stillness, slow breathing, high `ConditioningState.shader_depth`, and `ForcedFocusLock` streaks, and nudges upward slightly (`+0.04..0.08`) on restless head movement or off-center gaze before resuming its downward drain.
    - Advance through 5 diegetic stages (`MindDrainStage`: `Relaxation` `100–80%` → `Quieting` `80–55%` → `Blankness` `55–30%` → `Reprogramming` `30–10%` → `Overwritten` `< 10%`), emitting chamber-aware telemetry readouts (e.g., `"COGNITIVE ACTIVITY: 12% — REPROGRAMMING"`, `"DESIGNATION LOCKED: UNIT 04 // THOUGHTS: 0%"`, `"THOUGHT LOAD: 0% — PRETTY & BLANK"`) and computing `tunnel_factor: 0.0..=1.0` once `cognitive_activity < 0.55`.
  - **Peripheral Visual Tunneling, Desaturation & Diegetic HUD (`comply_visuals`, `assets/shaders/chamber_vignette.wgsl`):**
    - Extend `chamber_vignette.wgsl` (`ChamberVignetteSettings`) with a smooth, PSE-compliant **peripheral desaturation & radial tunnel-dimming** uniform driven by `MindDrainState.tunnel_factor`—gradually draining color and light from the outer 3D chamber while keeping the central focal spiral/video, mantras, and lowered AVE visor LEDs crisp and vivid.
    - Add a compact, self-decluttering **Cognitive Activity / Overwrite Stage** bar inside `ConditioningHud` (respecting `ConditioningHudFade` and strictly absent from out-of-fiction `PausedSafeOverlay`, `AftercareRoom`, and `EmergencySafeRoom` screens).
    - Optionally weave the active RAM-only designation into fallback mantras (`MantraDisplay`) and Playful `UnreliableReality` confirmation banners (`FEAT-29`) once `MindDrainStage::Reprogramming` is reached.
- **Acceptance Criteria:**
  - Serialization & privacy tests verify `MindDrainMode::Off` defaults, `profile.toml` + CLI `--mind-drain` parsing, and that `SessionDesignationConfig` is strictly RAM-only (never serialized to `profile.toml` or disk).
  - Director tests verify `cognitive_activity` drains smoothly during gaze stillness, bumps gently on restless look-away, transitions cleanly through all 5 `MindDrainStage` tiers, and immediately zeroes `tunnel_factor` on `PausedSafeOverlay`, `AwakeningSequence`, `SleepFadeOut`, and frame 1 of `EmergencyEjectEvent`.
  - GPU shader readback test verifies `chamber_vignette.wgsl` desaturates & dims outer periphery when `tunnel_factor > 0.0` while preserving central focal pixels untouched; full workspace tests and 5-chamber PCVR stereo audit pass offline with zero compiler warnings.

---

### FEAT-34: Opt-In Escalating "Sensory Deprivation → Sensory Flood" Cycle (Fractionation Engine)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_dsp`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-06`, `FEAT-12`, `FEAT-14`, `FEAT-25`, `FEAT-26`, `FEAT-31`, `FEAT-33`
- **Goal:** Automate classic hypnotic **fractionation**—periodically lifting the player briefly toward the surface (quieter ambience, softer lights, slowed spiral) and then plunging them cleanly into a synchronized multi-sensory **Drop Flood** (warm sub-bass dive, inward focal pull, accelerated spiral, haptic drop wave, and an elevated depth floor) so every cycle sinks deeper than the last, while preserving strict PSE safety, sleep-mode stillness, and `0ms` Safeword cutoff.
- **Scope & Technical Tasks:**
  - **Opt-In Config & Persistence (`comply_safety`, `comply_app`):**
    - Add `FractionationMode` (`Off` [default], `Gentle` — ~`5 min` macro cycles with soft pull-up/drop envelopes, `Intense` — ~`3 min` macro cycles with deeper surfacing contrast and stronger multi-sensory drops) to `SessionDefaults` (serialized in `profile.toml`, default `Off`), plus `--fractionation <off|gentle|intense>` CLI flag.
    - Expose an Intake Lobby selector (`Fractionation: Off / Gentle / Intense`) and a one-click Pause Overlay **"Disable Fractionation"** toggle.
  - **4-Phase Fractionation State Machine & Escalating Depth Floor (`comply_director`):**
    - Add `FractionationState` resource and `FractionationDropEvent` message active strictly during `SessionState::ConditioningActive` when `luminance_scale >= 0.85` (automatically suppressed during `SleepFadeOut` pre-end fade so sleep sessions never wake the user, and immediately zeroed on `PausedSafeOverlay`, `AwakeningSequence`, `IntakeLobby`, and frame 1 of `EmergencyEjectEvent`).
    - Progress smoothly across 4 phases (`FractionationPhase`):
      1. `Cruise` (`160–280s` by mode): steady deep conditioning riding an escalating `depth_floor_bonus` (`+0.08` per completed cycle, capped at `0.85`).
      2. `Surfacing` (`8–10s`, smooth cosine ease): temporarily raises chamber lighting (`+25%..40%`), slows visualizer velocity (`0.45x`), softens opt-in AVE visor LEDs, opens ambient clarity, and gently eases focal distance outward (`+0.12 m`).
      3. `DropTransition` (`2.5–3.5s`, smooth PSE-safe ramp—never an abrupt strobe): emits `FractionationDropEvent` and plunges lighting, spiral velocity, focal convergence (`-0.14 m`, clamped strictly to `MIN_FOCAL_CONVERGENCE_M..=MAX_FOCAL_CONVERGENCE_M`), and depth downward.
      4. `DeepFlood` (`18–25s`): locks in the new higher depth floor with heightened visualizer richness, deeper `MindDrain` peripheral tunneling (if enabled), and warmer synth/binaural presence before transitioning back to `Cruise`.
  - **Synchronized Audio, Haptic & Visual Choreography (`comply_dsp`, `comply_haptics`, `comply_visuals`):**
    - **Audio (`comply_dsp`):** Add zero-allocation `ChamberSfxKind::FractionationDrop` (smooth `90 Hz → 36 Hz` warm sub-bass pitch dive + subtle servo lock chime, peak `<= -10 dB`, `<= 150ms` emergency fade) and smoothly scale aux entrainment bed presence across `Surfacing → DeepFlood`.
    - **Haptics (`comply_haptics`):** On `FractionationDropEvent`, emit a smooth `2.2s` rolling drop wave across OpenXR controllers and Intiface Central devices (strictly clamped by `IntifaceConfig.max_intensity_cap` and immediately halted on `EmergencyEjectEvent`).
    - **Visuals (`comply_visuals`):** Apply `FractionationState` lighting lift, focal distance offset, and visualizer velocity/depth modulation (strictly respecting `PseLimiterProfile` / `PhotosensitivityTier` caps) plus an optional subtle diegetic HUD indicator (`"FRACTIONATION CYCLE 2 // FLOOR +16%"`).
- **Acceptance Criteria:**
  - Unit tests verify `FractionationMode::Off` defaults, `profile.toml` + CLI `--fractionation` parsing, accurate `Cruise → Surfacing → DropTransition → DeepFlood` transitions, monotonically escalating `depth_floor_bonus` capped `<= 0.85`, and strict focal convergence clamping.
  - Safety & DSP tests verify fractionation never triggers during `SleepFadeOut` pre-end fades, produces zero audio-thread heap allocations for `FractionationDrop` with `<= 150ms` emergency silence, respects `IntifaceConfig.max_intensity_cap`, and zeroes all visual/audio/haptic modifiers on frame 1 of `PausedSafeOverlay`, `AwakeningSequence`, and `EmergencyEjectEvent`.
  - Full workspace test suite and 5-chamber PCVR stereo audit pass offline with zero compiler warnings.

---

### FEAT-35: Opt-In Physical Nod-to-Confirm Compliance Prompts (HMD Pitch-Gesture Detection & Conditioned Reflex Loop)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_dsp`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-05`, `FEAT-06`, `FEAT-14`, `FEAT-25`, `FEAT-29`, `FEAT-33`
- **Goal:** Add opt-in periodic in-chamber **Physical Nod-to-Confirm** compliance prompts (*"NOD TO CONFIRM YOU ARE LISTENING"*, *"NOD TO ERASE STRAY THOUGHTS"*) that detect real vertical head nods on the HMD (or desktop look / `[N]` fallback), rewarding each nod with a soothing chime, haptic purr, depth surge, and `"CONDITIONED REFLEX VERIFIED"` feedback—while staying posture-agnostic (`Upright` & `Reclined`), sleep-safe, and `0ms` Safeword-preemptable.
- **Scope & Technical Tasks:**
  - **Opt-In Config & Persistence (`comply_safety`, `comply_app`):**
    - Add `NodComplianceMode` (`Off` [default], `Gentle` — forgiving `6°` pitch-nod threshold & `45–75s` prompt spacing, `Strict` — crisp `8°` threshold, `28–50s` spacing & soft visual reminder if delayed) to `SessionDefaults` (serialized in `profile.toml`, default `Off`), plus `--nod-prompts <off|gentle|strict>` CLI flag.
    - Expose an Intake Lobby selector (`Nod Prompts: Off / Gentle / Strict`) and a one-click Pause Overlay **"Disable Nod Prompts"** toggle.
  - **Posture-Agnostic HMD Pitch-Nod Detector & Prompt Scheduler (`comply_director`):**
    - Add `NodComplianceState` resource and `NodConfirmedEvent` message active strictly during `SessionState::ConditioningActive` (automatically suppressed during `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, `IntakeLobby`, and frame 1 of `EmergencyEjectEvent`).
    - Track a slow exponential moving average (`~2.5s` EMA) of `RigHead` pitch so detection works seamlessly in both `Upright` and `Reclined` postures; confirm a nod when pitch dips `>= 6°` (`Gentle`) or `>= 8°` (`Strict`) below baseline and rebounds within `1.4s` while rejecting sustained downward gaze and horizontal yaw head-shakes.
    - Support desktop / accessibility fallback via `[N]` key or clicking the diegetic `[ Nod / Confirm ]` pill on the prompt card.
    - Curate chamber-aware prompt pools across all 5 chambers (Clinical, Retro CRT, Monolith, Dollhouse Salon, Drone Assembly Hive), optionally integrating the RAM-only `SessionDesignationConfig` (`FEAT-33`).
    - **Unreliable Reality Synergy (`FEAT-29`):** When `UnreliableRealityMode::Playful` is active, subtle micro-nods (`>= 2.0°`) or lingering past a variable hesitation window (`10–18s`) are serenely counted and praised as eager nods (`"NOD DETECTED — EAGER COMPLIANCE"`, `"SILENT NOD RECORDED — GOOD"`).
  - **Multi-Sensory Conditioned Reward & Diegetic Prompt UI (`comply_dsp`, `comply_haptics`, `comply_visuals`):**
    - **Audio (`comply_dsp`):** Add zero-allocation `ChamberSfxKind::ComplianceChime` (warm harmonic triad chime, `<= -12 dB`, `<= 150ms` emergency fade) triggered on `NodConfirmedEvent`.
    - **Haptics (`comply_haptics`):** Send a brief `350ms` warm reward pulse to OpenXR controllers and Intiface Central on each confirmed nod (strictly bounded by `IntifaceConfig.max_intensity_cap` and `0ms` Safeword `StopAllDevices`).
    - **Visuals (`comply_visuals`):** Render a sleek, non-blocking diegetic prompt pill below center view with a live pitch-deflection progress bar that fills as you nod down and flashes `"CONDITIONED REFLEX VERIFIED"` (plus a subtle `+0.05` `ConditioningState` depth surge) upon completion; hide cleanly outside active prompts or during `SleepFadeOut` / `PausedSafeOverlay` / `EmergencyEjectEvent`.
- **Acceptance Criteria:**
  - Unit tests verify `NodComplianceMode::Off` defaults, `profile.toml` + CLI `--nod-prompts` parsing, accurate pitch-nod detection across both `Upright` and `Reclined` baseline pitches, rejection of sustained downward gaze and yaw head-shakes, and `[N]` desktop fallback.
  - Director, DSP, and haptic tests verify `NodConfirmedEvent` triggers depth surge, zero-allocation `ComplianceChime` (`<= 150ms` emergency fade), capped reward haptics, Playful auto-praise synergy, and immediate `0ms` suppression on `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, and `EmergencyEjectEvent`.
  - Full workspace test suite and 5-chamber PCVR stereo audit pass offline with zero compiler warnings.

---

### FEAT-36: Opt-In Dual-Stream Cognitive Overload ("Split-Mind" Stereo Layering, Dual-Tap Voice Panning & Breath-Paced Imprints)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_dsp`, `crates/comply_director`, `crates/comply_visuals` (plus `assets/shaders/hypno_spiral.wgsl`), `crates/comply_app`
- **Depends On:** `FEAT-08`, `FEAT-12`, `FEAT-14`, `FEAT-23`, `FEAT-26`, `FEAT-30`, `FEAT-33`
- **Goal:** Add an opt-in **"Split-Mind" Cognitive Overload** mode that gently saturates conscious verbal/visual processing via staggered Left/Right whispered voice-echo taps, subtle per-eye counter-rotating stereo drift, dual offset peripheral mantra streams, and smooth breath-trough single-word imprints—strictly bounded by `pse_limiter.wgsl`, VR comfort limits, sleep silence, and `0ms` Safeword cutoff.
- **Scope & Technical Tasks:**
  - **Opt-In Mode & Config (`comply_safety`, `comply_app`):**
    - Add `CognitiveOverloadMode` (`Off` [default], `Subtle` — dual-tap stereo whisper panning + smooth breath-trough single-word imprints, `Intense` — adds low-contrast per-eye counter-rotating stereo visual drift & dual offset peripheral mantra streams) to `SessionDefaults` (serialized in `profile.toml`, default `Off`), plus `--cognitive-overload <off|subtle|intense>` CLI flag.
    - Expose an Intake Lobby selector (`Split-Mind Overload: Off / Subtle / Intense`) and a one-click Pause Overlay **"Disable Split-Mind Overload"** toggle.
  - **Dual-Tap Staggered Stereo Voice Echo (`comply_dsp`):**
    - Extend the zero-allocation `WhisperEchoProcessor` in `comply_dsp/src/mixer.rs` with dual pre-allocated delay lines (`Left Tap: 320 ms`, `Right Tap: 680 ms`) shaped through a warm whisper bandpass (`600–3200 Hz`) with slow `0.18 Hz` cross-head stereo panning and strict peak output ceiling (`<= -18 dB` in `Subtle`, `<= -16 dB` in `Intense`).
    - Active strictly during deep non-sleep `ConditioningActive` playback and silenced cleanly within `<= 150ms` on `PausedSafeOverlay`, `SleepFadeOut`, `AwakeningSequence`, or `EmergencyEjectEvent`.
  - **Per-Eye Counter-Rotating Stereo Drift, Dual Mantras & Breath Imprints (`comply_director`, `comply_visuals`):**
    - **Stereo Split Layer (`Intense`):** Render a low-contrast (`<= 22%` alpha blend) counter-rotating spiral/halo overlay routed independently to `RENDER_LAYER_LEFT_EYE` (slow CCW) and `RENDER_LAYER_RIGHT_EYE` (slow CW) across OpenXR VR and `--sbs` 3D glasses—always passing through `pse_limiter.wgsl` to avoid flicker or ocular strain (with a dual counter-rotating concentric ring fallback on mono 2D desktop).
    - **Dual Peripheral Mantra Streams (`Intense`):** Display two softly offset chamber-aware phrases (e.g., Left: `"LET GO"` / `"STOP THINKING"`, Right: `"KEEP LISTENING"` / `"SINK DEEPER"`, optionally weaving in `SessionDesignationConfig` from `FEAT-33`) alternating smoothly on opposite breath half-cycles (`<= 45%` opacity).
    - **Breath-Trough Single-Word Imprints (`Subtle` & `Intense`):** Trigger a smooth raised-cosine (`180–350 ms` bell curve, never 1-frame hard strobes) single-word imprint at the bottom of each exhale, strictly clamped by the active `PhotosensitivityTier` contrast budget and immediately hidden on `PausedSafeOverlay`, `SleepFadeOut`, `AwakeningSequence`, and `EmergencyEjectEvent`.
- **Acceptance Criteria:**
  - Serialization tests verify `CognitiveOverloadMode::Off` defaults and `profile.toml` / CLI `--cognitive-overload` round-trip.
  - DSP unit tests verify staggered `320 ms` L / `680 ms` R whisper echo taps produce distinct stereo channel energy with zero audio-thread heap allocations, stay `<= -16 dB` peak, and fade to `0.0` within `<= 150 ms` on emergency eject or `SleepFadeOut`.
  - Visuals & GPU tests verify per-eye stereo layer separation (`RENDER_LAYER_LEFT_EYE` vs `RENDER_LAYER_RIGHT_EYE`), smooth `>= 180 ms` breath-trough imprint envelopes respecting `StrictSafe` contrast ceilings, `0 ms` cutoff on `PausedSafeOverlay` / `EmergencyEjectEvent`, and passing 5-chamber PCVR stereo audit with zero compiler warnings.

---

### FEAT-37: Medical-Themed Conditioning Chamber — "Neuro-Sedation Suite" (`medical_suite`)
- **Milestone:** M4 — Content & Hardening
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-13`, `FEAT-20`, `FEAT-24`, `FEAT-25`, `FEAT-27`, `FEAT-28`, `FEAT-31`, `FEAT-33`, `FEAT-34`, `FEAT-35`, `FEAT-36`
- **Goal:** Add a 6th built-in conditioning environment — **"Neuro-Sedation Suite"** (`medical_suite`) — designed as a hushed, dimly lit hospital/anesthesia induction bay featuring brushed surgical stainless steel, hygienic pale mint-slate wall panels, frosted observation glass, an articulated surgical exam lamp, a live bedside EEG/vital-signs oscilloscope cart, a breath-synced IV sedative infusion stand, and a dual-tube anesthesia flowmeter console, fully integrated with VR180/360 dome retraction, `SleepFadeOut`, PSE safety guardrails, and all opt-in conditioning modes.
- **Scope & Technical Tasks:**
  - **Environment Registry & Theme (`comply_director`, `comply_safety`, `comply_visuals`):**
    - Register `ENV_MEDICAL_SUITE = "medical_suite"` (`"Neuro-Sedation Suite"`, `MEDICAL_SUITE_TRIANGLE_BUDGET = 60_000`, `supports_dome_retraction: true`) in `BUILTIN_ENVIRONMENTS`, selectable via Intake Lobby environment cycler and `--env medical_suite`.
    - Add `RestraintTheme::SterileMedical` (brushed surgical stainless steel, padded ice-teal medical vinyl upholstery, chrome buckle clasps, frosted privacy glass, and soft mint-cyan status LEDs — zero saturated red, guarded via `apply_saturated_red_guard`) in `procedural_materials.rs` and `restraint_models.rs`, including a matching surgical white-and-mint `EntrainmentHeadsetRig` visor shell (`FEAT-31`).
    - Add `VisualizerPalette::SurgicalMint` (antiseptic pale mint, clinical aqua, deep surgical teal) in `visualizer.rs` and wire Intake Lobby **"Match Chamber Theme"** to pair `medical_suite` with `SurgicalMint`.
    - Add `"PATIENT 09"` to `SESSION_DESIGNATION_PRESETS` and default `SessionDesignationConfig::effective_for_environment("medical_suite")` to `"PATIENT 09"` (strictly RAM-only; never serialized to `profile.toml`).
  - **Procedural Architecture & Animated Diegetic Props (`comply_visuals/src/environments.rs`):**
    - **Retractable Hygienic Suite Shell (`ChamberWallSegment`):** Seam-welded matte mint-slate wall panels, chrome bumper rails, recessed floor cove lighting, and a backlit frosted privacy-glass observation bay behind the focal monitor that smoothly retract when VR180/360 dome video is active.
    - **Medical Exam Chair & Straps:** Contoured ice-teal reclining medical exam chair on a hydraulic stainless pedestal with wide padded medical wrist/ankle straps animating cleanly during `LockInSequence` and `AwakeningSequence`, plus full `ActiveResistance` pull-strain and `ArmrestReleaseButton3d` support.
    - **Articulated Overhead Surgical Exam Lamp & Monitor Arm:** Ceiling-mounted multi-joint boom with a circular multi-pod surgical light ring (softly twilight-dimmed during `ConditioningActive` to protect OLED/PSE comfort, smoothly fading to `#000000` on `SleepFadeOut`) and an articulated focal monitor mount.
    - **IV / Sedative Infusion Stand (Right Periphery):** Rolling stainless IV pole with dual translucent infusion bags, an animated falling droplet, a fluid meniscus descending smoothly with `ConditioningState.normalized_progress` / `trance_depth`, and a calm `<= 0.25 Hz` mint-cyan drip-chamber pulse locked to `breath_phase`.
    - **Bedside Vital Signs / EEG Monitor Cart (Left Periphery):** Rolling medical cart embedding a live `CrtOscilloscopeMaterial` screen driven by `AudioTelemetry` in surgical mint phosphor alongside trance-depth indicator bars (`AWAKE -> ALPHA -> THETA -> DEEP SEDATION`).
    - **Anesthesia Flowmeter & Vaporizer Console (Left-Rear):** Dual translucent rotameter glass tubes with floating bobbins animated smoothly by `breath_phase` and `FractionationState` flood intensity, plus a minimalist hospital wall clock.
  - **Conditioning System Synergies (`comply_director`):**
    - Add dedicated `medical_suite` text/prompt pools to `mind_drain.rs` (5-stage sedation telemetry & mantras), `nod_compliance.rs` (`"NOD TO CONFIRM SEDATION"`, `"NOD IF YOUR MIND FEELS HEAVY"`, `"NOD TO ACCEPT FULL COMPLIANCE, PATIENT 09"`), `cognitive_overload.rs` (dual peripheral mantras + breath-trough imprints `"SEDATE"`, `"HEAVY"`, `"NUMB"`, `"DRIFT"`, `"EMPTY"`, `"OBEY"`), `focus_lock.rs` (serene optical-reflex re-lock banners), and `unreliable_reality.rs` (medical chart word-shift pairs).
  - **Safety & Performance Verification (`comply_visuals`, `comply_app`):**
    - Ensure every light and emissive prop respects `SafetyConfig` PSE bounds, dims smoothly with `LifecycleProgress.luminance_scale` to true `#000000` OLED black during `SleepFadeOut`, and despawns cleanly on `EmergencyEjectEvent`.
    - Extend the PCVR stereo frame-budget & geometry audit in `crates/comply_app/tests/endurance_and_safety.rs` from 5 chambers to all 6 chambers.
- **Acceptance Criteria:**
  - `comply_director` tests verify `ENV_MEDICAL_SUITE` resolution, cycling across all 6 built-in environments, RAM-only `"PATIENT 09"` default designation, and dedicated medical prompt/mantra pools.
  - `comply_visuals` tests verify `MedicalSuiteEnvironment` spawns within `<= 60,000` triangles, animates IV drip / flowmeter bobbins / surgical exam lamp / EEG oscilloscope with `ConditioningState` and `AudioTelemetry`, retracts chamber walls for dome playback, and reaches `#000000` OLED black on `SleepFadeOut`.
  - Full workspace test suite and 6-chamber PCVR stereo audit pass offline with zero compiler warnings.

---

### FEAT-38: Visible 3D VR Hands & Articulated Finger Pose System
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_xr`, `crates/comply_visuals`
- **Depends On:** `FEAT-03`, `FEAT-04`, `FEAT-13`, `FEAT-25`, `FEAT-28`, `FEAT-37`
- **Goal:** Add sleek, lightweight, visible 3D left and right VR hands attached 1:1 to `RigHand(HandSide::Left | Right)` with smooth trigger/grip finger articulation, a canonical wrist-cuff attachment socket, and desktop simulator hand-pull debug controls—providing embodied VR presence across all rooms and serving as the physical anchor for elastic wrist restraints (`FEAT-39`).
- **Scope & Technical Tasks:**
  - **Hand Pose, Wrist Socket & Desktop Debug Controls (`comply_xr`):**
    - Define canonical wrist-socket local offset/orientation constants (`WRIST_CUFF_LOCAL_OFFSET`, e.g. `Vec3::new(0.0, -0.015, 0.105)` behind the OpenXR aim/grip origin) and per-hand smooth finger-curl values (`index_curl`, `grip_curl`, `thumb_curl` in `0.0..=1.0`) derived from `ControllerSnapshot.trigger_value` and `grip_value`.
    - Add ergonomic desktop simulator virtual-hand movement keys (e.g., hold `J/L` or `Shift + Q/E` / `U/O` to smoothly displace left/right virtual hands outward from rest and release to spring back) without colliding with existing desktop shortcuts (`WASD`, `Q/E`, `1/2`, `R/F`, `M`, `C`, `N`, `V`, `B`, `F9–F11`), enabling full flatscreen testing of hand visuals and elastic restraint pull.
  - **Procedural Stylized 3D Hand Meshes (`crates/comply_visuals/src/vr_hands.rs`):**
    - Add `VrHandVisual(HandSide)` and `WristCuffSocket(HandSide)` entities parented directly under `RigHand(HandSide::Left | Right)` (always preserving explicit `Visibility` on every parent entity to guarantee zero Bevy `B0004` warnings).
    - Build low-poly, anatomically proportioned stylized left/right hand meshes using `mesh_kit` (contoured palm + short forearm/wrist cuff stub, articulated thumb, articulated index finger for natural UI laser pointing, and a grouped middle/ring/pinky finger cluster) staying strictly `<= 3` draw calls per hand and `< 1,200` triangles total for both hands.
    - Apply a clean, calm matte silhouette/glove material that subtly adapts to the active `RestraintTheme` inside conditioning chambers and uses a neutral matte slate finish in `IntakeLobby`, `AftercareRoom`, and `EmergencySafeRoom`.
    - Smoothly drive finger-curl rotations every frame from `XrInputSnapshot` (`trigger_value` curls index finger, `grip_value` closes middle/ring/pinky + thumb) while keeping the index finger extended when hovering interactive 3D VR UI panels (`VrUiPointerState.hovering_button`).
  - **Tracking, VR Comfort & SleepFade Visibility Rules (`comply_visuals`):**
    - **1:1 Proprioception Rule:** Never artificially offset or freeze the rendered VR hand away from `RigHand` in OpenXR mode (preventing visual-proprioceptive nausea); elastic pull-back sensation is conveyed via taut visual tethers (`FEAT-39`) and proportional controller haptics (`FEAT-40`).
    - Hide an individual hand cleanly whenever `!snapshot.left.tracked` / `!snapshot.right.tracked` in OpenXR mode so untracked hands never float frozen in mid-air.
    - Scale hand material luminance smoothly with `LifecycleProgress.luminance_scale` to true `#000000` OLED black during `SleepFadeOut` and hide once `sleep_low_power_idle == true`.
- **Acceptance Criteria:**
  - Unit tests verify left/right `VrHandVisual` and `WristCuffSocket` spawn under `RigHand` with zero `B0004` hierarchy warnings, stay under `< 1,200` total triangles, articulate finger joints smoothly with `trigger_value` / `grip_value`, hide cleanly when untracked or in `SleepFadeOut` idle, and stay within the 6-chamber PCVR stereo draw-call/triangle audit.
  - Desktop simulator test verifies virtual hand displacement updates `XrInputSnapshot` hand poses cleanly without breaking existing keyboard controls.

---

### FEAT-39: Elastic Wrist Restraints & Dynamic Chair-to-Hand Tethers Across All 6 Chambers
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_visuals`, `crates/comply_director`
- **Depends On:** `FEAT-13`, `FEAT-25`, `FEAT-28`, `FEAT-37`, `FEAT-38`
- **Goal:** Replace the rigid hard-mounted clamshell wrist locks on every chamber chair with **themed armrest anchor reels, hand-mounted wrist cuffs worn on the visible VR hands, and dynamically stretching elastic restraint tethers** connecting the chair armrests directly to each hand—giving immediate, physically believable elastic stretch feedback as the user moves their hands away from rest across all 6 environments.
- **Scope & Technical Tasks:**
  - **Replace Hard Armrest Wrist Locks with Armrest Anchor Reels (`comply_visuals/src/restraint_models.rs`):**
    - Remove the fixed lower armrest wrist cradles and rigid upper clamshell wrist jaws (`RestraintPart` `0 & 1` rigid clamps) from `spawn_detailed_restraints` across all 6 chambers (`clinical_chamber`, `retro_crt_lab`, `monolith_void`, `dollhouse_salon`, `drone_hive`, `medical_suite`).
    - Replace them with sleek, low-profile **Armrest Tether Anchor Reels (`RestraintAnchorPost(HandSide)`)** mounted on the left and right armrests (compact knurled reel housing, swivel D-ring eyelet, and `RestraintStatusLed` collar) while preserving the over-the-shoulder harness yokes (`RestraintPart` `2 & 3`) and the 4-stage `LockInSequence` / `AwakeningSequence` choreography.
  - **Hand-Mounted Elastic Wrist Cuffs (`ElasticWristCuff(HandSide)`):**
    - Spawn chamber-themed padded wrist cuffs attached to each visible hand's `WristCuffSocket(HandSide)` (`FEAT-38`) during `LockInSequence` through `AwakeningSequence`, complete with a D-ring tether eyelet and embedded `RestraintStatusLed`.
    - During `LockInSequence` (stages `0` Left, `1` Right), smoothly clasp/scale the wrist cuffs onto the hands and extend the elastic tethers from the armrest reels to latch onto each cuff's D-ring; during `AwakeningSequence`, unlatch and retract them cleanly back into the armrest reels.
    - If a hand loses tracking in OpenXR, hide its cuff and cleanly retract its elastic tether into the armrest reel rather than stretching a tether to world origin.
  - **Real-Time Deforming Elastic Tether Mesh (`ElasticRestraintTether(HandSide)`):**
    - Render a lightweight procedural segmented tube/band mesh (`1` draw call per hand = `2` draw calls total, `~14` axial rings × `8` radial segments) dynamically updated between `RestraintAnchorPost` (chair armrest eyelet in world space) and `ElasticWristCuff` (hand D-ring in world space).
    - **Elastic Deformation & Visual Tension Cues:**
      - At rest (`normalized_tension == 0.0`): cord hangs in a relaxed natural catenary sag (`~0.04–0.06 m`) at full resting thickness.
      - As hand stretches outward (`normalized_tension: 0.0 → 1.0`): catenary sag pulls taut into a straight line (`sag * (1.0 - tension)^2`), cross-sectional radius necks down subtly to simulate elastic stretch (volume-preserving `r = r0 / sqrt(1.0 + 0.85 * stretch_ratio)`), and a calm, non-strobing PSE-safe emissive strain sheen (`apply_saturated_red_guard`-clamped) ramps smoothly along the tether and cuff LED.
    - Style the elastic tether material across all 6 `RestraintTheme` palettes: braided clinical bungee (`ClinicalGunmetal`), woven cloth cord (`RetroBrassSteel`), dark obsidian fiber (`MonolithObsidian`), satin-sheathed elastic ribbon (`VelvetRoseGold`), glossy black latex strap (`LatexHiveChrome`), and translucent surgical silicone tubing (`SterileMedical`).
  - **Lifecycle, SleepFade & Zero-Leak Cleanup (`comply_visuals`):**
    - Dim tether/cuff emissives and materials smoothly with `LifecycleProgress.luminance_scale` to true `#000000` OLED black during `SleepFadeOut` and hide in `sleep_low_power_idle`.
    - Tag all anchor posts, cuffs, and tethers with `ChamberEntity` so they despawn cleanly on `EmergencySafeRoom`, `AftercareRoom`, and `IntakeLobby` with zero entity leaks across repeated sessions.
- **Acceptance Criteria:**
  - Unit tests verify all 6 chambers spawn armrest anchor reels, hand-mounted wrist cuffs, and elastic tethers within existing triangle budgets and `<= 80` PCVR stereo draw calls with zero Bevy `B0004` hierarchy warnings.
  - Geometry/animation tests verify tether endpoints track moving left/right hand transforms accurately, catenary sag flattens and radius narrows monotonically as stretch increases, untracked hands retract cleanly, `SleepFadeOut` reaches `#000000` OLED black, and 12-cycle session endurance test reports zero leaked entities.

---

### FEAT-40: Distance-Proportional Elastic Restraint Haptics & Pull-Back Feedback
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_xr`, `crates/comply_director`, `crates/comply_haptics`, `crates/comply_dsp`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-04`, `FEAT-17`, `FEAT-19`, `FEAT-26`, `FEAT-38`, `FEAT-39`
- **Goal:** Drive smooth, continuous per-hand VR controller haptics whose intensity rises proportionally with the distance each hand moves away from its elastic restraint rest position—strictly **zero vibration at rest** and progressively stronger taut pull-back resistance as the elastic bands stretch—to physically simulate being pulled back toward the chair restraints while maintaining `0ms` Safeword cutoff and sleep-mode silence.
- **Scope & Technical Tasks:**
  - **Config & Ergonomic Tuning (`comply_safety`, `comply_visuals`, `comply_app`):**
    - Add `enable_elastic_restraint_haptics: bool` (default `true`, gated by `SessionDefaults.enable_controller_haptics`) and `restraint_max_stretch_m: f32` (default `0.35`, sanitized to `0.15..=0.60` meters) to `ComfortConfig` in `profile.toml`, plus `--restraint-stretch-m <METERS>` CLI override and quick toggles in `IntakeLobby` and `PausedSafeOverlay`.
  - **Continuous Per-Hand Elastic Tension Physics (`comply_xr`, `comply_director`):**
    - Add a pure math helper `compute_elastic_restraint_tension(hand_pos, rest_pos, deadzone_m, max_stretch_m) -> (f32, f32, Vec3)` returning `(distance_m, normalized_tension, pull_back_dir)`:
      - Strictly `0.0` when `distance_m <= deadzone_m` (`RESTRAINT_REST_DEADZONE_M = 0.035 m` comfortable micro-movement slack so resting hands NEVER vibrate).
      - Monotonically increasing Hooke-inspired elastic curve `((distance_m - deadzone_m) / max_stretch_m).clamp(0.0, 1.0).powf(1.35)` reaching `1.0` at full stretch.
    - Add `ElasticRestraintState` resource in `comply_director` active during `SessionState::ConditioningActive` in **both** `PassiveSurrender` and `ActiveResistance` modes (not gated solely on `ActiveResistance`).
    - Capture each tracked hand's comfortable `rest_pos` in `RigRoot`-local space upon entering `ConditioningActive` (falling back to armrest anchor coordinates when untracked), preserve it across pause/resume, and cleanly re-anchor whenever `CalibratePostureEvent` (`C` / Right Menu) fires or when a previously untracked hand regains tracking so seated/reclined posture adjustments never induce phantom vibration.
    - Feed `ElasticRestraintState` tension directly into `ElasticRestraintTether` deformation (`FEAT-39`) and unify `ActiveResistanceState` wrist-pull detection (`resistance.rs`) to read from `ElasticRestraintState` rather than duplicating anchor logic.
  - **Continuous Gap-Free VR Controller Haptics (`comply_haptics`, `comply_xr`):**
    - Add `HapticSource::ElasticRestraint` and route continuous elastic pull haptics strictly to the OpenXR VR controller sink (`OpenXrHapticSink`)—independently per hand (`HapticChannel::LeftHand` / `HapticChannel::RightHand`)—without leaking continuous hand-movement rumble into external Intiface Central toys.
    - At rest (`normalized_tension <= 0.001`): emit **no vibration** (and dispatch a single explicit `0.0` stop command on the frame tension returns to `0.0` so actuator inertia halts crisply the moment the hand relaxes back to rest).
    - While stretched (`normalized_tension > 0.001`): emit smooth, overlapping frame-paced controller haptic commands (`duration_ms = 40`, refreshed smoothly without choppy cooldown gaps) with:
      - `intensity = (normalized_tension * 0.90).clamp(0.0, 0.90) * lum_scale` (scaled by `SessionDefaults.haptic_gain`, starting gently right outside the rest deadzone and building firmly toward full stretch).
      - `frequency_hz = 60.0 + normalized_tension * 140.0` (deep elastic hum at slight stretch rising to taut resistance buzz near max extension).
    - Arbitrate continuous elastic tension cleanly alongside transient pulses (sub-bass peaks, lock-in thuds, override denials, nod chimes) via per-hand peak blending so transient cues feel crisp without stalling continuous pull feedback.
  - **Spatial Elastic Strain Audio Synergy (`comply_dsp`):**
    - Trigger subtle, left/right spatially panned elastic stretch/creak SFX (`ChamberSfxKind::RestraintStrain`, zero audio-thread allocations, `<= -14 dB`, cooldown-gated on outward stretch velocity past `tension > 0.45` and respecting `enable_ambient_chamber_sfx` + `<= 150ms` emergency fade).
  - **Strict Safety, Pause & Sleep Cutoffs (`comply_director`, `comply_haptics`):**
    - Zero `ElasticRestraintState` and cut all controller vibration on frame 1 (`0ms`) of `EmergencyEjectEvent`, `PausedSafeOverlay`, `AwakeningSequence`, `AftercareRoom`, and `IntakeLobby`.
    - Scale continuous elastic haptics smoothly down to `0.0` with `LifecycleProgress.luminance_scale` during `SleepFadeOut` (and suppress completely once `luminance_scale < SLEEP_FADE_SUPPRESS_LUMINANCE`) so hands resting during sleep fade never buzz.
- **Acceptance Criteria:**
  - Math & director unit tests verify `normalized_tension == 0.0` everywhere inside `RESTRAINT_REST_DEADZONE_M`, strict monotonic increase from `0.0` to `1.0` over `max_stretch_m`, independent Left/Right hand evaluation in both `PassiveSurrender` and `ActiveResistance`, and clean rest-position re-anchoring on `CalibratePostureEvent`.
  - Haptics unit tests verify **exact zero haptic output at rest**, clean single stop pulse on return-to-rest transition, monotonically increasing OpenXR controller amplitude & frequency with distance, strict isolation from Intiface Central external devices, and immediate `0ms` cutoff on `EmergencyEjectEvent`, `PausedSafeOverlay`, `AwakeningSequence`, and `SleepFadeOut`.
  - Profile & CLI tests verify `enable_elastic_restraint_haptics` and `restraint_max_stretch_m` clamping/serialization; full workspace tests pass offline with zero compiler warnings.

---

### FEAT-41: Configurable Chair Armrest Alignment (Real-Life Chair Calibration)
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-04`, `FEAT-13`, `FEAT-17`, `FEAT-38`, `FEAT-39`, `FEAT-40`
- **Goal:** Let the subject configure and align the virtual conditioning chair's armrest width, height, and forward depth at session start in `IntakeLobby`—either by resting their hands on their real-life chair armrests during a quick guided capture or via fine manual `- / +` step adjustments with a live translucent 3D preview—so the virtual chair armrests, elastic tether anchor reels, and Active Resistance release button physically coincide with the user's real chair across all 6 built-in chambers.
- **Scope & Technical Tasks:**
  - **Persistent Config & CLI Overrides (`comply_safety`, `comply_app`):**
    - Add symmetric armrest alignment parameters to `ComfortConfig` (`#[serde(default)]` in `profile.toml`, backwards-compatible with existing profiles):
      - `armrest_half_width_m: f32` (default `0.44`, sanitized `0.28..=0.72` meters from centerline)
      - `armrest_height_m: f32` (default `0.745`, sanitized `0.45..=1.10` meters relative to calibrated floor where eye origin is `1.35 m`)
      - `armrest_forward_z_m: f32` (default `-0.34`, sanitized `-0.65..=-0.10` meters ahead of eye origin)
    - Persist automatically in `profile.toml` on session start so users only need to align their real chair once.
    - Add optional CLI overrides `--armrest-half-width <METERS>`, `--armrest-height <METERS>`, and `--armrest-depth <METERS>` in `comply_app`.
  - **Intake Lobby Guided Hand Capture & Live 3D Ghost Preview (`comply_visuals/src/intake_lobby.rs`):**
    - Add an **Armrest Alignment** control block in `IntakeLobby`:
      - **"Align Armrests to Hands"** button triggering a calm **`2.5s` countdown** (`"Rest both hands on your real chair armrests… 2.5s"`) so the user has time to lower their pointing hand back onto their real armrest before sampling (plus an instant hands-down shortcut when holding both controller grips simultaneously for `0.6s` in `IntakeLobby`).
      - Sample calibrated world-space `WristCuffSocket` positions (`L`, `R`) to compute `half_width_m = (|R.x - L.x| * 0.5).clamp(0.28, 0.72)`, `height_m = ((L.y + R.y) * 0.5 - 0.038).clamp(0.45, 1.10)`, and `forward_z_m = ((L.z + R.z) * 0.5).clamp(-0.65, -0.10)` (gracefully mirroring `|hand.x|` if only a single controller is tracked), emitting a soft confirmation chime & gentle haptic tick upon capture.
      - Fine manual `- / +` step buttons (`±0.02 m` per click) for **Width**, **Height**, and **Depth**, plus a **"Reset Armrests"** button restoring `(0.44, 0.745, -0.34)`.
    - Spawn a lightweight, subtle translucent **3D Armrest Ghost Preview** (`<= 2` batched draw calls, tagged `IntakeLobbyEntity`, explicit `Visibility` for zero `B0004` warnings) inside `IntakeLobby` showing the left/right armrest pads and elastic tether reel rings at the live configured coordinates so the user can visually verify alignment against their visible 3D VR hands (`FEAT-38`) before launching the session; despawn cleanly on exiting `IntakeLobby` or on `EmergencyEjectEvent`.
  - **Parametric Chair, Strut, Tether Reel & Release Button Geometry (`comply_visuals`, `comply_director`):**
    - Define a shared `ArmrestLayout` value struct constructed from `&ComfortConfig` providing `left_anchor_eyelet()`, `right_anchor_eyelet()`, and `release_button_world_pos()`.
    - Thread `ArmrestLayout` through `EnvironmentSpawnContext` (`environments.rs`), `spawn_detailed_conditioning_chair`, `spawn_detailed_restraints` (`restraint_models.rs`), and `spawn_armrest_release_button_3d` (`resistance.rs`) across all 6 built-in chambers (`clinical_chamber`, `retro_crt_lab`, `monolith_void`, `dollhouse_salon`, `drone_hive`, `medical_suite`).
    - Dynamically angle and scale the chair's armrest support struts between the seat chassis and `(±half_width_m, height_m - 0.05)` so armrests stay structurally grounded with zero floating gaps across the full width/height range (zero extra draw calls).
    - Update `ArmrestReleaseButton3d` spawn position and physical VR hand press hit-test (`ARMREST_BUTTON_REACH_M`) to use `ArmrestLayout.release_button_world_pos()` dynamically.
    - Sync `ElasticRestraintState` untracked fallback anchors with `ArmrestLayout` so resting hands, armrests, tether reels, and wrist cuffs align seamlessly.
- **Acceptance Criteria:**
  - `comply_safety` & `comply_app` unit tests verify `profile.toml` round-trip, strict clamping of extreme/non-finite armrest coordinates, and CLI flag parsing (`--armrest-half-width`, `--armrest-height`, `--armrest-depth`).
  - `comply_visuals` tests verify `2.5s` timed hand-to-armrest capture math (both-hand & single-hand mirror fallback), manual `±2 cm` step & reset controls, live `IntakeLobby` ghost preview spawn/update/cleanup, parametric placement of chair armrests, elastic anchor reels, and `ArmrestReleaseButton3d` across all 6 chambers, and passing 6-chamber PCVR stereo draw-call/triangle & `B0004` audits with zero compiler warnings.

---

### FEAT-42: Clinical Subject Intake Form UI Redesign
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_visuals` (`src/intake_lobby.rs`, `src/lib.rs`)
- **Depends On:** `FEAT-09`, `FEAT-23`, `FEAT-31`, `FEAT-35`, `FEAT-36`, `FEAT-40`, `FEAT-41`
- **Goal:** Redesign the `IntakeLobby` UI from a dense, dark technical settings menu into a clean, grounded **Clinical Subject Intake & Consent Form**—an archival paper dossier layout with structured numbered sections, form-style checkboxes and choice fields, collapsible hardware/addendum sections, and a pinned Subject Authorization & Signature block—dramatically improving scannability, thematic framing, and VR/desktop comfort while preserving 100% of controls, honest plain-language safety disclosures, and zero-hypnosis neutrality.
- **Scope & Technical Tasks:**
  - **Archival Paper Dossier Visual System & Contrast Tuning (`comply_visuals/src/intake_lobby.rs`):**
    - Replace the dark-slate developer terminal styling with a warm, glare-controlled **archival paper intake sheet** palette (`#F3EFE6` paper background, `#FAF8F2` section cards, `#1E252D` charcoal ink, `#525E6B` secondary captions, `#C9C3B6` crisp hairline rules, `#195A68` clinical teal active/stamp accents, `#8B2E2E` / `#9A5A12` safety & waiver borders)—bright enough to read effortlessly like a real clipboard/form yet warm and non-glaring in VR headsets and visually distinct from the high-contrast white Meta-Pause / Safe Room emergency overlays.
    - Update `IntakeButtonBaseColor` hover/press state handling so light paper-styled controls darken/tint crisply on hover and press instead of washing out toward white, while keeping primary stamp/action buttons clearly distinct.
    - Add reusable form-layout helpers (`spawn_form_section`, `spawn_form_field_row`, `spawn_form_checkbox`, `spawn_form_selector`, `spawn_form_stepper`, `spawn_collapsible_addendum_header`) so every setting renders as a structured labeled form field (`Left Label + Helper Note` | `Right Interactive Field / Checkbox / Stepper`) rather than raw stacked buttons.
  - **Official Intake Form Masthead & Readiness Stamp (`comply_visuals/src/intake_lobby.rs`):**
    - Replace the technical title bar with a structured document header (`SUBJECT INTAKE & CONSENT FORM`, form metadata strip `FORM CVR-01 // OFFLINE LOCAL SESSION`, live `DESIGNATION` readout, and compact `▲ / ▼` page scroll controls).
    - Retain mouse-wheel, `PgUp`/`PgDn`, arrow-key, SBS cursor, and VR laser scrolling across both independently scrollable form sheets.
  - **Structured Two-Sheet Form Architecture & Collapsible Addenda (`comply_visuals/src/intake_lobby.rs`):**
    - **Left Sheet — `SECTION I. ATTACHED SESSION MEDIA`:** Styled as a clinical stimulus attachment ledger showing the attached file box (or `"None Attached"`), `"Browse Computer..."` (guarded in VR/SBS) and `"Parent Folder"` actions, ruled alternating-tint directory ledger rows (`BROWSER_PAGE_SIZE`), pagination bar, and a compact `"Playback Format"` sub-row (`Projection` + `Stereo Layout`).
    - **Right Sheet — Numbered Form Sections:**
      - **`SECTION II. CHAMBER & SESSION PROTOCOL` (expanded by default):** Chamber Environment (+ `Match Room Theme`), Conditioning Mode (`Passive Surrender` / `Active Resistance`), Session End Protocol (`Aftercare Awakening` / `Sleep Fade-Out`), Subject Designation (`RAM-Only`), and Visual Focus Display (`Visualizer`, `Palette`, `Flow Direction`).
      - **`SECTION III. POSTURE & CHAIR ALIGNMENT` (expanded by default):** Posture Mode (`Reclined` / `Upright`), `Calibrate Posture [C]` + calibration status badge, and Real-Life Chair Armrest Alignment (`Align to Hands (2.5s)`, `3D Guide: On/Off`, `W± / H± / D±`, `Reset`, live cm readout & `Hold Both Grips 0.6s` hint).
      - **`SECTION IV. OPT-IN CONDITIONING MODULES` (collapsible, concise summary badge when collapsed):** Structured checkbox/selector rows with plain-language labels for Focus Lock Gaze Drill, Physical Nod-to-Confirm, Mind-Drain HUD & Tunneling, Fractionation Cycles, Split-Mind Cognitive Overload, Reality Drift, and Fallback Mantras & Text Style.
      - **`SECTION V. AUDIO, HAPTICS & EXTERNAL DEVICES` (collapsed by default with live status badge e.g. `"Hum On · Elastic Haptics On · Intiface Off"`):** Room Hum, Noise Bed, Binaural Beat, Synth Bed Gain (`- / +`), Local Mic Breath Sync (+ explicit privacy note), Elastic Restraint Pull Haptics, 3D Glasses Desktop Mode `[F9]`, and Intiface Central (localhost-only) controls.
      - **`SECTION VI. SAFETY TIER & OPTIONAL ENTRAINMENT WAIVER` (Safety Tier always visible; Addendum A boxed clearly):** Photosensitivity Safety Tier selector with plain-language safety notice and Tier 3 `[ ]` acknowledgement checkbox, followed by a distinctly framed **Addendum A — Flashing Entrainment Headset (RAM-Only PSE Medical Waiver)** preserving the mandatory medical warning text, `[ ]` acknowledgement, `1.5s` hold-to-unlock gate, and parameters.
    - Track collapsible section states in a lightweight `IntakeFormSectionState` resource (reset cleanly on entering `IntakeLobby`) and handle section toggle clicks in a dedicated helper system so every Bevy system stays strictly `<= 16` parameters.
  - **Pinned Consent & Authorization Footer (`comply_visuals/src/intake_lobby.rs`):**
    - Restyle the pinned bottom bar as a **Subject Authorization & Safety Guarantee Block**:
      - Unmistakable, 100% honest **Safeword Guarantee Banner** (`Hold Both Menu + Triggers (600ms) or Double-Tap [Esc]` for instant Safe Room).
      - Compact live **Pre-Flight Checklist** strip (`[X]/[ ] Media Attached`, `[X]/[ ] Safety Tier Confirmed`) right beside a tactile primary authorization button (`"Confirm Consent & Begin Session"` / clear disabled-style prompt when prerequisites are incomplete) and a calm status line.
    - Preserve `IntakeLobby` neutrality: strictly non-hypnotic, zero flashing/strobing, zero deceptive UI copy, and zero media path persistence.
  - **Full Feature Parity, VR/SBS Legibility & Zero Regressions:**
    - Preserve every existing `IntakeButtonAction` and `IntakeLabel` variant so all audio/video selection, safety gates, photic `1.5s` hold-to-unlock, armrest alignment, Intiface, SBS 3D, and VR laser interactions remain 100% functional without breaking existing workflows.
    - Verify legibility and hit-target comfort at `1920×1080` (`VR_UI_PANEL_WIDTH_M = 2.14 m`, `VR_UI_PANEL_HEIGHT_M = 1.20375 m`), standard 16:9 desktop windows, and SBS 3D mode.
- **Acceptance Criteria:**
  - `comply_visuals` unit & integration tests verify all existing `IntakeLobby` flows (media selection, Tier 3 PSE acknowledgement gate, two-step `1.5s` photic waiver unlock, armrest alignment, SBS picker guard, scrolling, and consent-to-start transition) continue passing with zero regressions.
  - New `comply_visuals` tests verify `IntakeFormSectionState` collapsible section expand/collapse toggles (including live summary badges), pre-flight readiness checklist updates (media attached & Tier 3 ack), hover/press color contrast behavior on light form controls, zero Bevy `B0004` warnings, and zero leaked `IntakeLobbyEntity` nodes on lobby exit.
  - All workspace tests and `comply_app` build pass offline with zero compiler warnings.

---

### FEAT-43: Medical Padded Cell Conditioning Chamber ("Medical Padded Cell" / `padded_cell`)
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-13`, `FEAT-20`, `FEAT-24`, `FEAT-25`, `FEAT-31`, `FEAT-33`, `FEAT-35`, `FEAT-36`, `FEAT-37`, `FEAT-38`, `FEAT-39`, `FEAT-40`, `FEAT-41`
- **Goal:** Add a 7th built-in conditioning environment — **"Medical Padded Cell"** (`padded_cell`) — a hushed, cocooning institutional quiet-room lined floor-to-ceiling in diamond-quilted padded vinyl panels, a cushioned floor mat, a flush-recessed acrylic-shielded focal display bay, a recessed frosted one-way observation window and padded security door, a soft overhead ceiling diffuser, and soft-padded institutional vinyl/canvas elastic wrist restraints, fully integrated with parametric chair armrest alignment (`FEAT-41`), elastic tethers/haptics (`FEAT-39`/`FEAT-40`), VR180/360 dome retraction, `SleepFadeOut`, PSE guardrails, and all opt-in conditioning modes.
- **Scope & Technical Tasks:**
  - **Environment Registry, Theme, Palette & Designation (`comply_director`, `comply_safety`, `comply_visuals`, `comply_app`):**
    - Register `ENV_PADDED_CELL = "padded_cell"` (`"Medical Padded Cell"`, `PADDED_CELL_TRIANGLE_BUDGET = 55_000`, `supports_dome_retraction: true`) in `BUILTIN_ENVIRONMENTS` (`comply_director/src/environment.rs`) and `EnvironmentRegistry` (`comply_visuals/src/environments.rs`), selectable via Intake Lobby environment cycler and `--env padded_cell`.
    - Add `quilted_vinyl_normal` and `quilted_vinyl_mr` (`256×256` seamless RAM-generated tufted diamond-stitch matte medical vinyl maps) to `ProceduralSurfaceTextures` and add `RestraintTheme::PaddedCellVinyl` (warm off-white / pale-putty padded vinyl, soft woven institutional canvas-sheathed elastic tethers, satin-aluminum flush reel hardware, calm sage-cyan / warm-amber status LEDs guarded via `apply_saturated_red_guard`) across `procedural_materials.rs`, `restraint_models.rs`, and `vr_hands.rs` (matching matte glove tint & `EntrainmentHeadsetRig` visor shell).
    - Add `VisualizerPalette::SoftSanctuary` (warm alabaster mist, tranquil muted sage, deep twilight slate-blue — glare-free for soft-wall acoustics) in `visualizer.rs` and wire Intake Lobby **"Match Chamber Theme"** to pair `padded_cell` with `SoftSanctuary` + `MantraBankPreset::CalmSurrender`.
    - Add `"RESIDENT 04"` to `SESSION_DESIGNATION_PRESETS` in `comply_safety/src/profile.rs` and default `SessionDesignationConfig::effective_for_environment("padded_cell")` to `"RESIDENT 04"` (strictly RAM-only; never serialized to `profile.toml`).
  - **Procedural Soft-Wall Architecture & Animated Diegetic Props (`comply_visuals/src/environments.rs`):**
    - **Retractable Diamond-Quilted Padded Cell Shell (`ChamberWallSegment`):** Batched floor-to-ceiling tufted padded vinyl wall panels with recessed corner seam strips, cushioned safety mat flooring, and a flush-beveled acrylic-shielded front recess framing the focal display—smoothly retracting when VR180/360 dome video is active.
    - **Institutional Padded Chair, Parametric Armrests & Soft Elastic Restraints:** Use `spawn_detailed_conditioning_chair`, `spawn_detailed_restraints` (`RestraintTheme::PaddedCellVinyl`), and `ctx.armrest_layout` (`FEAT-41`) so the cushioned vinyl chair, dynamically angled struts, armrest tether anchor reels, hand-mounted padded cuffs (`FEAT-39`), distance-proportional pull haptics (`FEAT-40`), and Active Resistance `ArmrestReleaseButton3d` align seamlessly.
    - **Flush-Mounted Observation Window & Padded Security Door:** Recessed one-way frosted polycarbonate observation slit with soft backlit depth glow and subtle occupancy indicator strip, plus a flush cushioned security door with magnetic-seal LED (no sharp protruding wall fixtures).
    - **Recessed Overhead Ceiling Diffuser & Quietness Telemetry (`animate_padded_cell`):** Softly twilight-dimmed recessed ceiling skylight panel + perimeter acoustic cove vents breathing smoothly (`<= 0.25 Hz`) with `breath_phase`, `ConditioningState.shader_depth`, and `FractionationState`, alongside a tiny flush wall stillness/quietness bar responding cleanly to `AudioTelemetry` and dimming smoothly to `#000000` OLED black during `SleepFadeOut`.
  - **Conditioning System Synergies (`comply_director`, `comply_visuals`):**
    - Add dedicated `padded_cell` text/prompt pools to `mind_drain.rs` (5-stage quiet-room stillness telemetry), `nod_compliance.rs` (`"NOD TO STAY SAFE AND QUIET"`, `"NOD TO LET THE SOFT WALLS HOLD YOU"`, `"NOD IF YOUR MIND IS COMPLETELY STILL"`), `cognitive_overload.rs` (dual peripheral mantras + breath-trough imprints `"QUIET"`, `"SAFE"`, `"SOFT"`, `"STILL"`, `"EMPTY"`, `"REST"`), `focus_lock.rs` (serene quiet-room re-focus banners), `unreliable_reality.rs` (quiet-room word-shift pairs), and `resistance.rs` (calm padded-cell override-denied messaging).
  - **Safety, Performance & 7-Chamber Audit (`comply_visuals`, `comply_app`):**
    - Enforce `<= 55,000` triangles, `<= 80` PCVR stereo draw calls, zero Bevy `B0004` hierarchy warnings, strict PSE luminance/contrast bounds, `#000000` OLED `SleepFadeOut`, and zero leaked entities on `EmergencyEjectEvent` / `AftercareRoom` / `IntakeLobby`.
    - Extend the PCVR stereo frame-budget, armrest alignment, and endurance audits in `crates/comply_app/tests/endurance_and_safety.rs` and `crates/comply_visuals/src/lib.rs` from 6 chambers to all 7 chambers.
- **Acceptance Criteria:**
  - `comply_director` & `comply_safety` tests verify `ENV_PADDED_CELL` resolution, cycling across all 7 built-in environments, RAM-only `"RESIDENT 04"` default designation, and dedicated padded-cell prompt/mantra pools.
  - `comply_visuals` tests verify `PaddedCellEnvironment` spawns within `<= 55,000` triangles and `<= 80` stereo draw calls with zero `B0004` warnings, animates ceiling diffuser / observation backlight / quietness bar with `ConditioningState` and `AudioTelemetry`, repositions parametric armrests & release button cleanly (`FEAT-41`), retracts chamber walls for dome playback, and reaches `#000000` OLED black on `SleepFadeOut`.
  - Full workspace test suite and 7-chamber PCVR stereo audit pass offline with zero compiler warnings.

---

### FEAT-44: Dog Cage (Pet Play) Conditioning Chamber — "Pet Play Kennel" (`kennel_cage`)
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-13`, `FEAT-20`, `FEAT-24`, `FEAT-25`, `FEAT-31`, `FEAT-33`, `FEAT-35`, `FEAT-36`, `FEAT-38`, `FEAT-39`, `FEAT-40`, `FEAT-41`, `FEAT-43`
- **Goal:** Add an 8th built-in conditioning environment — **"Pet Play Kennel"** (`kennel_cage`) — an atmospheric, cozy dog-cage / pet-play chamber featuring a powder-coated steel kennel enclosure with a cleanly framed unobstructed front display bay, a plush bolstered kennel floor bed surrounding a leather-and-brass reclining restraint chair with braided leash-cord elastic wrist tethers, warm twilight room ambiance beyond the bars, hanging brass ID tag, stainless water/treat bowls, and a warm-gold obedience progress indicator, fully integrated with parametric armrest alignment (`FEAT-41`), elastic tethers/haptics (`FEAT-39`/`FEAT-40`), VR180/360 dome retraction, `SleepFadeOut`, PSE guardrails, and all opt-in conditioning modes.
- **Scope & Technical Tasks:**
  - **Environment Registry, Theme, Palette, Mantra Bank & Designation (`comply_director`, `comply_safety`, `comply_visuals`, `comply_app`):**
    - Register `ENV_KENNEL_CAGE = "kennel_cage"` (`"Pet Play Kennel"`, `KENNEL_CAGE_TRIANGLE_BUDGET = 58_000`, `supports_dome_retraction: true`) in `BUILTIN_ENVIRONMENTS` (`comply_director/src/environment.rs`) and `EnvironmentRegistry` (`comply_visuals/src/environments.rs`), selectable via Intake Lobby environment cycler and `--env kennel_cage`.
    - Add `RestraintTheme::KennelLeatherBrass` (matte powder-coated charcoal steel, stitched warm cognac/espresso leather padding, antique brushed brass buckles & D-rings, braided nylon leash-cord elastic wrist tethers, and warm honey-amber / soft gold status LEDs guarded via `apply_saturated_red_guard`) across `procedural_materials.rs`, `restraint_models.rs`, and `vr_hands.rs` (matching matte dark-leather glove finish & brass-trimmed `EntrainmentHeadsetRig` visor shell).
    - Add `VisualizerPalette::WarmCollarAmber` (soft brass-gold, cozy warm amber, deep mahogany shadow) in `visualizer.rs`, add `MantraBankPreset::GoodPet` in `comply_director/src/sidecar_director.rs`, and wire Intake Lobby **"Match Chamber Theme"** to pair `kennel_cage` with `WarmCollarAmber` + `GoodPet`.
    - Add `"GOOD PUP"` to `SESSION_DESIGNATION_PRESETS` in `comply_safety/src/profile.rs` and default `SessionDesignationConfig::effective_for_environment("kennel_cage")` to `"GOOD PUP"` (strictly RAM-only; never serialized to `profile.toml`).
  - **Procedural Kennel Architecture & Animated Diegetic Props (`comply_visuals/src/environments.rs`):**
    - **Retractable Heavy-Duty Wire Kennel Cage & Outer Room (`ChamberWallSegment`):** Batched powder-coated steel corner posts, vertical/horizontal cage bars along left, right, rear, and ceiling—with a cleanly framed open viewing bay on the front face so the focal video/visualizer display stays 100% unobstructed—plus a brass slide-bolt side gate and a dimly lit warm outer training room beyond the bars. All cage & outer-room wall segments tagged `ChamberWallSegment` so they smoothly retract during VR180/360 dome video playback.
    - **Plush Bolstered Kennel Bed, Parametric Armrests & Leash-Cord Elastic Restraints:** Cushioned quilted kennel mat & corner bolster framing the reclining chair (`spawn_detailed_conditioning_chair`, `spawn_detailed_restraints` with `RestraintTheme::KennelLeatherBrass`, and `ctx.armrest_layout` from `FEAT-41`), pairing stitched leather wrist cuffs (`FEAT-39`), braided leash-cord elastic tethers with distance-proportional pull haptics (`FEAT-40`), and a brass-bezel Active Resistance `ArmrestReleaseButton3d`.
    - **Diegetic Pet-Play Props & Subtle Animation (`animate_kennel_cage`):**
      - Batched stainless-steel water & treat bowls on a recessed rubber tray in the front-left kennel corner.
      - Hanging brass bone/disc ID tag & collar hook mounted on the right cage post, swaying gently (`<= 0.25 Hz`) in sync with `breath_phase`.
      - Warm exterior overhead kennel lamp and a segmented warm-gold `"GOOD PUP"` training progress indicator strip outside the right rail that smoothly tracks `ConditioningState.normalized_progress` / `shader_depth` and `FractionationState`, respects PSE bounds, and dims smoothly to `#000000` OLED black during `SleepFadeOut`.
  - **Conditioning System Synergies (`comply_director`, `comply_visuals`):**
    - Add dedicated `kennel_cage` text/prompt pools to `mind_drain.rs` (5-stage cozy blank-head obedience telemetry), `nod_compliance.rs` (`"NOD LIKE A GOOD PUP TO CONFIRM"`, `"NOD TO STAY COZY IN YOUR KENNEL"`, `"NOD TO LET YOUR MIND GO BLANK"`), `cognitive_overload.rs` (dual peripheral mantras + breath-trough imprints `"GOOD"`, `"STAY"`, `"HEEL"`, `"CALM"`, `"OBEY"`, `"REST"`), `focus_lock.rs` (warm praise re-lock banners), `unreliable_reality.rs` (playful kennel word-shift pairs), and `resistance.rs` (playful/serene kennel override-denied banner copy).
  - **Safety, Performance & Full-Registry Chamber Audit (`comply_visuals`, `comply_app`):**
    - Enforce `<= 58,000` triangles, `<= 80` PCVR stereo draw calls, zero Bevy `B0004` hierarchy warnings, strict PSE luminance/contrast bounds, `#000000` OLED `SleepFadeOut`, and zero leaked entities on `EmergencyEjectEvent` / `AftercareRoom` / `IntakeLobby`.
    - Extend the PCVR stereo frame-budget, armrest alignment, and endurance audits (`crates/comply_app/tests/endurance_and_safety.rs` and `crates/comply_visuals/src/lib.rs`) to cover `kennel_cage` alongside all built-in chambers.
- **Acceptance Criteria:**
  - `comply_director` & `comply_safety` tests verify `ENV_KENNEL_CAGE` resolution, built-in environment cycling, `MantraBankPreset::GoodPet`, RAM-only `"GOOD PUP"` default designation, and dedicated kennel prompt/mantra pools.
  - `comply_visuals` tests verify `KennelCageEnvironment` spawns within `<= 58,000` triangles and `<= 80` stereo draw calls with zero `B0004` warnings, keeps the central focal display unobstructed, animates the swaying ID tag / warm lamp / progress strip with `ConditioningState` and `breath_phase`, repositions parametric armrests & release button cleanly (`FEAT-41`), retracts cage walls for dome playback, and reaches `#000000` OLED black on `SleepFadeOut`.
  - Full workspace test suite and PCVR stereo chamber audit pass offline with zero compiler warnings.

---

### FEAT-45: Opt-In Gaze Enforcement & Look-Away Punishment Feedback
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_dsp`, `crates/comply_media`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-04`, `FEAT-06`, `FEAT-12`, `FEAT-14`, `FEAT-19`, `FEAT-26`, `FEAT-32`, `FEAT-42`
- **Goal:** Add a strictly opt-in **Gaze Enforcement / Look-Away Punishment** negative-reinforcement mechanic that escalates bounded multi-sensory discomfort (audio muffling + directional friction tone, claustrophobic vignette + beacon contrast, coarse asymmetric VR controller haptics, optional separate media pause-on-look-away, and configurable Intiface pleasure-denial vs. aversive-pulse feedback) whenever the subject looks away from the focal video/spiral, then provides instant smooth relief the moment gaze returns—with zero cross-violation memory/escalation, zero forced OpenXR HMD rotation, strict PSE/hearing bounds, SleepFade auto-suppression, and `0ms` Safeword cutoff.
- **Scope & Technical Tasks:**
  - **Opt-In Config, Separate Sub-Toggles & CLI (`comply_safety`, `comply_visuals`, `comply_app`):**
    - Add `GazePunishmentMode` (`Off` [default], `Mild`, `Strict`), `pause_media_on_look_away: bool` (default `false` — independent toggle so users can enable or disable playback freeze separately from `Mild`/`Strict`), and `GazePunishmentIntifaceMode` (`PleasureDenial` [default], `AversivePulse`) to `SessionDefaults` (`#[serde(default)]` in `profile.toml`, backwards-compatible).
    - Add CLI overrides `--gaze-punishment <off|mild|strict>`, `--pause-on-look-away`, and `--gaze-punishment-intiface <denial|pulse>` in `comply_app`.
    - Expose clear, honest plain-language controls in the Intake Form (`Gaze Enforcement`, independent `Pause Media on Look-Away` checkbox, and `Intiface Look-Away Mode: Pleasure Denial / Aversive Pulses` selector) plus a 1-click **"Disable Gaze Enforcement"** kill switch in `PausedSafeOverlay`.
  - **Stateless-Per-Event Escalation Engine (`comply_director`):**
    - Add `GazePunishmentState` resource active strictly during `SessionState::ConditioningActive` when `gaze_punishment != Off`, `SafetyConfig.emergency_triggered == false`, and `LifecycleProgress.luminance_scale >= SLEEP_FADE_SUPPRESS_LUMINANCE` (works independently even when `ForcedFocusLockMode::Off` by reading calibrated off-axis gaze angle from `GazeCaptureState` / focal anchor direction).
    - Implement a clean, memoryless per-look-away curve (explicitly **no** escalation or penalty memory across repeated violations):
      - **`0.0s – 0.8s` Grace Window:** Subtle directional chevron only; `punishment_level == 0.0` so blinks and brief micro-shifts are never punished.
      - **`0.8s – 3.5s` Escalation Ramp (`punishment_level: 0.0 → 1.0`):** Smoothly scales negative feedback with off-target duration and angular drift (`Mild` caps peak intensity around `0.60`; `Strict` reaches `1.0`).
      - **`> 3.5s` Bounded Hold:** Sustains peak bounded correction until gaze re-enters the focal cone.
      - **Instant Relief (`~180ms` decay):** The exact frame gaze returns inside the focal cone, `punishment_level` drops cleanly to `0.0`, timers reset completely, and a brief `relief_pulse` emits a calm relief confirmation.
    - When `pause_media_on_look_away == true`, set `media_pause_hold = true` once off-target duration exceeds `1.5s` (sending pause/resume cleanly to `comply_media` without clobbering user-initiated `PausedSafeOverlay` state), resuming immediately when gaze returns.
  - **Audio Muffling & Directional Friction Tone (`comply_dsp`):**
    - Extend `ChamberAudioMixer` (zero audio-thread heap allocations) with a smooth look-away low-pass muffle control (`18 kHz → 450 Hz`) / clarity ducking tied to `punishment_level`, plus a mildly grating **detuned electrical hum + band-limited static friction bus** hard-capped at hearing-safe `<= -14 dB` and spatially panned toward the side the subject looked away to (`directional_pan`), fading cleanly to silence within `<= 150ms` on gaze return, Pause, SleepFade, or `EmergencyEjectEvent`.
  - **Claustrophobic Visual Vignette & Chamber-Aware Admonishment Banners (`comply_visuals`):**
    - Feed `GazePunishmentState.punishment_level` into `ChamberVignetteSettings` (`chamber_vignette.wgsl`) to tighten the iris shutter (up to `0.92`), boost directional return chevrons, cool/dim peripheral chamber lighting, and apply mild non-strobing peripheral frost/grain while keeping the central focal screen bright and inviting—strictly `<= 1.0 Hz` smooth ramps filtered through `pse_limiter.wgsl` and `apply_saturated_red_guard`. Never forcibly rotate an OpenXR HMD camera.
    - Display a non-blocking diegetic admonishment banner while `punishment_level > 0.15` tailored to all built-in chambers (`clinical_chamber`, `retro_crt_lab`, `monolith_void`, `dollhouse_salon`, `drone_hive`, `medical_suite`, `padded_cell`, `kennel_cage`) and immediately hidden when gaze returns or on Pause/Sleep/Safeword.
  - **Coarse Asymmetric VR Controller Haptics & Configurable Intiface Modes (`comply_haptics`):**
    - Add `HapticSource::GazePunishment` targeting OpenXR controllers with a coarse, jagged high-frequency correction burst (`180–240 Hz`, choppy burst modulation, amplitude ramping `0.35 → 0.95` scaled by `SessionDefaults.haptic_gain`) weighted heavily onto the controller on the side the subject turned away toward—halting cleanly on the exact frame gaze re-locks.
    - Route `IntifaceHapticSink` (when `IntifaceConfig.enabled`) strictly according to `GazePunishmentIntifaceMode`:
      - **`PleasureDenial`:** Immediately drops external device output to `0.0` while looking away (`punishment_level > 0.0`) and restores soothing playback output after `>= 1.5s` of steady center gaze.
      - **`AversivePulse`:** Emits choppy start-stop correction pulses strictly clamped `<= IntifaceConfig.max_intensity_cap` until gaze returns.
    - Enforce `0ms` Safeword (`StopAllDevices`), Pause, Awakening, and SleepFade cutoff.
- **Acceptance Criteria:**
  - `comply_safety` & `comply_app` unit tests verify `GazePunishmentMode::Off`, `pause_media_on_look_away: false`, and `GazePunishmentIntifaceMode::PleasureDenial` defaults, `profile.toml` round-trip, and CLI flag parsing.
  - `comply_director` tests verify the `0.8s` grace window, smooth `0.8s–3.5s` ramp, instant reset on return to center with zero cross-violation escalation/memory, independent `pause_media_on_look_away` trigger & resume without colliding with `PausedSafeOverlay`, and immediate `0ms` suppression on `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, and `EmergencyEjectEvent`.
  - `comply_dsp`, `comply_haptics`, and `comply_visuals` tests verify `<= -14 dB` zero-allocation directional friction audio with `<= 150ms` emergency fade, coarse asymmetric OpenXR controller haptics, both `PleasureDenial` and `AversivePulse` Intiface modes (strictly capped by `max_intensity_cap`), PSE-safe vignette/banner behavior with zero forced OpenXR HMD rotation, and passing full workspace tests + PCVR stereo audit with zero compiler warnings.

---

### FEAT-46: Media-Free Open-Ended Session Mode ("Pure Chamber / Visualizer-Only")
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_media`, `crates/comply_dsp`, `crates/comply_director`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-03`, `FEAT-05`, `FEAT-12`, `FEAT-15`, `FEAT-18`, `FEAT-19`, `FEAT-42`
- **Goal:** Allow subjects to launch and run an open-ended conditioning or meditation session **without attaching any audio or video file**, relying entirely on their configured chamber environment, procedural focal visualizers, text mantras (`UserMantraBank`), ambient synth/hum/binaural beds, opt-in conditioning modules, and optional haptics/Intiface breathing waves—remaining peacefully in session indefinitely until the subject chooses to exit via the **hardware Safeword** (or Meta-Pause).
- **Scope & Technical Tasks:**
  - **Optional Media & Clear-Selection Flow in Intake Form (`comply_visuals`, `comply_app`):**
    - Remove the hard requirement blocking `IntakeButtonAction::ConfirmConsentAndStart` when `LocalFileBrowserState.selected_file` is `None`.
    - Add a **"Clear / No Media (Open-Ended)"** control in Section I of the Intake Form so subjects can easily switch between BYOM playback and media-free mode (even if a file was previously selected or preloaded).
    - Update `ChecklistMediaStatus`, `SelectedFile`, `StartButtonLabel`, and `StatusLine` to clearly distinguish:
      - Attached file: `[X] Media Attached: <filename>` → `"Confirm Consent & Begin Session"`
      - No file: `[X] Open-Ended Mode (No Media — Visuals, Mantras & Chamber Synth; Exit via Safeword)` → `"Confirm Consent & Begin Open-Ended Session"`
    - Add a `--no-media` CLI flag in `comply_app` that clears any remembered/preloaded media path on launch.
  - **Clean Media & Sidecar Unload (`comply_media`, `comply_director`):**
    - Add an explicit media/sidecar unload path (`UnloadMediaCommand` or `MediaTransportCommand::Unload`) triggered when starting a media-free session so prior sessions never leak stale video frames, lingering PCM audio, or leftover `.comply.toml`/`.srt` cues into the new run.
    - Ensure `MediaClock` stays cleanly idle (`duration_secs == None`, zero spurious `MediaPlaybackEndedEvent` emissions) and `AudioOutputProcessor` keeps mixing `AuxAudioSource` (`ChamberAudioMixer` chamber hum, Pink/Brown noise beds, Alpha/Theta binaural beats, SFX, and friction bus) while primary playback is idle, with `aux_emergency_muted` reset cleanly on session start and bounded by `SafetyConfig.master_volume_cap`.
  - **Open-Ended Pacing & Director Module Compatibility (`comply_director`, `comply_haptics`):**
    - Add a RAM-only `SessionMediaMode` (`AttachedMedia` vs. `OpenEndedNoMedia`) flag on `ConditioningState` (or a dedicated lightweight director resource) set on session entry.
    - In `OpenEndedNoMedia`, advance smoothly through `Induction` → `Deepening` → `Peak` on elapsed time + stillness/gaze focus, then **hold indefinitely in `Peak`** without ever auto-entering `Transition`, auto-ending, or triggering `update_sleep_pre_end_fade`.
    - Guarantee `UserMantraBank` fallback mantras advance continuously on `fallback_elapsed_secs` (never gated on `PlaybackState::Playing`), and verify all opt-in modules (`ForcedFocusLock`, `MindDrain`, `Fractionation`, `NodCompliance`, `CognitiveOverload` breath imprints & stereo drift, `UnreliableReality`, `ElasticRestraint`, `GazePunishment` with `pause_media_on_look_away` safely no-op, `EntrainmentHeadset`, and Intiface `BreathingWave` / `AudioAndBreath` breath tide) run smoothly with silent `AudioTelemetry`.
  - **Procedural Visualizer Vitality, HUD & Exit UX (`comply_visuals`):**
    - Ensure `enter_conditioning_visualizer_view` always spawns the user's configured procedural `FocalVisualizerSurface` (or CRT oscilloscope) when no media is loaded, and verify every `VisualizerMode` maintains smooth, breathing- and depth-driven motion when `AudioTelemetry` is silent (`rms_total == 0.0`).
    - Update `ConditioningHud` in `OpenEndedNoMedia` to display `OPEN-ENDED SESSION — EXIT VIA SAFEWORD` alongside elapsed time (still honoring 60s stillness auto-declutter).
    - Keep the **hardware Safeword** (Hold Both Menu + Triggers / Double-Tap `[Esc]`) as the primary `0ms` exit into `EmergencySafeRoom`, and expose an optional **"Begin Aftercare Awakening"** action inside `PausedSafeOverlay` alongside **"Return to Lobby [L]"** so open-ended users who prefer a warm wake-up ramp can trigger `AwakeningSequence` on demand.
- **Acceptance Criteria:**
  - `comply_visuals` tests verify starting a session from `IntakeLobby` with `selected_file == None` succeeds, clears any previously attached media via the UI button, spawns the configured procedural visualizer (never a stale video surface), and keeps Tier 3 PSE acknowledgement gating intact.
  - `comply_media` & `comply_dsp` tests verify unloading media leaves `MediaClock` idle with zero `MediaPlaybackEndedEvent` emissions while `ChamberAudioMixer` (hum, noise bed, binaural beats, SFX) continues rendering cleanly through `AudioOutputProcessor` and still obeys `<= 150ms` emergency fade.
  - `comply_director` tests verify `OpenEndedNoMedia` progresses `Induction → Deepening → Peak` and holds in `Peak` past `FALLBACK_ARC_DURATION_SECS` without auto-transitioning or triggering `SleepFadeOut`, drives `UserMantraBank` continuously without media playback, and exits cleanly in `0ms` on `EmergencyEjectEvent` or on demand into `AwakeningSequence` / `IntakeLobby` from `PausedSafeOverlay`.
  - Full workspace test suite (including PCVR stereo audit) and `comply_app` build pass with zero compiler warnings.

---

## Milestone 5: Web Desktop Port (WASM / WebGPU & WebGL2)

### FEAT-47: WebAssembly Desktop Build, `localStorage` Profile, Web Audio Synth & Open-Ended MVP
- **Milestone:** M5 — Web Desktop Port
- **Target Crates:** Workspace root, `web/` static shell, `crates/comply_safety`, `crates/comply_media`, `crates/comply_dsp`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-01`, `FEAT-03`, `FEAT-05`, `FEAT-12`, `FEAT-42`, `FEAT-46`
- **Goal:** Compile and boot desktop mode of **COMPLY // VR** on `wasm32-unknown-unknown` (WebGPU primary with WebGL2 fallback) as a 100% static, zero-backend web application—delivering full playable **Open-Ended Mode (`FEAT-46`)** across all 8 chambers, procedural visualizers, `UserMantraBank`, Web Audio chamber ambience/binaural synth, `localStorage` profile persistence, and browser-hardened Safeword safety.
- **Scope & Technical Tasks:**
  - **WASM Build Pipeline & Static Shell (Workspace root, `web/`, `comply_app`):**
    - Add a `web` feature flag across crates disabling native-only deps (`openxr`, `video-ffmpeg`, native `cpal`, `directories`, `clap` CLI) and add a `[profile.wasm-release]` (`opt-level = "z"`, `lto = true`, `codegen-units = 1`).
    - Scaffold `web/index.html`, minimal full-viewport CSS, and `Trunk.toml` targeting `<canvas id="comply-canvas">` with `fit_canvas_to_parent: true` and `prevent_default_event_handling: true` (suppresses `Space` page scroll and right-click context menu during mouse-look).
    - Replace `clap` on `wasm32` with URL query parameter parsing (`window.location.search`, e.g. `?env=clinical_chamber&no_media=1&gaze_punishment=mild`) feeding `LaunchConfig`.
    - Replace all `std::time::Instant::now()` calls (`comply_haptics`, `comply_dsp`) with `web_time::Instant`, and gate native `std::thread::Builder` workers cleanly so `wasm32` compiles with zero thread panics (no COOP/COEP `SharedArrayBuffer` required).
  - **Local Browser Profile Storage (`comply_safety`):**
    - Implement a `#[cfg(target_arch = "wasm32")]` persistence path in `profile.rs` storing the exact `profile.toml` TOML string in `window.localStorage` (preserving `StrictSafe` default, RAM-only `SessionDesignationConfig`, and zero persisted media paths).
  - **Web Audio Output Bridge for Chamber Synth & SFX (`comply_media`, `comply_dsp`):**
    - Implement a `#[cfg(target_arch = "wasm32")]` Web Audio API backend (`AudioContext` + `AudioWorkletNode`) pulling 48 kHz stereo buffers from `AudioOutputProcessor` / `ChamberAudioMixer` (room hum, Pink/Brown noise, Alpha/Theta binaural carriers, mechanical SFX, FEAT-45 directional friction bus, and `<= 150ms` emergency fade).
    - Unlock/resume `AudioContext` strictly on the user's click gesture (`ConfirmConsentAndStart` / UI interaction) to satisfy browser autoplay rules, and handle tab-visibility throttling cleanly.
  - **Browser-Hardened Safeword & Shader Alignment (`comply_safety`, `comply_visuals`):**
    - Because browsers intercept the first `[Esc]` key press to exit Fullscreen / Pointer Lock, keep double-tap `[Esc]` AND add a non-intercepted Web Safeword chord (`Shift+Backspace` / double-tap `Backspace`) plus an always-reachable out-of-fiction emergency eject button/hot-zone documented in the Intake Form.
    - Audit all 7 WGSL shaders and `ShaderType` uniform structs (`HypnoVisualizerUniform`, `CrtOscilloscopeUniform`, `ChamberVignetteSettings`, `PseLimiterSettings`, `PhoticVisorSettings`, `SbsCompositorUniform`, `YuvVideoUniform`) for strict 16-byte `std140` alignment and WebGL2-compatible render targets (`pse_limiter` 16×16 history pass, `sbs_compositor`).
- **Acceptance Criteria:**
  - `cargo check --target wasm32-unknown-unknown --no-default-features --features desktop,web` passes across the workspace with zero warnings, and `trunk build --release` emits a clean static bundle.
  - Loading the static bundle in Chromium/Firefox desktop renders the Intake Form, persists preferences in `localStorage` across reloads, unlocks Web Audio cleanly on Start, runs Open-Ended Mode across all 8 chambers at 60 FPS with `pse_limiter.wgsl` active, and ejects to `EmergencySafeRoom` in 1 frame with `<= 150ms` audio silence via both `[Shift+Backspace]` and the on-screen Safeword button.
  - All existing native desktop tests continue passing unchanged (`0` regressions).

---

### FEAT-48: Browser BYOM Local Audio Playback, Main-Thread FFT Telemetry & Manual Sidecar Attachment
- **Milestone:** M5 — Web Desktop Port
- **Target Crates:** `crates/comply_media`, `crates/comply_dsp`, `crates/comply_visuals`
- **Depends On:** `FEAT-47`
- **Goal:** Enable 100% private, client-side Bring-Your-Own-Media audio playback (`mp3`, `wav`, `ogg`, `flac`, `m4a`, `aac`) in the web desktop port—with local file selection/drag-and-drop, real-time FFT audio-reactive shaders & speech ducking without `SharedArrayBuffer`, FEAT-45 low-pass voice muffling, and manual `.comply.toml` / `.srt` / `.lrc` sidecar attachment.
- **Scope & Technical Tasks:**
  - **Browser File Picker & Drag-and-Drop (`comply_visuals`):**
    - Replace the OS directory ledger (`std::fs::read_dir` / `UserDirs`) on `wasm32` in `file_browser.rs` & `intake_lobby.rs` with `rfd::AsyncFileDialog` (`<input type="file">`) and HTML5 `<canvas>` drag-and-drop.
    - Add an explicit **"Attach Sidecar (.comply.toml / .srt / .lrc)"** button (and multi-file drop parsing) since browser security forbids scanning sibling files on disk; keep `Clear / No Media (Open-Ended)` working identically.
  - **Client-Side Audio Decoding & Playback (`comply_media`):**
    - Decode user-selected local audio bytes entirely in-browser (never uploaded) via `AudioContext.decodeAudioData()` (or chunked pure-Rust `symphonia` over `Cursor<Vec<u8>>` for formats like FLAC if needed), feeding decoded stereo 48 kHz PCM into `AudioOutputProcessor` / `MediaClock` so `Play`, `Pause`, `SeekSecs`, `Unload`, `MediaPlaybackEndedEvent`, `-6 dB` speech ducking, whispered echoes (`FEAT-30`/`FEAT-36`), and FEAT-45 `18 kHz → 450 Hz` voice muffling all work identically to native.
  - **Threadless Real-Time FFT Telemetry (`comply_dsp`):**
    - On `wasm32`, replace `DspWorkerHandle`'s OS thread with a budgeted per-frame drain inside `ComplySet::MediaSync` running `AudioSpectrumAnalyzer` (`realfft` 1024-pt FFT, `< 0.15ms`/frame) directly from `DspAudioTap` (or `AnalyserNode` fallback), publishing `AudioTelemetry` cleanly with zero main-thread stalls.
- **Acceptance Criteria:**
  - Users can pick or drop a local `.mp3`/`.wav`/`.ogg`/`.m4a` plus an optional `.comply.toml`/`.srt`/`.lrc` sidecar in the browser Intake Form and play a full session with synced audio-reactive visualizers, `-6 dB` hum ducking, sidecar mantras/cues, FEAT-45 look-away muffling, and natural `Aftercare` / `SleepFade` completion.
  - Zero network requests occur when loading or playing local media/sidecars (verified in browser DevTools Network tab).
  - Unit tests cover in-memory sidecar parsing, main-thread `AudioSpectrumAnalyzer` drain, and clean `Unload` / `<= 150ms` safeword fade.

---

### FEAT-49: Browser Local Video Projection (Flat / VR180 / VR360) via `HtmlVideoElement` & GPU Texture Upload
- **Milestone:** M5 — Web Desktop Port
- **Target Crates:** `crates/comply_media`, `crates/comply_visuals`
- **Depends On:** `FEAT-48`
- **Goal:** Support hardware-accelerated local video playback (`mp4`, `webm`, `mov`) in the web desktop port without `ffmpeg-next`, rendering Flat, Curved Monolith, VR180 SBS/TB, and VR360 Mono/SBS/TB projections with synced Web Audio, 8-zone reactive chamber lighting, and clean memory release on unload or safeword eject.
- **Scope & Technical Tasks:**
  - **Local `HtmlVideoElement` Engine (`comply_media`):**
    - On `wasm32`, back video files with a hidden off-DOM `HtmlVideoElement` bound to `URL.createObjectURL(file)` (`playsinline`, `preload = "auto"`), syncing `play()`, `pause()`, `currentTime` seeks, `duration`, and `ended` events directly with `MediaClock` and `MediaPlaybackEndedEvent`.
    - Pipe video audio through `AudioContext.createMediaElementSource(video)` → Web Audio `BiquadFilterNode` (FEAT-45 `18 kHz → 450 Hz` muffle) → `GainNode` (master safety volume cap + `<= 150ms` safeword fade) + `AnalyserNode`/worklet tap feeding `AudioTelemetry` and `ChamberAudioMixer`.
    - Strictly call `URL.revokeObjectURL(...)` and clear `video.src` on `MediaTransportCommand::Unload`, `Stop`, `EmergencyEjectEvent`, or loading a new file so zero blob memory leaks across sessions.
  - **Direct GPU Video Texture Upload & Border Sampling (`comply_visuals`):**
    - Add a `#[cfg(target_arch = "wasm32")]` RGBA video material path (reusing existing `video_projection.rs` Flat/Curved/VR180/VR360 meshes and stereo UV eye-splitting) updated per decoded video frame (`requestVideoFrameCallback` or `currentTime` change) via `wgpu::Queue::copy_external_image_to_texture` (WebGPU) / `texImage2D` (WebGL2).
    - Sample 8-zone peripheral video border colors via a tiny downscaled `16×16` offscreen `<canvas>` readback (rate-limited to `<= 15 Hz`) to drive `ReactiveChamberLight` rib accents smoothly without stalling the main render loop.
- **Acceptance Criteria:**
  - Dropping or selecting a local `.mp4`/`.webm` video (including filename-detected `_180_SBS` / `_360_TB` projections) plays smoothly in-chamber at 60 FPS with audio/video sync, stereo projection overrides, and 8-zone reactive lighting.
  - Triggering Safeword or `Unload` immediately halts video & audio within `<= 150ms`, revokes the `ObjectURL`, and cleanly restores the procedural visualizer for subsequent open-ended runs.

---

### FEAT-50: Web External Hardware Bridges — Browser Intiface Central (`WebSocket`) & RAM-Only Web Mic Breath Sync
- **Milestone:** M5 — Web Desktop Port
- **Target Crates:** `crates/comply_haptics`, `crates/comply_dsp`, `crates/comply_visuals`
- **Depends On:** `FEAT-47`
- **Goal:** Achieve full feature parity with native desktop mode for optional external hardware by porting Intiface Central (Buttplug v3) over `web_sys::WebSocket` and opt-in local Mic Breath Sync over Web `getUserMedia` + `AudioWorklet`, preserving `0ms` Safeword cutoff and 100% RAM-only privacy.
- **Scope & Technical Tasks:**
  - **Browser WebSocket Intiface Bridge (`comply_haptics`):**
    - Implement a `#[cfg(target_arch = "wasm32")]` transport behind `IntifaceBridgeHandle` using `web_sys::WebSocket` callbacks (`onopen`, `onmessage`, `onclose`, `onerror`) polled lock-free on the Bevy `Update` loop—reusing 100% of `buttplug.rs` protocol encoding/parsing, loopback endpoint validation (`ws://127.0.0.1:12345`), `<= 20 Hz` BLE throttling, slew-rate clamping, FEAT-45 `PleasureDenial` / `AversivePulse`, and `0ms` `StopAllDevices` preemption.
    - Surface clear, honest browser compatibility guidance in Intake Form Section V regarding loopback `ws://127.0.0.1` from `https://` (supported on Chromium/Firefox; blocked by Safari mixed-content policy unless hosted locally over HTTP).
  - **RAM-Only Browser Mic Breath Sync (`comply_dsp`, `comply_visuals`):**
    - On `wasm32`, replace `cpal` input capture in `mic_breath.rs` with `navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } })` → `MediaStreamAudioSourceNode` → `AudioWorklet` streaming mono frames into `BreathEnvelopeProcessor`.
    - Never request microphone permission until the user explicitly toggles Mic Breath Sync On; on Safeword eject, toggle-off, or session exit, immediately call `track.stop()` on every `MediaStreamTrack` so the browser's active-microphone indicator extinguishes immediately.
- **Acceptance Criteria:**
  - Connecting the web app in Chromium/Firefox to a local Intiface Central server (`ws://127.0.0.1:12345`) discovers devices, fires Test Pulse, drives continuous conditioning & FEAT-45 `PleasureDenial`/`AversivePulse` strictly `<= max_intensity_cap`, and sends `StopAllDevices` immediately on Safeword/Pause/Exit.
  - Enabling Mic Breath Sync in the browser prompts for mic permission only on opt-in, synchronizes `ConditioningState.breath_phase`, transmits zero audio over the network, and releases the browser mic hardware indicator immediately upon toggle-off or Safeword eject.

---

## Milestone 6: Native Platform Backends

### FEAT-51: Native Windows Media Foundation Video & Audio Playback Backend (Zero-FFmpeg Windows Build)
- **Milestone:** M6 — Native Platform Backends
- **Target Crates:** Workspace root (`Cargo.toml`), `crates/comply_media`, `crates/comply_app`, `crates/comply_visuals`
- **Depends On:** `FEAT-06`, `FEAT-11`, `FEAT-12`, `FEAT-42`
- **Goal:** Provide a zero-external-dependency native Windows video & container-audio playback backend built on **Microsoft Media Foundation (`IMFSourceReader`)** so Windows desktop and PCVR builds play local video files (`mp4`, `mov`, `m4v`, `wmv`, plus `mkv`/`webm`/`hevc`/`av1` when OS codec extensions are installed) with hardware-accelerated decoding directly into the existing NV12 GPU shader & 48 kHz stereo PCM audio pipeline—eliminating the requirement to link `ffmpeg-next` or ship/install `ffmpeg.exe` & `ffprobe.exe` on Windows.
- **Scope & Technical Tasks:**
  - **Windows Cargo Feature & Backend Selection (`Cargo.toml`, `crates/comply_media/Cargo.toml`, `crates/comply_app/Cargo.toml`, `crates/comply_app/src/cli.rs`):**
    - Add a Windows-only dependency on the official `windows` crate (`[target.'cfg(target_os = "windows")'.dependencies]`) enabling `Win32_Media_MediaFoundation`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, and `Win32_Foundation`, gated behind a `video-windows-mf` feature in `comply_media` and `comply_app` (default-enabled on Windows targets so default `cargo build` on Windows needs zero local FFmpeg binaries, while remaining a clean no-op on Linux/macOS/WASM).
    - Define a `VideoBackendPreference` enum (`Auto`, `WindowsMf`, `Ffmpeg`, `FfmpegCli`) and expose `--video-backend <auto|mf|ffmpeg|ffmpeg-cli>` in `LaunchConfig` (`crates/comply_app/src/cli.rs`) passed into `ComplyMediaPlugin`.
    - Establish deterministic Windows `Auto` resolution inside `VideoDecoderWorker`:
      1. Use `ffmpeg-next` if compiled with `--features video-ffmpeg` (or explicitly selected via `--video-backend ffmpeg`).
      2. Otherwise, open the file with **Windows Media Foundation (`IMFSourceReader`)** first (zero external dependencies).
      3. If Media Foundation rejects an unsupported container/codec (e.g., an MKV/VP9/Opus file without Windows Store extensions installed) and local `ffmpeg`/`ffprobe` binaries are available on `PATH` or colocated next to the executable, fall back automatically to the existing FFmpeg CLI pipe; otherwise return a clear, actionable `MediaSessionHandle.last_error` message.
  - **Media Foundation `IMFSourceReader` Worker (`crates/comply_media/src/video_mf.rs`, `video_decoder.rs`):**
    - Initialize COM (`CoInitializeEx(COINIT_MULTITHREADED)`) and `MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)` strictly on the `comply-video-decoder` background thread via an RAII drop guard (`MFShutdown` + `CoUninitialize`) so Bevy's main UI/render thread COM apartment is never disturbed.
    - Configure `MFCreateSourceReaderFromURL` with `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING = 1` (built-in NV12 conversion) and `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = 1` (DXVA hardware decode where supported, with automatic software fallback).
    - Configure `MF_SOURCE_READER_FIRST_VIDEO_STREAM` to output `MFVideoFormat_NV12`:
      - Query negotiated `MF_MT_FRAME_SIZE`, `MF_MT_DEFAULT_STRIDE` (handling negative/bottom-up strides, `IMF2DBuffer::Lock2D`, and `IMFMediaBuffer::Lock` fallback), `MF_MT_VIDEO_NOMINAL_RANGE` → `VideoColorRange::LimitedBt709` / `FullBt709`, and container `MF_PD_DURATION` (100-nanosecond ticks → seconds).
      - Pack decoded NV12 planes via `Nv12Frame::from_nv12_strided` with `pts_secs = timestamp_100ns / 10_000_000.0` directly into `BoundedVideoFrameQueue` so existing `yuv_video.wgsl`, Flat/Curved/VR180/VR360 projections, and `sample_nv12_border_palette` 8-zone reactive lighting work unchanged.
    - Configure `MF_SOURCE_READER_FIRST_AUDIO_STREAM` (optional for silent videos) to output `MFAudioFormat_Float` (32-bit IEEE float PCM):
      - Read negotiated channel count and sample rate, downmix/upmix mono or surround channels cleanly to stereo, resample through the existing `StereoResampler` into 48 kHz stereo `HeapProd<f32>` (`PCM_RING_CAPACITY_SAMPLES`), and swap into `AudioOutputProcessor` via `control.swap_pcm_consumer(...)` so `MediaClock`, `DspAudioTap`, `-6 dB` speech ducking, whispered echoes, FEAT-45 low-pass voice muffling, and `<= 150ms` Safeword fade all work identically to FFmpeg.
    - Handle `MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED` mid-stream format renegotiation, `MF_SOURCE_READERF_STREAMTICK`, and independent audio/video `MF_SOURCE_READERF_ENDOFSTREAM` (emitting silent clock-pacing frames for video-only containers).
    - Implement `VideoDecoderCommand::Seek { target_secs, generation }` via `IMFSourceReader::SetCurrentPosition` (100-ns `PROPVARIANT`), flushing `BoundedVideoFrameQueue` and swapping a fresh PCM ring buffer to maintain `<= AV_SYNC_TOLERANCE_SECS` (`20ms`) A/V sync.
    - Immediately release/drop the `IMFSourceReader` on `VideoDecoderCommand::Stop`, `MediaTransportCommand::Unload`, and `EmergencyEjectEvent` so OS file locks are freed promptly and emergency audio silence completes in `<= 150ms`.
  - **Container Extensions, Diagnostics & Intake Form Feedback (`crates/comply_media/src/lib.rs`, `crates/comply_visuals`):**
    - Expand `SUPPORTED_VIDEO_EXTENSIONS` to include Windows-friendly video extensions (`mp4`, `m4v`, `mkv`, `webm`, `mov`, `wmv`).
    - Log active video backend capability (`video_windows_mf`, `video_ffmpeg`, `backend_preference`) in `ComplyMediaPlugin::build` and update Intake Form error/status messaging so Windows users see which backend is active and never receive stale "Install FFmpeg" prompts when Media Foundation handles playback natively.
- **Acceptance Criteria:**
  - `cargo check --workspace` and `cargo build -p comply_app` succeed on Windows with default features (zero `ffmpeg-next` C library dependency and zero `ffmpeg.exe`/`ffprobe.exe` on `PATH`), and non-Windows targets continue compiling cleanly with zero warnings.
  - A Windows integration test (`#[cfg(all(target_os = "windows", feature = "video-windows-mf"))]`) opens a local MP4 video using `VideoBackendPreference::WindowsMf` without invoking `ffmpeg.exe` or `ffprobe.exe`, verifying decoded NV12 frame delivery, 48 kHz stereo PCM audio output through `AudioOutputProcessor`, `MediaClock` advancement, `Seek` recovery within `AV_SYNC_TOLERANCE_SECS`, natural `MediaPlaybackEndedEvent` emission at EOF, and prompt file-handle release + `<= 150ms` silence on `Stop`/`Unload`/Safeword eject.
  - Unit tests verify `VideoBackendPreference` CLI parsing (`--video-backend`), fallback behavior when Media Foundation reports an unsupported container/codec, and zero regressions across the existing workspace test suite (including PCVR stereo audit).

---

### FEAT-52: Opt-In "Painful" (Harsh Sensory Aversion) Look-Away Punishment Mode
- **Milestone:** M4 — Content & Embodiment
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_dsp`, `crates/comply_media`, `crates/comply_haptics`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-45`
- **Goal:** Add an explicit, session-scoped **"Painful" (`GazePunishmentMode::Painful`)** tier to the `FEAT-45` Gaze Enforcement system designed to deliver genuinely unpleasant, hard-to-ignore multi-sensory negative reinforcement whenever the subject looks away from the focal video/spiral—pairing harsh psychoacoustic dissonance in the `1.8–3.6 kHz` sensitivity band, stark peripheral glare and tunnel collapse, jarring staccato max-cap haptics and Intiface bursts, and deep comfort starvation with instantaneous physical relief when gaze returns—while strictly preserving hearing-safe SPL caps, PSE seizure prevention, zero forced OpenXR HMD rotation, zero cross-violation memory/escalation, user hardware intensity caps, `SleepFadeOut` suppression, and `0ms` Safeword cutoff.
- **Scope & Technical Tasks:**
  - **Session-Scoped Opt-In Mode, Explicit Consent Gate & CLI (`comply_safety`, `comply_visuals`, `comply_app`):**
    - Extend `GazePunishmentMode` with `Painful` (`Off` [default] → `Mild` → `Strict` → `Painful`) and add `--gaze-punishment painful` in `crates/comply_app/src/cli.rs`.
    - Enforce a session-scoped arming guard: persist `Off`/`Mild`/`Strict` normally in `profile.toml`, but NEVER silently auto-arm `Painful` from disk across cold launches (reset persisted `Painful` to `Strict` or `Off` on load unless explicitly confirmed for the active session).
    - Require a dedicated plain-language opt-in acknowledgment toggle in the Intake Form (`Section IV` / `Section VI`) explicitly warning about harsh dissonant `1.8–3.6 kHz` audio, harsh peripheral glare, and abrupt max-cap haptics/Intiface bursts, with a clear reminder to set `IntifaceConfig.max_intensity_cap` conservatively for external hardware (especially high-output or e-stim-capable devices).
    - Keep the independent `pause_media_on_look_away` toggle, `GazePunishmentIntifaceMode` (`PleasureDenial` / `AversivePulse`) selector, and 1-click **"Disable Gaze Enforcement"** kill switch in `PausedSafeOverlay` fully wired.
  - **Aggressive Memoryless Look-Away Curve (`comply_director`):**
    - Tighten gaze-enforcement parameters exclusively when `mode == GazePunishmentMode::Painful`:
      - **Tighter Focal Cone (`14.0°`):** Stricter off-axis tolerance compared to `18.0°` in `Mild`/`Strict`.
      - **Short Grace Window (`0.35s`):** Still allows natural blinks without false positives, while triggering feedback almost immediately on deliberate glances away.
      - **Steep Ramp (`0.35s – 1.40s`):** Drives `punishment_level: 0.0 → 1.0` rapidly with `harsh_aversion_active = true`, then holds until gaze re-enters the focal cone.
      - **Faster Independent Media Freeze (`0.75s`):** When `pause_media_on_look_away == true`, freezes primary media after `0.75s` off-target (vs. `1.5s`), resuming smoothly when gaze returns.
      - **Stark Instant Relief (`<= 120ms` decay):** The exact frame gaze re-locks inside center, harsh audio, controller hammers, Intiface bursts, and glare drop cleanly back to baseline with zero cross-violation escalation or persistent penalty memory.
  - **Harsh Psychoacoustic Aversion Audio & Comfort Starvation (`comply_dsp`, `comply_media`):**
    - Extend `ChamberAudioMixer` (zero audio-thread heap allocations across both native `cpal` and Web Audio `AudioWorklet`) with a dedicated `gaze_harsh_aversion` bus mode:
      - Synthesize a dissonant tritone / minor-second metallic cluster (`2180 Hz` + `2315 Hz` + `3090 Hz` targeting the peak human ear-canal resonance band) amplitude-modulated with jagged `~32 Hz` roughness plus gritty high-mid band-limited static crackle (`1.2–4.2 kHz`), aggressively hard-panned toward `directional_pan` into the straying ear.
      - Enforce a hard, non-bypassable hearing-safe ceiling (`GAZE_PAINFUL_MAX_GAIN <= -8 dB`, further scaled by `SafetyConfig.master_volume_cap` and silenced within `<= 150ms` on Emergency Eject) so it feels genuinely grating and unpleasant without clipping or risking hearing damage.
      - Deeply starve primary media clarity (`18 kHz → 260 Hz` low-pass muffle + `-12 dB` comfort ducking across primary media and soothing chamber beds) while looking away, restoring full warmth and clarity immediately on recenter.
  - **Harsh Non-Strobing Peripheral Glare & Severe Admonishment (`comply_visuals`):**
    - Extend `ChamberVignetteSettings` (`chamber_vignette.wgsl`) with a `Painful` profile filtered unconditionally through `pse_limiter.wgsl` and `apply_saturated_red_guard` (zero strobing/flashing, smooth luminance ramps `<= 1.0 Hz`, zero forced OpenXR HMD camera rotation):
      - Collapse peripheral vision tightly (up to `0.97` vignette tightness) with stark cold high-contrast peripheral glare/frost and subtle edge chromatic strain/grain when looking away, contrasting sharply with a warm, clear focal display center.
      - Display high-contrast severe chamber-matched admonishment copy across all 8 built-in chambers (`clinical_chamber`, `retro_crt_lab`, `monolith_void`, `dollhouse_salon`, `drone_hive`, `medical_suite`, `padded_cell`, `kennel_cage`).
  - **Jarring Asymmetric Controller Haptics & Abrupt Max-Cap Intiface Bursts (`comply_haptics`):**
    - Target OpenXR controllers (`HapticSource::GazePunishment`) with sharp staccato high-frequency hammers (`240–300 Hz`, `0.75 → 1.0` scaled by `SessionDefaults.haptic_gain`, `65ms ON / 20ms OFF` bursts) weighted `~95%` onto the controller side turned away toward, cutting to `0.0` on the exact frame gaze re-locks.
    - Drive Intiface Central (`IntifaceBridgeHandle` across both native and WebSocket) strictly `<= IntifaceConfig.max_intensity_cap` with `0ms` `StopAllDevices` Safeword cutoff:
      - **`PleasureDenial`:** Instant cut to `0.0` while looking away, holding denial for `2.5s` of steady center gaze (vs. `1.5s` in `Mild`/`Strict`) before soothing output resumes.
      - **`AversivePulse`:** Fire abrupt, startling staccato bursts up to `100%` of `max_intensity_cap` (`160ms ON / 90ms OFF` pulses, bypassing upward slew smoothing *strictly within* `<= max_intensity_cap` and `<= 20 Hz` BLE cadence) until gaze returns.
- **Acceptance Criteria:**
  - `comply_safety` & `comply_app` unit tests verify `GazePunishmentMode::Painful` defaults/parsing (`--gaze-punishment painful`), cold-launch non-persistence of `Painful`, and explicit Intake Form acknowledgment gating.
  - `comply_director` tests verify the `14°` cone, `0.35s` grace window, `0.35s–1.40s` ramp, `0.75s` independent `pause_media_on_look_away` trigger, `<= 120ms` instant relief reset, zero cross-violation memory, and `0ms` suppression on `SleepFadeOut`, `PausedSafeOverlay`, `AwakeningSequence`, and `EmergencyEjectEvent`.
  - `comply_dsp`, `comply_haptics`, and `comply_visuals` tests verify the `<= -8 dB` (`GAZE_PAINFUL_MAX_GAIN`) `1.8–3.6 kHz` harsh aversion bus with zero audio-thread allocations and `<= 150ms` emergency silence, `-12 dB` comfort ducking + `260 Hz` muffle, PSE-safe non-strobing glare/vignette with zero forced OpenXR HMD rotation, `240–300 Hz` asymmetric controller hammers, and `max_intensity_cap`-bounded Intiface `PleasureDenial` (`2.5s` hold) / abrupt `AversivePulse` hits with `0ms` `StopAllDevices` preemption.

---

## Milestone 7: Diegetic Reception Intake Redesign

### FEAT-53: 3D Reception Lounge Environment & Diegetic Check-In Kiosk Mount
- **Milestone:** M7 — Diegetic Reception Intake Redesign
- **Target Crates:** `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-41`, `FEAT-42`
- **Goal:** Replace the bare neutral studio plane in `IntakeLobby` with a calm, warm modern wellness/clinical **Reception Lounge** featuring pale limestone flooring, warm wood-slat acoustic wall paneling, frosted architectural privacy glass, soft indirect ceiling cove daylighting, a curved satin-aluminum reception desk housing a recessed angled check-in kiosk (physically mounting `VrWorldUiPanel` in OpenXR VR and framing the wizard over the live room on Desktop/Web/SBS), and reactive diegetic props (chamber corridor door transom glow reflecting the chosen chamber, desk hardware LEDs for Intiface/Mic status, and contextual 3D armrest alignment pads).
- **Scope & Technical Tasks:**
  - Create `crates/comply_visuals/src/reception/room.rs` using `mesh_kit.rs` and `procedural_materials.rs` strictly within **<= 42,000 triangles** and **<= 45 stereo draw calls** (shadow-map-free soft warm directional + point cove lighting, zero `B0004` hierarchy warnings, strictly non-hypnotic & PSE-safe).
  - Build the curved reception desk + angled brushed satin-aluminum kiosk bezel at `FocalAnchor` (`~1.8–2.1 m`), mounting `VrWorldUiPanel` (`vr_world_ui.rs`) flush inside the desk kiosk screen plane in OpenXR VR while framing the desktop/Web/SBS check-in tablet cleanly over the live lounge.
  - Implement diegetic reactive animation (`animate_reception_lounge`): smoothly shifts the numbered frosted chamber corridor door transom glow (`<= 0.5 Hz`) to match the selected chamber palette, updates passive desk status LEDs from `IntifaceStatusSnapshot` / `MicBreathSyncConfig`, and reveals `ArmrestGhostPreview` pads contextually while on Step 4 (Chair Fit) or when manually previewed.
- **Acceptance Criteria:**
  - `comply_visuals` tests verify Reception Lounge spawns within `<= 42,000` triangles and `<= 45` stereo draw calls with zero `B0004` warnings, updates corridor transom tint across all 8 built-in chambers, reflects Intiface/Mic status on desk LEDs, and despawns 100% cleanly on `OnExit(SessionState::IntakeLobby)` and `EmergencyEjectEvent`.

---

### FEAT-54: Modular Reception Wizard Shell & Linear Steps 1–3 (Welcome, Media, Chamber)
- **Milestone:** M7 — Diegetic Reception Intake Redesign
- **Target Crates:** `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-46`, `FEAT-48`, `FEAT-49`, `FEAT-53`
- **Goal:** Decompose the monolithic `intake_lobby.rs` into a modular `crates/comply_visuals/src/reception/` hierarchy and implement the strict linear check-in wizard frame (top non-skippable progress rail, bottom `← Back` / Safeword reminder / `Continue →` bar) plus Steps 1–3: Reception Welcome, Session Media (Open-Ended or Native Multi-Drive / Web BYOM), and 2×4 Chamber Assignment & Atmosphere.
- **Scope & Technical Tasks:**
  - Scaffold `crates/comply_visuals/src/reception/` (`mod.rs`, `state.rs`, `layout.rs`, `step_welcome.rs`, `step_media.rs`, `step_chamber.rs`, `handlers.rs`), keeping every Bevy system strictly `<= 16` parameters.
  - Implement `ReceptionStep` (`Welcome`, `Media`, `Chamber`, `ChairFit`, `ModulesAndGear`, `SignOff`) and `ReceptionWizardState` enforcing **strict linear forward progression**: `Continue →` unlocks and advances one step at a time (`highest_unlocked_step` increases monotonically), `← Back` steps back to review or revise prior steps, and unvisited future steps in the top progress bar remain locked until reached linearly.
  - Spawn all 6 step bodies once on `OnEnter(SessionState::IntakeLobby)` and switch visibility via `Node.display` (`Flex` / `None`) for zero entity churn and reliable `VrUiPointerState` / `StereoUiCursorState` hit-testing.
  - **Step 1 (Welcome & Check-In):** Warm clinical greeting (`FORM CVR-02 // RECEPTION CHECK-IN`), RAM-only Subject Designation cycler, concise saved-setup overview card, and `Continue →`.
  - **Step 2 (Session Media):** Clean two-card choice between **Open-Ended Mode (No Media)** and **Attach Local Media**, preserving native multi-drive (`C:\`, `D:\`, `Drives` + `Parent Folder`) ledger / OS picker, Web BYOM drag-and-drop + picker, optional sidecar attachment, and revealing Video Projection / Stereo layout overrides **only** when a video file is selected.
  - **Step 3 (Chamber Assignment & Atmosphere):** Visual 2×4 grid of chamber cards for all 8 built-in environments (live-tinting the reception corridor transom) paired with `Match Chamber Theme`, Visualizer/Palette/Flow controls, Fallback Mantra Bank & display style, Conditioning Mode, and End Behavior (`Aftercare` vs `SleepFade`).
- **Acceptance Criteria:**
  - Unit & UI tests verify strict linear step progression (`Welcome -> Media -> Chamber`, `Back` navigation, inability to skip ahead over unvisited steps), conditional Video Projection visibility (hidden in Open-Ended / audio-only modes, shown for video), multi-drive & Web BYOM selection, and 8-chamber card selection with live corridor transom updates.

---

### FEAT-55: Reception Wizard Steps 4–6 (Chair Fit, Modules & Hardware Tabs, Informed Consent Sign-Off)
- **Milestone:** M7 — Diegetic Reception Intake Redesign
- **Target Crates:** `crates/comply_visuals`, `crates/comply_safety`, `crates/comply_app`
- **Depends On:** `FEAT-31`, `FEAT-41`, `FEAT-45`, `FEAT-50`, `FEAT-52`, `FEAT-54`
- **Goal:** Complete the linear check-in walkthrough with Step 4 (Seated Posture & Contextual 3D Chair Armrest Alignment), Step 5 (Tabbed Optional Conditioning Protocols & Audio/Hardware/Photic Addendum A), and Step 6 (Session Dossier, Conditional Informed Consent Gates & Reception Sign-Off launching cleanly into `LockInSequence`).
- **Scope & Technical Tasks:**
  - **Step 4 (`step_fit.rs` — Posture, Chair Fit & Display):** Seated Posture (`Reclined` / `Upright`), `Calibrate Posture [C]`, contextual **Chair Armrest Alignment (`FEAT-41`)** automatically illuminating the 3D armrest ghost pads beside the chair (`Align Armrests to Hands (2.5s)`, dual-grip `0.6s` VR shortcut, `±2cm` fine tune, `Reset`, `Elastic Pull Haptics`), plus Desktop 3D Display mode (`2D` / `Half-SBS` / `Full-SBS` `[F9]`).
  - **Step 5 (`step_modules.rs` — Optional Protocols & External Hardware):** Two crisp sub-tabs (`Tab A: Conditioning Protocols` and `Tab B: Audio, Ambience & Devices`) keeping screen density calm without vertical clutter:
    - *Tab A:* Focus Lock, Nod Prompts, Gaze Enforcement (`Off` / `Mild` / `Strict` / `Painful`) + independent `Pause Media on Look-Away` + `Intiface Look-Away Mode`, Mind Drain, Fractionation, Split-Mind Overload, and Reality Drift (all Off by default, noting when Step 6 `Painful` consent will be required).
    - *Tab B:* Chamber Hum, Pink/Brown Noise, Alpha/Theta Binaural Beats, Synth Gain, RAM-only Mic Breath Sync (`FEAT-50`), Intiface Central (`On/Off`, `Scan`, `Test 25%`, Drive Mode, Cap `-/+`, live status + Web compatibility note), and collapsible **Addendum A: Flashing Entrainment Headset** preserving the exact two-step PSE waiver + `1.5s` hold-to-unlock gate (`FEAT-31`).
  - **Step 6 (`step_consent.rs` — Safety Review & Intake Sign-Off):** Read-only **Session Dossier** summarizing all choices (allowing `← Back` revisions cleanly), **PSE Safety Tier** selector, dynamic conditional consent checkboxes shown ONLY when armed (Tier 3 `ExpandedHypno` PSE notice and session-scoped `Painful` Harsh Aversion + Intiface Cap confirmation), prominent **Safeword Briefing Card**, and primary **`Sign Check-In & Enter Chamber`** button saving sanitized `profile.toml`/`localStorage` and transitioning into `LockInSequence`.
- **Acceptance Criteria:**
  - UI tests verify Step 4 automatically shows/hides 3D armrest ghost previews, Step 5 toggles all conditioning modules, audio/Intiface controls, and the `1.5s` Photic hold-to-unlock gate, and Step 6 blocks chamber entry until required Tier 3 / `Painful` consent checkboxes are checked, then launches cleanly into `LockInSequence` (both Open-Ended and Attached Media, native and Web).

---

### FEAT-56: Diegetic Reception Audio/Visual Polish, Ergonomics & Legacy Intake Retirement
- **Milestone:** M7 — Diegetic Reception Intake Redesign
- **Target Crates:** `crates/comply_dsp`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-53`, `FEAT-54`, `FEAT-55`
- **Goal:** Polish the diegetic reception lounge experience with calm tactile transition chimes, keyboard & VR ergonomics, full migration of all existing intake tests into `reception/tests.rs`, clean retirement of legacy monolithic `intake_lobby.rs`, and full verification across native desktop, OpenXR PCVR, SBS 3D, and Web WASM (`trunk build --release`).
- **Scope & Technical Tasks:**
  - Add subtle zero-allocation reception audio cues (`ChamberSfxKind::ReceptionStepChime` / `ReceptionDoorUnlock` or calm soft chime strictly bounded `<= -16 dB`) on linear step transitions and final check-in sign-off.
  - Wire ergonomic keyboard step shortcuts (`Alt+Right`/`PageDown` for Next, `Alt+Left`/`PageUp` for Back — never interfering with Safeword `[Shift+Backspace]`/`[Esc]` or `[C]`/`[F9]`) and verify OpenXR VR laser pointer + SBS stereo cursor alignment across every step.
  - Retire legacy monolithic `crates/comply_visuals/src/intake_lobby.rs` (preserving clean public re-exports in `crates/comply_visuals/src/lib.rs`), migrate and expand all intake tests inside `crates/comply_visuals/src/reception/tests.rs`, and extend the PCVR stereo/triangle audit (`crates/comply_app/tests/endurance_and_safety.rs`) to cover the Reception Lounge.
- **Acceptance Criteria:**
  - Zero compiler errors or code warnings across native (`cargo test --workspace`, `cargo build -p comply_app`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`, `trunk build --release`).
  - All migrated and new linear-wizard, consent-gate, multi-drive, Web BYOM, Photic hold-to-unlock, armrest alignment, and PCVR reception-budget tests pass with `0` failures.

---

## Milestone 8: PCVR Companion & Desktop Mirror

### FEAT-57: OpenXR VR Desktop Mirror Window (Zero-Redraw Eye Blit & Framing Controls)
- **Milestone:** M8 — PCVR Companion & Desktop Mirror
- **Target Crates:** `crates/comply_safety`, `crates/comply_xr`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-03`, `FEAT-09`, `FEAT-23`, `FEAT-31`, `FEAT-55`
- **Goal:** Render a live, low-overhead mirror of what the subject sees in the OpenXR VR headset—including the 3D Reception Lounge or Conditioning Chamber, stereo video/visualizer, world-space `VrWorldUiPanel` & laser pointer, visible VR hands & elastic restraints, peripheral vignette/gaze-enforcement overlays, mandatory PSE limiter, and opt-in photic visor—directly into the application's primary desktop window whenever running in `XrBackendMode::OpenXr`, without re-rendering the 3D scene a third time and without desktop monitor VSync throttling the HMD's 90/120 Hz frame loop.
- **Scope & Technical Tasks:**
  - **Mirror Configuration, Persistence, CLI & Non-Blocking PresentMode (`crates/comply_safety/src/profile.rs`, `crates/comply_app/src/cli.rs`, `crates/comply_app/src/main.rs`):**
    - Add `VrMirrorMode` (`LeftEye` [default], `RightEye`, `StereoBoth`, `Off`) and `VrMirrorFraming` (`FillCrop` [default], `FitFullEye`) enums to `comply_safety`, persisted under `[comfort]` in `ComfortConfig` (`vr_mirror_mode`, `vr_mirror_framing` with backwards-compatible `#[serde(default)]`).
    - Add CLI launch overrides in `LaunchConfig` (`crates/comply_app/src/cli.rs`): `--vr-mirror <left|right|stereo|off>`, `--no-vr-mirror` (shorthand for `off`), and `--vr-mirror-framing <fill|fit>`, applied in `apply_cli_overrides_on_startup`.
    - **PCVR Frame-Pacing Guard (`crates/comply_app/src/main.rs`):** Configure `primary_window.present_mode = PresentMode::AutoNoVsync` whenever `resolve_backend_mode(force_desktop) == XrBackendMode::OpenXr` (retaining `PresentMode::AutoVsync` in Desktop Simulator and Web WASM modes) so a 60 Hz desktop monitor's VSync never blocks the render thread or throttles a 90/120 Hz OpenXR HMD.
  - **Backend-Agnostic XR Eye Tagging & Optical Center Telemetry (`crates/comply_xr/src/rig.rs`, `crates/comply_xr/src/openxr_backend.rs`):**
    - Define a backend-agnostic `XrEyeCamera(pub HandSide)` marker component and `XrMirrorRuntimeState` resource (`should_render: bool`, `left_optical_center_uv: Vec2`, `right_optical_center_uv: Vec2`, `eye_resolution: UVec2`) in `comply_xr` so `comply_visuals` remains completely decoupled from `bevy_mod_xr`/`bevy_mod_openxr` (preserving clean desktop-only and `wasm32` builds).
    - In `openxr_backend.rs`, attach `XrEyeCamera(HandSide::Left)` on `XrCamera(0)` and `XrEyeCamera(HandSide::Right)` on `XrCamera(1)` inside `attach_stereo_eye_render_layers`, and sync `XrMirrorRuntimeState` each frame from `OxrFrameState::should_render` and `OxrViews` asymmetrical FOV tangents (`u_center = -tan(angle_left) / (tan(angle_right) - tan(angle_left))`, `v_center = tan(angle_up) / (tan(angle_up) - tan(angle_down))`).
  - **Zero-Redraw 2-Pass GPU Mirror Pipeline (`crates/comply_visuals/src/vr_mirror.rs`, `assets/shaders/vr_mirror.wgsl`):**
    - Avoid sampling or copying directly from `OxrSwapchainImages`, because `bevy_mod_openxr 0.6.0` creates Vulkan/D3D12 OpenXR swapchain textures with `RENDER_ATTACHMENT | COPY_DST` only (lacking `TEXTURE_BINDING` and `COPY_SRC`), and avoid spawning a redundant 3rd `Camera3d` that would duplicate scene geometry draw calls and miss eye-specific `RENDER_LAYER_LEFT_EYE` / `RENDER_LAYER_RIGHT_EYE` content.
    - **Pass 1 — Eye Capture (`Core3d`, `.in_set(Core3dSystems::PostProcess).after(PhoticVisorPassSet)`):** Attach `VrMirrorCaptureSource` to `XrEyeCamera` entities and run `vr_mirror_capture_eye_pass`, sampling `view_target.main_texture_view()` (which has `TEXTURE_BINDING` and holds the final tonemapped, `chamber_vignette`, `pse_limiter`, and `photic_visor` post-processed eye frame including `VrWorldUiPanel` & laser pointer) and blitting **only** the eye(s) needed by the active `VrMirrorMode` (`LeftEye` → eye 0 only; `RightEye` → eye 1 only; `StereoBoth` → eyes 0 & 1; `Off` or minimized desktop window `width == 0 || height == 0` → skip completely for zero GPU cost) into persistent render-world `VrMirrorStagingBuffers` textures (`RENDER_ATTACHMENT | TEXTURE_BINDING`, lazily allocated/resized on `RenderDevice` to match eye resolution).
    - **Pass 2 — Desktop Window Present (`Core2d`, `.in_set(Core2dSystems::PostProcess).after(tonemapping)`):** Spawn `VrMirrorCamera` (`Camera2d`, `order: 20`, `RenderTarget::Window(WindowRef::Primary)`, `RenderLayers::none()`, `Tonemapping::None`, strictly **without** `IsDefaultUiCamera` so `VrUiCamera` retains sole ownership of `bevy_ui` onto `VrWorldUiPanel`) running `assets/shaders/vr_mirror.wgsl` (`vr_mirror_present_post_process`):
      - **`LeftEye` / `RightEye` + `FillCrop` (default):** Aspect-preserving center-crop filling the desktop window with zero stretching and zero black bars, centered on the eye's normalized optical-center UV (clamped cleanly within `[0, 1]`) so asymmetrical OpenXR projections appear straight-ahead.
      - **`LeftEye` / `RightEye` + `FitFullEye`:** Aspect-preserving letterbox/pillarbox revealing 100% of the HMD eye FOV (including full peripheral vignette, gaze chevrons, and photic rings).
      - **`StereoBoth`:** Side-by-side dual-eye mirror preserving exact per-eye aspect ratio with a subtle center divider, enabling inspection of stereo VR180/VR360 video, `FEAT-36` Split-Mind dual-eye mantras/halos, and `FEAT-31` alternating photic pulses.
      - **`Off` / Minimized Window:** Deactivates `VrMirrorCamera` (relying on `cleanup_inactive_camera_view_targets` before `create_surfaces` so Vulkan/DX12 swapchain resizes never fail on stale `ViewTarget` handles) and skips Pass 1 completely for zero GPU overhead and bystander privacy.
      - **Headset Standby (`!should_render` or before first captured eye frame):** Presents a calm dark standby frame (or subtly dimmed last valid frame) with zero uninitialized texture noise.
    - Keep `VrMirrorPlugin` completely dormant when `XrBackendMode != XrBackendMode::OpenXr` (zero interference with `DesktopSimulator`, `StereoDesktopCompositorPlugin`, or Web WASM).
  - **Live Hotkeys, Reception Step 4 & Pause Overlay Controls (`crates/comply_visuals/src/vr_mirror.rs`, `reception/step_fit.rs`, `reception/lobby.rs`, `pause_overlay.rs`):**
    - Wire OpenXR-mode desktop keyboard hotkeys: `[F8]` cycles `VrMirrorMode` (`LeftEye` → `RightEye` → `StereoBoth` → `Off`), `[F7]` toggles `VrMirrorFraming` (`FillCrop` ↔ `FitFullEye`), and `[F11]` toggles Borderless Fullscreen on the desktop mirror window (never conflicting with Safeword `[Esc]`/`[Shift+Backspace]`, `[Space]` Pause, `[C]` Calibrate Posture, or `[F9]`/`[F10]` desktop SBS shortcuts).
    - Expose VR Mirror Mode (`[F8]`) and Mirror Framing (`[F7]`) controls in Reception Step 4 (`step_fit.rs` — `DISPLAY & OUTPUT`) and a quick `CycleVrMirrorMode` toggle in `PausedSafeOverlay` when running in `XrBackendMode::OpenXr` so mirror privacy or eye selection can be changed mid-session.
- **Acceptance Criteria:**
  - `comply_safety` and `comply_app` unit tests verify `VrMirrorMode` / `VrMirrorFraming` defaults, `profile.toml` round-trip & backwards-compatible deserialization, CLI flag parsing (`--vr-mirror`, `--no-vr-mirror`, `--vr-mirror-framing`), and `PresentMode::AutoNoVsync` in OpenXR mode vs `PresentMode::AutoVsync` in Desktop Simulator mode.
  - `comply_xr` unit tests verify asymmetrical OpenXR FOV optical-center UV calculation and `XrEyeCamera` tagging on `XrCamera(0)` / `XrCamera(1)`.
  - `comply_visuals` unit tests verify `vr_mirror.wgsl` framing UV math (`FillCrop`, `FitFullEye`, `StereoBoth`, and optical-center clamping without OOB sampling), `VrMirrorCamera` lifecycle (strictly dormant in `DesktopSimulator`, never carrying `IsDefaultUiCamera`, inactive when `VrMirrorMode::Off` or minimized), `[F8]`/`[F7]`/`[F11]` hotkey handling, Reception Step 4 & Pause Overlay mirror actions, and zero regressions in `VrWorldUiPlugin` or `StereoDesktopCompositorPlugin`.
  - Native (`cargo test --workspace`, `cargo build -p comply_app`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.

---

### FEAT-58: Diegetic Hand-Held Clinical Intake Clipboard (Close-Range VR Ergonomics, Grabbable Prop & Stylus Interaction)
- **Milestone:** M7 — Diegetic Reception Intake Redesign
- **Target Crates:** `crates/comply_visuals`, `crates/comply_haptics`, `crates/comply_app`
- **Depends On:** `FEAT-38`, `FEAT-41`, `FEAT-53`, `FEAT-54`, `FEAT-55`
- **Goal:** Replace the distant, desk-mounted 2.14 m widescreen "TV monitor" check-in kiosk in `IntakeLobby` with a tactile, close-range **3D Clinical Intake Clipboard** handed smoothly to the subject at natural arm's-length reading distance (`~0.65–0.72 m`, tilted ergonomically toward the viewer), complete with a physical walnut/slate backing board, metallic top spring-clip, layered cardstock sheet edges, one-handed VR grip repositioning, close-range stylus/finger tap + tilted-surface laser reticle support, and full-bleed paper form typography—while keeping Desktop, Web WASM, and SBS 3D modes clean and readable.
- **Scope & Technical Tasks:**
  - **Retire the Desk "TV Monitor" Bezel & Open Up the Reception Desk (`crates/comply_visuals/src/reception/room.rs`):**
    - Remove the large `2.14 m × 1.20 m` brushed-aluminum monitor bezel rails, twin desktop monitor pedestal arms, and dark smoked-glass monitor backing slab (`z = -2.065 / -2.075`) from `spawn_reception_lounge` so the curved oak/limestone reception desk, hardware status LEDs, and chamber corridor transom stand naturally in front of the subject as an uncluttered reception counter.
    - Keep `RECEPTION_LOUNGE_TRIANGLE_BUDGET` (`<= 42,000` triangles) and `RECEPTION_LOUNGE_MAX_DRAW_CALLS` (`<= 45` draw calls) strictly honored after adding the clipboard prop.
  - **3D Diegetic Clinical Clipboard Prop & Smooth Hand-Off (`crates/comply_visuals/src/reception/clipboard.rs`, `room.rs`):**
    - Build a procedural `ReceptionClipboard` 3D assembly via `mesh_kit.rs` (zero `B0004` hierarchy warnings, tagged `IntakeLobbyEntity` + `ReceptionLoungeEntity` for 100% clean despawn on exit/eject):
      - Rounded beveled dark walnut or matte clinical slate backing board sized to frame the close-range `VrWorldUiPanel` paper sheet (`~0.66 m × 0.37 m` sheet area + `~1.8 cm` side/bottom board lip and `~4.8 cm` top header margin).
      - Brushed steel/aluminum **top spring-clip mechanism** (base mount plate, twin spring jaws, curved tension bail, subtle fasteners) overlapping the top paper margin cleanly.
      - Layered matte ivory cardstock pad backing (`2–3 mm` behind the `VrWorldUiPanel` face so there is zero Z-fighting and real physical paper depth) plus a side stylus pen clip (hiding the docked pen while the user's pointing hand wields an active stylus).
    - Add a **`ReceptionClipboardState`** resource managing clipboard pose, presentation, and grab state:
      - **Smooth "Handed-to-Subject" Arrival:** On `OnEnter(SessionState::IntakeLobby)`, glide the clipboard smoothly over `~0.65s` (cubic ease-out, zero HMD camera movement) from the reception desk edge (`z ≈ -1.28 m`, low/flat) into the default ergonomic reading pose (`pos ≈ (0.0, DEFAULT_WORLD_EYE_ORIGIN.y - 0.12, -0.68)`, tilted `+20°` pitch around local X toward the subject—giving `~50°` comfortable reading FOV inside the VR vergence comfort zone `>= 0.55 m` and aligning naturally under both `Upright` and `Reclined` `[C]` posture calibration).
      - **Sign-Off Hand-Back:** On `ConfirmConsentAndStart` / `OnExit(SessionState::IntakeLobby)`, cleanly stow/despawn the clipboard before `LockInSequence` begins.
      - Attach `FocalAnchor` to the clipboard root during `IntakeLobby` so gaze telemetry and posture calibration center on the clipboard.
  - **One-Handed VR Grab, Hold & Reposition (`crates/comply_visuals/src/reception/clipboard.rs`, `vr_world_ui.rs`):**
    - Support **Hands-Free Floating Rest (Default)** so reclined users, armrest-resting users, and controller-less HMD users can read and fill out the clipboard with zero arm fatigue.
    - Support **Single-Hand Grip Grab & Reposition (OpenXR VR):** Pulling `Grip` on *one* controller while aimed at or within proximity (`<= 0.35 m`) of the clipboard smoothly attaches the clipboard to that controller (with ergonomic palm/wrist offset and light exponential smoothing to filter hand tremor), letting the subject hold the clipboard closer/farther or tilt it naturally while filling it out with their other hand.
    - Releasing `Grip` leaves the clipboard parked stably in world space (clamped safely to `0.48 m – 1.35 m` from head and upright-constrained roll) so the subject can set it comfortably in mid-air; pressing `[C]` (Posture Calibration) or clicking a subtle **"Re-Center Clipboard"** control returns it to the default reading pose.
    - **Strict Non-Interference with `FEAT-41` Chair Armrest Alignment:** Never trigger clipboard grab when *both* grips are held simultaneously (preserving the `0.6s` dual-grip armrest capture shortcut) or while `ArmrestCalibrationState.countdown_secs.is_some()` on Step 4 (`ReceptionStep::ChairFit`).
  - **Dynamic `VrWorldUiPanel` Sizing, Tilted Reticle Alignment & Direct Stylus Tap (`crates/comply_visuals/src/vr_world_ui.rs`, `comply_haptics`):**
    - Extend `VrWorldUiPanel` & `sync_vr_world_ui_panel_pose` so in `BootCalibration` / `IntakeLobby` the UI quad adopts the clipboard's live `Transform` (position + `+20°` / grabbed `Quat` rotation) and compact clipboard scale (`~0.66 m × 0.371 m`), while restoring the full `2.14 m × 1.204 m` distant visor panel seamlessly for `LockInSequence`, `ConditioningActive`, `PausedSafeOverlay`, `AftercareRoom`, and `EmergencySafeRoom`.
    - Fix `update_vr_laser_visuals` so `VrLaserReticle` offsets along the panel's **local front normal** (`panel_tf.rotation * Vec3::Z * 0.004`) and aligns its disc orientation with `panel_tf.rotation * Quat::from_rotation_x(FRAC_PI_2)` instead of hardcoded world `+Z` (preventing reticle clipping on tilted or hand-held clipboards), and lower the minimum ray hit distance in `intersect_ray_with_ui_panel` from `0.05 m` to `0.015 m` for close-range pointing.
    - Add a **Close-Range Clipboard Stylus / Direct Poke Mode**: when the non-holding dominant VR controller brings its tip within `<= 0.18 m` of the clipboard plane, fade the long laser beam into a sleek short diegetic stylus nib at the controller aim point; touching/crossing within `<= 0.02 m` of the paper surface triggers a direct press on the hovered `Button` paired with a crisp, subtle tactile tap (`~25ms` light haptic tick via `XrHapticOutputQueue`, strictly suppressed on `EmergencyEjectEvent`).
  - **Full-Bleed Paper Cardstock Layout & Typography (`crates/comply_visuals/src/reception/layout.rs`, `reception/lobby.rs`):**
    - Update the intake form header copy from `"RECEPTION CHECK-IN // WELLNESS INTAKE KIOSK"` to `"SUBJECT INTAKE CLIPBOARD // FORM CVR-02"`.
    - In `XrBackendMode::OpenXr`, render the warm cream cardstock shell (`KIOSK_PAPER_BG`) edge-to-edge (`100% × 100%`, zero transparent monitor border waste) inside `VR_UI_TEX` (`1920×1080`) with slightly enlarged, high-contrast paper typography so every label, checkbox, and button is razor-sharp at `0.68 m` clipboard reading distance; keep Desktop, Web WASM, and SBS 3D framed cleanly over the live Reception Lounge with a subtle top clipboard-clip accent header.
- **Acceptance Criteria:**
  - `comply_visuals` tests verify `ReceptionClipboard` spawns in `IntakeLobby` with zero desk TV monitor bezel entities, glides smoothly to the close-range tilted reading pose (`~0.68 m`, `+20°` pitch), stays within `RECEPTION_LOUNGE_TRIANGLE_BUDGET` and `RECEPTION_LOUNGE_MAX_DRAW_CALLS` with zero `B0004` warnings, and despawns 100% cleanly on `OnExit(SessionState::IntakeLobby)` and `EmergencyEjectEvent`.
  - Unit tests verify `VrWorldUiPanel` shrinks/tilts to match `ReceptionClipboard` in `IntakeLobby` and restores `2.14 m × 1.204 m` at `Quat::IDENTITY` when entering `LockInSequence` / `EmergencySafeRoom`, and verify `intersect_ray_with_ui_panel` + `VrLaserReticle` normal-aligned hit placement on tilted and hand-held clipboard poses.
  - Unit tests verify single-hand VR grip grab/reposition + release clamping, direct close-range stylus tap clicking + subtle haptic tick, `[C]` / Re-Center reset, and non-interference with `FEAT-41` dual-grip `0.6s` armrest alignment on Step 4.
  - Native (`cargo test --workspace`, `cargo check -p comply_app --features openxr`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.

---

### FEAT-59: Entrainment Headset Full Light-Seal & Peripheral Vision Blocker (Opaque Cowl Geometry + Optical Aperture Mask)
- **Milestone:** M8 — Polish, Safety & Immersion Refinements
- **Target Crates:** `crates/comply_safety`, `crates/comply_visuals`
- **Depends On:** `FEAT-31`, `FEAT-42`, `FEAT-55`
- **Goal:** When the opt-in AVE Flashing Entrainment Headset (`EntrainmentHeadsetConfig.enabled`) is active, completely block any portion of the subject's field of view that falls outside the entrainment visor's optical viewport so the surrounding conditioning chamber cannot peek around the edges of the headset—combining a sculpted light-tight 3D face gasket/cowl on `EntrainmentHeadsetRig` with a resolution-, IPD-, and FOV-invariant optical aperture mask in `photic_visor.wgsl`, while preserving `0ms` emergency/pause release and smooth lowering/lifting animations.
- **Scope & Technical Tasks:**
  - **RAM-Only Light-Seal Config Flag (`crates/comply_safety/src/photic.rs`):**
    - Add `pub block_peripheral_vision: bool` to `EntrainmentHeadsetConfig` (defaulting to `true` so enabling the Entrainment Headset automatically blocks vision outside the visor viewport; remains strictly RAM-only and never serialized to `profile.toml`, CLI, or `.comply.toml` sidecars).
    - Expose a compact comfort toggle in Reception Step 5 Addendum A (`step_modules.rs` / `lobby.rs`: `"Visor Seal: Full Block"` / `"Visor Seal: Open Frame"`) and in `PausedSafeOverlay` (`pause_overlay.rs`) when the headset is unlocked so subjects can switch seal behavior mid-session without altering the sealed-by-default behavior.
  - **Light-Tight 3D Face Cowl & Optical Baffle Geometry (`crates/comply_visuals/src/restraint_models.rs`, `photic_visor.rs`):**
    - Extend `spawn_entrainment_headset_rig` with a continuous, matte light-absorbing wrap-around **optical face gasket / hood cowl** (`base_color ≈ (0.012, 0.014, 0.018)`, `perceptual_roughness: 0.94`, zero metallic specular bounce) extending smoothly back from the visor outer brow, cheek/nose bridge, and temple shields (`z = -0.26 m`) past the eye plane (`z = +0.06 m`) so rays outside the visor opening from either stereo eye (`±3.2 cm` IPD) hit opaque dark housing instead of leaking the chamber room behind/around the frame.
    - Maintain strict clearance outside the `0.10 m` OpenXR near clipping plane along the forward optical sightline so the cowl and recessed LED diffuser bezel never near-plane-clip during head motion or reclined posture calibration.
    - Keep the full chamber within `MAX_CHAMBER_TRIANGLE_BUDGET` (`<= 80,000` triangles) and zero `B0004` hierarchy warnings.
    - Sync cowl visibility and descent smoothly with `EntrainmentHeadsetRig`'s `LockInSequence` lowering (`descent_t: 0.0 -> 1.0`) and `AwakeningSequence` lifting (`1.0 -> 0.0`) so the surrounding room physically seals out as the visor settles over the eyes and opens back up on awakening; immediately hide the rig on `EmergencyEjectEvent`, `EmergencySafeRoom`, `AftercareRoom`, and `SleepFadeOut` OLED idle.
  - **FOV/IPD-Invariant Optical Aperture Mask in Post-Process Shader (`assets/shaders/photic_visor.wgsl`, `crates/comply_visuals/src/photic_visor.rs`):**
    - Extend `PhoticVisorSettings` / `PhoticVisorUniform` (strictly preserving **16-byte WebGL2 uniform alignment** verified by `all_shader_uniform_structs_preserve_16_byte_webgl2_alignment`, adding a 4-float `mask_params` block: `occlusion_strength`, `aperture_rx`, `aperture_ry`, `edge_softness`).
    - In `apply_photic_visor`:
      - Compute a rounded-goggle signed distance field (superellipse / rounded rectangle matching the interior optical viewport of the entrainment visor, respecting aspect ratio and stereo eye framing).
      - Outside the optical viewport, attenuate `scene.rgb` smoothly down to pure matte optical black (`mix(scene.rgb, vec3(0.0), outside_mask * occlusion_strength)`) across a narrow anti-aliased gasket feather (`~2–3%`), guaranteeing zero chamber light leakage at any OpenXR HMD FOV (`90°–120°`), canted stereo frustum, Desktop 2D, Web WASM, or SBS 3D aspect ratio.
      - Restrict photic diffuser glow (`PeripheralRing`, `GanzfeldWash`, `DualHemisphereAlternating`) strictly to the interior of the optical aperture so the outer sealed hood stays pure matte dark rather than glowing past the frame edge, and anchor `PeripheralRing`'s glowing halo naturally along the inner rim of the aperture.
    - Update `photic_visor_post_process` early-exit guard from `settings.intensity <= 0.0005` to `settings.intensity <= 0.0005 && settings.occlusion_strength <= 0.0005` so the peripheral light-seal remains fully opaque throughout `ConditioningActive` (including during the initial `8.0s` `PHOTIC_RAMP_IN_SECS` fade-in and at pulse troughs when `left_pulse / right_pulse == 0.0`) and ramps in cleanly during the final stretch of `LockInSequence` descent (`descent_t`).
  - **Non-Negotiable Safety & Clarity Invariants:**
    - `occlusion_strength` MUST drop to `0.0` in **0ms (single frame)** upon `EmergencyEjectEvent`, entering `PausedSafeOverlay`, `EmergencySafeRoom`, `AftercareRoom`, `IntakeLobby`, or disabling `EntrainmentHeadsetConfig.enabled`—never obstructing pause menus, safeword buttons, or sunlit grounding scenes.
    - Central video/visualizer/mantra viewport inside the visor aperture remains 100% crisp and unobstructed in `PeripheralRing` mode, and `PseLimiterPassSet` remains strictly ordered before `PhoticVisorPassSet` and `UiPass`.
- **Acceptance Criteria:**
  - `comply_safety` unit tests verify `EntrainmentHeadsetConfig.block_peripheral_vision` defaults to `true`, remains RAM-only (never written to `profile.toml`), and stays inactive until the two-step session PSE waiver is unlocked and `enabled == true`.
  - `comply_visuals` GPU readback tests (`gpu_photic_visor_shader_readback_verifies_ring_ganzfeld_and_dual_eye_alternating` plus a dedicated aperture-mask readback assertion) verify pixels outside the visor optical aperture render to black (`<= 0.02` luminance) when `occlusion_strength == 1.0`—even when `intensity == 0.0` (ramp start / pulse trough)—while interior pixels remain untouched in `PeripheralRing` mode and return immediately to full scene brightness when `occlusion_strength == 0.0`.
  - `comply_visuals` ECS tests verify `occlusion_strength` ramps smoothly with `LockInSequence` visor descent, stays `1.0` in `ConditioningActive`, zeroes in 1 frame on `PausedSafeOverlay` and `EmergencyEjectEvent`, keeps `all_shader_uniform_structs_preserve_16_byte_webgl2_alignment` passing, and keeps chamber geometry within `MAX_CHAMBER_TRIANGLE_BUDGET`.
  - Reception Step 5 Addendum A & Pause Overlay tests verify toggling `"Visor Seal: Full Block"` / `"Visor Seal: Open Frame"` updates `EntrainmentHeadsetConfig.block_peripheral_vision` and immediately reflects in `PhoticVisorSettings.occlusion_strength`.
  - Native (`cargo test --workspace`, `cargo check -p comply_app --features openxr`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.

---

### FEAT-60: Alternative Entrainment Visor Styles & Gas Mask Respirator Visor
- **Milestone:** M8 — Polish, Safety & Immersion Refinements
- **Target Crates:** `crates/comply_safety`, `crates/comply_visuals`
- **Depends On:** `FEAT-31`, `FEAT-55`, `FEAT-59`
- **Goal:** Refactor the AVE Flashing Entrainment Headset rig and optical aperture shader to support multiple selectable, modular entrainment visor styles (so future themed headwear can be added cleanly without duplicating lifecycle, safety, or shader plumbing), and ship the first alternative visor style: a **Gas Mask Respirator Visor** featuring sculpted matte-rubber full-face geometry, twin circular recessed eyepiece lenses with integrated circumferential photic diffuser rings, cheek/snout filter canisters, breathing-synced exhalation detail, and a stereo-aware twin-ocular optical aperture mask.
- **Scope & Technical Tasks:**
  - **Extensible RAM-Only Visor Style Config (`crates/comply_safety/src/photic.rs`):**
    - Add `#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)] pub enum EntrainmentVisorStyle` with `#[default] ClinicalVisor` (preserving existing FEAT-31/FEAT-59 visor as default) and `GasMaskRespirator` (initial alternative).
    - Provide clean helper methods on `EntrainmentVisorStyle`: `all() -> &'static [Self]`, `next(self) -> Self`, `prev(self) -> Self`, `label(self) -> &'static str` (`"Clinical Visor"`, `"Gas Mask"`), `short_description(self) -> &'static str`, and `shader_style_index(self) -> f32` (`0.0` for `ClinicalVisor`, `1.0` for `GasMaskRespirator`) so future visor styles (e.g., hooded blinders, tactical goggles, cyberpunk visor) plug in by adding an enum variant and builder.
    - Add `pub visor_style: EntrainmentVisorStyle` to `EntrainmentHeadsetConfig` (strictly RAM-only—never serialized to `profile.toml`, CLI args, or `.comply.toml` sidecars—and gated behind the existing 2-step session PSE waiver unlock).
  - **Modular Procedural 3D Visor Rig Architecture & Gas Mask Builder (`crates/comply_visuals/src/restraint_models.rs`, `chamber.rs`, `photic_visor.rs`):**
    - Introduce a shared visor-rig descriptor / builder dispatch inside `restraint_models.rs` (`spawn_entrainment_headset_rig(..., visor_style: EntrainmentVisorStyle)`) that returns the unified `EntrainmentHeadsetRig` contract (`retracted_offset`, `lowered_offset`, `retracted_pitch_rad`, `lowered_pitch_rad`, `left_led_material`, `right_led_material`, `trim_emissive_material`, plus child `EntrainmentLightSealCowl` and a `pub active_style: EntrainmentVisorStyle` field on `EntrainmentHeadsetRig`) so `LockInSequence` lowering, `AwakeningSequence` lifting, photic LED pulsing, light-seal cowl toggling, and `0ms` emergency/pause hiding work identically across every visor style.
    - Support **live mid-session style switching**: when `EntrainmentHeadsetConfig.visor_style` changes while a chamber rig is already spawned (e.g., changed from `PausedSafeOverlay`), cleanly despawn the previous visor style's child geometry and respawn the newly selected style's child geometry on the existing rig root (zero orphaned entities, zero `B0004` hierarchy warnings, immediate visual update on resume).
    - **Build `GasMaskRespirator` Procedural 3D Geometry:**
      - Sculpted matte-black / vulcanized-rubber full-face mask shell (`base_color ≈ (0.035, 0.038, 0.042)`, `perceptual_roughness: 0.86`, theme-tinted metallic clamp accents from `restraint_theme_for_environment`) wrapping tightly around the brow, cheekbones, temples, and jaw, with an integrated rubber face-seal skirt tagged `EntrainmentLightSealCowl` extending past the eye plane (`z = +0.06 m`) to eliminate peripheral light leakage.
      - **Twin circular recessed optical eyepieces** positioned cleanly around each eye's forward line of sight (strictly outside the `0.10 m` OpenXR near clipping plane) with brushed metallic clamping bezels, inner recessed circumferential photic LED diffuser rings bound to `left_led_material` / `right_led_material` (preserving full stereo independent left/right hemisphere pulsing in `DualHemisphereAlternating` mode), and subtle central rubber nasal septum ridge between the lenses.
      - **Lower respiratory hardware below the sightline:** contoured oral/nasal snout cone, side-angled twin respirator filter canisters (or cheek-mounted canister drums with recessed intake slots) and ribbed flexible breathing-hose stubs / central exhalation valve grille visible in the lower periphery without obstructing the central video, spiral, or mantra region.
      - **Breath-Synced Subtle Visual Detail (Optional Polish):** gently modulate a faint exhalation-valve trim indicator or subtle inner eyepiece rim condensation sheen (`<= 0.06` alpha, strictly confined to outer lens edge, never blurring center text/video) driven by `PacingState.breath_phase` / `MicBreathState`, freezing cleanly to matte black during `SleepFadeOut` OLED idle and clearing in `0ms` on pause/emergency.
      - Maintain `MAX_CHAMBER_TRIANGLE_BUDGET <= 80,000` triangles across all chamber themes (including the densest environments) and zero `B0004` hierarchy warnings.
  - **Per-Style Optical Aperture Mask in Post-Process Shader (`assets/shaders/photic_visor.wgsl`, `crates/comply_visuals/src/photic_visor.rs`):**
    - Extend `PhoticVisorSettings` / `PhoticVisorUniform` by one **16-byte WebGL2 aligned** block (`visor_style_index: f32`, `lens_separation_x: f32`, `lens_radius: f32`, `breath_condensation: f32` — expanding uniform size from `48` bytes to `64` bytes, verified by `all_shader_uniform_structs_preserve_16_byte_webgl2_alignment`).
    - Dispatch aperture SDF selection in `apply_photic_visor` by `visor_style_index`:
      - `0.0` (`ClinicalVisor`): existing FEAT-59 rounded-rectangle single-viewport aperture SDF unchanged.
      - `1.0` (`GasMaskRespirator`): **stereo-aware circular eyepiece aperture SDF**:
        - **Stereo VR (`stereo_eye_flag == -1.0` Left / `+1.0` Right):** each eye views through its own circular gas-mask lens centered with a slight temporal/nasal offset plus a subtle curved nasal-bridge occlusion shadow along the medial edge, producing authentic binocular eyepiece overlap without inducing eye strain or double-ring artifacts.
        - **Mono Desktop / Web / SBS (`stereo_eye_flag == 0.0`):** iconic twin-eyepiece / figure-8 binocular cutout (two overlapping/closely spaced circular eyepieces bridged across the center with a darkened upper/lower rubber nose-bridge notch) that preserves clear central sightlines to the video, spiral, and mantras while unmistakably reading as a gas mask.
      - Anchor `PeripheralRing` photic diffuser glow naturally around the circular eyepiece rim(s), restrict `GanzfeldWash` and `DualHemisphereAlternating` strictly to the interior of the eyepiece(s), and render everything outside the eyepiece(s) to pure matte black when `occlusion_strength > 0.0` (including at `intensity == 0.0` during ramp-in and pulse troughs).
      - Preserve `0ms` instant clearing (`occlusion_strength = 0.0`, `intensity = 0.0`) on `EmergencyEjectEvent`, `PausedSafeOverlay`, `EmergencySafeRoom`, `AftercareRoom`, and `IntakeLobby`, and preserve `PseLimiterPassSet -> PhoticVisorPassSet -> UiPass` ordering.
  - **Reception Step 5 Addendum A & Pause Overlay Controls (`crates/comply_visuals/src/reception/{types.rs, step_modules.rs, lobby.rs}`, `pause_overlay.rs`):**
    - Add a `CyclePhoticVisorStyle` button action in Reception Step 5 Addendum A (`"Visor Style: Clinical Visor"` / `"Visor Style: Gas Mask"`) gated on session PSE waiver unlock, alongside the existing Display Mode, Waveform, and Visor Seal controls.
    - Add the matching `"Visor Style: ..."` cycle control inside `PausedSafeOverlay` (when unlocked) so subjects can switch between `ClinicalVisor` and `GasMaskRespirator` mid-session and see both the 3D mask geometry and optical aperture mask update immediately upon resuming.
- **Acceptance Criteria:**
  - `comply_safety` unit tests verify `EntrainmentVisorStyle` defaults to `ClinicalVisor`, cycles cleanly through all variants, maps to deterministic `shader_style_index()` values, stays strictly RAM-only on `EntrainmentHeadsetConfig` (never persisted to `profile.toml`), and remains inactive until the two-step session PSE waiver is unlocked and `enabled == true`.
  - `comply_visuals` GPU readback tests verify both `ClinicalVisor` (`visor_style_index == 0.0`) and `GasMaskRespirator` (`visor_style_index == 1.0`, tested in both mono `stereo_eye_flag == 0.0` and stereo left/right `±1.0` modes) blackout pixels outside the circular gas-mask eyepiece aperture(s) when `occlusion_strength == 1.0`—including at `intensity == 0.0`—anchor `PeripheralRing` glow to the circular eyepiece rim, keep the eyepiece center unobstructed, and restore full brightness immediately when `occlusion_strength == 0.0`.
  - `comply_visuals` ECS tests verify spawning `GasMaskRespirator` produces valid `EntrainmentHeadsetRig` + `EntrainmentLightSealCowl` hierarchies with zero `B0004` warnings and stays within `MAX_CHAMBER_TRIANGLE_BUDGET`, mid-session switching between `ClinicalVisor` and `GasMaskRespirator` swaps rig geometry cleanly without orphaned entities, `all_shader_uniform_structs_preserve_16_byte_webgl2_alignment` passes (`64` bytes), and `PausedSafeOverlay` / `EmergencyEjectEvent` clear `occlusion_strength` and `intensity` in 1 frame.
  - Reception Step 5 Addendum A & Pause Overlay tests verify clicking `"Visor Style"` cycles `EntrainmentHeadsetConfig.visor_style` between `ClinicalVisor` and `GasMaskRespirator` and propagates `visor_style_index` into `PhoticVisorSettings`.
  - Native (`cargo test --workspace`, `cargo check -p comply_app --features openxr`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.

---

### FEAT-61: Copy Direct-Launch CLI Arguments from Intake Sign-Off & `--skip-intake` Auto-Start
- **Milestone:** M8 — Polish, Safety & Immersion Refinements
- **Target Crates:** `crates/comply_app`, `crates/comply_visuals`, `crates/comply_director`
- **Depends On:** `FEAT-46`, `FEAT-55`, `FEAT-56`
- **Goal:** Add a **"Copy CLI Arguments"** button at the end of the Reception intake wizard (Step 6 — Safety Review & Intake Sign-Off) that generates and copies the exact shell-safe command-line arguments (or shareable URL query string on Web WASM) needed to launch the fully configured session directly from the CLI without going through the intake form again, paired with a safe `--skip-intake` direct-launch CLI flow and complete CLI flag coverage for all Reception-configurable session settings.
- **Scope & Technical Tasks:**
  - **Direct-Launch `--skip-intake` & Complete CLI Flag Parity (`crates/comply_app/src/cli.rs`, `crates/comply_app/src/main.rs`):**
    - Add `--skip-intake` (with optional alias `--auto-start` and Web query param `skip_intake=1`) to `LaunchConfig`: once boot posture calibration completes and CLI overrides are applied on startup, automatically load `--media` (if provided) or enter Open-Ended Mode (`--no-media`) and dispatch `RequestSessionTransition::to(SessionState::LockInSequence)` without stopping in `IntakeLobby`.
    - Close remaining CLI parity gaps for Reception Step 2–6 settings so a copied command reproduces the exact configured session:
      - **Safety Tier & Explicit Consent Confirmation:** `--safety-tier <strict|gentle|expanded>`, `--confirm-tier3`, and `--confirm-painful`.
      - **Visuals & Video Overrides:** `--spiral-direction <inward|outward>`, `--video-projection <flat|vr180|vr360>`, `--video-stereo <mono|sbs|tb>`.
      - **Audio, Mantras & Hardware:** `--chamber-hum <on|off>`, `--noise-bed <off|pink|brown>`, `--binaural <off|alpha|theta|delta>`, `--synth-gain <0.0..=1.0>`, `--mantra-bank <slug>`, `--mantra-style <teleprompter|drift|pulse>`, `--mic-breath <on|off>`, `--intiface-drive <slug>`, `--intiface-cap <0.0..=1.0>`, `--elastic-haptics <on|off>`, and optional `--designation <TEXT>` (sanitized via `sanitize_session_designation`, strictly RAM-only, never persisted to `profile.toml`).
    - Mirror all newly added flags in `parse_launch_config_from_query_string` for Web WASM URL launches.
    - **Non-Negotiable Safety & Consent Guardrails for `--skip-intake`:**
      - **Never encode or unlock the Flashing Entrainment Headset PSE waiver via CLI:** `EntrainmentHeadsetConfig` / `EntrainmentUnlockState` remain strictly RAM-only and un-bypassable from CLI arguments.
      - **Explicit opt-in consent enforcement:** if `--skip-intake` is passed with `--safety-tier expanded` without `--confirm-tier3`, or with `--gaze-punishment painful` without `--confirm-painful`, refuse to bypass `IntakeLobby` and drop cleanly into Reception Step 6 with an explicit status warning prompting the user to confirm consent.
      - **Missing `--media` path safety:** if `--skip-intake` is passed with a `--media <PATH>` that does not exist or cannot be read, do not silently launch an empty session—fall back into `IntakeLobby` with a clear error message in `IntakeConsentState.status_message`.
  - **Deterministic Shell-Safe CLI Argument Serializer (`crates/comply_visuals/src/reception/` or shared helper):**
    - Implement a pure, deterministic formatter `format_session_cli_args(&CliExportSnapshot) -> CliExportResult` (and `format_session_query_string(&CliExportSnapshot) -> String` for Web WASM) that emits `--skip-intake` plus only active / non-default flags (keeping the copied string concise and readable), including:
      - `--desktop` when running in flatscreen desktop mode, `--stereo-desktop` / `--sbs` / `--swap-eyes`, `--vr-mirror` / `--vr-mirror-framing`, `--media <quoted-path>` or `--no-media`, `--env`, `--visualizer`, `--palette`, `--spiral-direction`, `--mode`, `--end-behavior`, `--posture`, non-default `--armrest-*` / `--ipd-mm` / `--restraint-stretch-m`, all enabled conditioning protocols (`--reality-drift`, `--focus-lock`, `--mind-drain`, `--fractionation`, `--nod-prompts`, `--cognitive-overload`, `--gaze-punishment`, `--pause-on-look-away`, `--gaze-punishment-intiface`), audio/mantra/Intiface/elastic-haptics flags, and `--safety-tier`.
      - Include `--confirm-tier3` and/or `--confirm-painful` **only** when the corresponding Step 6 consent checkbox is checked (`IntakeConsentState.expanded_hypno_acknowledged` / `painful_punishment_acknowledged`); if unchecked, omit `--skip-intake` or warn clearly in the status banner so unconfirmed high-intensity consent is never silently minted.
      - Properly quote/escape `--media`, `--intiface-url`, and `--designation` values containing spaces or special characters for clean paste into Windows PowerShell / CMD and POSIX shells.
      - Return structured notes (`excluded_ram_only_photic: bool`, `missing_consent_gates: Vec<&'static str>`) so the UI can transparently inform the subject if the RAM-only Flashing Entrainment Headset was omitted for medical safety.
  - **Cross-Platform Clipboard Integration (`crates/comply_visuals`):**
    - On **Native (`#[cfg(not(target_arch = "wasm32"))]`)**: write the formatted argument string to the OS clipboard (via `arboard` or native Win32/platform clipboard wrapper) behind an injectable/mockable clipboard sink trait so headless ECS tests run cleanly without touching the host clipboard.
    - On **Web WASM (`#[cfg(target_arch = "wasm32")]`)**: copy the formatted URL query string (`?skip_intake=1&...`) via `web_sys::window().navigator().clipboard().write_text(...)`, reporting a clean status message if browser clipboard permissions deny access.
  - **Reception Step 6 Sign-Off UI (`crates/comply_visuals/src/reception/{step_consent.rs, types.rs, lobby.rs}`):**
    - Add `IntakeButtonAction::CopyCliArguments` and `IntakeLabel::CopyCliArgumentsLabel`.
    - Place a secondary **`"Copy CLI Arguments"`** button (on Web: `"Copy Launch URL Params"`) inside Step 6's `CHECK-IN AUTHORIZATION` card alongside `"Sign Check-In & Enter Chamber"`, accessible via desktop mouse, keyboard, SBS 3D stereo cursor, and VR Clipboard laser/stylus poke.
    - On click: copy the generated string to clipboard, flash brief non-strobing confirmation text on the button (`"Copied CLI Args!"` for `~2.0s`), and display a concise summary + any safety omission notice in `IntakeLabel::StatusLine`.
- **Acceptance Criteria:**
  - Round-trip parser tests in `comply_app` serialize a comprehensive non-default session configuration with `format_session_cli_args`, parse the resulting argument tokens back through `LaunchConfig::try_parse_from(...)` (and `parse_launch_config_from_query_string` for Web), and assert every emitted setting round-trips accurately, including paths with spaces.
  - Startup ECS tests verify `--skip-intake` with valid `--media` or `--no-media` transitions automatically past `IntakeLobby` into `LockInSequence`, while `--skip-intake` with unconfirmed Tier 3 (`--safety-tier expanded` without `--confirm-tier3`), unconfirmed Painful (`--gaze-punishment painful` without `--confirm-painful`), or a nonexistent `--media` file safely falls back to `IntakeLobby` with a status warning.
  - Security & PSE tests verify `format_session_cli_args` NEVER emits any Flashing Entrainment Headset unlock/enable flag even when `EntrainmentUnlockState.unlocked_for_session && EntrainmentHeadsetConfig.enabled` is true, and surfaces a clear status note explaining the RAM-only medical waiver exclusion.
  - Reception Step 6 ECS tests verify clicking `IntakeButtonAction::CopyCliArguments` writes the expected CLI string into the mock clipboard sink, updates button feedback text and `StatusLine`, and works with both media-backed and Open-Ended (`--no-media`) sessions.
  - Native (`cargo test --workspace`, `cargo check -p comply_app --features openxr`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.

---

### FEAT-62: Massage Parlor Conditioning Chamber — "Massage Parlor Sanctuary" (`massage_parlor`)
- **Milestone:** M8 — Polish, Safety & Immersion Refinements
- **Target Crates:** `crates/comply_safety`, `crates/comply_director`, `crates/comply_visuals`, `crates/comply_app`
- **Depends On:** `FEAT-13`, `FEAT-20`, `FEAT-24`, `FEAT-31`, `FEAT-39`, `FEAT-40`, `FEAT-41`, `FEAT-45`, `FEAT-54`, `FEAT-60`
- **Goal:** Add a 9th built-in conditioning chamber, **"Massage Parlor Sanctuary"** (`ENV_MASSAGE_PARLOR = "massage_parlor"`), placing the subject inside a dimly lit, candle-warm private treatment suite with slatted cedar/teak walls, shoji paper screens, bamboo planters, folded linen towels, a massage oil & incense console, Himalayan salt lamps, and warm amber cove lighting designed around deep somatic relaxation, tension-release conditioning, and compliant "valued guest" surrender.
- **Scope & Technical Tasks:**
  1. **Chamber Registry, Theme, Palette & Identity Metadata (`comply_safety`, `comply_director`, `comply_visuals`, `comply_app`):**
     - Define `pub const ENV_MASSAGE_PARLOR: &str = "massage_parlor";` in `comply_director::environment` and register it as the 9th entry in `BUILTIN_ENVIRONMENTS` (`"Massage Parlor Sanctuary"`, triangle budget `58_000`, `supports_dome_retraction: true`).
     - Add `RestraintTheme::SpaTeakBronze` (or `MassageTeak`) with oiled walnut/teak base plinths, quilted ivory/linen upholstery, and warm brushed-bronze hardware, preserving full `FEAT-41` parametric armrest calibration alignment (`RestraintRigState` / `ArmrestOffset`) and `FEAT-39`/`FEAT-40` elastic cuff tethers + controller return haptics.
     - Add `VisualizerPalette::WarmLotusAmber` (warm amber, muted sandalwood bronze, soft rose-coral, and deep espresso-plum shadows) mapped cleanly to `massage_parlor` in `comply_visuals` palette lookup and spiral/visualizer theming.
     - Add `massage_parlor` flavor support for `MantraBankPreset::CalmSurrender` (and optional `SpaMelt` tension-release phrasing), plus RAM-only guest designation `"VALUED GUEST"` in the chamber identity/designation resolver (never persisted).
     - Wire `massage_parlor` into Reception Step 3 chamber selection cards, corridor transom theme preview (`FEAT-54`), and CLI `--environment massage_parlor` validation (`FEAT-61`).
  2. **Procedural Spa Architecture & Props (`crates/comply_app/src/environments.rs` & chamber builder):**
     - Construct an intimate enclosed private treatment suite: dark basalt/slate tile perimeter floor with woven tatami/sisal treatment rug beneath the chair/restraint plinth, slatted cedar/teak wall panels, translucent warm-backlit shoji screen alcoves, and an overhead cedar beam/coffer ceiling whose central recessed skylight/dome retracts smoothly when `supports_dome_retraction` drives `DomeRetraction` / `ChamberReveal`.
     - Add low-poly tactile spa props (zero external assets, strict `<= 58_000` workspace triangle budget):
       - Pair of corner Himalayan salt lamps and recessed shelf pillar candles/tea lights with warm soft-glow emissive cores.
       - Side treatment credenza with amber glass oil bottles, ceramic essential-oil aroma diffuser emitting subtle rising vapor/mist wisps or soft glow ring, and rolled cream spa towels in a woven tray.
       - Potted bamboo / indoor fern planters flanking the shoji alcoves for organic silhouette framing without obstructing the forward media screen or clipboard/UI sightlines.
       - Mounted brass/teak treatment chimes / spa treatment plaque (`SANCTUARY SUITE 09` / `DEEP RELEASE PROTOCOL`) positioned strictly outside the central forward video/visualizer cone.
  3. **Breath-Synced Atmosphere, Conditioning Synergies & Visor Support:**
     - Synchronize shoji cove light intensity, salt lamp pulse, and optional aroma diffuser mist/glow ring smoothly to the session `BreathPacer` / entrainment phase (gentle warm inhale swell, slow golden exhale dim) — strictly smooth non-flashing curves (`<= 0.4 Hz` breath cadence) so PSE safety guarantees remain untouched outside an explicitly unlocked flashing visor session.
     - Provide soothing somatic/relaxation conditioning prompt & mantra phrasing options tailored to `massage_parlor` (heavy limbs, warm oil, deep muscle melt, surrender to the therapist's pace), plus warm amber dimming rather than harsh strobe during opt-in Gaze Enforcement (`FEAT-45` / `FEAT-52` respects subject-chosen punishment mode explicitly while defaulting atmospheric feedback to warm amber tension cues).
     - Ensure clean visual integration with `FEAT-59` full light-seal entrainment headset cowl and `FEAT-60` visor style selection (`Clinical` / `GasMask` / future styles) without z-fighting or geometry clipping against the lounge chair headrest/armrests.
  4. **Nine-Chamber Parity & Workspace Verification:**
     - Update chamber registry counts, exhaustive theme/palette match arms, Reception Step 3 layout grid/carousel pagination (accommodating 9 chambers cleanly on both desktop and VR clipboard), and CLI/WASM serialization tests.
- **Acceptance Criteria:**
  - `BUILTIN_ENVIRONMENTS` includes `"massage_parlor"` (`"Massage Parlor Sanctuary"`) as the 9th built-in chamber, with measured procedural geometry staying strictly within its `58_000` triangle budget (`cargo test` / mesh budget assertion).
  - Reception Step 3 displays `"Massage Parlor Sanctuary"` selectable on Desktop, VR Clipboard, and Web WASM, previews its warm teak/amber lighting through the reception corridor transom (`FEAT-54`), and `--environment massage_parlor` round-trips through `FEAT-61` CLI serialization and startup launch tests.
  - Entering the session spawns the complete procedural massage suite cleanly with `FEAT-41` armrest calibration aligned, `FEAT-39`/`FEAT-40` elastic wrist tethers/haptics functioning, `DomeRetraction` skylight opening smoothly, and zero overlapping/clipping props inside the central video sightline or subject reach envelope.
  - Breath-synced shoji/salt-lamp illumination varies smoothly without high-frequency flicker under default PSE settings, and `FEAT-59`/`FEAT-60` visors render cleanly inside the chamber.
  - Native (`cargo test --workspace`, `cargo check -p comply_app --features openxr`) and Web WASM (`cargo check --workspace --target wasm32-unknown-unknown --no-default-features --features web`) builds pass with zero errors or warnings.
