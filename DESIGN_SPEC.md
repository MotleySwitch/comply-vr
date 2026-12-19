# Project Specification & Technical Design Document
## Working Title: **COMPLY // VR** *(Forceful Conditioning & Hypnosis-Meditation VR Experience)*

- **Document Version:** 0.1 (Initial Architecture & Design Specification)
- **Target Engine:** Bevy Engine (`0.19` / `0.20` ecosystem, Rust)
- **Target Runtime:** OpenXR (`bevy_mod_xr` + `bevy_mod_openxr`) with Desktop Flatscreen Dev Mode
- **Primary Genre:** Interactive VR Hypnosis / Meditation / Bring-Your-Own-Media (BYOM) Sensory Experience

---

## 1. Executive Summary & Product Vision

### 1.1 High-Level Concept
**COMPLY // VR** is a seated/reclined virtual reality hypnosis and meditation experience built around a **consensual "forceful brainwashing" / sci-fi conditioning chamber** aesthetic. Unlike passive VR media players (e.g., Bigscreen or Skybox) or fixed-script hypnosis apps, COMPLY // VR lets listeners **bring their own audio or video files** and wraps them in a reactive, theatrical VR conditioning environment.

The core fantasy balances **diegetic helplessness and inescapable focus** (descending optical visors, mechanical chair restraints, narrowing peripheral tunnels, "override denied" terminals, escalating visual entrainment) with **ironclad real-world user safety, comfort, and instant control**.

### 1.2 Design Pillars
1. **Bring Your Own Media, Zero-Config Magic:** Any local audio file (`.mp3`, `.flac`, `.ogg`, `.wav`, `.m4a`) or video file (`.mp4`, `.mkv`, `.webm`, including flat and 180°/360° VR video) immediately drives chamber lighting, hypnotic shaders, haptics, and pacing via real-time audio DSP—with optional sidecar cue files (`.toml`, `.srt`, `.lrc`) for handcrafted precision.
2. **Consensual Theater, Unbreakable Safety:** The *"forceful"* element is strictly theatrical and opt-in. A hardware-level **Instant Eject / Safeword** always bypasses the fiction immediately, and a mandatory **Photosensitivity Limiter** guards visual output in hardware shaders.
3. **Comfort-First Entrapment:** Feeling "locked in" in VR must never induce cybersickness. Camera orientation is never forcibly hijacked; instead, entrapment is achieved via diegetic head-mounted optical rigs, dynamic vignetting, spatial audio cues, and soft gaze-recapture mechanics.
4. **Playful Surrender Loop:** Optional lightweight interactive mechanics turn passive listening into an engaging meditative game—allowing users to either *playfully resist* (watching diegetic countermeasures overwhelm their resistance) or *surrender into stillness* (using HMD/controller steadiness and breathing cadence to deepen visual immersion).
5. **Ergonomic for Real Trance & Sleep:** Full support for **reclined / lying-down calibration**, hands-free gaze interaction, and a configurable **Sleep / Trance-End Mode** that fades silently to black rather than jolting the listener awake.

---

## 2. Safety, Consent & VR Comfort Architecture

Because this experience combines hypnosis, sensory immersion, and consensual non-consent (CNC) themes, safety systems are designed as **first-class architectural invariants** rather than UI afterthoughts.

### 2.1 The Two-Layer Control Model
Every input and UI element strictly belongs to one of two layers:

| Layer | Purpose | Behavior | Visual Language |
| :--- | :--- | :--- | :--- |
| **Diegetic Layer (In-Fiction)** | Enhances the "forceful conditioning" roleplay | Fake "Abort / Release Restraints" levers or resistance gestures that playfully fail (*"COMPLIANCE OVERRIDE ACTIVE"*) | Industrial amber/crimson/cyan chamber displays, retro-clinical typography |
| **Meta-Safety Layer (Out-of-Fiction)** | Real user control, health, and consent | **Cannot be disabled, delayed, or spoofed** by any preset, cue file, or visual effect | Clean, high-contrast neutral white overlay; distinct chime; instant halt |

### 2.2 Hard-Wired Instant Eject (Safeword)
- **Physical Chord:** Holding both controller **Menu/System-adjacent buttons + Triggers** for `0.6s` (or pressing `Esc` / `Space` twice on keyboard, or triple-tapping a dedicated gaze-free controller chord).
- **Immediate Effect (< 50ms):**
  1. Smoothly ramps media audio to `0.0` over `150ms` (prevents startling pops).
  2. Kills all hypnotic shaders, strobes, and haptics on the next frame.
  3. Transitions the scene immediately into the brightly lit, calm **Safe / Grounding Room** (or exits cleanly to desktop/OpenXR home).
- **Architectural Enforcement:** The `SafetyWatchdogPlugin` runs in `PreUpdate` with exclusive priority over `SessionDirectorPlugin` and reads raw OpenXR action state directly.

