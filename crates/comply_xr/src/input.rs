use bevy::ecs::resource::Resource;
use bevy::math::{Vec2, Vec3};
use bevy::transform::components::Transform;

/// Active XR runtime backend selected at startup.
#[derive(Resource, Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum XrBackendMode {
    #[default]
    DesktopSimulator,
    OpenXr,
}

/// Identifies the left or right tracked controller/hand.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum HandSide {
    Left,
    Right,
}

/// Threshold at which an analog trigger or grip counts as digitally pressed.
pub const ANALOG_PRESS_THRESHOLD: f32 = 0.75;

/// Local-space offset from `RigHand` controller/aim origin back to the anatomical wrist cuff socket
/// (meters: slightly below and behind the palm center so wrist cuffs wrap naturally around the wrist).
pub const WRIST_CUFF_LOCAL_OFFSET: Vec3 = Vec3::new(0.0, -0.018, 0.105);

/// Hardware-agnostic pose and button state for a single VR controller (or desktop proxy).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControllerSnapshot {
    pub tracked: bool,
    /// Pose relative to the tracking root (`RigRoot`).
    pub local_pose: Transform,
    /// World-space pose after `RigRoot` / `ReclineOffset` transforms.
    pub world_pose: Transform,
    /// Analog trigger pull (`0.0..=1.0`).
    pub trigger: f32,
    pub trigger_pressed: bool,
    /// Analog grip squeeze (`0.0..=1.0`).
    pub grip: f32,
    pub grip_pressed: bool,
    /// Controller menu / secondary system-adjacent button.
    pub menu_pressed: bool,
    /// Analog thumbstick / joystick direction (`-1.0..=1.0` on each axis).
    pub joystick: Vec2,
}

impl Default for ControllerSnapshot {
    fn default() -> Self {
        Self {
            tracked: false,
            local_pose: Transform::IDENTITY,
            world_pose: Transform::IDENTITY,
            trigger: 0.0,
            trigger_pressed: false,
            grip: 0.0,
            grip_pressed: false,
            menu_pressed: false,
            joystick: Vec2::ZERO,
        }
    }
}

impl ControllerSnapshot {
    pub fn set_trigger(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.trigger = clamped;
        self.trigger_pressed = clamped >= ANALOG_PRESS_THRESHOLD;
    }

    pub fn set_grip(&mut self, value: f32) {
        let clamped = value.clamp(0.0, 1.0);
        self.grip = clamped;
        self.grip_pressed = clamped >= ANALOG_PRESS_THRESHOLD;
    }

    /// Returns normalized `(index_curl, grip_curl, thumb_curl)` in `0.0..=1.0` for hand articulation.
    pub fn finger_curls(&self) -> (f32, f32, f32) {
        let index = self.trigger.clamp(0.0, 1.0);
        let grip = self.grip.clamp(0.0, 1.0);
        let thumb = (grip * 0.75 + index * 0.25).clamp(0.0, 1.0);
        (index, grip, thumb)
    }

    /// Computes the world-space position of the anatomical wrist cuff attachment socket on this hand.
    pub fn wrist_socket_world_pos(&self) -> Vec3 {
        self.world_pose.transform_point(WRIST_CUFF_LOCAL_OFFSET)
    }
}

/// Out-of-fiction meta-input signals (safeword, pause, posture calibration).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MetaInputSnapshot {
    /// True while the hardware safeword chord (or desktop equivalent) is held.
    pub safeword_chord_held: bool,
    /// Single-frame pulse when the quick-tap safeword key (`Esc`) is pressed.
    pub safeword_quick_tap: bool,
    /// Single-frame pulse when the meta-pause input (`Space` / pause toggle) is pressed.
    pub pause_toggled: bool,
    /// Single-frame pulse when posture recalibration (`C` / calibrate button) is pressed.
    pub calibrate_posture_pressed: bool,
}

/// Unified hardware-agnostic XR tracking and input snapshot consumed by all downstream crates.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct XrInputSnapshot {
    pub mode: XrBackendMode,
    pub session_running: bool,
    pub head_tracked: bool,
    /// Head pose relative to `RigRoot`.
    pub head_local_pose: Transform,
    /// Head pose in world space.
    pub head_world_pose: Transform,
    pub left: ControllerSnapshot,
    pub right: ControllerSnapshot,
    pub meta: MetaInputSnapshot,
}

impl Default for XrInputSnapshot {
    fn default() -> Self {
        Self {
            mode: XrBackendMode::DesktopSimulator,
            session_running: false,
            head_tracked: false,
            head_local_pose: Transform::IDENTITY,
            head_world_pose: Transform::IDENTITY,
            left: ControllerSnapshot::default(),
            right: ControllerSnapshot::default(),
            meta: MetaInputSnapshot::default(),
        }
    }
}

impl XrInputSnapshot {
    pub fn controller(&self, side: HandSide) -> &ControllerSnapshot {
        match side {
            HandSide::Left => &self.left,
            HandSide::Right => &self.right,
        }
    }

    /// Returns `true` when the dual-controller hardware safeword chord (both Menu + Trigger)
    /// or desktop safeword chord is actively held.
    pub fn is_safeword_chord_held(&self) -> bool {
        let dual_controller_chord = self.left.menu_pressed
            && self.left.trigger_pressed
            && self.right.menu_pressed
            && self.right.trigger_pressed;
        dual_controller_chord || self.meta.safeword_chord_held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_values_clamp_and_set_pressed_flags() {
        let mut hand = ControllerSnapshot::default();
        hand.set_trigger(0.5);
        assert_eq!(hand.trigger, 0.5);
        assert!(!hand.trigger_pressed);

        hand.set_trigger(1.5);
        assert_eq!(hand.trigger, 1.0);
        assert!(hand.trigger_pressed);

        hand.set_grip(-0.2);
        assert_eq!(hand.grip, 0.0);
        assert!(!hand.grip_pressed);

        hand.set_grip(0.8);
        assert!(hand.grip_pressed);
    }

    #[test]
    fn hardware_safeword_chord_requires_both_hands_menu_and_trigger() {
        let mut snap = XrInputSnapshot::default();
        assert!(!snap.is_safeword_chord_held());

        snap.left.menu_pressed = true;
        snap.left.set_trigger(1.0);
        snap.right.menu_pressed = true;
        assert!(!snap.is_safeword_chord_held());

        snap.right.set_trigger(1.0);
        assert!(snap.is_safeword_chord_held());
    }
}
