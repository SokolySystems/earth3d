//! Schema-v2 regional build manifest and built-in test corridor presets.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::building::GeoBbox;
use crate::vector_layer::VectorLayerInfo;
use crate::viewer::ViewerHints;

/// Preset geographic test region definition.
#[derive(Clone, Copy, Debug)]
pub struct RegionPreset {
    /// Region slug (e.g. `"nyc-midtown"`).
    pub id: &'static str,
    /// Human-readable description.
    pub description: &'static str,
    /// Geographic bounding box.
    pub bbox: GeoBbox,
}

/// Built-in regional presets starting with NYC and its surrounding metro area.
pub const REGION_PRESETS: &[RegionPreset] = &[
    RegionPreset {
        id: "nyc-lower",
        description: "Lower Manhattan Baseline (Battery Park, One WTC, Financial District, Hudson Square, Little Italy, Brooklyn Bridge)",
        bbox: GeoBbox {
            min_lon: -74.022,
            min_lat: 40.698,
            max_lon: -73.988,
            max_lat: 40.730,
        },
    },
    RegionPreset {
        id: "nyc-midtown",
        description: "Midtown Manhattan (Empire State, Chrysler, Hudson Yards, Rockefeller)",
        bbox: GeoBbox {
            min_lon: -74.010,
            min_lat: 40.740,
            max_lon: -73.965,
            max_lat: 40.770,
        },
    },
    RegionPreset {
        id: "nyc-harbor",
        description: "Lower & Midtown Manhattan + Hoboken, Jersey City & East River Bridges",
        bbox: GeoBbox {
            min_lon: -74.048,
            min_lat: 40.696,
            max_lon: -73.952,
            max_lat: 40.772,
        },
    },
    RegionPreset {
        id: "nyc-manhattan",
        description: "Whole Manhattan Island (Battery Park & Governors Island to Inwood + Hudson/East River Bridges)",
        bbox: GeoBbox {
            min_lon: -74.028,
            min_lat: 40.692,
            max_lon: -73.908,
            max_lat: 40.880,
        },
    },
    RegionPreset {
        id: "nyc-corridor",
        description: "NYC Core + Surrounding NJ Waterfront (Manhattan, Brooklyn, Queens, Jersey City, Hoboken, LGA)",
        bbox: GeoBbox {
            min_lon: -74.120,
            min_lat: 40.660,
            max_lon: -73.850,
            max_lat: 40.820,
        },
    },
    RegionPreset {
        id: "nyc-metro",
        description: "Greater NYC Five Boroughs + NJ Waterfront + JFK/LGA/EWR/TEB Airports",
        bbox: GeoBbox {
            min_lon: -74.260,
            min_lat: 40.495,
            max_lon: -73.700,
            max_lat: 40.920,
        },
    },
    RegionPreset {
        id: "us-delaware",
        description: "US East Coast Delaware / Wilmington / Philadelphia Approach Corridor",
        bbox: GeoBbox {
            min_lon: -75.790,
            min_lat: 39.450,
            max_lon: -75.400,
            max_lat: 39.840,
        },
    },
];

/// Looks up a built-in [`RegionPreset`] by slug.
#[must_use]
pub fn find_region_preset(id: &str) -> Option<&'static RegionPreset> {
    REGION_PRESETS.iter().find(|preset| preset.id == id)
}

/// Returns built-in `(lon, lat)` clip corridor rings by slug (e.g. `"manhattan-corridor"`).
#[must_use]
pub fn find_clip_corridor(id: &str) -> Option<&'static [(f64, f64)]> {
    if id == "manhattan-corridor" {
        return Some(MANHATTAN_CORRIDOR_RING);
    }
    None
}

const MANHATTAN_CORRIDOR_RING: &[(f64, f64)] = &[
    (-74.028, 40.684),
    (-73.992, 40.686),
    (-73.982, 40.700),
    (-73.963, 40.712),
    (-73.956, 40.736),
    (-73.938, 40.753),
    (-73.916, 40.774),
    (-73.912, 40.806),
    (-73.922, 40.844),
    (-73.910, 40.879),
    (-73.932, 40.880),
    (-73.965, 40.854),
    (-73.998, 40.790),
    (-74.026, 40.742),
    (-74.030, 40.710),
    (-74.028, 40.684),
];

/// Output artifact kind in a compiled region bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    /// Hilbert-ordered `PMTiles` v3 MVT archive.
    Pmtiles,
    /// OGC 3D Tiles 1.1 `.3tz` single-file archive.
    Tileset3tz,
    /// Exploded OGC 3D Tiles `tileset.json`.
    TilesetJson,
    /// Structured ML / distillation semantic ground-truth JSONL.
    MlGroundTruth,
    /// `PMTiles` v3 archive of MLT v2 tiles holding the buildings as triangle meshes.
    MeshPmtiles,
    /// Raw 256 px Terrarium PNG tiles, elevation in metres above mean sea level.
    TerrainPmtiles,
    /// Raw 256 px JPEG orthoimagery tiles.
    ImageryPmtiles,
    /// Categorical surface mask PNGs for the bundled world.
    CoverPmtiles,
    /// IGBP land cover classifications for the bundled world.
    IgbpPmtiles,
    /// A local tileset index or instanced GLB of an authored visual landmark.
    Landmark,
}