### 2.3 Photosensitivity & Optical Comfort Guardrails
Hypnotic visuals can pose photosensitive epilepsy (PSE) and eye-strain risks if unconstrained.
- **Shader-Level Temporal Luminance Limiter:** A mandatory post-process pass tracks frame-to-frame average and localized luminance deltas and clamps flash transitions.
- **Selectable Safety Tiers (Configured at Pre-Session Intake):**
  - **Tier 1 — Strict Safe (Default):** Zero strobing; all pulses are slow sinusoidal curves `<= 1.0 Hz`; max contrast modulation capped at 35%; smooth spiral rotation (`<= 0.4 rad/s`).
  - **Tier 2 — Gentle Entrainment:** Smooth sinusoidal pulsing up to `2.5 Hz` (strictly below the 3–65 Hz high-risk PSE band); moderate contrast.
  - **Tier 3 — Expanded Hypno (Explicit Opt-In Warning):** Allows faster rhythmic accents and text flashes, still forbidding full-screen hard-square flashes between `3 Hz` and `60 Hz` and enforcing max luminance delta limits.

### 2.4 VR Comfort & Reclined Calibration
- **Zero Forced Camera Rotation:** Never override HMD yaw/pitch/roll.
- **Reclined / Lying-Down Pitch Calibration:** Hypnosis listeners frequently lie in bed or recline. During Intake, clicking **"Calibrate Posture"** captures current HMD pitch/yaw and applies an inverse `ReclineOffset` transform to the chamber root so "looking straight up at the ceiling" becomes "looking comfortably forward into the visor/chamber."
- **Optical Convergence Comfort:** All focal screens, text mantras, and spirals default to a comfortable `1.8m – 3.0m` virtual focal distance to minimize vergence-accommodation fatigue.

---

## 3. Core User Journey & Session State Machine

```mermaid
stateDiagram-v2
    [*] --> BootCalibration
    BootCalibration --> IntakeLobby: OpenXR Ready & Posture Calibrated

    IntakeLobby --> LockInSequence: User Selects Media & Confirms Consent
    IntakeLobby --> [*]: Quit

    LockInSequence --> ConditioningActive: Visor Sealed & Media Starts

    ConditioningActive --> PausedSafeOverlay: Meta-Pause Input
    PausedSafeOverlay --> ConditioningActive: Resume
    PausedSafeOverlay --> IntakeLobby: Abort to Lobby

    ConditioningActive --> AwakeningSequence: Media Ends (Standard Mode)
    ConditioningActive --> SleepFadeOut: Media Ends (Sleep Mode)

    AwakeningSequence --> AftercareRoom: Restraints Released
    AftercareRoom --> IntakeLobby: Return to Lobby
    AftercareRoom --> [*]: Exit

    SleepFadeOut --> [*]: Blackout & Idle Power Save

    LockInSequence --> EmergencySafeRoom: Hardware Safeword
    ConditioningActive --> EmergencySafeRoom: Hardware Safeword
    AwakeningSequence --> EmergencySafeRoom: Hardware Safeword
    EmergencySafeRoom --> IntakeLobby: Grounded & Ready
```

### 3.1 Phase Breakdown

#### Phase 0: Intake Lobby (Neutral & Grounded)
- **Aesthetic:** Clean, softly lit minimalist lounge/terminal—deliberately *not* hypnotic so the user configures everything with a clear head.
- **Actions:**
  - **Media Browser:** Pick local audio/video file (supports drag-and-drop on desktop mirror + in-VR directory browser + recent playlist history). Auto-detects matching sidecar files (`filename.toml`, `filename.srt`, `filename.lrc`).
  - **Session Profile:** Choose Environment, Mode (*Active Resistance* vs. *Passive Surrender*), End Behavior (*Aftercare Awakening* vs. *Sleep Fade-Out*), and Photosensitivity Tier.
  - **Optional Custom Mantra Bank:** User can type/load short phrases (e.g., *"Breathe deep"*, *"Let go"*, *"Focus"*) for audio-only or overlay sessions.
  - **Consent & Start Gate:** Displays active Safeword chord reminder and posture calibration button before launching.

#### Phase 1: Capture & Lock-In (`10s – 30s`, skippable)
- The neutral lobby lights power down; chamber architecture materializes or shutters descend around the listener.
- **Diegetic Theater:**
  - Mechanical armrests and shoulder harnesses smoothly close around the avatar's seated silhouette (rendered cleanly without uncanny IK arms—using sleek minimalist harness geometry + spatial hydraulic audio).
  - An articulated overhead **Conditioning Visor / Display Rig** lowers smoothly into the user's forward field of view.
  - Optional controller haptic thuds accompany each mechanical latch.
  - A diegetic status display cycles: `SUBJECT DETECTED -> CALIBRATING FOCUS -> NEURAL LOCK ENGAGED`, seamlessly cross-fading into the user's media playback.

