use std::sync::{Arc, Mutex};

use bevy::ecs::resource::Resource;

use crate::input::HandSide;

/// Low-level controller vibration command queued for the active OpenXR backend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XrHapticCommand {
    /// Apply vibration pulse to a specific hand controller.
    Pulse {
        hand: HandSide,
        amplitude: f32,
        frequency_hz: f32,
        duration_ns: i64,
    },
    /// Immediately halt all active vibration (`0ms` residual) on a hand controller.
    Stop { hand: HandSide },
}

/// Thread-safe bridge queue connecting `comply_haptics::OpenXrHapticSink` to `comply_xr`'s OpenXR runtime.
///
/// Cloning shares the same underlying command queue so `OpenXrHapticSink` can push commands inside
/// `HapticSink::send` / `HapticSink::stop_all` while `openxr_backend` drains them directly to OpenXR.
#[derive(Resource, Debug, Clone, Default)]
pub struct XrHapticOutputQueue {
    commands: Arc<Mutex<Vec<XrHapticCommand>>>,
}

const MAX_QUEUED_HAPTIC_COMMANDS: usize = 64;

impl XrHapticOutputQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, cmd: XrHapticCommand) {
        if let Ok(mut guard) = self.commands.lock() {
            if guard.len() >= MAX_QUEUED_HAPTIC_COMMANDS {
                guard.remove(0);
            }
            guard.push(cmd);
        }
    }

    /// Immediately discards any pending pulse commands and queues hard `Stop` commands for both hands.
    pub fn stop_all_immediately(&self) {
        if let Ok(mut guard) = self.commands.lock() {
            guard.clear();
            guard.push(XrHapticCommand::Stop {
                hand: HandSide::Left,
            });
            guard.push(XrHapticCommand::Stop {
                hand: HandSide::Right,
            });
        }
    }

    pub fn drain_all(&self) -> Vec<XrHapticCommand> {
        if let Ok(mut guard) = self.commands.lock() {
            std::mem::take(&mut *guard)
        } else {
            Vec::new()
        }
    }

    pub fn pending_len(&self) -> usize {
        self.commands.lock().map(|g| g.len()).unwrap_or(0)
    }
}
