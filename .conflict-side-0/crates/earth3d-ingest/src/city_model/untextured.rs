//! Chooses between a mirrored building without photo texture and the generated building on
//! the same ground. A published model has plain boxes where its survey predates a building;
//! the generated building there has a facade and roof imagery, so it is the better of the
//! two, and exactly one of them is drawn.

use std::collections::{HashMap, HashSet};

use earth3d_core::{BuildingRecord, GeoBbox};
use rayon::prelude::*;

use super::convert::{ConvertContext, survey_tile};
use super::error::CityModelError;
use super::features::{FeatureSurvey, TriangleSelection, select_triangles};
use super::footprint::{FootprintRaster, REPLACED_SHARE};
use super::glb::Gltf;

/// Share of a feature's surface that must carry a photo texture for it to count as textured.
/// Publishers leave floors and hidden faces of photographed buildings plain, so the share is
/// taken over the whole surface and only a feature with next to nothing textured is plain.
const TEXTURED_SHARE: f64 = 0.1;
/// Share of an untextured feature's ground the generated buildings must cover for them to
/// stand in for that part of it. Below this they are outbuildings beside or inside a larger
/// volume, and the feature stays whole.
const CUT_SHARE: f64 = 0.2;
/// Cells a generated footprint is grown by when a feature is cut along it. The two models
/// draw the same wall a metre or two apart, and the mirrored one must not be left standing
/// as a loose sheet in front of the generated facade.
const CUT_MARGIN_CELLS: usize = 3;

/// Mirrored features without photo texture, and what became of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UntexturedFeatures {
    /// Features drawn without photo texture anywhere in the mirrored tree.
    pub total: usize,
    /// Of those, the ones left out because generated buildings cover most of their ground.
    pub replaced: usize,
    /// Of those, the ones cut back to the ground no generated building stands on.
    pub cut: usize,
}

impl UntexturedFeatures {
    /// Untextured features drawn whole: nothing generated stands in for them.
    #[must_use]
    pub fn kept(&self) -> usize {
        self.total.saturating_sub(self.replaced + self.cut)
    }
}

/// Which mirrored features are left out of every tile, whole or in part.
#[derive(Clone, Debug, Default)]
pub(super) struct FeatureChoice {
    /// Object ids of the features left out.
    removed: HashSet<String>,
    /// Object ids of the features cut back to the ground outside [`Self::cut_ground`].
    cut: HashSet<String>,
    /// Ground of the generated buildings drawn, grown by the cutting margin.
    cut_ground: Option<FootprintRaster>,
    pub untextured: UntexturedFeatures,
}

impl FeatureChoice {
    /// How many of `ids` are left out whole.
    pub(super) fn removed_among(&self, ids: &[String]) -> usize {
        ids.iter().filter(|id| self.removed.contains(*id)).count()
    }

    /// The triangles to take out of a tile whose batch ids name `ids`. Empty when the tile
    /// shows none of the chosen features. The test is the feature's id and the ground under
    /// the triangle, both the same in every level of detail.
    pub(super) fn selection(
        &self,
        gltf: &Gltf,
        ids: &[String],
        origin: [f64; 3],
    ) -> TriangleSelection {
        #[derive(Clone, Copy, PartialEq)]
        enum Fate {
            Kept,
            Cut,
            Removed,
        }
        let fates: Vec<Fate> = ids
            .iter()
            .map(|id| {
                if self.removed.contains(id) {
                    Fate::Removed
                } else if self.cut.contains(id) {
                    Fate::Cut
                } else {
                    Fate::Kept
                }
            })
            .collect();
        if fates.iter().all(|fate| *fate == Fate::Kept) {
            return TriangleSelection::new();
        }
        select_triangles(gltf, origin, |batch, corners| match fates.get(batch) {
            Some(Fate::Removed) => true,
            Some(Fate::Cut) => self
                .cut_ground
                .as_ref()
                .is_some_and(|ground| ground.covers_triangle(corners)),
            _ => false,
        })
    }
}

#[derive(Default)]
struct FeatureTotals {
    textured_m2: f64,
    untextured_m2: f64,
    cells: Vec<usize>,
}

impl FeatureTotals {
    fn is_textured(&self) -> bool {
        let surface = self.textured_m2 + self.untextured_m2;
        surface > 0.0 && self.textured_m2 / surface >= TEXTURED_SHARE
    }
}