#### Phase 2: Conditioning & Immersion (Duration of User Media)
- The user's audio or video takes center stage while the **Session Director** orchestrates visual depth, lighting, haptics, and interactive feedback across 4 normalized progress stages (unless overridden by a sidecar cue file):
  1. **Induction (`0% – 20%`):** Chamber settles; gentle rhythmic breathing pacer; peripheral distraction dimming begins.
  2. **Deepening (`20% – 65%`):** Visual shaders deepen; chamber ambient lighting syncs tightly to vocal energy / video colors; "Resistance" meter drains as stillness increases.
  3. **Peak Conditioning (`65% – 90%`):** Maximum immersion; minimal HUD clutter; deepest tunnel/spiral layers; subtle mantra overlays (if enabled); tightest comfortable gaze framing.
  4. **Transition (`90% – 100%`):** Either prepares for Awakening (gradually lifting tunnel vignette) or Sleep Fade-Out (slowly lowering luminance and shader velocity toward calm darkness).

#### Phase 3A: Awakening & Aftercare (Standard Mode)
- Restraints disengage with crisp mechanical release sounds; the optical visor retracts upward.
- Warm morning-light environment fades in.
- Optional 30–60 second **Grounding Sequence**: gentle chime, deep-breath prompt, hand-wiggle check ("Tap triggers to confirm awareness"), and session summary.

#### Phase 3B: Sleep / Trance-End Mode
- Designed for bedtime hypnosis or open-ended meditation files.
- Over the final `30s` (or `15s` post-media), all visuals smoothly dim to pure OLED black (`#000000`), ambient machinery fades out, haptics disable, and the app enters a low-GPU-utilization idle state so the headset can rest or sleep naturally without waking the listener.

---

## 4. Gameplay Mechanics & Interactive Systems

To make COMPLY // VR feel like an evocative **VR game/experience** rather than a flat media player, four interlocking systems respond continuously to the listener.

### 4.1 Mode Selection: Passive Surrender vs. Active Resistance
- **Passive Surrender Mode (Meditation-First):** Hands-free. Controllers can be set down entirely. Focuses on HMD gaze steadiness, breathing/stillness depth, and seamless audio-reactive progression.
- **Active Resistance Mode (Playful Forceful Fantasy):** Controllers remain active for theatrical interaction:
  - A glowing diegetic **"RELEASE / ABORT"** button sits within reach on the armrest. Pressing it triggers a dramatic chamber response: warning klaxon chirp (volume-capped so it never overwhelms the audio file), `"OVERRIDE DENIED — INCREASING CONDITIONING GAIN"`, a brief haptic buzz, and a momentary surge in spiral intensity before draining the diegetic **Resistance Bar** further.
  - Trying to pull controllers outward against the virtual wrist restraints triggers subtle haptic tension and metallic creak audio, reinforcing the tactile illusion of being held gently in place.
  - *Crucial Rule:* No resistance action ever pauses, breaks, or ruins the underlying hypnosis audio/video; every reaction enhances the audio without masking speech clarity.

### 4.2 Comfort-Safe Gaze Capture System
Instead of forcibly turning the user's head, the system tracks angular deviation $\theta$ between the HMD forward vector and the primary focal target:
- **Deadzone ($\theta < 12^\circ$):** Pure clarity. Focal media at 100% sharpness; ambient chamber noise quiet; **Focus/Depth Meter** steadily builds.
- **Drift Zone ($12^\circ \le \theta < 32^\circ$):** Subtle peripheral narrowing (dark mechanical shutter vignette eases in); gentle directional audio hum pulls attention back toward center; soft glowing chevron markers guide eyes back.
- **Look-Away Zone ($\theta \ge 32^\circ$ for $> 1.5\text{s}$):**
  - *Recapture Visor Option (Toggleable):* A translucent holographic projection of the focal screen / spiral smoothly glides along a damped spring curve (`spring-damper` at comfortable angular velocity) to softly re-enter the user's gaze, embodying the "you can't look away" theme without any camera hijack.
  - *Audio Ducking Feedback (Toggleable):* Subtle low-pass filter softens peripheral room ambience while keeping the focal voice centered, creating natural magnetic pull back to center.

### 4.3 Stillness & Trance-Depth Proxy
Computes a continuous normalized `trance_depth: f32` (`0.0` to `1.0`) from non-intrusive telemetry:
1. **HMD Micro-Motion Variance:** Rolling 5-second RMS of angular velocity and positional jitter. Lower movement -> higher stillness score.
2. **Controller Rest State:** Detects whether hands are resting calmly (or controllers placed down/idle).
3. **Optional Breath-Pacer Sync (Experimental / Opt-In):**
   - If the user enables HMD microphone input (processed strictly locally in RAM, never recorded), a low-pass envelope detector identifies slow rhythmic exhalations (`4–8` breaths/min) and synchronizes the chamber's ambient breathing glow with the user's real breath.
4. **Effect of `trance_depth`:** Smoothly drives visual layering (e.g., fading out technical telemetry HUD elements so the field of view becomes purer, deepening harmonic chamber resonance, softening edge lighting).

