//! The declarative region list (`regions.json`): every place the pipeline builds and
//! publishes, with exactly the inputs its build takes. Workflows derive their job matrix
//! from it and builds read their flags from it, so adding a place is adding one entry.

use std::collections::HashSet;
use std::path::Path;

use earth3d_core::{GeoBbox, find_clip_corridor, find_coverage_region, find_region_preset};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::PublishError;

#[cfg(test)]
mod tests;

/// Version of the region list document this crate reads.
pub const REGION_LIST_SCHEMA_VERSION: u8 = 1;

/// Directory names the published prefix uses beside the region directories.
pub const RESERVED_SLUGS: &[&str] = &["data", "styles", "tilejson", crate::rehost::REHOST_DIR];

/// Which files of a built region are published.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServeScope {
    /// Vector tiles, 3D Tiles, the `.3tz` archive, trees, the viewer and the manifest.
    #[default]
    Full,
    /// What a viewer streams: vector tiles, exploded 3D Tiles, trees and the manifest, without
    /// the `.3tz` archive, the ML export and the standalone viewer page. For hosts with a
    /// tight size limit.
    Streaming,
    /// The vector tile archive and the manifest only: a context region shown on the 2D map
    /// that no 3D viewer opens.
    Vector,
}

impl ServeScope {
    /// The value as written in the region list and on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Streaming => "streaming",
            Self::Vector => "vector",
        }
    }

    /// Parses `"full"`, `"streaming"` or `"vector"`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "full" => Some(Self::Full),
            "streaming" => Some(Self::Streaming),
            "vector" => Some(Self::Vector),
            _ => None,
        }
    }

    /// Whether a file at `rel` inside a region directory is published in this scope.
    #[must_use]
    pub fn serves(self, rel: &str) -> bool {
        match self {
            Self::Full => true,
            Self::Streaming => {
                !(rel.ends_with(".3tz") || rel.ends_with(".jsonl") || rel.ends_with(".html"))
            }
            Self::Vector => rel == "manifest.json" || rel.ends_with(".pmtiles"),
        }
    }
}

/// One region of the list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionSpec {
    /// Region id: the directory the region is published under and its `manifest.region_id`.
    pub slug: String,
    /// Built-in preset supplying the bounds; its id is the slug.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// `[west, south, east, north]` in degrees, for a region without a preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f64; 4]>,
    /// Built-in clip corridor or a GeoJSON polygon path the build is clipped to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_polygon: Option<String>,
    /// Open sources the build ingests, in `--sources` order.
    pub sources: Vec<String>,
    /// Lowest vector tile zoom; the build's default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_zoom: Option<u8>,
    /// Highest vector tile zoom; the build's default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_zoom: Option<u8>,
    /// Files published for the region.
    #[serde(default)]
    pub serve: ServeScope,
    /// Whether the build also writes the buildings as an archive of MLT v2 mesh tiles.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub building_meshes: bool,
}

impl RegionSpec {
    /// `--sources` value of the build.
    #[must_use]
    pub fn sources_csv(&self) -> String {
        self.sources.join(",")
    }

    /// `--bbox` value of the build, when the region has no preset.
    #[must_use]
    pub fn bbox_csv(&self) -> Option<String> {
        self.bbox.map(|[w, s, e, n]| format!("{w},{s},{e},{n}"))
    }

