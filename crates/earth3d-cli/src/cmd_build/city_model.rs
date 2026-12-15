//! Published city-model layers of a region build (`--sources city-model`): which registered
//! layers the region takes, and which generated features they replace.

use std::path::Path;

use earth3d_core::{
    BridgeSpec, BuildingRecord, CityModelDelivery, CityModelLayer, CityModelLayerHint,
    CityModelRole, CityModelSource, GeoBbox, SourceProvenance, ViewerHints, city_models_for_bbox,
};
use earth3d_ingest::{HttpCache, TreeTuple, index_upstream_layer};

mod mirror;

use self::mirror::{Replaced, take_mirrored};
use super::overlays::requested;
use crate::error::CliError;

/// Source name that turns the registry lookup on.
pub(super) const SOURCE: &str = "city-model";
/// Directory of the region output holding one sub-directory per layer.
const DIR: &str = "citymodel";

/// Roles a region takes from a published model. The ground layer is not among them: the
/// orthophoto-draped terrain shows real paving, markings and grass where a published ground
/// layer is a set of flat untextured surfaces.
const ADOPTED_ROLES: [CityModelRole; 4] = [
    CityModelRole::Mesh,
    CityModelRole::Buildings,
    CityModelRole::Bridges,
    CityModelRole::Trees,
];

/// Whether a region build takes a published layer of `role`.
pub(crate) fn adopts_role(role: CityModelRole) -> bool {
    ADOPTED_ROLES.contains(&role)
}

/// City-model layers a region build took, and what they stand in for.
#[derive(Default)]
pub(super) struct CityModelLayers {
    pub hints: Vec<CityModelLayerHint>,
    pub provenance: Vec<SourceProvenance>,
    /// What mirrored object layers stand in for.
    replaced: Replaced,
    /// Ground height of a whole-scene mesh at the region centre.
    mesh_ground_m: Option<f64>,
}

impl CityModelLayers {
    /// Blending a true ellipsoidal mesh with sea-level ground would leave a
    /// geoid-sized step at every boundary.
    pub(super) fn is_whole_scene(&self) -> bool {
        self.hints
            .iter()
            .any(|h| h.role == CityModelRole::Mesh.as_tag() && !h.generated_fallback)
    }

    /// Generated buildings to draw in 3D: those the mirrored buildings do not replace.
    pub(super) fn buildings_to_draw(&self, fused: &[BuildingRecord]) -> Vec<BuildingRecord> {
        if self.is_whole_scene() {
            return Vec::new();
        }
        self.replaced.buildings_kept(fused)
    }

    /// Generated bridges to draw in 3D: those the mirrored bridges do not replace.
    pub(super) fn bridges_to_draw(&self, bridges: &[BridgeSpec]) -> Vec<BridgeSpec> {
        if self.is_whole_scene() {
            return Vec::new();
        }
        self.replaced.bridges_kept(bridges)
    }

    /// Removes the generated trees the mirrored tree layer (or a whole-scene mesh) replaces.
    pub(super) fn drop_trees(&self, trees: &mut Vec<TreeTuple>) {
        if self.is_whole_scene() {
            trees.clear();
            return;
        }
        self.replaced.drop_trees(trees);
    }

    /// Records the layers in the viewer hints. Under a whole-scene mesh the presets, which
    /// are laid out over ground at height 0, are lifted onto the mesh.
    pub(super) fn apply_to_hints(&self, hints: &mut ViewerHints) {
        hints.city_model.clone_from(&self.hints);
        if self.is_whole_scene() {
            // The mesh carries its own photographed ground.
            hints.imagery.clear();
        }
        if let Some(ground) = self.mesh_ground_m {
            for preset in &mut hints.presets {
                preset.target[2] += ground;
                preset.camera[2] += ground;
            }
        }
    }
}

/// How a layer of `registered` delivery reaches viewers of the region as built. A rehosted
/// layer is indexed at its publisher: the copy belongs to a store, and
/// `rehost-city-models` turns the index and this tag to it when that store holds it.
const fn built_delivery(registered: CityModelDelivery) -> CityModelDelivery {
    match registered {
        CityModelDelivery::Mirror => CityModelDelivery::Mirror,
        CityModelDelivery::Upstream | CityModelDelivery::Rehost => CityModelDelivery::Upstream,
    }
}