### 4.4 Haptic Feedback & Extensible Peripheral API
- **Built-In OpenXR Controller Haptics:** Low-amplitude rhythmic pulses mapped to sub-bass (`20–80 Hz`), vocal cadence peaks, or mechanical lock-in events.
- **Modular Haptic Sink Trait (`HapticOutput`):** Abstracted behind a Rust trait so future optional community plugins (e.g., WebSocket client for **Intiface Central / Buttplug.io** or bHaptics vests) can subscribe to the exact same normalized `HapticEvent` stream (`intensity`, `frequency`, `channel`) without touching core game logic.

---

## 5. Bring Your Own Media (BYOM) Specification

### 5.1 Supported Media Formats & Playback Modes
| Media Type | Containers / Codecs | Presentation Modes in VR |
| :--- | :--- | :--- |
| **Flat Video** | `.mp4`, `.mkv`, `.webm`, `.mov` (H.264, H.265/HEVC, VP9, AV1) | Curved Monolith Screen, Eye-Close Optical Visor, Multi-CRT Monitor Wall, Floating Void Frame |
| **VR Stereo / Dome Video** | 180° SBS/TB, 360° Equirectangular Mono/SBS/TB | Chamber walls retract into a seamless 180°/360° projection dome while keeping optional translucent conditioning HUD/visor framing |
| **Audio-Only** | `.mp3`, `.flac`, `.ogg`, `.opus`, `.wav`, `.m4a`, `.aac` | Full-focus Procedural Hypnotic Visualizer inside the chosen Chamber + optional mantra text & reactive geometry |

### 5.2 Audio-Only Procedural Visualizers
When the user brings an audio-only hypnosis or meditation track, the focal display runs a composable **WGSL Shader Visualizer Stack** driven in real time by the audio DSP resource:
1. **Base Hypnotic Field (Choose 1 or Blend):**
   - *Logarithmic Spiral:* Counter-rotating multi-arm spiral with smooth chromatic drift.
   - *Concentric Depth Tunnel:* Infinite geometric rings receding along the Z-axis, accelerating gently with vocal cadence.
   - *Clinical CRT Oscilloscope:* Retro phosphor-green/cyan radial waveform and Lissajous figures sculpted directly by stereo audio phase (looks extraordinary with stereo/binaural hypnosis files!).
   - *Neural Lattice / Sacred Geometry:* Slowly morphing wireframe mandalas breathing with low-frequency envelopes.
2. **Voice-Reactive Core Layer:** A central focal orb/aperture that expands, brightens, or ripples strictly in response to the **Human Speech Band (`300 Hz – 3.4 kHz`)**, giving the speaker's voice a hypnotic physical presence.
3. **Optional Mantra / Text Overlay Layer:**
   - Displays timed captions from `.srt`/`.lrc`, custom user mantras, or sidecar cues.
   - Supports three visual styles: *Crisp Teleprompter*, *Soft Drift* (slow alpha fade at focal center), or *Subtle Rhythmic Pulse* (always bounded by the Photosensitivity Limiter).

### 5.3 Zero-Config Real-Time Audio Choreography
Even with zero sidecar metadata, the `AudioDspPlugin` analyzes the incoming PCM stream in real time to make every track feel purposefully choreographed:
- **Sub-Bass / Bass (`20 – 150 Hz`):** Drives chamber floor/wall light pulse, controller haptic rumble, and tunnel depth speed.
- **Vocal Presence / VAD (`300 – 3400 Hz`):** Detects when the hypnotist/guide is actively speaking vs. pausing. During speech, focal core locks sharp and ambient chamber machinery ducks `-6 dB`; during pauses, slow spiral drift and breathing rings bloom gently.
- **Stereo Difference (`L - R` Correlation):** Detects stereo panning effects (common in dual-voice / binaural hypnosis tracks) and subtly shifts spatial accent lights left/right to match the speaker's position in the listener's head.
- **Dynamic Energy Envelope:** Automatically tracks long-term loudness (`30s` rolling average) to recognize quiet meditative passages vs. intense climactic moments.

### 5.4 Optional Sidecar Choreography Format (`.toml`)
Power users and hypnosis audio creators can distribute an optional sidecar file alongside their media (e.g., `session_01.mp3` + `session_01.comply.toml`) to script exact moments:

```toml
schema_version = 1
title = "Deep Focus Conditioning"
recommended_environment = "clinical_chamber"
default_end_mode = "aftercare" # or "sleep_fade"

[defaults]
visualizer = "lissajous_spiral"
primary_color = "#00E5FF"
accent_color = "#9D4EDD"
ambient_hum_gain = 0.25

[[cues]]
time_sec = 0.0
phase = "induction"
text = "BREATHE IN... LET THE VISOR LOCK."
spiral_speed = 0.25
vignette_strength = 0.20

[[cues]]
time_sec = 180.0
phase = "deepening"
primary_color = "#7B2CBF"
spiral_speed = 0.45
vignette_strength = 0.50
haptic_pulse = { intensity = 0.35, duration_ms = 600 }

[[cues]]
time_sec = 600.0
phase = "peak"
text = "EMPTY. FOCUSED. OBEDIENT."
text_style = "soft_drift"
visor_distance_m = 1.85

[[cues]]
time_sec = 1080.0
phase = "awakening"
vignette_strength = 0.0
primary_color = "#FFD166"
```