/// Surveys every tile of a layer and chooses the features to leave out; `ground` is the
/// extent the layer's footprint is measured over. A feature is one
/// object id, so the choice is the same in every level of detail. Without generated
/// buildings nothing is surveyed and nothing is left out.
pub(super) fn choose_for_layer(
    ctx: &ConvertContext<'_>,
    contents: &[(&str, bool, GeoBbox)],
    generated: &[BuildingRecord],
    ground: GeoBbox,
) -> Result<FeatureChoice, CityModelError> {
    if generated.is_empty() {
        return Ok(FeatureChoice::default());
    }
    let raster = FootprintRaster::new(ground);
    let surveys: Vec<Vec<FeatureSurvey>> = contents
        .par_iter()
        // Ground is measured on the finest tiles only, the ones the footprint of the layer is
        // measured on, so both describe the same triangles.
        .map(|&(url, finest, _)| survey_tile(ctx, url, finest.then_some(&raster)))
        .collect::<Result<_, _>>()?;
    Ok(choose_features(
        surveys.into_iter().flatten(),
        generated,
        ground,
    ))
}

/// How much of an untextured feature is drawn. The order is the only direction a feature
/// moves in while the choice settles.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Drawn {
    Nothing,
    OutsideGenerated,
    Whole,
}

/// Ground of the generated buildings that `kept` mirrored geometry does not replace.
fn generated_ground(
    generated: &[BuildingRecord],
    kept: &FootprintRaster,
    bbox: GeoBbox,
) -> FootprintRaster {
    let mut ground = FootprintRaster::new(bbox);
    for building in generated {
        if !kept.replaces_building(building) {
            ground.mark_ring(&building.footprint.exterior);
        }
    }
    ground
}

/// Chooses the features to leave out from what the tiles show of each.
///
/// An untextured feature is left out when the generated buildings that will be drawn cover
/// most of its ground, cut back to the rest of its ground when they cover a fair part, and
/// drawn whole otherwise. Which generated buildings are drawn depends in turn on the ground
/// the mirrored features keep, so the choice is repeated until it settles: ground given back
/// to a feature hides the generated buildings on it, which can only give further ground back.
pub(super) fn choose_features(
    surveys: impl IntoIterator<Item = FeatureSurvey>,
    generated: &[BuildingRecord],
    bbox: GeoBbox,
) -> FeatureChoice {
    let mut totals: HashMap<String, FeatureTotals> = HashMap::new();
    for survey in surveys {
        let total = totals.entry(survey.id).or_default();
        total.textured_m2 += survey.textured_m2;
        total.untextured_m2 += survey.untextured_m2;
        total.cells.extend(survey.cells);
    }
    let mut kept = FootprintRaster::new(bbox);
    let mut plain: Vec<(String, Vec<usize>, Drawn)> = Vec::new();
    for (id, total) in totals {
        if total.is_textured() {
            kept.mark_cells(&total.cells);
        } else {
            // A feature with no ground inside the region has nothing generated to stand in
            // for it.
            let drawn = if total.cells.is_empty() {
                Drawn::Whole
            } else {
                Drawn::Nothing
            };
            plain.push((id, total.cells, drawn));
        }
    }
    let cut_ground = loop {
        let ground = generated_ground(generated, &kept, bbox);
        let cut_ground = ground.grown(CUT_MARGIN_CELLS);
        let before = kept.covered_m2();
        for (_, cells, drawn) in &mut plain {
            let covered = ground.share_of_cells(cells);
            let now = if covered >= REPLACED_SHARE {
                Drawn::Nothing
            } else if covered >= CUT_SHARE {
                Drawn::OutsideGenerated
            } else {
                Drawn::Whole
            };
            *drawn = now.max(*drawn);
            match *drawn {
                Drawn::Nothing => {}
                Drawn::OutsideGenerated => {
                    let outside: Vec<usize> = cut_ground.uncovered(cells).collect();
                    kept.mark_cells(&outside);
                }
                Drawn::Whole => kept.mark_cells(cells),
            }
        }
        if kept.covered_m2() <= before {
            break cut_ground;
        }
    };
    let count = |state: Drawn| plain.iter().filter(|(_, _, drawn)| *drawn == state).count();
    let untextured = UntexturedFeatures {
        total: plain.len(),
        replaced: count(Drawn::Nothing),
        cut: count(Drawn::OutsideGenerated),
    };
    let ids = |state: Drawn| -> HashSet<String> {
        plain
            .iter()
            .filter(|(_, _, drawn)| *drawn == state)
            .map(|(id, _, _)| id.clone())
            .collect()
    };
    FeatureChoice {
        removed: ids(Drawn::Nothing),
        cut: ids(Drawn::OutsideGenerated),
        cut_ground: (untextured.cut > 0).then_some(cut_ground),
        untextured,
    }
}
