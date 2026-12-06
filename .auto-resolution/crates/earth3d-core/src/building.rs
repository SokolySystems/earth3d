//! Core building intermediate representation, bounding boxes, and polygon primitives.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// WGS84 geographic bounding box in decimal degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeoBbox {
    /// Western longitude bound in degrees.
    pub min_lon: f64,
    /// Southern latitude bound in degrees.
    pub min_lat: f64,
    /// Eastern longitude bound in degrees.
    pub max_lon: f64,
    /// Northern latitude bound in degrees.
    pub max_lat: f64,
}

impl GeoBbox {
    /// Constructs a normalized bounding box, returning `None` if inverted or non-finite.
    #[must_use]
    pub fn new(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> Option<Self> {
        if !min_lon.is_finite()
            || !min_lat.is_finite()
            || !max_lon.is_finite()
            || !max_lat.is_finite()
            || min_lon > max_lon
            || min_lat > max_lat
        {
            return None;
        }
        Some(Self {
            min_lon,
            min_lat,
            max_lon,
            max_lat,
        })
    }

    /// Parses a comma-separated `min_lon,min_lat,max_lon,max_lat` bounding box string.
    #[must_use]
    pub fn parse_csv(text: &str) -> Option<Self> {
        let mut parts = text.split(',').map(str::trim);
        let min_lon = parts.next()?.parse::<f64>().ok()?;
        let min_lat = parts.next()?.parse::<f64>().ok()?;
        let max_lon = parts.next()?.parse::<f64>().ok()?;
        let max_lat = parts.next()?.parse::<f64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Self::new(min_lon, min_lat, max_lon, max_lat)
    }

    /// Returns `true` if `other` overlaps this bounding box.
    #[must_use]
    pub const fn intersects(&self, other: &Self) -> bool {
        self.min_lon <= other.max_lon
            && self.max_lon >= other.min_lon
            && self.min_lat <= other.max_lat
            && self.max_lat >= other.min_lat
    }

    /// Returns `true` if `(lon, lat)` lies inside or on the boundary of this box.
    #[must_use]
    pub const fn contains_point(&self, lon: f64, lat: f64) -> bool {
        lon >= self.min_lon && lon <= self.max_lon && lat >= self.min_lat && lat <= self.max_lat
    }

    /// Returns the geographic midpoint `(lon, lat)`.
    #[must_use]
    pub const fn center(&self) -> LonLat {
        LonLat {
            lon: 0.5 * (self.min_lon + self.max_lon),
            lat: 0.5 * (self.min_lat + self.max_lat),
        }
    }

    /// Approximate east-west span in meters at the box's mid-latitude.
    #[must_use]
    pub fn width_m(&self) -> f64 {
        let mid_lat = 0.5 * (self.min_lat + self.max_lat);
        let meters_per_deg_lon = 111_320.0 * libm::cos(mid_lat.to_radians()).abs().max(0.01);
        (self.max_lon - self.min_lon).max(0.0) * meters_per_deg_lon
    }

    /// Approximate north-south span in meters.
    #[must_use]
    pub fn height_m(&self) -> f64 {
        (self.max_lat - self.min_lat).max(0.0) * 110_574.0
    }
}

/// 2D geographic coordinate in WGS84 decimal degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LonLat {
    /// Longitude in degrees (`-180.0..=180.0`).
    pub lon: f64,
    /// Latitude in degrees (`-90.0..=90.0`).
    pub lat: f64,
}

/// 2D building footprint polygon in WGS84 degrees with optional interior holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FootprintPolygon {
    /// Exterior ring vertices (open or closed).
    pub exterior: Vec<LonLat>,
    /// Interior hole rings.
    #[serde(default)]
    pub interiors: Vec<Vec<LonLat>>,
}

impl FootprintPolygon {
    /// Computes the geographic bounding box of the exterior ring.
    #[must_use]
    pub fn bbox(&self) -> Option<GeoBbox> {
        let first = self.exterior.first()?;
        let (mut min_lon, mut max_lon) = (first.lon, first.lon);
        let (mut min_lat, mut max_lat) = (first.lat, first.lat);
        for pt in &self.exterior {
            min_lon = min_lon.min(pt.lon);
            max_lon = max_lon.max(pt.lon);
            min_lat = min_lat.min(pt.lat);
            max_lat = max_lat.max(pt.lat);
        }
        GeoBbox::new(min_lon, min_lat, max_lon, max_lat)
    }

    /// Computes the arithmetic centroid of unique exterior vertices.
    #[must_use]
    pub fn centroid(&self) -> Option<LonLat> {
        let ring = open_ring(&self.exterior);
        if ring.is_empty() {
            return None;
        }
        let mut sum_lon = 0.0;
        let mut sum_lat = 0.0;
        for pt in ring {
            sum_lon += pt.lon;
            sum_lat += pt.lat;
        }
        let inv = 1.0 / (ring.len() as f64);
        Some(LonLat {
            lon: sum_lon * inv,
            lat: sum_lat * inv,
        })
    }