*(Note: Sidecar files can **never** disable the Safeword, override the user's Photosensitivity Tier, or raise volume above the user's master gain cap.)*

---

## 6. Environments, Art Direction & Audio Design

### 6.1 Initial Environment Roster (MVP -> v1.0)
1. **The Clinical Conditioning Chamber (MVP Flagship):**
   - Sleek, dark matte sci-fi laboratory with brushed gunmetal ribs, subtle recessed volumetric light strips, ergonomic reclining chair silhouette with articulating restraints, and a descending curved glass visor rig.
   - Real-time ambient light bleed: For video playback, an 8-zone edge-color sampler tints the chamber ribs and glass reflections to match the video frame.
2. **Retro-CRT Mind Lab (v0.5):**
   - 1980s/90s analog cybernetics aesthetic. Stacked curved CRT monitors humming softly, reel-to-reel tape decks spinning in sync with audio playback, phosphor scanline shaders, analog VU meters driven by live FFT bands.
3. **The Monolith Void (v0.5 — Minimalist / High-FPS):**
   - Infinite dark obsidian space with a single towering luminous focal monolith (or seamless 180°/360° dome), floating acoustic rings, and zero architectural clutter—ideal for pure meditation or low-spec standalone headsets.

### 6.2 Spatial Audio Architecture
- **Primary Media Stream:** Clean, uncompressed stereo or binaural pass-through (never corrupted by unwanted room reverb so binaural beats and ASMR panning remain 100% intact!).
- **Diegetic Chamber Audio Bed (Optional / Mixable):**
  - Low-volume spatialized soundscapes (soft ventilation hum, hydraulic lock-in clicks, subtle CRT coil whine, distant mechanical relays).
  - Automatic **Vocal Ducking:** Side-chained against the media's vocal-band detector so chamber SFX never compete with the narrator's voice.
- **Optional Built-In Entrainment Synthesizer (`AudioBed`):**
  - Pure Rust DSP generator (using `fundsp` or custom oscillator nodes) allowing users to optionally layer soft pink/brown noise or gentle binaural/isochronic carrier tones (Alpha `8–12 Hz`, Theta `4–7 Hz`) underneath plain spoken-word files.

---

## 7. Bevy Technical Architecture

### 7.1 Target Rust & Bevy Stack
Targeting the modern **Bevy `0.19` / `0.20`** ecosystem:

| Subsystem | Recommended Crates | Rationale |
| :--- | :--- | :--- |
| **Core Engine** | `bevy` (`0.19` / `0.20`) | ECS, PBR rendering, WGSL custom materials/post-process, async task pools |
| **VR / OpenXR** | `bevy_mod_xr` (`0.6.x`), `bevy_mod_openxr` (`0.6.x`) | Cross-platform OpenXR (SteamVR, Oculus/Meta Link, Virtual Desktop, Monado, Quest Android) |
| **Media Decoding (Video + Audio)** | `ffmpeg-next` *(primary)* or `gstreamer` (`bevy_gstreamer`) | Broad codec coverage (H.264/HEVC/AV1/VP9 + all audio formats), hardware decode support |
| **Pure-Rust Audio Fallback** | `symphonia` | Zero-C-dependency audio decoding for lightweight audio-only builds / testing |
| **Audio Output & DSP Sync** | `cpal`, `ringbuf` (lock-free SPSC) | Deterministic hardware-clock A/V sync & direct PCM tap without engine latency drift |
| **Real-Time FFT & DSP** | `rustfft`, `realfft`, `fundsp` | High-performance spectrum analysis, VAD filtering, optional pink noise / binaural bed |
| **Config & Sidecar Parsing** | `serde`, `toml`, `srtlib` / custom `.lrc` parser | Clean typed schemas for presets, user safety profiles, and cue sheets |
| **Native File Picker (Desktop)** | `rfd` | Native OS file dialog on the desktop companion mirror window |

> **Packaging Note (Windows/Linux):** For easiest user distribution on Windows PCVR without external runtime installs, bundling LGPL-compliant shared FFmpeg DLLs alongside the binary (via `ffmpeg-next`) or shipping a GStreamer runtime bundle is recommended. Audio-only decoding via `symphonia` ensures unit tests and CI run cleanly without native FFmpeg libraries installed.