fn hint(
    source: &CityModelSource,
    layer: &CityModelLayer,
    bbox: GeoBbox,
    (tile_count, size_bytes): (usize, u64),
) -> CityModelLayerHint {
    CityModelLayerHint {
        source: source.id.to_string(),
        role: layer.role.as_tag().to_string(),
        delivery: built_delivery(layer.delivery).as_tag().to_string(),
        tileset: format!("{DIR}/{}/tileset.json", layer.role.as_tag()),
        upstream: layer.tileset_url.to_string(),
        bounds: [bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat],
        error_scale: layer.error_scale,
        attribution: source.attribution.to_string(),
        license: source.license.to_string(),
        tile_count,
        size_bytes,
        height_range_m: None,
        generated_fallback: layer.role == CityModelRole::Mesh
            && source.height_reference == earth3d_core::HeightReference::SeaLevelOnEllipsoid,
    }
}

/// Removes city-model output of an earlier build into the same directory, which would
/// otherwise be published as this region's.
fn clear_output(out_dir: &Path) -> Result<(), CliError> {
    let path = out_dir.join(DIR);
    match std::fs::remove_dir_all(&path) {
        Err(source) if source.kind() != std::io::ErrorKind::NotFound => {
            Err(CliError::Io { path, source })
        }
        _ => Ok(()),
    }
}

/// Takes the registered city-model layers covering `bbox` when `city-model` is among the
/// sources: mirrored layers are written under `out_dir/citymodel/<role>/`, upstream layers
/// get an index there. `generated` are the region's own buildings, which stand in for
/// mirrored buildings that have no photo texture.
pub(super) fn fetch_city_model_layers(
    sources_csv: &str,
    cache_dir: &Path,
    bbox: GeoBbox,
    out_dir: &Path,
    generated: &[BuildingRecord],
) -> Result<CityModelLayers, CliError> {
    clear_output(out_dir)?;
    let mut out = CityModelLayers::default();
    if !requested(sources_csv, SOURCE) {
        return Ok(out);
    }
    let cache = HttpCache::new(cache_dir)?;
    let models = city_models_for_bbox(&bbox);
    if models.is_empty() {
        println!("city-model: no published city model is registered for this bbox; skipping");
    }
    for source in models {
        for role in ADOPTED_ROLES {
            let Some(layer) = source.layer(role) else {
                continue;
            };
            let layer_dir = out_dir.join(DIR).join(role.as_tag());
            let request = LayerRequest {
                cache: &cache,
                source,
                layer,
                bbox,
                layer_dir: &layer_dir,
                generated,
            };
            match built_delivery(layer.delivery) {
                CityModelDelivery::Mirror => take_mirrored(&request, &mut out)?,
                CityModelDelivery::Upstream | CityModelDelivery::Rehost => {
                    take_indexed(&request, &mut out)?;
                }
            }
        }
    }
    Ok(out)
}

struct LayerRequest<'a> {
    cache: &'a HttpCache,
    source: &'static CityModelSource,
    layer: &'static CityModelLayer,
    bbox: GeoBbox,
    layer_dir: &'a Path,
    generated: &'a [BuildingRecord],
}

impl LayerRequest<'_> {
    fn record(&self, out: &mut CityModelLayers, counts: (usize, u64), features: usize) {
        let (source, layer) = (self.source, self.layer);
        out.hints.push(hint(source, layer, self.bbox, counts));
        out.provenance.push(SourceProvenance {
            source: format!("{}-{}", source.id, layer.role.as_tag()),
            license: source.license.to_string(),
            reference: layer.tileset_url.to_string(),
            feature_count: features,
        });
    }
}

fn take_indexed(req: &LayerRequest<'_>, out: &mut CityModelLayers) -> Result<(), CliError> {
    let (source, layer) = (req.source, req.layer);
    let Some(indexed) = index_upstream_layer(req.cache, source, layer, req.bbox, req.layer_dir)?
    else {
        return Ok(());
    };
    println!(
        "city model {} {}: indexed {} upstream tiles ({} bytes of index; content {}), ground \
         at {} m",
        source.id,
        layer.role.as_tag(),
        indexed.tile_count,
        indexed.size_bytes,
        match layer.delivery {
            CityModelDelivery::Rehost => "is copied to a store by rehost-city-models",
            _ => "stays at the publisher",
        },
        indexed
            .ground_height_m
            .map_or("unknown".to_string(), |h| format!("{h:.1}")),
    );
    if layer.role == CityModelRole::Mesh {
        out.mesh_ground_m = indexed.ground_height_m;
    }
    req.record(
        out,
        (indexed.tile_count, indexed.size_bytes),
        indexed.tile_count,
    );
    if let Some(hint) = out.hints.last_mut() {
        hint.height_range_m = indexed.height_range_m;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
