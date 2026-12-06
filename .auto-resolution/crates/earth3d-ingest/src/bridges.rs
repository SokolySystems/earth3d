//! Open-data 3D bridge ingestion: OSM structure tags and mapped supports, plus Overture
//! `base/infrastructure` footprints where OSM maps no structure.
//!
//! Specs are only ever built from ingested features; there is no place-specific catalog.

use earth3d_core::{BridgeSpec, BridgeStyle, GeoBbox, SourceProvenance};

use crate::http_cache::HttpCache;
use crate::osm_infra::{OsmWay, fetch_osm_infra, short};
use crate::overture::DEFAULT_OVERTURE_STAC_URL;
use crate::overture_infra::fetch_overture_infra_bridges;
use crate::raster::TerrariumDemSampler;

mod axis;
mod cluster;
mod generic;
mod osm;
mod typology;

#[cfg(test)]
mod tests;

/// Builds bridge specs from already-fetched OSM ways, sampling terrain from `dem` when given.
#[must_use]
pub fn bridges_from_osm(
    ways: &[OsmWay],
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> Vec<BridgeSpec> {
    ingest_osm(ways, bbox, dem).0
}

/// The specs of the structures mapped in `ways`, and the ids of the stand-ins among them:
/// straight girders for ramps no single deck carries, each to give way where the road layer
/// builds those ramps decks from their ribbons.
fn ingest_osm(
    ways: &[OsmWay],
    bbox: GeoBbox,
    dem: Option<&TerrariumDemSampler>,
) -> (Vec<BridgeSpec>, Vec<String>) {
    let (mut specs, mut stand_ins) = (Vec::new(), Vec::new());
    for mut draft in osm::drafts_from_osm(ways, bbox) {
        let line = match draft.lay {
            osm::Lay::Apart => {
                stand_ins.push(draft.spec.id.clone());
                None
            }
            osm::Lay::Along(line) => Some(line),
            osm::Lay::Straight => None,
        };
        if let Some(dem) = dem {
            generic::apply_terrain(&mut draft.spec, dem, draft.needs_terrain);
        }
        // The profile may have turned an untagged span into a cable-stayed or arch one.
        if let Some(line) = line
            && draft.spec.style == BridgeStyle::Beam
        {
            generic::follow_alignment(&mut draft.spec, line, dem);
        }
        specs.push(draft.spec);
    }
    (specs, stand_ins)
}

/// Fetches structural 3D [`BridgeSpec`]s intersecting `bbox`, and the ids of the stand-ins
/// among them: straight girders for ramps no single deck carries, each to be dropped where the
/// ramps ride decks built from their road ribbons.
///
/// A failed OSM fetch is reported in the provenance `source` rather than silently yielding zero
/// bridges.
#[must_use]
pub fn fetch_bridges_in_bbox(
    cache: &HttpCache,
    bbox: GeoBbox,
) -> (Vec<BridgeSpec>, Vec<String>, SourceProvenance) {
    let dem = TerrariumDemSampler::new(cache.clone(), generic::DEM_ZOOM);
    let mut source = String::from("osm-overpass");
    let (mut bridges, stand_ins) = match fetch_osm_infra(cache, bbox) {
        Ok(ways) => ingest_osm(&ways, bbox, Some(&dem)),
        Err(err) => {
            source = format!("osm-overpass(FAILED: {})", short(&err));
            (Vec::new(), Vec::new())
        }
    };
    if let Some(extra) = fetch_overture_infra_bridges(cache, DEFAULT_OVERTURE_STAC_URL, bbox) {
        source.push_str("+overture-infrastructure");
        for mut cand in extra {
            let overlaps = cand.bbox().is_some_and(|cb| {
                bridges
                    .iter()
                    .any(|b| b.bbox().is_some_and(|bb| bb.intersects(&cb)))
            });
            if !overlaps {
                generic::apply_terrain(&mut cand, &dem, true);
                bridges.push(cand);
            }
        }
    }
    let prov = SourceProvenance {
        source,
        license: "ODbL-1.0".to_string(),
        reference: DEFAULT_OVERTURE_STAC_URL.to_string(),
        feature_count: bridges.len(),
    };
    (bridges, stand_ins, prov)
}