### 7.2 Cargo Workspace Structure
```text
vr-game/
├── Cargo.toml                  # Workspace manifest
├── assets/
│   ├── shaders/
│   │   ├── yuv_video.wgsl          # GPU NV12/YUV420P -> RGBA conversion + stereo UV crop
│   │   ├── hypno_spiral.wgsl       # Procedural logarithmic spiral & depth tunnel
│   │   ├── crt_oscilloscope.wgsl   # Stereo Lissajous & waveform phosphor shader
│   │   ├── chamber_vignette.wgsl   # Comfort-safe peripheral shutter vignette
│   │   └── pse_limiter.wgsl        # Mandatory Photosensitivity temporal luminance clamp
│   ├── models/                     # glTF chamber, chair, restraint, visor rigs
│   └── audio/                      # Hydraulic SFX, chimes, ambient loops
└── crates/
    ├── comply_app/             # Binary entry point, CLI flags (--desktop, --media), plugin wiring
    ├── comply_xr/              # OpenXR rig, reclined posture offset, gaze/stillness telemetry, desktop sim
    ├── comply_safety/          # Hard-wired safeword watchdog, PSE limiter uniforms, safe room controller
    ├── comply_media/           # Threaded decoder, A/V PTS clock, GPU texture upload, sidecar cue loader
    ├── comply_dsp/             # Lock-free PCM tap, FFT spectrum, VAD, stereo correlation, synth bed
    ├── comply_director/        # Session state machine, surrender/resistance math, cue execution
    ├── comply_visuals/         # Custom Bevy Materials, edge-color ambient lighting, diegetic HUD/mantras
    └── comply_haptics/         # OpenXR haptics driver + extensible HapticSink trait
```

### 7.3 Media Decode, GPU Upload & Audio DSP Pipeline
Keeping VR locked at **90 Hz – 120 Hz** (`8.3ms – 11.1ms` frame budget) requires strict isolation between media decoding and Bevy's main/render threads.

```mermaid
flowchart LR
    File["User Media File\n(MP4 / MKV / MP3 / FLAC)"] --> Demux["Decoder Worker Thread\n(FFmpeg / Symphonia)"]

    Demux -->|"Decoded Audio PCM"| AudioRing["Lock-Free RingBuffer\n(Audio Playback)"]
    AudioRing --> CPAL["CPAL Audio Output\n(Master Hardware Clock)"]
    CPAL -->|"Current Audio PTS"| Clock["Atomic MediaClock"]

    AudioRing -->|"PCM Tap Copy"| DSPThread["DSP / FFT Worker\n(rustfft + VAD)"]
    DSPThread -->|"Triple-Buffered Snapshot"| DspRes["Bevy Resource:\nAudioTelemetry"]

    Demux -->|"Decoded YUV420/NV12\n+ Video PTS"| VideoQueue["Bounded Frame Queue\n(Capacity: 3)"]
    Clock --> SyncSys["Bevy Update System:\nVideoSyncSystem"]
    VideoQueue --> SyncSys
    SyncSys -->|"Upload Y & UV Planes"| GPUImg["Assets<Image>\n(R8Unorm + Rg8Unorm)"]
    GPUImg --> Shader["WGSL Video Material\n(YUV->RGBA + Stereo + Edge Sample)"]
    DspRes --> Visuals["Hypno Shaders,\nChamber Lights & Haptics"]
```

**Why GPU YUV Conversion Matters:**
Decoding a 4K 60fps VR video to full `RGBA8` on the CPU consumes `~1.9 GB/s` of memory bandwidth and heavy `swscale` CPU time. Uploading raw `NV12` (`Y` as `R8Unorm` full-res + `UV` as `Rg8Unorm` half-res) cuts CPU-to-GPU upload bandwidth by **62.5%** and performs BT.709 color conversion virtually for free inside `yuv_video.wgsl`.

### 7.4 Core ECS Architecture (Resources, Components, Messages, Schedules)

#### Key States & Schedules
```rust
#[derive(States, Debug, Clone, Eq, PartialEq, Hash, Default)]
pub enum SessionState {
    #[default]
    BootCalibration,
    IntakeLobby,
    LockInSequence,
    ConditioningActive,
    PausedSafeOverlay,
    AwakeningSequence,
    AftercareRoom,
    SleepFadeOut,
    EmergencySafeRoom,
}

#[derive(SystemSet, Debug, Clone, Eq, PartialEq, Hash)]
pub enum ComplySet {
    SafetyWatchdog,     // Runs FIRST in PreUpdate; cannot be blocked
    XrTelemetry,        // HMD gaze angle, micro-motion, controller state
    MediaSync,          // Pulls latest video frame & AudioTelemetry snapshot
    DirectorLogic,      // Updates resistance/surrender, phase progress, cues
    VisualAndHaptics,   // Updates WGSL material uniforms, lights, haptics
}
```

