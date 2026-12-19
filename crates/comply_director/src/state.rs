use bevy::ecs::message::Message;
use bevy::state::state::States;

/// Top-level application lifecycle state machine for COMPLY // VR.
#[derive(States, Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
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

impl SessionState {
    /// Returns `true` when transitioning from `self` to `target` is allowed by the session state graph.
    pub const fn can_transition_to(self, target: Self) -> bool {
        use SessionState::*;
        match (self, target) {
            (BootCalibration, IntakeLobby | LockInSequence) => true,
            (IntakeLobby, LockInSequence | EmergencySafeRoom) => true,
            (LockInSequence, ConditioningActive | EmergencySafeRoom) => true,
            (
                ConditioningActive,
                PausedSafeOverlay | AwakeningSequence | SleepFadeOut | EmergencySafeRoom,
            ) => true,
            (
                PausedSafeOverlay,
                ConditioningActive | AwakeningSequence | IntakeLobby | EmergencySafeRoom,
            ) => true,
            (AwakeningSequence, AftercareRoom | EmergencySafeRoom) => true,
            (AftercareRoom, IntakeLobby) => true,
            (SleepFadeOut, IntakeLobby | EmergencySafeRoom) => true,
            (EmergencySafeRoom, IntakeLobby) => true,
            _ => false,
        }
    }

    /// Returns `true` for states where the user is actively inside a conditioning session.
    pub const fn is_active_session(self) -> bool {
        matches!(
            self,
            Self::LockInSequence
                | Self::ConditioningActive
                | Self::AwakeningSequence
                | Self::SleepFadeOut
        )
    }
}

/// Request a guarded transition to a new [`SessionState`].
#[derive(Message, Debug, Clone, Copy, Eq, PartialEq)]
pub struct RequestSessionTransition {
    pub target: SessionState,
}

impl RequestSessionTransition {
    pub const fn to(target: SessionState) -> Self {
        Self { target }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_happy_path_transitions_are_allowed() {
        use SessionState::*;
        assert!(BootCalibration.can_transition_to(IntakeLobby));
        assert!(BootCalibration.can_transition_to(LockInSequence));
        assert!(IntakeLobby.can_transition_to(LockInSequence));
        assert!(LockInSequence.can_transition_to(ConditioningActive));
        assert!(ConditioningActive.can_transition_to(PausedSafeOverlay));
        assert!(PausedSafeOverlay.can_transition_to(ConditioningActive));
        assert!(PausedSafeOverlay.can_transition_to(AwakeningSequence));
        assert!(PausedSafeOverlay.can_transition_to(IntakeLobby));
        assert!(ConditioningActive.can_transition_to(AwakeningSequence));
        assert!(AwakeningSequence.can_transition_to(AftercareRoom));
        assert!(AftercareRoom.can_transition_to(IntakeLobby));
        assert!(ConditioningActive.can_transition_to(SleepFadeOut));
        assert!(SleepFadeOut.can_transition_to(IntakeLobby));
        assert!(EmergencySafeRoom.can_transition_to(IntakeLobby));
    }

    #[test]
    fn emergency_safe_room_is_reachable_from_all_active_states() {
        use SessionState::*;
        for active in [
            IntakeLobby,
            LockInSequence,
            ConditioningActive,
            PausedSafeOverlay,
            AwakeningSequence,
            SleepFadeOut,
        ] {
            assert!(
                active.can_transition_to(EmergencySafeRoom),
                "expected {active:?} -> EmergencySafeRoom to be allowed"
            );
        }
    }

    #[test]
    fn invalid_and_self_transitions_are_rejected() {
        use SessionState::*;
        assert!(!BootCalibration.can_transition_to(ConditioningActive));
        assert!(!BootCalibration.can_transition_to(BootCalibration));
        assert!(!IntakeLobby.can_transition_to(ConditioningActive));
        assert!(!IntakeLobby.can_transition_to(AftercareRoom));
        assert!(!LockInSequence.can_transition_to(AftercareRoom));
        assert!(!EmergencySafeRoom.can_transition_to(ConditioningActive));
        assert!(!AftercareRoom.can_transition_to(ConditioningActive));
    }
}