    fn check(&self) -> Result<(), String> {
        let slug = &self.slug;
        if !is_valid_slug(slug) {
            return Err(format!(
                "slug '{slug}' must be 1-64 lowercase letters, digits and '-', not starting with '-'"
            ));
        }
        if RESERVED_SLUGS.contains(&slug.as_str()) {
            return Err(format!("slug '{slug}' is a reserved directory name"));
        }
        match (&self.region, self.bbox) {
            (Some(preset), None) => {
                if find_region_preset(preset).is_none() && find_coverage_region(preset).is_none() {
                    return Err(format!("{slug}: unknown region preset '{preset}'"));
                }
                if preset != slug {
                    return Err(format!(
                        "{slug}: a preset build is published under its preset id '{preset}'"
                    ));
                }
            }
            (None, Some([w, s, e, n])) => {
                let in_range = (-180.0..=180.0).contains(&w)
                    && (-180.0..=180.0).contains(&e)
                    && (-90.0..=90.0).contains(&s)
                    && (-90.0..=90.0).contains(&n);
                if !in_range || w >= e || s >= n || GeoBbox::new(w, s, e, n).is_none() {
                    return Err(format!("{slug}: bbox must be [west, south, east, north]"));
                }
            }
            _ => return Err(format!("{slug}: give exactly one of 'region' and 'bbox'")),
        }
        if let Some(clip) = &self.clip_polygon
            && find_clip_corridor(clip).is_none()
            && !clip.ends_with(".geojson")
        {
            return Err(format!(
                "{slug}: clip_polygon '{clip}' is neither a built-in corridor nor a .geojson path"
            ));
        }
        let source_ok = |s: &String| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if self.sources.is_empty() || !self.sources.iter().all(source_ok) {
            return Err(format!(
                "{slug}: sources must be a non-empty list of source names"
            ));
        }
        if let (Some(min), Some(max)) = (self.min_zoom, self.max_zoom)
            && min > max
        {
            return Err(format!("{slug}: min_zoom {min} exceeds max_zoom {max}"));
        }
        Ok(())
    }
}

/// Whether `s` can name a region directory.
#[must_use]
pub fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The parsed region list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionList {
    /// Document version ([`REGION_LIST_SCHEMA_VERSION`]).
    pub schema_version: u8,
    /// Regions in build order.
    pub regions: Vec<RegionSpec>,
}

impl RegionList {
    /// Parses and validates a region list document.
    ///
    /// # Errors
    ///
    /// Returns the reason the document is not a valid region list.
    pub fn parse(text: &str) -> Result<Self, String> {
        let list: Self = serde_json::from_str(text).map_err(|err| err.to_string())?;
        if list.schema_version != REGION_LIST_SCHEMA_VERSION {
            return Err(format!(
                "schema_version {} is not {REGION_LIST_SCHEMA_VERSION}",
                list.schema_version
            ));
        }
        let mut seen = HashSet::new();
        for spec in &list.regions {
            spec.check()?;
            if !seen.insert(spec.slug.as_str()) {
                return Err(format!("slug '{}' is listed twice", spec.slug));
            }
        }
        Ok(list)
    }

    /// The entry published as `slug`.
    #[must_use]
    pub fn find(&self, slug: &str) -> Option<&RegionSpec> {
        self.regions.iter().find(|spec| spec.slug == slug)
    }

    /// The entries named by `slugs`, in list order; every entry when `slugs` is empty.
    ///
    /// # Errors
    ///
    /// Returns the first slug the list does not contain.
    pub fn select(&self, slugs: &[&str]) -> Result<Vec<&RegionSpec>, String> {
        if let Some(missing) = slugs.iter().find(|slug| self.find(slug).is_none()) {
            return Err(format!("region '{missing}' is not in the region list"));
        }
        Ok(self
            .regions
            .iter()
            .filter(|spec| slugs.is_empty() || slugs.contains(&spec.slug.as_str()))
            .collect())
    }
}

/// GitHub Actions matrix (`{"include": [{"slug": ...}, ...]}`) with one job per region.
#[must_use]
pub fn github_matrix(regions: &[&RegionSpec]) -> Value {
    let include: Vec<Value> = regions
        .iter()
        .map(|spec| json!({ "slug": spec.slug }))
        .collect();
    json!({ "include": include })
}

/// Reads and validates the region list at `path`.
///
/// # Errors
///
/// Returns [`PublishError::Io`] if the file cannot be read and [`PublishError::RegionList`]
/// if it is not a valid region list.
pub fn load_region_list(path: &Path) -> Result<RegionList, PublishError> {
    let text = std::fs::read_to_string(path).map_err(|source| PublishError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    RegionList::parse(&text).map_err(|reason| PublishError::RegionList {
        path: path.to_path_buf(),
        reason,
    })
}
