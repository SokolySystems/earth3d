//! The checks of a layer published as an I3S scene layer. Such a layer is always mirrored,
//! so nothing is asked about cross-origin access: browsers never read the service.

use earth3d_core::{CityModelLayer, CityModelSource};

use super::rules::{judge_coverage, judge_height, terrain_offset};
use super::{CheckStatus, LayerCheck, Probes};
use crate::city_model::i3s::{convert_node, descend_scene, node_vertices};
use crate::city_model::survey::ground_of;

/// Checks `layer` of `source`: the layer document and one path to a node, the declared
/// coverage against the layer's extent, the mirror's conversion of that node, and its
/// ground against the terrain.
pub(super) fn check_scene_layer(
    probes: &Probes<'_>,
    source: &CityModelSource,
    layer: &CityModelLayer,
) -> LayerCheck {
    let mut out = LayerCheck::default();
    let leaf = match descend_scene(probes.cache, layer.tileset_url) {
        Ok(leaf) => leaf,
        Err(err) => {
            out.push("tileset", CheckStatus::Fail, err.to_string());
            for name in ["coverage", "content", "height"] {
                out.push(name, CheckStatus::Skipped, "the scene layer was not read");
            }
            return out;
        }
    };
    out.push(
        "tileset",
        CheckStatus::Pass,
        format!(
            "an I3S integrated mesh the mirror reads; the build's planner read the layer and \
             one path to a node {} nodes down, {}; nodes off that path were not read",
            leaf.depth, leaf.url
        ),
    );
    let coverage = judge_coverage(source.coverage, &leaf.extent);
    out.push("coverage", coverage.0, coverage.1);
    match convert_node(probes.cache, &leaf.content, source.attribution, false) {
        Ok(tile) => out.push(
            "content",
            CheckStatus::Pass,
            format!(
                "an uncompressed I3S node; the mirror converts it ({} bytes of glTF 2.0)",
                tile.glb.len()
            ),
        ),
        Err(err) => out.push("content", CheckStatus::Fail, err.to_string()),
    }
    let (status, detail) = match node_vertices(probes.cache, &leaf.content) {
        Err(err) => (CheckStatus::Fail, err.to_string()),
        Ok(vertices) => match ground_of(&vertices) {
            None => (
                CheckStatus::Fail,
                "the node has no vertices to measure its ground from".to_string(),
            ),
            Some(ground_m) => judge_height(
                source.height_reference,
                ground_m,
                terrain_offset(&vertices, probes.terrain_m),
            ),
        },
    };
    out.push("height", status, detail);
    out
}
