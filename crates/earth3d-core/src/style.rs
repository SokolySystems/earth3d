//! Deterministic PBR facade style taxonomy and color tag parsing.

use serde::{Deserialize, Serialize};

use crate::building::BuildingClass;

/// Opaque identifier indexing into a shared client PBR facade atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FacadeStyleId(pub u16);

/// Glass curtain-wall skyscraper style.
pub const FACADE_STYLE_COMMERCIAL_GLASS: u16 = 1;
/// Masonry / brick residential apartment or townhouse style.
pub const FACADE_STYLE_RESIDENTIAL_BRICK: u16 = 2;
/// Precast concrete mid-rise office or residential style.
pub const FACADE_STYLE_CONCRETE_MIDRISE: u16 = 3;
/// Corrugated metal / warehouse industrial style.
pub const FACADE_STYLE_INDUSTRIAL: u16 = 4;
/// Clapboard / residential suburban house style.
pub const FACADE_STYLE_SUBURBAN_SIDING: u16 = 5;
/// Limestone / granite civic & historic landmark style.
pub const FACADE_STYLE_LANDMARK_STONE: u16 = 6;

/// Broad regional architectural prior derived from geographic coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegionArchetype {
    /// Dense North American downtown core (brick/glass towers).
    NorthAmericaUrban,
    /// North American suburban residential belt.
    NorthAmericaSuburban,
    /// Historic European masonry/stucco city center.
    EuropeHistoric,
    /// East Asian high-density concrete/tile high-rises.
    EastAsiaHighRise,
    /// Generic global fallback.
    Generic,
}

impl RegionArchetype {
    /// Infers an architectural region prior from WGS84 `(lon, lat)`.
    #[must_use]
    pub const fn from_lon_lat(lon: f64, lat: f64) -> Self {
        if lon >= -130.0 && lon <= -52.0 && lat >= 24.0 && lat <= 60.0 {
            Self::NorthAmericaUrban
        } else if lon >= -12.0 && lon <= 32.0 && lat >= 35.0 && lat <= 70.0 {
            Self::EuropeHistoric
        } else if lon >= 100.0 && lon <= 150.0 && lat >= 20.0 && lat <= 46.0 {
            Self::EastAsiaHighRise
        } else {
            Self::Generic
        }
    }
}

/// Assigns a deterministic `(facade_style_id, floor_height_m)` from building metadata.
#[must_use]
pub fn assign_facade_style(
    class: BuildingClass,
    height_m: f32,
    area_m2: f64,
    facade_material: Option<&str>,
    facade_color: Option<&str>,
    archetype: RegionArchetype,
) -> (u16, f32) {
    if let Some(mat) = facade_material {
        let lower = mat.to_ascii_lowercase();
        if lower.contains("glass") || lower.contains("mirror") {
            return (FACADE_STYLE_COMMERCIAL_GLASS, 3.8);
        }
        if lower.contains("brick") {
            return (FACADE_STYLE_RESIDENTIAL_BRICK, 3.1);
        }
        if lower.contains("stone") || lower.contains("granite") || lower.contains("limestone") {
            return (FACADE_STYLE_LANDMARK_STONE, 3.6);
        }
        if lower.contains("metal") || lower.contains("steel") {
            return (FACADE_STYLE_INDUSTRIAL, 4.5);
        }
    }
    let _ = facade_color;
    match class {
        BuildingClass::Skyscraper => (FACADE_STYLE_COMMERCIAL_GLASS, 3.8),
        BuildingClass::Landmark | BuildingClass::Civic => (FACADE_STYLE_LANDMARK_STONE, 3.8),
        BuildingClass::Industrial | BuildingClass::Airport => (FACADE_STYLE_INDUSTRIAL, 5.0),
        BuildingClass::Commercial if height_m >= 35.0 => (FACADE_STYLE_COMMERCIAL_GLASS, 3.6),
        BuildingClass::Commercial => (FACADE_STYLE_CONCRETE_MIDRISE, 3.5),
        BuildingClass::Outbuilding => (FACADE_STYLE_SUBURBAN_SIDING, 3.0),
        BuildingClass::Residential if height_m < 14.0 && area_m2 < 280.0 => match archetype {
            RegionArchetype::NorthAmericaUrban | RegionArchetype::NorthAmericaSuburban => {
                (FACADE_STYLE_SUBURBAN_SIDING, 3.0)
            }
            _ => (FACADE_STYLE_RESIDENTIAL_BRICK, 3.0),
        },
        BuildingClass::Residential => (FACADE_STYLE_RESIDENTIAL_BRICK, 3.1),
        BuildingClass::Unknown if height_m >= 50.0 => (FACADE_STYLE_COMMERCIAL_GLASS, 3.7),
        BuildingClass::Unknown if height_m >= 18.0 => (FACADE_STYLE_CONCRETE_MIDRISE, 3.3),
        BuildingClass::Unknown => (FACADE_STYLE_RESIDENTIAL_BRICK, 3.1),
    }
}

/// Parses `#RRGGBB`, `#RGB`, or common CSS/OSM color names into `[R, G, B]`.
#[must_use]
pub fn parse_color_hex_or_name(raw: &str) -> Option<[u8; 3]> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(hex.get(0..2)?, 16).ok()?;
            let g = u8::from_str_radix(hex.get(2..4)?, 16).ok()?;
            let b = u8::from_str_radix(hex.get(4..6)?, 16).ok()?;
            return Some([r, g, b]);
        }
        if hex.len() == 3 {
            let r = u8::from_str_radix(hex.get(0..1)?, 16).ok()?;
            let g = u8::from_str_radix(hex.get(1..2)?, 16).ok()?;
            let b = u8::from_str_radix(hex.get(2..3)?, 16).ok()?;
            return Some([r * 17, g * 17, b * 17]);
        }
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "red" | "dark_red" => Some([168, 66, 56]),
        "grey" | "gray" => Some([140, 144, 150]),
        "lightgrey" | "lightgray" | "light_grey" => Some([188, 192, 198]),
        "darkgrey" | "darkgray" | "dark_grey" => Some([88, 92, 98]),
        "brown" | "saddlebrown" => Some([128, 86, 62]),
        "white" => Some([232, 232, 230]),
        "beige" | "tan" | "cream" => Some([214, 198, 170]),
        "black" | "charcoal" => Some([48, 50, 56]),
        "blue" | "slate" => Some([84, 112, 140]),
        "green" => Some([82, 116, 94]),
        "terracotta" | "orange" => Some([178, 92, 64]),
        "yellow" | "ochre" => Some([206, 176, 108]),
        _ => None,
    }
}

/// Returns a sensible default facade albedo `[R, G, B]` for a `facade_style_id`.
#[must_use]
pub const fn default_facade_rgb(style_id: u16) -> [u8; 3] {
    match style_id {
        FACADE_STYLE_COMMERCIAL_GLASS => [114, 126, 138],
        FACADE_STYLE_RESIDENTIAL_BRICK => [146, 118, 106],
        FACADE_STYLE_CONCRETE_MIDRISE => [172, 170, 164],
        FACADE_STYLE_INDUSTRIAL => [134, 138, 142],
        FACADE_STYLE_SUBURBAN_SIDING => [178, 172, 162],
        FACADE_STYLE_LANDMARK_STONE => [192, 186, 174],
        _ => [164, 162, 158],
    }
}
