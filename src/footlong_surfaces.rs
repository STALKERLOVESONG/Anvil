//! Footlong (H3VR2) bullet surfaces for `.mustard` levels.
//!
//! The game decides how a round penetrates, ricochets, sparks and leaves a hole from the
//! `SurfaceMaterial` component on the collider it hits, which points at one of the game's
//! `SurfaceMaterialDef`s (`extref://footlong.base/SurfaceMaterial/<name>`). Each def's
//! ballistic material is a hollow shell of one thickness, so the game ships families of them:
//! `Concrete_10mm` .. `Concrete_500mm` + `Concrete_Solid`, `WoodSpruce_6mm` .. `_Solid`,
//! `MildSteel_1mm` .. `_Solid`, `Aluminium_5mm` .. `_50mm`, `Plastic_50mm` / `_Solid`,
//! `SafetyGlass_Solid`, `Sand_Solid`, `Target_Cardboard`.
//!
//! Each Anvil object gets the def of its material's family whose shell is nearest half the
//! object's thickness (a bullet crosses two faces of a solid slab). Plank, plate and sheet
//! materials are hollow construction whatever their size: a crate of planks is 24 mm wood,
//! diamond plate 5 mm steel, corrugated (corroded) metal 3 mm steel. level.json carries
//! `"surfaces": { "<anvil id>": { "surface", "material", "thickness" } }`; H3VR2Lib adds the
//! game's `SurfaceMaterial` with that def to the object's collider.

use crate::map::{Kind, Material, Object};
use glam::Vec3;

/// A family of the game's surface defs: name prefix, shell thicknesses (mm) and whether
/// `<prefix>_Solid` exists.
struct Family {
    prefix: &'static str,
    mm: &'static [(f32, &'static str)],
    solid: bool,
}

const CONCRETE: Family = Family { prefix: "Concrete", mm: &[(10.0, "10mm"), (25.0, "25mm"), (50.0, "50mm"), (100.0, "100mm"), (200.0, "200mm"), (500.0, "500mm")], solid: true };
const WOOD: Family = Family { prefix: "WoodSpruce", mm: &[(6.0, "6mm"), (12.0, "12mm"), (24.0, "24mm"), (48.0, "48mm"), (96.0, "96mm"), (200.0, "200mm"), (500.0, "500mm")], solid: true };
const STEEL: Family = Family { prefix: "MildSteel", mm: &[(1.0, "1mm"), (3.0, "3mm"), (5.0, "5mm"), (10.0, "10mm"), (25.0, "25mm"), (50.0, "50mm"), (100.0, "100mm")], solid: true };
const ALUMINIUM: Family = Family { prefix: "Aluminium", mm: &[(5.0, "5mm"), (10.0, "10mm"), (20.0, "20mm"), (50.0, "50mm")], solid: false };
const PLASTIC: Family = Family { prefix: "Plastic", mm: &[(50.0, "50mm")], solid: true };

impl Family {
    /// The def whose shell is nearest `shell_mm` (log scale); `_Solid` past twice the thickest.
    fn pick(&self, shell_mm: f32) -> String {
        let (top, _) = self.mm[self.mm.len() - 1];
        if self.solid && shell_mm > top * 2.0 {
            return format!("{}_Solid", self.prefix);
        }
        let s = shell_mm.max(0.1).ln();
        let best = self.mm.iter().min_by(|a, b| (a.0.ln() - s).abs().total_cmp(&(b.0.ln() - s).abs())).unwrap();
        format!("{}_{}", self.prefix, best.1)
    }
}

/// The game's surface def name for `material` on an object `thickness_m` thick (its smallest extent).
pub fn surface_for(material: Material, thickness_m: f32) -> String {
    let shell_mm = thickness_m.max(0.0) * 1000.0 * 0.5;
    match material {
        Material::Concrete | Material::Slate | Material::Granite | Material::Marble | Material::Brick | Material::Pebble | Material::Cobblestone | Material::Ice => CONCRETE.pick(shell_mm),
        Material::Wood => WOOD.pick(shell_mm),
        // planks: hollow board construction (crates, plank walls, floors)
        Material::WoodPlanks => WOOD.pick(shell_mm.min(24.0)),
        Material::Metal => STEEL.pick(shell_mm),
        Material::DiamondPlate => STEEL.pick(shell_mm.min(5.0)),
        Material::CorrodedMetal => STEEL.pick(shell_mm.min(3.0)),
        Material::Foil => ALUMINIUM.pick(shell_mm.min(5.0)),
        Material::Plastic | Material::SmoothPlastic | Material::Neon => PLASTIC.pick(shell_mm),
        Material::Glass => "SafetyGlass_Solid".into(),
        Material::Sand | Material::Grass => "Sand_Solid".into(),
        Material::Fabric => "Target_Cardboard".into(),
    }
}