    /// Estimates footprint area in square meters using local equirectangular scaling.
    #[must_use]
    pub fn area_m2(&self) -> f64 {
        let Some(center) = self.centroid() else {
            return 0.0;
        };
        let scale_x = 111_320.0 * libm::cos(center.lat.to_radians()).abs().max(0.01);
        let scale_y = 110_574.0;
        let mut area = ring_area_m2(&self.exterior, center, scale_x, scale_y);
        for hole in &self.interiors {
            area -= ring_area_m2(hole, center, scale_x, scale_y);
        }
        area.max(0.0)
    }
}

fn open_ring(ring: &[LonLat]) -> &[LonLat] {
    if ring.len() >= 2
        && let (Some(first), Some(last)) = (ring.first(), ring.last())
        && (first.lon - last.lon).abs() < 1e-11
        && (first.lat - last.lat).abs() < 1e-11
    {
        return ring.get(..ring.len().saturating_sub(1)).unwrap_or(ring);
    }
    ring
}

fn ring_area_m2(ring: &[LonLat], origin: LonLat, scale_x: f64, scale_y: f64) -> f64 {
    let pts = open_ring(ring);
    if pts.len() < 3 {
        return 0.0;
    }
    let mut twice_area = 0.0;
    for (idx, a) in pts.iter().enumerate() {
        let next_idx = if idx.wrapping_add(1) == pts.len() {
            0
        } else {
            idx.wrapping_add(1)
        };
        let Some(b) = pts.get(next_idx) else {
            continue;
        };
        let ax = (a.lon - origin.lon) * scale_x;
        let ay = (a.lat - origin.lat) * scale_y;
        let bx = (b.lon - origin.lon) * scale_x;
        let by = (b.lat - origin.lat) * scale_y;
        twice_area += ax * by - bx * ay;
    }
    0.5 * twice_area.abs()
}

/// Parametric or observed building roof shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoofShape {
    /// Flat roof.
    #[default]
    Flat,
    /// Two-slope gabled roof.
    Gabled,
    /// Four-slope hipped roof.
    Hipped,
    /// Four-sided or polygonal pyramidal roof.
    Pyramidal,
    /// Single-slope shed/skillion roof.
    Skillion,
    /// Hemispherical dome roof.
    Dome,
    /// Half-hipped roof.
    HalfHipped,
    /// Two-pitch gambrel roof.
    Gambrel,
    /// Four-sided mansard roof.
    Mansard,
    /// Barrel / rounded roof.
    Round,
}

impl RoofShape {
    /// Parses an Overture or OpenStreetMap `roof:shape` tag into [`RoofShape`].
    #[must_use]
    pub fn from_tag(tag: &str) -> Self {
        match tag.trim().to_ascii_lowercase().as_str() {
            "gabled" | "gable" => Self::Gabled,
            "hipped" | "hip" => Self::Hipped,
            "pyramidal" | "pyramid" => Self::Pyramidal,
            "skillion" | "shed" | "lean_to" => Self::Skillion,
            "dome" | "onion" => Self::Dome,
            "half-hipped" | "half_hipped" => Self::HalfHipped,
            "gambrel" => Self::Gambrel,
            "mansard" => Self::Mansard,
            "round" | "barrel" => Self::Round,
            _ => Self::Flat,
        }
    }

    /// Canonical lowercase string representation used in MVT and ML exports.
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Gabled => "gabled",
            Self::Hipped => "hipped",
            Self::Pyramidal => "pyramidal",
            Self::Skillion => "skillion",
            Self::Dome => "dome",
            Self::HalfHipped => "half_hipped",
            Self::Gambrel => "gambrel",
            Self::Mansard => "mansard",
            Self::Round => "round",
        }
    }
}

/// Semantic building classification shared between OTW rendering and ML ground-truth export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildingClass {
    /// Single or multi-family residential housing.
    Residential,
    /// Office, retail, or commercial tower.
    Commercial,
    /// Warehouse, factory, or logistics facility.
    Industrial,
    /// Civic, educational, healthcare, or cultural building.
    Civic,
    /// High-rise tower (`height >= 80 m`).
    Skyscraper,
    /// Named architectural landmark or monument.
    Landmark,
    /// Airport terminal, hangar, or control tower.
    Airport,
    /// Shed, garage, carport, or minor outbuilding.
    Outbuilding,
    /// Unclassified building.
    #[default]
    Unknown,
}