#### Core Resources
- `SafetyConfig`: Active `PhotosensitivityTier`, max master volume, safeword chord config, `emergency_triggered: bool`.
- `PostureCalibration`: `recline_quat: Quat`, `origin_offset: Vec3`, `visor_distance_m: f32`.
- `MediaSessionHandle`: Active file path, `MediaKind` (`AudioOnly`, `FlatVideo`, `Vr180Sbs`, `Vr360Mono`, etc.), duration, playback state, atomic master PTS.
- `AudioTelemetry`: Smoothed real-time DSP snapshot updated every frame:
  - `rms_total: f32`, `sub_bass: f32`, `bass: f32`, `vocal_energy: f32`, `highs: f32`
  - `voice_active: bool`, `stereo_pan: f32` (`-1.0..1.0`), `long_term_energy: f32`
  - `waveform_samples: [f32; 128]` (for CRT oscilloscope shader)
- `ConditioningState`:
  - `mode: ConditioningMode` (`PassiveSurrender` | `ActiveResistance`)
  - `normalized_progress: f32` (`0.0..1.0`)
  - `gaze_deviation_deg: f32`
  - `stillness_score: f32` (`0.0..1.0`)
  - `trance_depth: f32` (`0.0..1.0`)
  - `diegetic_resistance: f32` (`1.0..0.0`)
- `CueTimeline`: Parsed sidecar `.toml`/`.srt`/`.lrc` events indexed by timestamp.

#### Key Components
- `FocalAnchor`: Marks the primary visual target for gaze deviation math.
- `ConditioningVisorRig`: Controls animated lowering/retracting and optional soft gaze-recapture spring damping.
- `RestraintPart { latch_order: u8, closed_transform: Transform, open_transform: Transform }`: Drives animated mechanical lock-in / release.
- `ReactiveChamberLight { band: FrequencyBand, edge_zone: Option<u8> }`: Syncs chamber emissives and point lights to audio DSP or video edge colors.
- `MantraTextDisplay`: World-space text entity for timed captions and affirmations.