/// Provenance record for one upstream open dataset consumed during build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceProvenance {
    /// Upstream source identifier.
    pub source: String,
    /// Upstream license identifier (e.g. `"ODbL-1.0"`, `"CC0"`, `"NYC Open Data"`).
    pub license: String,
    /// Upstream release string or endpoint URL.
    pub reference: String,
    /// Number of raw records ingested from this source.
    pub feature_count: usize,
}

/// Metadata and cryptographic integrity record for one compiled output artifact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRecord {
    /// Artifact format kind.
    pub kind: ArtifactKind,
    /// Relative path inside the region distribution directory.
    pub path: String,
    /// Exact byte length on disk.
    pub size_bytes: u64,
    /// Lowercase 64-character SHA-256 hex digest.
    pub sha256_hex: String,
    /// Optional IPFS CIDv1 if computed or pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipfs_cid: Option<String>,
}

/// Summary statistics of a compiled 3D building region.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionStats {
    /// Total fused buildings emitted (after part deduplication and airport clearance).
    pub building_count: usize,
    /// Number of `building_part` sub-volumes emitted.
    pub building_part_count: usize,
    /// Number of buildings removed or clipped inside airport runway exclusion zones.
    pub airport_clipped_count: usize,
    /// Maximum building height in meters.
    pub max_height_m: f32,
    /// Number of `PMTiles` tiles written.
    pub pmtiles_tile_count: usize,
    /// Number of OGC 3D Tiles `.glb` leaf payloads written.
    pub tiles3d_glb_count: usize,
    /// Transport, water and vegetation counts.
    #[serde(default)]
    pub network: NetworkStats,
}

/// Counts of the non-building features a region build emitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworkStats {
    /// Road and rail centreline pieces.
    pub road_segment_count: usize,
    /// Length in kilometres of carriageway (motorway, arterial, local and service roads).
    pub carriageway_km: f64,
    /// Kilometres of carriageway whose lane count comes from a source tag.
    pub lane_tagged_km: f64,
    /// Modelled bridge structures.
    pub bridge_count: usize,
    /// Tunnel portals.
    pub tunnel_portal_count: usize,
    /// Tunnel centreline portions of the transport network.
    pub tunnel_way_count: usize,
    /// Water polygons.
    pub water_polygon_count: usize,
    /// Tree instances.
    pub tree_count: usize,
}

impl NetworkStats {
    /// Share (`0.0..=1.0`) of carriageway length whose lanes are tagged; `None` without roads.
    #[must_use]
    pub fn lane_tagged_share(&self) -> Option<f64> {
        (self.carriageway_km > 0.0).then(|| self.lane_tagged_km / self.carriageway_km)
    }
}

/// The tool build that produced a pack.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    /// `earth3d` crate version.
    pub tool_version: String,
    /// Source commit of the tool, when the build environment names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// Schema-v2 distribution manifest (`manifest.json`) aligned with `Flightbag`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionManifest {
    /// Manifest schema version (`2`).
    pub schema_version: u32,
    /// Region identifier (e.g. `"nyc-midtown"`).
    pub region_id: String,
    /// Build timestamp in RFC-3339 UTC.
    pub created_utc: String,
    /// Composite copyleft/open license string.
    pub license: String,
    /// Attribution notice or URL.
    pub attribution: String,
    /// Geographic bounds `[min_lon, min_lat, max_lon, max_lat]`.
    pub bounds: [f64; 4],
    /// Closed `[lon, lat]` ring the build was clipped to; empty when the region is `bounds`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footprint: Vec<[f64; 2]>,
    /// Upstream open data provenance entries.
    pub sources: Vec<SourceProvenance>,
    /// Compiled output artifacts with SHA-256 digests.
    pub artifacts: Vec<ArtifactRecord>,
    /// Build statistics.
    pub stats: RegionStats,
    /// Layers of the vector tile archive; empty in manifests that do not describe them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vector_layers: Vec<VectorLayerInfo>,
    /// Tool build that produced the pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildInfo>,
    /// Viewer framing hints; optional so manifests without them still parse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<ViewerHints>,
}

impl RegionManifest {
    /// Closed `[lon, lat]` ring covered by the build: the clip ring, else the bounds rectangle.
    #[must_use]
    pub fn footprint_ring(&self) -> Vec<[f64; 2]> {
        if self.footprint.len() >= 4 {
            return self.footprint.clone();
        }
        let [w, s, e, n] = self.bounds;
        alloc::vec![[w, s], [e, s], [e, n], [w, n], [w, s]]
    }

    /// Whether the vector tile archive carries layer `id`.
    #[must_use]
    pub fn has_vector_layer(&self, id: &str) -> bool {
        self.vector_layers.iter().any(|l| l.id == id)
    }
}