/// An object's thickness in meters: a brush's smallest size, else its world bounds' smallest extent.
pub fn thickness_m(o: &Object, world_min: Vec3, world_max: Vec3, k: f32) -> f32 {
    match &o.kind {
        Kind::Brush { size, .. } => size.min_element() * k,
        _ => (world_max - world_min).min_element().max(0.0) * k,
    }
}

/// level.json's entry for one object.
pub fn entry(o: &Object, thickness: f32) -> serde_json::Value {
    serde_json::json!({
        "surface": surface_for(o.material, thickness),
        "material": format!("{:?}", o.material),
        "thickness": (thickness * 1000.0).round() / 1000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thick_concrete_and_metal_stop_thin_wood_and_glass_dont() {
        // a 0.7 m concrete wall: 350 mm shells -> 500 mm
        assert_eq!(surface_for(Material::Concrete, 0.7), "Concrete_500mm");
        // a 3 m concrete block is solid
        assert_eq!(surface_for(Material::Concrete, 3.0), "Concrete_Solid");
        assert_eq!(surface_for(Material::Brick, 0.05), "Concrete_25mm");
        // solid metal stops everything
        assert_eq!(surface_for(Material::Metal, 0.56), "MildSteel_Solid");
        assert_eq!(surface_for(Material::Metal, 0.01), "MildSteel_5mm");
        // plank crates and plate stay thin however big the box is
        assert_eq!(surface_for(Material::WoodPlanks, 2.0), "WoodSpruce_24mm");
        assert_eq!(surface_for(Material::WoodPlanks, 0.012), "WoodSpruce_6mm");
        assert_eq!(surface_for(Material::DiamondPlate, 0.28), "MildSteel_5mm");
        assert_eq!(surface_for(Material::CorrodedMetal, 2.5), "MildSteel_3mm");
        assert_eq!(surface_for(Material::Wood, 0.1), "WoodSpruce_48mm");
        assert_eq!(surface_for(Material::Glass, 0.02), "SafetyGlass_Solid");
        assert_eq!(surface_for(Material::Plastic, 0.1), "Plastic_50mm");
        assert_eq!(surface_for(Material::Plastic, 1.0), "Plastic_Solid");
        assert_eq!(surface_for(Material::Foil, 0.5), "Aluminium_5mm");
        assert_eq!(surface_for(Material::Grass, 0.5), "Sand_Solid");
    }

    #[test]
    fn every_material_has_a_game_surface() {
        const GAME: &[&str] = &[
            "Aluminium_10mm",
            "Aluminium_20mm",
            "Aluminium_50mm",
            "Aluminium_5mm",
            "Concrete_100mm",
            "Concrete_10mm",
            "Concrete_200mm",
            "Concrete_25mm",
            "Concrete_500mm",
            "Concrete_50mm",
            "Concrete_Solid",
            "MildSteel_100mm",
            "MildSteel_10mm",
            "MildSteel_1mm",
            "MildSteel_25mm",
            "MildSteel_3mm",
            "MildSteel_50mm",
            "MildSteel_5mm",
            "MildSteel_Solid",
            "Plastic_50mm",
            "Plastic_Solid",
            "SafetyGlass_Solid",
            "Sand_Solid",
            "Target_Cardboard",
            "WoodSpruce_12mm",
            "WoodSpruce_200mm",
            "WoodSpruce_24mm",
            "WoodSpruce_48mm",
            "WoodSpruce_500mm",
            "WoodSpruce_6mm",
            "WoodSpruce_96mm",
            "WoodSpruce_Solid",
        ];
        for m in Material::ALL {
            for t in [0.0, 0.001, 0.01, 0.05, 0.2, 0.5, 1.0, 3.0, 50.0] {
                let s = surface_for(m, t);
                assert!(GAME.contains(&s.as_str()), "{m:?} {t} -> {s} is not a game surface def");
            }
        }
    }
}
