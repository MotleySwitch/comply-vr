#[cfg(not(target_arch = "wasm32"))]
use std::fs;
use std::path::{Path, PathBuf};

use bevy::ecs::resource::Resource;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// Supported sidecar filename extensions (case-insensitive; `.comply.toml` also matches `.toml`).
pub const SUPPORTED_SIDECAR_EXTENSIONS: &[&str] = &["toml", "srt", "lrc"];

/// Returns `true` when `filename` ends with `.comply.toml`, `.toml`, `.srt`, or `.lrc`.
pub fn is_supported_sidecar_filename(filename: &str) -> bool {
    let lower = filename.trim().to_ascii_lowercase();
    lower.ends_with(".comply.toml")
        || lower.ends_with(".toml")
        || lower.ends_with(".srt")
        || lower.ends_with(".lrc")
}

/// Classifies a sidecar filename without reading disk.
pub fn sidecar_kind_from_filename(filename: &str) -> Option<SidecarKind> {
    let lower = filename.trim().to_ascii_lowercase();
    if lower.ends_with(".comply.toml") || lower.ends_with(".toml") {
        Some(SidecarKind::ComplyToml)
    } else if lower.ends_with(".srt") {
        Some(SidecarKind::Srt)
    } else if lower.ends_with(".lrc") {
        Some(SidecarKind::Lrc)
    } else {
        None
    }
}

/// Visual presentation style for timed mantras and sidecar captions.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MantraTextStyle {
    /// Crisp high-legibility subtitle strip at lower-focal depth.
    Teleprompter,
    /// Gentle slow vertical drift & smooth alpha fade at focal center.
    #[default]
    SoftDrift,
    /// Subtle calm rhythmic breathing pulse (strictly bounded by `SafetyConfig` PSE limits).
    RhythmicPulse,
}

impl MantraTextStyle {
    pub const fn next(self) -> Self {
        match self {
            Self::SoftDrift => Self::Teleprompter,
            Self::Teleprompter => Self::RhythmicPulse,
            Self::RhythmicPulse => Self::SoftDrift,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Teleprompter => "Teleprompter",
            Self::SoftDrift => "Soft Drift",
            Self::RhythmicPulse => "Rhythmic Pulse",
        }
    }
}

/// Optional tactile controller pulse attached to a sidecar cue (consumed by `comply_haptics` in FEAT-19).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CueHapticPulse {
    pub intensity: f32,
    pub duration_ms: u32,
}

impl CueHapticPulse {
    pub fn sanitized(self) -> Self {
        let intensity = if self.intensity.is_finite() {
            self.intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            intensity,
            duration_ms: self.duration_ms.clamp(20, 2_000),
        }
    }
}

/// Optional session defaults embedded in a `.comply.toml` sidecar file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SidecarDefaults {
    pub visualizer: Option<String>,
    pub primary_color: Option<[f32; 3]>,
    pub accent_color: Option<[f32; 3]>,
    pub ambient_hum_gain: Option<f32>,
}

/// A single timestamped sidecar cue (from `.comply.toml`, `.srt`, or `.lrc`).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineCue {
    /// Trigger timestamp in seconds relative to `MediaClock` PTS.
    pub time_sec: f64,
    /// Explicit end timestamp (populated for `.srt`; `None` for `.comply.toml`/`.lrc`).
    pub end_time_sec: Option<f64>,
    pub phase: Option<String>,
    pub text: Option<String>,
    pub text_style: Option<MantraTextStyle>,
    pub primary_color: Option<[f32; 3]>,
    pub accent_color: Option<[f32; 3]>,
    pub spiral_speed: Option<f32>,
    pub vignette_strength: Option<f32>,
    pub visor_distance_m: Option<f32>,
    pub haptic_pulse: Option<CueHapticPulse>,
}

/// Source format of an auto-discovered sidecar choreography or caption file.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum SidecarKind {
    #[default]
    None,
    ComplyToml,
    Srt,
    Lrc,
}

/// Sorted timeline of sidecar cues auto-discovered alongside the loaded user media file.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CueTimeline {
    pub kind: SidecarKind,
    pub source_path: Option<PathBuf>,
    pub title: Option<String>,
    pub recommended_environment: Option<String>,
    pub default_end_mode: Option<String>,
    pub defaults: SidecarDefaults,
    pub cues: Vec<TimelineCue>,
}

