use bevy::ecs::resource::Resource;
use bevy::ecs::system::{Res, ResMut};
use comply_safety::SessionDefaults;

/// Canonical environment ID for the flagship Clinical Conditioning Chamber (FEAT-13).
pub const ENV_CLINICAL_CHAMBER: &str = "clinical_chamber";

/// Canonical environment ID for the Retro-CRT Mind Lab (FEAT-20).
pub const ENV_RETRO_CRT_LAB: &str = "retro_crt_lab";

/// Canonical environment ID for the ultra-lightweight Monolith Void (FEAT-20).
pub const ENV_MONOLITH_VOID: &str = "monolith_void";

/// Canonical environment ID for the Dollhouse Salon bimbofication-themed chamber (FEAT-27).
pub const ENV_DOLLHOUSE_SALON: &str = "dollhouse_salon";

/// Canonical environment ID for the Drone Assembly Hive dronification-themed chamber (FEAT-28).
pub const ENV_DRONE_HIVE: &str = "drone_hive";

/// Canonical environment ID for the Neuro-Sedation Suite medical-themed chamber (FEAT-37).
pub const ENV_MEDICAL_SUITE: &str = "medical_suite";

/// Canonical environment ID for the Medical Padded Cell chamber (FEAT-43).
pub const ENV_PADDED_CELL: &str = "padded_cell";

/// Canonical environment ID for the Pet Play Kennel dog-cage chamber (FEAT-44).
pub const ENV_KENNEL_CAGE: &str = "kennel_cage";

/// Canonical environment ID for the Massage Parlor Sanctuary chamber (FEAT-62).
pub const ENV_MASSAGE_PARLOR: &str = "massage_parlor";

/// Maximum PCVR triangle budget for the Clinical Conditioning Chamber.
pub const CLINICAL_CHAMBER_TRIANGLE_BUDGET: usize = 80_000;

/// Maximum PCVR triangle budget for the Retro-CRT Mind Lab.
pub const RETRO_CRT_LAB_TRIANGLE_BUDGET: usize = 45_000;

/// Ultra-lightweight standalone/low-spec triangle budget for Monolith Void (`< 15k` tris per FEAT-20).
pub const MONOLITH_VOID_TRIANGLE_BUDGET: usize = 15_000;

/// Maximum PCVR triangle budget for the Dollhouse Salon chamber (`< 55k` tris per FEAT-27).
pub const DOLLHOUSE_SALON_TRIANGLE_BUDGET: usize = 55_000;

/// Maximum PCVR triangle budget for the Drone Assembly Hive chamber (`< 65k` tris per FEAT-28).
pub const DRONE_HIVE_TRIANGLE_BUDGET: usize = 65_000;

/// Maximum PCVR triangle budget for the Neuro-Sedation Suite medical chamber (`< 60k` tris per FEAT-37).
pub const MEDICAL_SUITE_TRIANGLE_BUDGET: usize = 60_000;

/// Maximum PCVR triangle budget for the Medical Padded Cell chamber (`< 55k` tris per FEAT-43).
pub const PADDED_CELL_TRIANGLE_BUDGET: usize = 55_000;

/// Maximum PCVR triangle budget for the Pet Play Kennel chamber (`< 58k` tris per FEAT-44).
pub const KENNEL_CAGE_TRIANGLE_BUDGET: usize = 58_000;

/// Maximum PCVR triangle budget for the Massage Parlor Sanctuary chamber (`<= 58k` tris per FEAT-62).
pub const MASSAGE_PARLOR_TRIANGLE_BUDGET: usize = 58_000;

/// Metadata describing a selectable conditioning chamber environment.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub struct EnvironmentDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub tagline: &'static str,
    pub max_triangle_budget: usize,
    pub supports_dome_retraction: bool,
}

