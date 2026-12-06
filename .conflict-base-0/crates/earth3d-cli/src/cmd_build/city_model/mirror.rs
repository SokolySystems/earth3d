//! Mirrored city-model layers of a region build, and the generated features they replace.

use earth3d_core::{BridgeSpec, BuildingRecord, CityModelRole, GeoBbox};
use earth3d_ingest::{
    FootprintRaster, TreeTuple, drop_replaced_bridges, drop_replaced_buildings,
    drop_replaced_trees, mirror_city_model_layer,
};

use super::{CityModelLayers, LayerRequest};
use crate::error::CliError;

/// Where mirrored object layers have geometry. An upstream layer leaves this empty: its
/// content is never read by the build, so nothing generated is known to be replaced.
#[derive(Default)]
pub(super) struct Replaced {
    buildings: Option<FootprintRaster>,
    bridges: Option<FootprintRaster>,
    tree_tiles: Vec<GeoBbox>,
}

impl Replaced {
    pub(super) fn buildings_kept(&self, fused: &[BuildingRecord]) -> Vec<BuildingRecord> {
        let mut kept = fused.to_vec();
        if let Some(raster) = &self.buildings {
            let dropped = drop_replaced_buildings(&mut kept, raster);
            println!(
                "city model: {dropped} generated buildings replaced by mirrored ones, {} kept \
                 where the model has none",
                kept.len()
            );
        }
        kept
    }

    pub(super) fn bridges_kept(&self, bridges: &[BridgeSpec]) -> Vec<BridgeSpec> {
        let mut kept = bridges.to_vec();
        if let Some(raster) = &self.bridges {
            let dropped = drop_replaced_bridges(&mut kept, raster);
            println!(
                "city model: {dropped} generated bridges and carried decks replaced by mirrored \
                 ones, {} kept",
                kept.len()
            );
        }
        kept
    }

    pub(super) fn drop_trees(&self, trees: &mut Vec<TreeTuple>) {
        if self.tree_tiles.is_empty() {
            return;
        }
        let dropped = drop_replaced_trees(trees, &self.tree_tiles);
        println!(
            "city model: {dropped} generated trees replaced by the mirrored inventory, {} kept",
            trees.len()
        );
    }
}

pub(super) fn take_mirrored(
    req: &LayerRequest<'_>,
    out: &mut CityModelLayers,
) -> Result<(), CliError> {
    let (source, layer) = (req.source, req.layer);
    let Some(mirrored) =
        mirror_city_model_layer(req.cache, source, layer, req.bbox, req.layer_dir)?
    else {
        return Ok(());
    };
    println!(
        "city model {} {}: mirrored {} tiles, {} bytes, {} features ({} inner payloads without \
         a glTF form left out)",
        source.id,
        layer.role.as_tag(),
        mirrored.tile_count,
        mirrored.size_bytes,
        mirrored.feature_count,
        mirrored.skipped_payloads
    );
    req.record(
        out,
        (mirrored.tile_count, mirrored.size_bytes),
        mirrored.feature_count,
    );
    match layer.role {
        CityModelRole::Buildings => out.replaced.buildings = Some(mirrored.footprint),
        CityModelRole::Bridges => out.replaced.bridges = Some(mirrored.footprint),
        CityModelRole::Trees => out.replaced.tree_tiles = mirrored.tile_extents,
        CityModelRole::Ground | CityModelRole::Mesh => {}
    }
    Ok(())
}