impl CueTimeline {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn is_empty(&self) -> bool {
        self.cues.is_empty() && self.source_path.is_none()
    }

    /// Auto-discovers and loads a sibling sidecar matching `<media_stem>` in priority order:
    /// 1. `<stem>.comply.toml`
    /// 2. `<stem>.srt`
    /// 3. `<stem>.lrc`
    ///
    /// Also merges `.srt`/`.lrc` captions if a `.comply.toml` exists alongside them without text cues.
    #[cfg(target_arch = "wasm32")]
    pub fn discover_for_media(_media_path: &Path) -> Self {
        Self::default()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn discover_for_media(media_path: &Path) -> Self {
        let Some(parent) = media_path.parent() else {
            return Self::default();
        };
        let Some(stem) = media_path.file_stem().and_then(|s| s.to_str()) else {
            return Self::default();
        };

        let toml_path = parent.join(format!("{stem}.comply.toml"));
        let srt_path = parent.join(format!("{stem}.srt"));
        let lrc_path = parent.join(format!("{stem}.lrc"));

        if toml_path.is_file() {
            match fs::read_to_string(&toml_path).and_then(|s| {
                parse_comply_toml(&s, Some(toml_path.clone()))
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            }) {
                Ok(mut timeline) => {
                    info!(
                        target: "comply::media",
                        path = %toml_path.display(),
                        cues = timeline.cues.len(),
                        "Loaded .comply.toml sidecar choreography"
                    );
                    // Optionally merge sibling .srt/.lrc captions if the TOML has no text cues.
                    let has_text = timeline.cues.iter().any(|c| c.text.is_some());
                    if !has_text {
                        if let Ok(raw) = fs::read_to_string(&srt_path) {
                            let srt = parse_srt(&raw, Some(srt_path));
                            timeline.cues.extend(srt.cues);
                            sort_cues(&mut timeline.cues);
                        } else if let Ok(raw) = fs::read_to_string(&lrc_path) {
                            let lrc = parse_lrc(&raw, Some(lrc_path));
                            timeline.cues.extend(lrc.cues);
                            sort_cues(&mut timeline.cues);
                        }
                    }
                    return timeline;
                }
                Err(err) => {
                    warn!(
                        target: "comply::media",
                        path = %toml_path.display(),
                        error = %err,
                        "Failed to parse .comply.toml sidecar; checking caption fallbacks"
                    );
                }
            }
        }

        if srt_path.is_file()
            && let Ok(raw) = fs::read_to_string(&srt_path)
        {
            let timeline = parse_srt(&raw, Some(srt_path.clone()));
            info!(
                target: "comply::media",
                path = %srt_path.display(),
                cues = timeline.cues.len(),
                "Loaded .srt sidecar captions"
            );
            return timeline;
        }

        if lrc_path.is_file()
            && let Ok(raw) = fs::read_to_string(&lrc_path)
        {
            let timeline = parse_lrc(&raw, Some(lrc_path.clone()));
            info!(
                target: "comply::media",
                path = %lrc_path.display(),
                cues = timeline.cues.len(),
                "Loaded .lrc sidecar captions"
            );
            return timeline;
        }

        Self::default()
    }

    /// Parses a single in-memory sidecar file (`.comply.toml`, `.srt`, or `.lrc`).
    pub fn from_memory_file(filename: &str, contents: &str) -> Result<Self, String> {
        let source = Some(PathBuf::from(filename));
        match sidecar_kind_from_filename(filename) {
            Some(SidecarKind::ComplyToml) => parse_comply_toml(contents, source),
            Some(SidecarKind::Srt) => Ok(parse_srt(contents, source)),
            Some(SidecarKind::Lrc) => Ok(parse_lrc(contents, source)),
            _ => Err(format!(
                "Unsupported sidecar format '{filename}' (expected .comply.toml, .srt, or .lrc)"
            )),
        }
    }

    /// Parses and prioritizes/merges a set of in-memory `(filename, contents)` sidecar attachments.
    ///
    /// Mirrors disk discovery priority: `.comply.toml` choreography takes precedence and merges
    /// `.srt` (or `.lrc`) captions if the TOML contains no text cues; otherwise falls back to
    /// `.srt`, then `.lrc`.
    pub fn from_memory_files(files: &[(String, String)]) -> Result<Self, String> {
        if files.is_empty() {
            return Ok(Self::default());
        }

        let toml_entry = files
            .iter()
            .find(|(name, _)| sidecar_kind_from_filename(name) == Some(SidecarKind::ComplyToml));
        let srt_entry = files
            .iter()
            .find(|(name, _)| sidecar_kind_from_filename(name) == Some(SidecarKind::Srt));
        let lrc_entry = files
            .iter()
            .find(|(name, _)| sidecar_kind_from_filename(name) == Some(SidecarKind::Lrc));

        if let Some((toml_name, toml_raw)) = toml_entry {
            match parse_comply_toml(toml_raw, Some(PathBuf::from(toml_name))) {
                Ok(mut timeline) => {
                    let has_text = timeline.cues.iter().any(|c| c.text.is_some());
                    if !has_text {
                        if let Some((srt_name, srt_raw)) = srt_entry {
                            let srt = parse_srt(srt_raw, Some(PathBuf::from(srt_name)));
                            timeline.cues.extend(srt.cues);
                            sort_cues(&mut timeline.cues);
                        } else if let Some((lrc_name, lrc_raw)) = lrc_entry {
                            let lrc = parse_lrc(lrc_raw, Some(PathBuf::from(lrc_name)));
                            timeline.cues.extend(lrc.cues);
                            sort_cues(&mut timeline.cues);
                        }
                    }
                    info!(
                        target: "comply::media",
                        file = %toml_name,
                        cues = timeline.cues.len(),
                        "Loaded in-memory .comply.toml sidecar choreography"
                    );
                    return Ok(timeline);
                }
                Err(err) => {
                    if srt_entry.is_none() && lrc_entry.is_none() {
                        return Err(err);
                    }
                    warn!(
                        target: "comply::media",
                        file = %toml_name,
                        error = %err,
                        "Failed to parse in-memory .comply.toml; falling back to caption sidecar"
                    );
                }
            }
        }

        if let Some((srt_name, srt_raw)) = srt_entry {
            let timeline = parse_srt(srt_raw, Some(PathBuf::from(srt_name)));
            info!(
                target: "comply::media",
                file = %srt_name,
                cues = timeline.cues.len(),
                "Loaded in-memory .srt sidecar captions"
            );
            return Ok(timeline);
        }

        if let Some((lrc_name, lrc_raw)) = lrc_entry {
            let timeline = parse_lrc(lrc_raw, Some(PathBuf::from(lrc_name)));
            info!(
                target: "comply::media",
                file = %lrc_name,
                cues = timeline.cues.len(),
                "Loaded in-memory .lrc sidecar captions"
            );
            return Ok(timeline);
        }

        Err(format!(
            "Unsupported sidecar attachment '{}' (expected .comply.toml, .srt, or .lrc)",
            files[0].0
        ))
    }
}

fn sort_cues(cues: &mut [TimelineCue]) {
    cues.sort_by(|a, b| a.time_sec.total_cmp(&b.time_sec));
}

/// Parses `#RRGGBB` (or `RRGGBB`) hex color strings into normalized sRGB `[f32; 3]`.
pub fn parse_hex_rgb(input: &str) -> Option<[f32; 3]> {
    let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0])
}

