//! Catalog of regional packs (`data/catalog.json`): what is built and served, kept apart from
//! candidate presets whose open sources exist but which no build has produced (`no_std` +
//! `alloc`).

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::coverage::ReadinessLevel;
use crate::manifest::NetworkStats;

/// Download and streaming URLs of one regional pack.
///
/// A relative URL is relative to the site root, the directory that holds `data/catalog.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackUrls {
    /// `manifest.json`.
    pub manifest: String,
    /// Vector tile archive, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmtiles: Option<String>,
    /// Archive of MLT v2 mesh tiles of the buildings, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh_pmtiles: Option<String>,
    /// Terrarium elevation PNGs for a MapLibre raster-dem source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain_pmtiles: Option<String>,
    /// Orthophoto JPEGs for a MapLibre raster source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imagery_pmtiles: Option<String>,
    /// `3dtiles/tileset.json`, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tileset_3d: Option<String>,
    /// Single-file `.3tz` offline archive, if served.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_3tz: Option<String>,
    /// `trees.json` canopy instances, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trees: Option<String>,
    /// Generated `MapLibre` style drawing the pack's vector layers, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Generated `TileJSON` describing the vector tile archive and its layers, if built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilejson: Option<String>,
}

impl PackUrls {
    /// Every URL of the pack, for rewriting them all alike.
    pub fn each_mut(&mut self) -> impl Iterator<Item = &mut String> {
        core::iter::once(&mut self.manifest).chain(
            [
                &mut self.pmtiles,
                &mut self.mesh_pmtiles,
                &mut self.terrain_pmtiles,
                &mut self.imagery_pmtiles,
                &mut self.tileset_3d,
                &mut self.archive_3tz,
                &mut self.trees,
                &mut self.style,
                &mut self.tilejson,
            ]
            .into_iter()
            .flatten(),
        )
    }
}

/// Offline availability state for a client EFB pack cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfflinePackStatus {
    /// Not cached offline; available on demand via S3/CDN streaming or download.
    NotDownloaded,
    /// Currently downloading and hashing pack artifacts.
    Downloading,
    /// Cached offline with matching SHA-256 verification.
    VerifiedReady,
    /// Remote catalog digest differs from cached pack; update available.
    UpdateAvailable,
}

/// Whether a catalog region has been built.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionState {
    /// A build produced the pack and its artifacts are served; `built` holds its facts.
    Built,
    /// A preset whose open sources are known but which has not been built; `candidate` names
    /// the sources.
    Candidate,
}

/// One upstream dataset a build consumed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceUse {
    /// Provenance identifier.
    pub source: String,
    /// Upstream license.
    pub license: String,
    /// Records ingested from the source.
    pub feature_count: usize,
}

/// Facts of a built pack, all read from its `manifest.json` and the files beside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuiltFacts {
    /// Build timestamp in RFC-3339 UTC.
    pub created_utc: String,
    /// `earth3d` version that built the pack, when the manifest records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_version: Option<String>,
    /// Source commit of the tool, when the manifest records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Fused buildings and building parts.
    pub building_count: usize,
    /// Tallest building in metres.
    pub max_height_m: f32,
    /// Datasets the build consumed.
    pub sources: Vec<SourceUse>,
    /// Identifiers of the imagery services verified over the region, base to detail.
    pub imagery: Vec<String>,
    /// Attribution the pack requires.
    pub attribution: String,
    /// Transport, water and vegetation counts.
    pub network: NetworkStats,
    /// Names of the layers in the vector tile archive.
    pub vector_layers: Vec<String>,
    /// Vector tile archive size in bytes (`0` if absent).
    pub pmtiles_size_bytes: u64,
    /// Total bytes of the exploded `3dtiles/` directory (`0` if absent).
    pub tileset_size_bytes: u64,
    /// `.3tz` archive size in bytes (`0` if not served).
    pub tz_size_bytes: u64,
    /// Lowercase SHA-256 of the vector tile archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pmtiles_sha256: Option<String>,
    /// Lowercase SHA-256 of the `.3tz` archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz_sha256: Option<String>,
}

impl BuiltFacts {
    /// Bytes served for the pack: vector tiles, exploded 3D Tiles and the `.3tz` archive.
    #[must_use]
    pub const fn served_bytes(&self) -> u64 {
        self.pmtiles_size_bytes
            .saturating_add(self.tileset_size_bytes)
            .saturating_add(self.tz_size_bytes)
    }
}

/// Open sources known for a preset that has not been built.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateSources {
    /// Readiness tier the sources would support.
    pub level: ReadinessLevel,
    /// Building geometry sources.
    pub building_sources: String,
    /// Aerial / satellite imagery sources.
    pub aerial_source: String,
    /// Bridge and transport sources.
    pub bridge_source: String,
    /// `earth3d` command that would build the region.
    pub cli_command: String,
}

/// One region of the catalog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackCatalogEntry {
    /// Region slug: `manifest.region_id` of a built pack, the `--region` preset otherwise.
    pub id: String,
    /// Display name; the slug when no preset names the region.
    pub name: String,
    /// Country, when a preset names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// Built or candidate.
    pub state: RegionState,
    /// Centre `[lon, lat]`.
    pub center: [f64; 2],
    /// Bounding box `[min_lon, min_lat, max_lon, max_lat]`.
    pub bbox: [f64; 4],
    /// Closed `[lon, lat]` ring of the region: the build's clip ring or bounds for a built
    /// pack, the preset rectangle for a candidate.
    pub footprint: Vec<[f64; 2]>,
    /// Composite license summary.
    pub license: String,
    /// Artifact URLs of a built pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urls: Option<PackUrls>,
    /// Facts of the build; present exactly when `state` is [`RegionState::Built`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<BuiltFacts>,
    /// Known sources; present exactly when `state` is [`RegionState::Candidate`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<CandidateSources>,
}

/// Top-level pack index emitted as `data/catalog.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlobalPackCatalog {
    /// JSON Schema of this document, relative to it or absolute.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Schema version (`2`).
    pub schema_version: u8,
    /// Generation timestamp in RFC-3339 UTC.
    pub generated_utc: String,
    /// Base URL prefix used to form artifact URLs (`"."` or `"https://..."`).
    pub base_url: String,
    /// Built regions first, then candidates.
    pub entries: Vec<PackCatalogEntry>,
}

impl GlobalPackCatalog {
    /// Regions a build produced.
    pub fn built(&self) -> impl Iterator<Item = (&PackCatalogEntry, &BuiltFacts)> {
        self.entries
            .iter()
            .filter_map(|e| e.built.as_ref().map(|facts| (e, facts)))
    }

    /// Presets not built.
    pub fn candidates(&self) -> impl Iterator<Item = (&PackCatalogEntry, &CandidateSources)> {
        self.entries
            .iter()
            .filter_map(|e| e.candidate.as_ref().map(|sources| (e, sources)))
    }
}

/// Returns the compact tier code `"L0"`..`"L4"` for a [`ReadinessLevel`].
#[must_use]
pub const fn level_code_str(level: ReadinessLevel) -> &'static str {
    match level {
        ReadinessLevel::L0SparseUnverified => "L0",
        ReadinessLevel::L1GlobalBaseline => "L1",
        ReadinessLevel::L2RegionalHighRes => "L2",
        ReadinessLevel::L3OpenLod2Ready => "L3",
        ReadinessLevel::L4PhotorealLod2 => "L4",
    }
}
