//! Seats PLATEAU buildings on the terrain model the rest of the scene stands on.
//!
//! PLATEAU heights are surveyed elevations above Tokyo Bay mean sea level, while footprints
//! from other sources and the ground a viewer draws come from a global terrain model that
//! reads many metres high in dense city centres. Kept at their surveyed elevation, the meshes
//! would be buried in that ground, so each building is moved vertically, as one rigid piece,
//! until its base meets the terrain.

use std::collections::HashMap;

use earth3d_core::{BuildingRecord, FootprintPolygon};
use rayon::prelude::*;

/// Side of the neighbourhoods whose typical shift bounds each building's own (about 150 m,
/// the scale over which a terrain model's error is a level offset rather than noise).
const CELL_DEG: f64 = 0.0015;
/// How far a building's shift may leave its neighbourhood's median. A terrain model's relief
/// between neighbouring blocks of a dense centre runs to several metres, and a building has
/// to follow it to meet the ground drawn around it; a departure well beyond that is a spike
/// or pit (a tower mistaken for ground, a void at a river bank) that would perch or bury it.
const NEIGHBOUR_TOLERANCE_M: f32 = 8.0;

type Cell = (i64, i64);

/// What [`seat_on_terrain`] did to a set of buildings.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Seating {
    /// Buildings moved onto the terrain model.
    pub moved: usize,
    /// Median vertical shift in metres.
    pub median_shift_m: f32,
    /// Buildings held above the terrain sampled under them, where that sample is a pit.
    pub held_above: usize,
    /// Buildings held below the terrain sampled under them, where that sample is a spike.
    pub held_below: usize,
}

/// Moves every building so that its base stands at the elevation `ground` reports under its
/// footprint, held within [`NEIGHBOUR_TOLERANCE_M`] of what its neighbours needed; a building
/// `ground` cannot place is left at its surveyed elevation.
pub(super) fn seat_on_terrain<G>(buildings: &mut [BuildingRecord], ground: G) -> Seating
where
    G: Fn(&FootprintPolygon) -> Option<f32> + Sync,
{
    let wanted: Vec<Option<(Cell, f32)>> = buildings
        .par_iter()
        .map(|rec| {
            let centre = rec.footprint.centroid()?;
            let cell = (
                (centre.lon / CELL_DEG).floor() as i64,
                (centre.lat / CELL_DEG).floor() as i64,
            );
            Some((cell, ground(&rec.footprint)? - rec.ground_elev_m))
        })
        .collect();
    let mut by_cell: HashMap<Cell, Vec<f32>> = HashMap::new();
    for (cell, shift) in wanted.iter().flatten() {
        by_cell.entry(*cell).or_default().push(*shift);
    }

    let mut seating = Seating::default();
    let mut applied = Vec::new();
    for (rec, want) in buildings.iter_mut().zip(&wanted) {
        let Some((cell, own)) = *want else {
            continue;
        };
        let typical = neighbourhood_median(&by_cell, cell).unwrap_or(own);
        let shift = own.clamp(
            typical - NEIGHBOUR_TOLERANCE_M,
            typical + NEIGHBOUR_TOLERANCE_M,
        );
        if shift > own {
            seating.held_above = seating.held_above.wrapping_add(1);
        } else if shift < own {
            seating.held_below = seating.held_below.wrapping_add(1);
        }
        if let Some(mesh) = rec.explicit_lod2.as_mut() {
            for vertex in &mut mesh.vertices {
                vertex[2] += f64::from(shift);
            }
        }
        rec.ground_elev_m += shift;
        applied.push(shift);
    }
    seating.moved = applied.len();
    seating.median_shift_m = median(&mut applied).unwrap_or(0.0);
    seating
}

/// Median shift wanted by the buildings of `cell` and the eight cells around it.
fn neighbourhood_median(by_cell: &HashMap<Cell, Vec<f32>>, cell: Cell) -> Option<f32> {
    let mut shifts: Vec<f32> = (-1..=1)
        .flat_map(|dx| (-1..=1).map(move |dy| (cell.0.wrapping_add(dx), cell.1.wrapping_add(dy))))
        .filter_map(|c| by_cell.get(&c))
        .flatten()
        .copied()
        .collect();
    median(&mut shifts)
}

fn median(values: &mut [f32]) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}