### 7.5 Photosensitivity Limiter Post-Process (`pse_limiter.wgsl`)
Rather than trusting every individual visualizer shader or user-provided video to be flash-safe, a dedicated fullscreen post-process node in Bevy's render graph inspects the rendered scene:
1. Computes downsampled frame luminance (`16x16` average luminance history texture).
2. Compares current luminance against previous frame luminance using an exponential moving average tied to `SafetyConfig.tier`.
3. If rapid high-contrast flashing is detected (including from a user's own flashing hypnosis video when in **Strict Safe** mode), the shader smoothly blends toward the temporally damped luminance envelope, capping effective flash rate and contrast swing.
4. Enforces `SafetyTier` hard limits on all procedural shader uniforms (`pulse_hz`, `contrast_amp`, `spiral_rad_s`) on the CPU before upload as a first line of defense.

### 7.6 Desktop Flatscreen Simulator Mode
Developing VR apps solely inside a headset is slow. `comply_xr` provides a compile-time/runtime `--desktop` fallback:
- Replaces the OpenXR camera rig with a mouse-look (`Right-Click + Drag`) camera and simulated `WASD`/recline pitch controls.
- Emulates left/right controllers via keyboard hotkeys (`Q`/`E` for resistance/trigger, `Esc` x2 for Safeword).
- Renders the exact same shaders, media decoder, DSP pipeline, and state machine so 90% of iteration happens instantaneously on desktop.

---

## 8. User Preferences & Persistent Data Schema

Stored locally in the OS config directory (`~/.config/comply-vr/` or `%APPDATA%\comply-vr\`), strictly **offline and private** (zero telemetry, zero cloud sync, zero media-path analytics):

```toml
# profile.toml
[safety]
photosensitivity_tier = "strict_safe" # strict_safe | gentle_entrainment | expanded_hypno
master_volume_cap = 0.85
enable_video_flash_damping = true
safeword_hold_ms = 600

[comfort]
default_posture = "reclined"          # upright | reclined
visor_distance_m = 2.1
enable_gaze_recapture_visor = true
enable_vignette_narrowing = true
max_vignette_strength = 0.55

[session_defaults]
environment = "clinical_chamber"
conditioning_mode = "active_resistance"
end_behavior = "aftercare"            # aftercare | sleep_fade
enable_ambient_chamber_sfx = true
ambient_sfx_gain = 0.25
enable_controller_haptics = true
haptic_gain = 0.60

[privacy]
remember_recent_files = false         # Off by default for user privacy!
```

---

## 9. Performance Budgets & Target Platforms

| Metric | PCVR Target (Primary MVP) | Standalone OpenXR / Quest (Stretch) |
| :--- | :--- | :--- |
| **Frame Rate** | Locked `90 Hz` (or `120 Hz` on Valve Index / Quest Link) | Locked `72 Hz` / `90 Hz` |
| **Frame Budget (CPU + GPU)** | `< 9.5 ms` total at 90 Hz | `< 11.0 ms` total at 72 Hz |
| **Media Decode Latency** | `< 20 ms` A/V drift tolerance (auto-corrected via PTS) | Hardware MediaCodec / Vulkan video decode |
| **Scene Complexity** | `< 80k` tris chamber, baked AO + 2 dynamic accent lights + emissives | `< 25k` tris, unlit/emissive + single directional light |
| **VR Rendering Features** | MSAA 4x, multiview stereo (`bevy_mod_openxr`), zero expensive screen-space GI | MSAA 4x, foveated rendering where supported |

---

## 10. Phased Development Roadmap & Milestones

### Milestone 0: Engine Skeleton & Safety Foundation (`Weeks 1–2`)
- Initialize Cargo workspace (`comply_app`, `comply_xr`, `comply_safety`).
- Integrate `bevy` + `bevy_mod_xr` + `bevy_mod_openxr` alongside `--desktop` simulator mode.
- Implement `ReclineOffset` posture calibration and HMD gaze/stillness telemetry.
- Build `SafetyWatchdogPlugin` (instant Safeword chord -> Safe Room) and `SessionState` machine.
- **Exit Criteria:** Can launch in VR and Desktop, calibrate reclined posture, and trigger instant transition to Safe Room from any state.

### Milestone 1: BYOM Audio Engine & Procedural Hypno Shaders (`Weeks 3–5`)
- Implement `comply_media` audio playback (`symphonia` + `cpal` + `ringbuf` master clock) and `comply_dsp` (`rustfft`, VAD, stereo correlation).
- Build core WGSL visualizer shaders (`hypno_spiral.wgsl`, `crt_oscilloscope.wgsl`) + `pse_limiter.wgsl` post-process.
- Create minimal Intake Lobby file picker (`rfd` desktop + in-VR list) to load any local `.mp3`/`.wav`/`.flac`.
- **Exit Criteria:** Dropping in an arbitrary hypnosis MP3 produces smooth, zero-stutter, voice-reactive hypnotic visuals locked to 90 FPS in VR.

### Milestone 2: Video Playback & Conditioning Chamber (`Weeks 6–9`)
- Add FFmpeg video decode pipeline with GPU `NV12 -> RGBA` WGSL shader (`yuv_video.wgsl`) supporting Flat, Curved, and 180°/360° Stereo projections.
- Build the flagship **Clinical Conditioning Chamber** (greybox -> stylized glTF): animated chair restraints, descending optical visor, 8-zone video edge-color ambient lighting.
- Implement Lock-In, Awakening/Aftercare, and Sleep Fade-Out sequences.
- **Exit Criteria:** A 4K 60fps MP4 or 180° VR video plays smoothly inside the chamber with synced audio, reactive chamber lights, and clean lock-in/awakening transitions.

### Milestone 3: Gameplay Loop, Sidecars & Haptics (`Weeks 10–12`)
- Implement **Active Resistance** interactions (diegetic "Override Denied" armrest controls, virtual restraint tension haptics) and **Passive Surrender** stillness/trance-depth curve.
- Implement comfort-safe Gaze Capture (vignette narrowing + optional soft recapture visor).
- Add `.comply.toml`, `.srt`, and `.lrc` sidecar parser + world-space Mantra Text layer.
- Integrate OpenXR controller haptics + `HapticSink` trait.
- **Exit Criteria:** Full end-to-end session playable in both Active Resistance and Passive Surrender modes with timed cues and haptics.

### Milestone 4: Content Polish & v1.0 Hardening (`Weeks 13–16`)
- Add secondary environments (*Retro-CRT Mind Lab*, *Monolith Void*).
- Add optional built-in ambient synthesizer bed (pink/brown noise + gentle binaural tones).
- Comprehensive comfort testing (seated + lying-down 45-minute endurance tests), memory leak checks on long 2-hour video files, and strict verification of all 3 Photosensitivity Tiers.

---

## 11. Key Technical Risks & Mitigations

| Risk | Severity | Mitigation |
| :--- | :---: | :--- |
| **Bevy / `bevy_mod_openxr` Version Churn** | High | Pin workspace versions strictly (`bevy` + matching `bevy_mod_xr` / `bevy_mod_openxr` release) and isolate XR glue strictly inside `crates/comply_xr`. |
| **FFmpeg Native Linking Friction on Windows** | Medium | Provide a clean Cargo feature split: `default = ["audio-symphonia", "video-ffmpeg"]` so developers can build/test audio & shaders with pure Rust while CI/releases bundle prebuilt LGPL FFmpeg DLLs. |
| **A/V Drift Over Long Sessions (60–120 min)** | Medium | Never track time via Bevy `Time::delta()` for media sync; always anchor video presentation timestamps directly to the CPAL hardware audio sample clock. |
| **Cybersickness from Entrapment Visuals** | High | Hard architectural rule prohibiting HMD rotation overrides; maintain a stationary diegetic chamber horizon reference and test reclined mode extensively. |
| **Unexpected Strobing in User-Supplied Videos** | High | Enforce `pse_limiter.wgsl` on the final composited buffer (not just procedural shaders) when `enable_video_flash_damping` is active. |