#[derive(Debug, Deserialize)]
struct RawComplyToml {
    #[allow(dead_code)]
    schema_version: Option<u32>,
    title: Option<String>,
    recommended_environment: Option<String>,
    default_end_mode: Option<String>,
    #[serde(default)]
    defaults: RawComplyDefaults,
    #[serde(default)]
    cues: Vec<RawComplyCue>,
}

#[derive(Debug, Default, Deserialize)]
struct RawComplyDefaults {
    visualizer: Option<String>,
    primary_color: Option<String>,
    accent_color: Option<String>,
    ambient_hum_gain: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct RawComplyCue {
    time_sec: f64,
    end_time_sec: Option<f64>,
    phase: Option<String>,
    text: Option<String>,
    text_style: Option<MantraTextStyle>,
    primary_color: Option<String>,
    accent_color: Option<String>,
    spiral_speed: Option<f32>,
    vignette_strength: Option<f32>,
    visor_distance_m: Option<f32>,
    haptic_pulse: Option<CueHapticPulse>,
}

/// Parses a `.comply.toml` choreography document into a sorted [`CueTimeline`].
pub fn parse_comply_toml(
    content: &str,
    source_path: Option<PathBuf>,
) -> Result<CueTimeline, String> {
    let raw: RawComplyToml =
        toml::from_str(content).map_err(|e| format!("TOML syntax error: {e}"))?;

    let defaults = SidecarDefaults {
        visualizer: raw.defaults.visualizer,
        primary_color: raw
            .defaults
            .primary_color
            .as_deref()
            .and_then(parse_hex_rgb),
        accent_color: raw.defaults.accent_color.as_deref().and_then(parse_hex_rgb),
        ambient_hum_gain: raw
            .defaults
            .ambient_hum_gain
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 0.50)),
    };

    let mut cues = Vec::with_capacity(raw.cues.len());
    for c in raw.cues {
        if !c.time_sec.is_finite() || c.time_sec < 0.0 {
            continue;
        }
        cues.push(TimelineCue {
            time_sec: c.time_sec,
            end_time_sec: c.end_time_sec.filter(|e| e.is_finite() && *e >= c.time_sec),
            phase: c.phase,
            text: c
                .text
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            text_style: c.text_style,
            primary_color: c.primary_color.as_deref().and_then(parse_hex_rgb),
            accent_color: c.accent_color.as_deref().and_then(parse_hex_rgb),
            spiral_speed: c.spiral_speed.filter(|v| v.is_finite()),
            vignette_strength: c.vignette_strength.filter(|v| v.is_finite()),
            visor_distance_m: c.visor_distance_m.filter(|v| v.is_finite()),
            haptic_pulse: c.haptic_pulse.map(CueHapticPulse::sanitized),
        });
    }
    sort_cues(&mut cues);

    Ok(CueTimeline {
        kind: SidecarKind::ComplyToml,
        source_path,
        title: raw.title,
        recommended_environment: raw.recommended_environment,
        default_end_mode: raw.default_end_mode,
        defaults,
        cues,
    })
}

