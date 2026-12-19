use bevy::ecs::component::Component;
use bevy::ecs::resource::Resource;

/// Strict linear 6-step Reception Check-In progression (`FEAT-54`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Hash, Default)]
pub enum ReceptionStep {
    #[default]
    Welcome = 0,
    Media = 1,
    Chamber = 2,
    ChairFit = 3,
    ModulesAndGear = 4,
    SignOff = 5,
}

impl ReceptionStep {
    pub const ALL: [ReceptionStep; 6] = [
        Self::Welcome,
        Self::Media,
        Self::Chamber,
        Self::ChairFit,
        Self::ModulesAndGear,
        Self::SignOff,
    ];

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Welcome),
            1 => Some(Self::Media),
            2 => Some(Self::Chamber),
            3 => Some(Self::ChairFit),
            4 => Some(Self::ModulesAndGear),
            5 => Some(Self::SignOff),
            _ => None,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn step_number(self) -> usize {
        (self as usize) + 1
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Welcome => "1. Welcome",
            Self::Media => "2. Media",
            Self::Chamber => "3. Chamber",
            Self::ChairFit => "4. Chair Fit",
            Self::ModulesAndGear => "5. Modules & Gear",
            Self::SignOff => "6. Sign-Off",
        }
    }

    pub const fn heading(self) -> &'static str {
        match self {
            Self::Welcome => "STEP 1 OF 6 // RECEPTION CHECK-IN",
            Self::Media => "STEP 2 OF 6 // SESSION MEDIA",
            Self::Chamber => "STEP 3 OF 6 // CHAMBER & ATMOSPHERE",
            Self::ChairFit => "STEP 4 OF 6 // POSTURE & CHAIR FIT",
            Self::ModulesAndGear => "STEP 5 OF 6 // MODULES & DEVICES",
            Self::SignOff => "STEP 6 OF 6 // SAFETY REVIEW & SIGN-OFF",
        }
    }

    pub const fn next(self) -> Option<Self> {
        Self::from_index(self.index() + 1)
    }

    pub const fn prev(self) -> Option<Self> {
        if self.index() == 0 {
            None
        } else {
            Self::from_index(self.index() - 1)
        }
    }
}

/// Sub-tabs inside Step 5 (`Modules & Devices`) to keep viewport density calm (`FEAT-55`).
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum ModulesTab {
    #[default]
    Protocols = 0,
    AudioAndDevices = 1,
}

impl ModulesTab {
    pub const ALL: [ModulesTab; 2] = [Self::Protocols, Self::AudioAndDevices];

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Protocols),
            1 => Some(Self::AudioAndDevices),
            _ => None,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Primary media workflow selection on Step 2.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
pub enum MediaSourceChoice {
    #[default]
    OpenEnded,
    LocalFile,
}

/// Manages strict linear check-in progression across [`ReceptionStep`].
///
/// Users advance one step at a time via `Continue ->`, may step back freely to review or change
/// previously visited steps, and cannot skip forward over unvisited steps.
#[derive(Resource, Debug, Clone, Eq, PartialEq)]
pub struct ReceptionWizardState {
    pub current_step: ReceptionStep,
    pub highest_unlocked_step: ReceptionStep,
    pub media_choice: MediaSourceChoice,
    pub modules_tab: ModulesTab,
}

impl Default for ReceptionWizardState {
    fn default() -> Self {
        Self {
            current_step: ReceptionStep::Welcome,
            highest_unlocked_step: ReceptionStep::Welcome,
            media_choice: MediaSourceChoice::OpenEnded,
            modules_tab: ModulesTab::Protocols,
        }
    }
}

impl ReceptionWizardState {
    pub fn reset(&mut self, has_selected_media: bool) {
        self.current_step = ReceptionStep::Welcome;
        self.highest_unlocked_step = ReceptionStep::Welcome;
        self.media_choice = if has_selected_media {
            MediaSourceChoice::LocalFile
        } else {
            MediaSourceChoice::OpenEnded
        };
        self.modules_tab = ModulesTab::Protocols;
    }

    /// Unlocks and advances strictly to the next sequential step.
    pub fn advance(&mut self) -> bool {
        if let Some(next_step) = self.current_step.next() {
            self.current_step = next_step;
            if next_step > self.highest_unlocked_step {
                self.highest_unlocked_step = next_step;
            }
            true
        } else {
            false
        }
    }

    /// Steps backward by one step without locking previously reached steps.
    pub fn go_back(&mut self) -> bool {
        if let Some(prev_step) = self.current_step.prev() {
            self.current_step = prev_step;
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn can_jump_to(&self, target: ReceptionStep) -> bool {
        target <= self.highest_unlocked_step
    }

    /// Jumps only to steps already reached linearly (`target <= highest_unlocked_step`).
    pub fn try_jump_to(&mut self, target: ReceptionStep) -> bool {
        if self.can_jump_to(target) {
            self.current_step = target;
            true
        } else {
            false
        }
    }
}

/// Marks the container holding one wizard step's UI tree.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionStepBody(pub ReceptionStep);

/// Marks one pill in the top progress rail.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionStepRailPill(pub ReceptionStep);

/// Marks Step 2's local media picker/browser drawer (shown only when `LocalFile` is active).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionLocalMediaPanel;

/// Marks Step 2's video format override block (shown strictly when a video file is selected).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionVideoFormatBlock;

/// Marks one of the two Step 2 mode-selection cards (`OpenEnded` vs `LocalFile`).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionMediaChoiceCard(pub MediaSourceChoice);

/// Marks one of the visual Chamber Assignment cards in Step 3 (`BUILTIN_ENVIRONMENTS[idx]`).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionChamberCard(pub usize);

/// Marks the bottom `<- Back` navigation button.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionNavBackButton;

/// Marks the bottom `Continue ->` navigation button.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionNavNextButton;

/// Marks one of Step 5's sub-tab header buttons (`Tab A: Conditioning Protocols`, `Tab B: Audio & Devices`).
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionModulesTabButton(pub ModulesTab);

/// Marks one of Step 5's sub-tab body containers.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionModulesTabPane(pub ModulesTab);

/// Marks the conditional Tier 3 Expanded Hypno PSE consent box on Step 6 Sign-Off.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionTier3ConsentGate;

/// Marks the conditional Painful Aversion consent box on Step 6 Sign-Off.
#[derive(Component, Debug, Clone, Copy, Eq, PartialEq)]
pub struct ReceptionPainfulConsentGate;
