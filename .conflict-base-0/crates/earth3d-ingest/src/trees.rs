//! Tree instances of a region from the open tree evidence Overture Maps carries: individually
//! mapped trees, tree rows and woods (`base/land`), parks, gardens and cemeteries
//! (`base/land_use`), and generalised forest cover (`base/land_cover`).

mod evidence;
mod overture_base;
mod placement;
mod spacing;

use earth3d_core::{BuildingRecord, GeoBbox, SourceProvenance, WaterPolygon};

use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::overture::resolve_latest_release_catalog;
use crate::overture_landcover::fetch_landcover_trees;
use crate::raster::TerrariumDemSampler;

use overture_base::fetch_tree_evidence;
use placement::{Site, clear_open_ground, place_trees};

/// Compact tree placement tuple `[lon, lat, elev_m, radius_m, seed]` serialized to `trees.json`.
pub type TreeTuple = [f64; 5];

/// Ground level given to a tree where no elevation model is sampled.
const DEFAULT_GROUND_M: f64 = 1.5;

/// Where trees are wanted and what they must stay clear of while being placed.
#[derive(Clone, Copy)]
pub struct TreeRequest<'a> {
    /// Region bounds.
    pub bbox: GeoBbox,
    /// `(lon, lat)` ring the region is clipped to. Roads and buildings end at it, so mapped and
    /// park trees beyond it would stand on ground nothing was cleared for.
    pub clip_ring: Option<&'a [(f64, f64)]>,
    /// Elevation model the trees are seated on.
    pub dem: Option<&'a TerrariumDemSampler>,
    /// Buildings of the region.
    pub buildings: &'a [BuildingRecord],
    /// Water polygons of the region.
    pub waters: &'a [WaterPolygon],
}

/// Trees of one region, split by how their position is known.
#[derive(Clone, Debug, Default)]
pub struct RegionTrees {
    /// Trees standing where a tree, or a row of trees, is mapped.
    pub mapped: Vec<TreeTuple>,
    /// Trees scattered over polygons known to carry trees.
    pub scattered: Vec<TreeTuple>,
    /// One entry per Overture collection that placed a tree.
    pub provenance: Vec<SourceProvenance>,
}

/// Fetches every kind of Overture tree evidence in the request's bounds and places trees from it.
///
/// # Errors
///
/// Returns [`IngestError`] if STAC discovery or Parquet Range requests fail.
pub fn fetch_overture_trees(
    cache: &HttpCache,
    stac_url: &str,
    request: &TreeRequest<'_>,
) -> Result<RegionTrees, IngestError> {
    let release_href = resolve_latest_release_catalog(cache, stac_url)?;
    let release_base = release_href
        .strip_suffix("/catalog.json")
        .unwrap_or(&release_href);
    let (mut cover_trees, mut cover_prov) = fetch_landcover_trees(
        cache,
        release_base,
        request.bbox,
        request.dem,
        request.buildings,
        request.waters,
    )?;
    let fetched = fetch_tree_evidence(cache, release_base, request.bbox)?;
    clear_open_ground(&mut cover_trees, &fetched.evidence);
    cover_prov.feature_count = cover_trees.len();
    let elevation = |lon: f64, lat: f64| {
        request
            .dem
            .and_then(|d| d.sample_elevation_m(lon, lat))
            .map_or(DEFAULT_GROUND_M, f64::from)
    };
    let placed = place_trees(
        &fetched.evidence,
        &cover_trees,
        &Site {
            bbox: request.bbox,
            clip_ring: request.clip_ring,
            waters: request.waters,
            elevation: &elevation,
        },
    );
    let mut provenance = vec![
        cover_prov,
        overture_provenance(
            "overture-maps-land-trees",
            fetched.land_url,
            placed.mapped.len().saturating_add(placed.woods.len()),
        ),
        overture_provenance(
            "overture-maps-landuse-trees",
            fetched.land_use_url,
            placed.green_spaces.len(),
        ),
    ];
    // A region credits only the collections its trees come from.
    provenance.retain(|p| p.feature_count > 0);
    let mut scattered = cover_trees;
    scattered.extend(placed.woods);
    scattered.extend(placed.green_spaces);
    Ok(RegionTrees {
        mapped: placed.mapped,
        scattered,
        provenance,
    })
}

fn overture_provenance(source: &str, reference: String, feature_count: usize) -> SourceProvenance {
    SourceProvenance {
        source: source.to_string(),
        license: "ODbL-1.0".to_string(),
        reference,
        feature_count,
    }
}

#[cfg(test)]
mod tests;