fn parse_srt_timestamp(raw: &str) -> Option<f64> {
    let clean = raw.trim().replace(',', ".");
    let mut parts = clean.split(':');
    let h: f64 = parts.next()?.trim().parse().ok()?;
    let m: f64 = parts.next()?.trim().parse().ok()?;
    let s: f64 = parts.next()?.trim().parse().ok()?;
    if h.is_finite() && m.is_finite() && s.is_finite() && h >= 0.0 && m >= 0.0 && s >= 0.0 {
        Some(h * 3600.0 + m * 60.0 + s)
    } else {
        None
    }
}

fn strip_simple_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// Parses a standard SubRip (`.srt`) subtitle file into a sorted [`CueTimeline`].
pub fn parse_srt(content: &str, source_path: Option<PathBuf>) -> CueTimeline {
    let normalized = content.replace("\r\n", "\n");
    let mut cues = Vec::new();

    for block in normalized.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let Some(arrow_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let mut ts = lines[arrow_idx].split("-->");
        let (Some(start_raw), Some(end_raw)) = (ts.next(), ts.next()) else {
            continue;
        };
        let (Some(start), Some(end)) =
            (parse_srt_timestamp(start_raw), parse_srt_timestamp(end_raw))
        else {
            continue;
        };

        let text = lines[arrow_idx + 1..]
            .iter()
            .map(|l| strip_simple_tags(l))
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            continue;
        }

        cues.push(TimelineCue {
            time_sec: start,
            end_time_sec: Some(end.max(start + 0.25)),
            phase: None,
            text: Some(text),
            text_style: Some(MantraTextStyle::Teleprompter),
            primary_color: None,
            accent_color: None,
            spiral_speed: None,
            vignette_strength: None,
            visor_distance_m: None,
            haptic_pulse: None,
        });
    }

    sort_cues(&mut cues);
    CueTimeline {
        kind: SidecarKind::Srt,
        source_path,
        title: None,
        recommended_environment: None,
        default_end_mode: None,
        defaults: SidecarDefaults::default(),
        cues,
    }
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (m_str, s_str) = tag.split_once(':')?;
    let m: f64 = m_str.trim().parse().ok()?;
    let s: f64 = s_str.trim().parse().ok()?;
    if m.is_finite() && s.is_finite() && m >= 0.0 && s >= 0.0 {
        Some(m * 60.0 + s)
    } else {
        None
    }
}