impl BuildingClass {
    /// Maps Overture/OSM `subtype` and `class` tags into [`BuildingClass`].
    #[must_use]
    pub fn from_tags(subtype: Option<&str>, class: Option<&str>, height_m: f32) -> Self {
        let sub = subtype.unwrap_or("").to_ascii_lowercase();
        let cls = class.unwrap_or("").to_ascii_lowercase();
        let combined = if cls.is_empty() { sub } else { cls };
        let base = match combined.as_str() {
            "residential" | "apartments" | "house" | "detached" | "terrace"
            | "semidetached_house" | "dormitory" | "bungalow" => Self::Residential,
            "commercial" | "office" | "retail" | "hotel" | "supermarket" => Self::Commercial,
            "industrial" | "warehouse" | "factory" | "manufacture" => Self::Industrial,
            "civic" | "public" | "school" | "university" | "hospital" | "church" | "cathedral"
            | "museum" | "government" | "station" | "transportation" => Self::Civic,
            "hangar" | "terminal" | "airport" | "control_tower" => Self::Airport,
            "garage" | "garages" | "shed" | "carport" | "hut" | "outbuilding" => Self::Outbuilding,
            "landmark" | "monument" => Self::Landmark,
            _ => Self::Unknown,
        };
        if height_m >= 80.0 && matches!(base, Self::Unknown | Self::Commercial | Self::Residential)
        {
            Self::Skyscraper
        } else {
            base
        }
    }

    /// Canonical lowercase string representation.
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::Residential => "residential",
            Self::Commercial => "commercial",
            Self::Industrial => "industrial",
            Self::Civic => "civic",
            Self::Skyscraper => "skyscraper",
            Self::Landmark => "landmark",
            Self::Airport => "airport",
            Self::Outbuilding => "outbuilding",
            Self::Unknown => "unknown",
        }
    }
}

/// Source fidelity tier in the 4-tier open 3D building pyramid (`Tier0` highest priority).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum SourceTier {
    /// Handcrafted landmarks & airport terminals (FlightGear GPL / 3DMR / OSM `building:part`).
    Tier0Landmark = 0,
    /// Authoritative municipal LoD2/photogrammetric datasets (NYC 3D, PLATEAU, 3DBAG, Berlin).
    Tier1MunicipalLod2 = 1,
    /// Self-reconstructed LiDAR LoD2.2 (`roofer` + USGS 3DEP / IGN LiDAR HD).
    Tier2LidarRoofer = 2,
    /// Global footprint + height fallback (Overture, OSM, 3D-GloBFP).
    Tier3GlobalBase = 3,
}

/// Semantic surface kind inside an explicit LoD2/LoD3 mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshSurfaceKind {
    /// Exterior vertical wall surface.
    #[default]
    Wall,
    /// Exterior roof surface.
    Roof,
    /// Ground closure polygon.
    Ground,
    /// Subsurface terrain skirt.
    Skirt,
    /// Other architectural detail.
    Other,
}

/// Explicit triangulated LoD2 mesh imported from CityJSON, `roofer`, or CityGML.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lod2Mesh {
    /// Vertices as `[lon_deg, lat_deg, elevation_m_msl]`.
    pub vertices: Vec<[f64; 3]>,
    /// Triangle index triplets referencing `vertices`.
    pub triangles: Vec<[u32; 3]>,
    /// Semantic surface label per triangle (`surface_kinds.len() == triangles.len()`).
    pub surface_kinds: Vec<MeshSurfaceKind>,
}

/// Unified building intermediate representation (IR) shared across ingest, geometry, pack, and runtime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildingRecord {
    /// Stable feature identifier (Overture GERS ID, NYC BIN/DOITT ID, or OSM ID).
    pub id: String,
    /// Parent building ID when `is_part == true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// `true` if this record represents a `building:part` sub-volume.
    #[serde(default)]
    pub is_part: bool,
    /// `true` if the parent building has child `building_part` geometries.
    #[serde(default)]
    pub has_parts: bool,
    /// Fidelity tier used during fusion deduplication.
    pub tier: SourceTier,
    /// Provenance source tag (e.g. `"overture"`, `"nyc-opendata-footprints"`).
    pub source: String,
    /// 2D ground footprint polygon in WGS84 degrees.
    pub footprint: FootprintPolygon,
    /// Total building height above ground in meters.
    pub height_m: f32,
    /// Minimum elevation above ground in meters (for overhanging/stepped parts).
    #[serde(default)]
    pub min_height_m: f32,
    /// Terrain elevation at building base in meters (NAVD88/MSL).
    #[serde(default)]
    pub ground_elev_m: f32,
    /// Subsurface skirt depth in meters (`3.0..=10.0`) preventing floating on slopes.
    #[serde(default)]
    pub skirt_depth_m: f32,
    /// Floor count when known or inferred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num_floors: Option<u16>,
    /// Floor-to-floor height in meters used for integer window UV tiling.
    pub floor_height_m: f32,
    /// Parametric roof shape.
    pub roof_shape: RoofShape,
    /// Roof height component in meters (`0.0` for flat roofs).
    #[serde(default)]
    pub roof_height_m: f32,
    /// Roof ridge direction in degrees clockwise from north, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roof_direction_deg: Option<f32>,
    /// Sampled or tagged roof albedo color `[R, G, B]`.
    pub roof_rgb: [u8; 3],
    /// Optional explicit facade albedo color `[R, G, B]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facade_rgb: Option<[u8; 3]>,
    /// Deterministic PBR facade atlas style identifier.
    pub facade_style_id: u16,
    /// Semantic building category.
    pub class: BuildingClass,
    /// Optional explicit LoD2 mesh from CityJSON/`roofer`/CityGML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_lod2: Option<Lod2Mesh>,
}