/// Built-in canonical environment descriptors in cycle order.
pub const BUILTIN_ENVIRONMENTS: &[EnvironmentDescriptor] = &[
    EnvironmentDescriptor {
        id: ENV_CLINICAL_CHAMBER,
        display_name: "Clinical Chamber",
        tagline: "Flagship gunmetal restraint bay & optical conditioning visor",
        max_triangle_budget: CLINICAL_CHAMBER_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_RETRO_CRT_LAB,
        display_name: "Retro-CRT Mind Lab",
        tagline: "Stacked curved CRT wall, reel-to-reel tape transport & live analog VU meters",
        max_triangle_budget: RETRO_CRT_LAB_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_MONOLITH_VOID,
        display_name: "Monolith Void",
        tagline: "Minimalist obsidian void, floating monolith & acoustic rings (< 15k tris)",
        max_triangle_budget: MONOLITH_VOID_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_DOLLHOUSE_SALON,
        display_name: "Dollhouse Salon",
        tagline: "Glossy rose-gold vanity arches, quilted blush velvet & neon heart sconces",
        max_triangle_budget: DOLLHOUSE_SALON_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_DRONE_HIVE,
        display_name: "Drone Assembly Hive",
        tagline: "Hexagonal carbon honeycomb pod, wet-gloss latex restraints & unit-sync telemetry",
        max_triangle_budget: DRONE_HIVE_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_MEDICAL_SUITE,
        display_name: "Neuro-Sedation Suite",
        tagline: "Hushed surgical induction bay, IV drip stand, live EEG cart & anesthesia flowmeter",
        max_triangle_budget: MEDICAL_SUITE_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_PADDED_CELL,
        display_name: "Medical Padded Cell",
        tagline: "Hushed diamond-quilted soft-wall quiet room, recessed acrylic display & soft vinyl restraints",
        max_triangle_budget: PADDED_CELL_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_KENNEL_CAGE,
        display_name: "Pet Play Kennel",
        tagline: "Powder-coated steel kennel enclosure, plush floor bed, leather-brass restraints & warm twilight room",
        max_triangle_budget: KENNEL_CAGE_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
    EnvironmentDescriptor {
        id: ENV_MASSAGE_PARLOR,
        display_name: "Massage Parlor Sanctuary",
        tagline: "Slatted cedar walls, backlit shoji screens, Himalayan salt lamps, aroma diffuser & warm teak restraints",
        max_triangle_budget: MASSAGE_PARLOR_TRIANGLE_BUDGET,
        supports_dome_retraction: true,
    },
];

/// Resolves an environment ID to its canonical [`EnvironmentDescriptor`], defaulting to
/// `clinical_chamber` if unrecognized.
pub fn resolve_environment_descriptor(id: &str) -> EnvironmentDescriptor {
    BUILTIN_ENVIRONMENTS
        .iter()
        .copied()
        .find(|env| env.id == id)
        .unwrap_or(BUILTIN_ENVIRONMENTS[0])
}

/// Returns the next canonical environment ID in selection cycle order.
pub fn next_builtin_environment_id(current: &str) -> &'static str {
    let idx = BUILTIN_ENVIRONMENTS
        .iter()
        .position(|env| env.id == current)
        .unwrap_or(0);
    BUILTIN_ENVIRONMENTS[(idx + 1) % BUILTIN_ENVIRONMENTS.len()].id
}

/// Tracks the currently resolved conditioning environment synchronized from `SessionDefaults`.
#[derive(Resource, Debug, Clone, Eq, PartialEq)]
pub struct ActiveEnvironment {
    pub id: String,
    pub display_name: &'static str,
    pub max_triangle_budget: usize,
}

impl Default for ActiveEnvironment {
    fn default() -> Self {
        let desc = BUILTIN_ENVIRONMENTS[0];
        Self {
            id: desc.id.to_string(),
            display_name: desc.display_name,
            max_triangle_budget: desc.max_triangle_budget,
        }
    }
}

impl ActiveEnvironment {
    pub fn apply_id(&mut self, id: &str) {
        let desc = resolve_environment_descriptor(id);
        if self.id != desc.id {
            self.id = desc.id.to_string();
        }
        self.display_name = desc.display_name;
        self.max_triangle_budget = desc.max_triangle_budget;
    }
}

pub(crate) fn sync_active_environment(
    defaults: Res<SessionDefaults>,
    mut active: ResMut<ActiveEnvironment>,
) {
    let desc = resolve_environment_descriptor(&defaults.environment);
    if active.id != desc.id {
        active.apply_id(desc.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_cycles_all_three_canonical_environments() {
        assert_eq!(
            resolve_environment_descriptor(ENV_CLINICAL_CHAMBER).display_name,
            "Clinical Chamber"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_RETRO_CRT_LAB).display_name,
            "Retro-CRT Mind Lab"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_MONOLITH_VOID).max_triangle_budget,
            15_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_DOLLHOUSE_SALON).display_name,
            "Dollhouse Salon"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_DOLLHOUSE_SALON).max_triangle_budget,
            55_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_DRONE_HIVE).display_name,
            "Drone Assembly Hive"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_DRONE_HIVE).max_triangle_budget,
            65_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_MEDICAL_SUITE).display_name,
            "Neuro-Sedation Suite"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_MEDICAL_SUITE).max_triangle_budget,
            60_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_PADDED_CELL).display_name,
            "Medical Padded Cell"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_PADDED_CELL).max_triangle_budget,
            55_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_KENNEL_CAGE).display_name,
            "Pet Play Kennel"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_KENNEL_CAGE).max_triangle_budget,
            58_000
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_MASSAGE_PARLOR).display_name,
            "Massage Parlor Sanctuary"
        );
        assert_eq!(
            resolve_environment_descriptor(ENV_MASSAGE_PARLOR).max_triangle_budget,
            58_000
        );
        // Unknown IDs safely fall back to clinical_chamber.
        assert_eq!(
            resolve_environment_descriptor("unknown_room").id,
            ENV_CLINICAL_CHAMBER
        );

        let a = next_builtin_environment_id(ENV_CLINICAL_CHAMBER);
        let b = next_builtin_environment_id(a);
        let c = next_builtin_environment_id(b);
        let d = next_builtin_environment_id(c);
        let e = next_builtin_environment_id(d);
        let f = next_builtin_environment_id(e);
        let g = next_builtin_environment_id(f);
        let h = next_builtin_environment_id(g);
        let i = next_builtin_environment_id(h);
        assert_eq!(a, ENV_RETRO_CRT_LAB);
        assert_eq!(b, ENV_MONOLITH_VOID);
        assert_eq!(c, ENV_DOLLHOUSE_SALON);
        assert_eq!(d, ENV_DRONE_HIVE);
        assert_eq!(e, ENV_MEDICAL_SUITE);
        assert_eq!(f, ENV_PADDED_CELL);
        assert_eq!(g, ENV_KENNEL_CAGE);
        assert_eq!(h, ENV_MASSAGE_PARLOR);
        assert_eq!(i, ENV_CLINICAL_CHAMBER);
    }
}