/// Parses an `.lrc` timed lyrics / affirmation file (including multi-timestamp lines) into [`CueTimeline`].
pub fn parse_lrc(content: &str, source_path: Option<PathBuf>) -> CueTimeline {
    let mut title = None;
    let mut cues = Vec::new();

    for raw_line in content.lines() {
        let mut rest = raw_line.trim();
        if rest.is_empty() {
            continue;
        }

        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let inside = &rest[1..close];
            if let Some(t) = parse_lrc_timestamp(inside) {
                timestamps.push(t);
            } else if let Some(val) = inside.strip_prefix("ti:") {
                let clean = val.trim();
                if !clean.is_empty() {
                    title = Some(clean.to_string());
                }
            }
            rest = rest[close + 1..].trim();
        }

        let text = rest.trim();
        if timestamps.is_empty() || text.is_empty() {
            continue;
        }
        for t in timestamps {
            cues.push(TimelineCue {
                time_sec: t,
                end_time_sec: None,
                phase: None,
                text: Some(text.to_string()),
                text_style: Some(MantraTextStyle::SoftDrift),
                primary_color: None,
                accent_color: None,
                spiral_speed: None,
                vignette_strength: None,
                visor_distance_m: None,
                haptic_pulse: None,
            });
        }
    }

    sort_cues(&mut cues);
    CueTimeline {
        kind: SidecarKind::Lrc,
        source_path,
        title,
        recommended_environment: None,
        default_end_mode: None,
        defaults: SidecarDefaults::default(),
        cues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_comply_toml_srt_lrc_and_auto_discovers_siblings() {
        // 1. Parse full DESIGN_SPEC .comply.toml schema
        let toml_doc = r##"
schema_version = 1
title = "Deep Focus Conditioning"
recommended_environment = "clinical_chamber"
default_end_mode = "aftercare"

[defaults]
visualizer = "lissajous_spiral"
primary_color = "#00E5FF"
accent_color = "#9D4EDD"
ambient_hum_gain = 0.25

[[cues]]
time_sec = 600.0
phase = "peak"
text = "EMPTY. FOCUSED. OBEDIENT."
text_style = "soft_drift"
visor_distance_m = 1.85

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
"##;
        let parsed = parse_comply_toml(toml_doc, None).expect("valid comply.toml");
        assert_eq!(parsed.title.as_deref(), Some("Deep Focus Conditioning"));
        assert_eq!(parsed.cues.len(), 3);
        // Must be sorted chronologically regardless of input order!
        assert_eq!(parsed.cues[0].time_sec, 0.0);
        assert_eq!(parsed.cues[1].time_sec, 180.0);
        assert_eq!(parsed.cues[2].time_sec, 600.0);
        assert_eq!(parsed.cues[2].text_style, Some(MantraTextStyle::SoftDrift));
        assert_eq!(parsed.cues[1].haptic_pulse.unwrap().duration_ms, 600);
        assert!(parsed.defaults.primary_color.is_some());

        // 2. Parse .srt captions with multi-line & HTML tags
        let srt_doc = "1\n00:00:02,500 --> 00:00:06,000\n<i>Breathe deeply</i>\nand let go.\n\n2\n00:01:00,000 --> 00:01:04,500\nFocus on the center.\n";
        let srt = parse_srt(srt_doc, None);
        assert_eq!(srt.kind, SidecarKind::Srt);
        assert_eq!(srt.cues.len(), 2);
        assert!((srt.cues[0].time_sec - 2.5).abs() < 1e-6);
        assert!((srt.cues[0].end_time_sec.unwrap() - 6.0).abs() < 1e-6);
        assert_eq!(
            srt.cues[0].text.as_deref(),
            Some("Breathe deeply\nand let go.")
        );

        // 3. Parse .lrc with multi-timestamp line
        let lrc_doc =
            "[ti:Calm Drift]\n[00:10.50][01:05.00]Sink deeper now\n[00:25.00]Everything softens\n";
        let lrc = parse_lrc(lrc_doc, None);
        assert_eq!(lrc.kind, SidecarKind::Lrc);
        assert_eq!(lrc.title.as_deref(), Some("Calm Drift"));
        assert_eq!(lrc.cues.len(), 3);
        assert!((lrc.cues[0].time_sec - 10.5).abs() < 1e-6);
        assert!((lrc.cues[1].time_sec - 25.0).abs() < 1e-6);
        assert!((lrc.cues[2].time_sec - 65.0).abs() < 1e-6);

        // 4. Auto-discovery priority: .comply.toml > .srt > .lrc
        let dir = tempdir().unwrap();
        let mp3 = dir.path().join("demo.mp3");
        fs::write(&mp3, b"audio").unwrap();
        fs::write(dir.path().join("demo.lrc"), lrc_doc).unwrap();
        assert_eq!(CueTimeline::discover_for_media(&mp3).kind, SidecarKind::Lrc);

        fs::write(dir.path().join("demo.srt"), srt_doc).unwrap();
        assert_eq!(CueTimeline::discover_for_media(&mp3).kind, SidecarKind::Srt);

        fs::write(dir.path().join("demo.comply.toml"), toml_doc).unwrap();
        let discovered = CueTimeline::discover_for_media(&mp3);
        assert_eq!(discovered.kind, SidecarKind::ComplyToml);
        assert_eq!(discovered.cues.len(), 3);
    }

    #[test]
    fn parses_and_merges_in_memory_sidecars() {
        let toml_no_text = r##"
title = "In-Memory Sync"
[[cues]]
time_sec = 0.0
phase = "induction"
spiral_speed = 0.3
[[cues]]
time_sec = 10.0
phase = "deepening"
vignette_strength = 0.45
"##;
        let srt_doc = "1\n00:00:04,000 --> 00:00:08,000\nHold focus here.\n";
        let lrc_doc = "[00:02.00]Drift slowly.\n";

        let single_toml =
            CueTimeline::from_memory_file("session.comply.toml", toml_no_text).expect("toml");
        assert_eq!(single_toml.kind, SidecarKind::ComplyToml);
        assert_eq!(single_toml.cues.len(), 2);

        let single_srt = CueTimeline::from_memory_file("CAPS.SRT", srt_doc).expect("srt");
        assert_eq!(single_srt.kind, SidecarKind::Srt);
        assert_eq!(single_srt.cues[0].text.as_deref(), Some("Hold focus here."));

        let single_lrc = CueTimeline::from_memory_file("lyrics.lrc", lrc_doc).expect("lrc");
        assert_eq!(single_lrc.kind, SidecarKind::Lrc);
        assert_eq!(single_lrc.cues[0].text.as_deref(), Some("Drift slowly."));

        assert!(CueTimeline::from_memory_file("notes.txt", "ignored").is_err());

        // Merging .comply.toml without text cues + .srt sorts all cues chronologically.
        let merged = CueTimeline::from_memory_files(&[
            ("session.comply.toml".to_string(), toml_no_text.to_string()),
            ("session.srt".to_string(), srt_doc.to_string()),
        ])
        .expect("merged");
        assert_eq!(merged.kind, SidecarKind::ComplyToml);
        assert_eq!(merged.cues.len(), 3);
        assert_eq!(merged.cues[0].time_sec, 0.0);
        assert_eq!(merged.cues[1].time_sec, 4.0);
        assert_eq!(merged.cues[1].text.as_deref(), Some("Hold focus here."));
        assert_eq!(merged.cues[2].time_sec, 10.0);

        // Invalid TOML with no caption fallback returns Err.
        let invalid = CueTimeline::from_memory_files(&[(
            "broken.comply.toml".to_string(),
            "not = [valid toml".to_string(),
        )]);
        assert!(invalid.is_err());
    }
}
