//! The decisions of a registry check, each a function of facts already gathered, so that
//! what passes and what fails can be read and tested without a publisher's server.

use earth3d_core::{GeoBbox, HeightReference};

use super::CheckStatus;
use super::format::{Container, TileFormat};

/// A decision and the line that explains it.
pub(in crate::city_model) type Verdict = (CheckStatus, String);

/// Whether a server that answered a request from `origin` with this
/// `Access-Control-Allow-Origin` value lets a page of any origin read the response: the
/// wildcard, or the asking origin echoed back. A fixed other origin, `null` or a list does
/// not.
pub(in crate::city_model) fn cors_allows(header: Option<&str>, origin: &str) -> bool {
    header
        .map(str::trim)
        .is_some_and(|value| value == "*" || value.eq_ignore_ascii_case(origin))
}

/// Largest share of the declared coverage that may lie outside a layer's root tile.
///
/// Coverage belongs to the model and is shared by its layers, and a sparse layer's root is
/// honestly smaller than the model: a city's bridges do not reach its outskirts. So a layer's
/// root need not fill the coverage, but when less than half of the coverage has the layer
/// under it the box describes some other area than this tileset's, and regions placed by it
/// would ask for the model and get nothing. Mistakes of units, of axis order or of city put
/// (nearly) all of the coverage outside and fail either this or the centre test.
pub(in crate::city_model) const MAX_COVERAGE_OUTSIDE_ROOT: f64 = 0.5;

fn area(bbox: &GeoBbox) -> f64 {
    (bbox.max_lon - bbox.min_lon).max(0.0) * (bbox.max_lat - bbox.min_lat).max(0.0)
}

fn overlap(a: &GeoBbox, b: &GeoBbox) -> f64 {
    area(&GeoBbox {
        min_lon: a.min_lon.max(b.min_lon),
        min_lat: a.min_lat.max(b.min_lat),
        max_lon: a.max_lon.min(b.max_lon),
        max_lat: a.max_lat.min(b.max_lat),
    })
}

fn boxed(b: &GeoBbox) -> String {
    format!(
        "[{:.3}, {:.3}, {:.3}, {:.3}]",
        b.min_lon, b.min_lat, b.max_lon, b.max_lat
    )
}

/// Share of the coverage that may lie outside the root tile before the root's centre has to
/// lie inside the coverage: room for boxes rounded outward.
const COVERAGE_WITHIN_ROOT_SLACK: f64 = 0.01;

/// Compares the declared coverage boxes with the extent of a layer's root tile. At most
/// [`MAX_COVERAGE_OUTSIDE_ROOT`] of the coverage (by area in degrees, the boxes taken as
/// disjoint) may lie outside the root, and coverage that leaves the root at all must hold the
/// root's centre. Coverage wholly inside the root is in the tileset wherever the centre falls:
/// a publisher's stray tile can stretch a root volume far past the place it serves.
pub(in crate::city_model) fn judge_coverage(coverage: &[GeoBbox], root: &GeoBbox) -> Verdict {
    let centre = root.center();
    let root_text = boxed(root);
    let declared: f64 = coverage.iter().map(area).sum();
    let inside: f64 = coverage.iter().map(|c| overlap(c, root)).sum();
    let outside = if declared > 0.0 {
        1.0 - inside / declared
    } else {
        1.0
    };
    let holds_centre = coverage
        .iter()
        .any(|c| c.contains_point(centre.lon, centre.lat));
    if !holds_centre && outside > COVERAGE_WITHIN_ROOT_SLACK {
        return (
            CheckStatus::Fail,
            format!(
                "the root tile {root_text} is centred at ({:.3}, {:.3}), outside every \
                 coverage box, and {:.0}% of the coverage lies outside it; set coverage to the \
                 root tile's extent as [W, S, E, N] degrees",
                centre.lon,
                centre.lat,
                outside * 100.0
            ),
        );
    }
    let summary = format!(
        "{:.0}% of the coverage lies outside the root tile {root_text}",
        outside * 100.0
    );
    if outside > MAX_COVERAGE_OUTSIDE_ROOT {
        return (
            CheckStatus::Fail,
            format!(
                "{summary}, more than the {:.0}% allowed; shrink coverage to the root tile's \
                 extent",
                MAX_COVERAGE_OUTSIDE_ROOT * 100.0
            ),
        );
    }
    if holds_centre {
        (CheckStatus::Pass, summary)
    } else {
        (
            CheckStatus::Pass,
            format!("{summary}, which reaches far beyond the coverage"),
        )
    }
}

/// Extensions a glTF 2.0 tile may require and still be drawn by the viewer: the three
/// compressions it loads decoders for, and what its glTF loader reads unaided.
const VIEWER_GLTF2_EXTENSIONS: [&str; 7] = [
    "KHR_draco_mesh_compression",
    "KHR_texture_basisu",
    "EXT_meshopt_compression",
    "KHR_mesh_quantization",
    "KHR_texture_transform",
    "KHR_materials_unlit",
    "EXT_texture_webp",
];

/// Extensions a binary glTF 1.0 tile may use: the viewer's reader for that version builds
/// plain positions, one UV set and the embedded texture around the model's own centre, and
/// knows no other extension's encoding.
const VIEWER_GLTF1_EXTENSIONS: [&str; 2] = ["KHR_binary_glTF", "CESIUM_RTC"];

/// Whether the viewer draws a tile of this format straight from the publisher: `Err` names
/// the first thing it does not read.
pub(in crate::city_model) fn viewer_reads(format: &TileFormat) -> Result<(), String> {
    if !matches!(format.container, Container::B3dm | Container::Glb) {
        return Err(format!(
            "a `{}` tile; the viewer draws upstream b3dm and glb tiles",
            format.container.name()
        ));
    }
    if format.models.is_empty() {
        return Err("no glTF model in the tile".to_string());
    }
    for model in &format.models {
        let (named, known): (&[String], &[&str]) = match model.version {
            1 => (&model.used, &VIEWER_GLTF1_EXTENSIONS),
            2 => (&model.required, &VIEWER_GLTF2_EXTENSIONS),
            other => {
                return Err(format!(
                    "binary glTF version {other}; the viewer reads 1 and 2"
                ));
            }
        };
        if let Some(unknown) = named.iter().find(|name| !known.contains(&name.as_str())) {
            return Err(format!(
                "glTF {}.0 needs `{unknown}`, which the viewer does not read",
                model.version
            ));
        }
    }
    Ok(())
}

/// How far a mesh's measured ground may stand from the sea-level terrain model and still be
/// taken to lie on it. The terrain model is a 30 m grid of a surface that includes some
/// canopy and roofs, and at flat sites with surveyed heights it has been found as much as
/// 13 m off them; the mesh's ground is a low percentile of one tile's vertices. Where the
/// geoid is closer to the ellipsoid than this, the check cannot tell the two height
/// conventions apart and says so.
pub(in crate::city_model) const HEIGHT_TOLERANCE_M: f64 = 15.0;

/// No geoid height on Earth reaches this, so a mesh standing farther from the sea-level
/// terrain follows neither convention.
pub(in crate::city_model) const MAX_GEOID_HEIGHT_M: f64 = 110.0;

/// Most vertices of a tile compared with the terrain under them: enough for a steady
/// percentile, few enough to stay inside one or two terrain tiles' worth of lookups.
const TERRAIN_SAMPLES: usize = 512;

/// Share of the sampled vertices taken to be ground, as in the build's height survey: roofs
/// and canopy stand above the terrain model, the ground stands on it.
const GROUND_SHARE: f64 = 0.10;

/// Latitude beyond which the terrain model is not used as a sea-level reference. Over
/// Finland and eastern Sweden north of it the terrain tiles stand 12 to 19 m above surveyed
/// sea-level heights, about the geoid height there, so a mesh compared with them would be
/// judged against the wrong datum. No judgement is made there, in either direction.
pub(in crate::city_model) const TERRAIN_SEA_LEVEL_MAX_LAT: f64 = 60.0;

/// What comparing a mesh tile with the terrain under it gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::city_model) enum TerrainOffset {
    /// Metres the tile's ground stands above the sea-level terrain under it.
    Measured(f64),
    /// The tile lies beyond [`TERRAIN_SEA_LEVEL_MAX_LAT`].
    BeyondReference,
    /// No terrain height could be had under the tile.
    Unavailable,
}

/// How far the ground of a mesh tile stands above the sea-level terrain under it: a low
/// percentile of each sampled vertex's height less the terrain height at its own position,
/// so neither a slope across the tile nor the buildings on it move the answer.
pub(in crate::city_model) fn terrain_offset(
    vertices: &[(f64, f64, f64)],
    terrain_m: &dyn Fn(f64, f64) -> Option<f64>,
) -> TerrainOffset {
    let stride = vertices.len().div_ceil(TERRAIN_SAMPLES).max(1);
    let sampled: Vec<&(f64, f64, f64)> = vertices
        .iter()
        .step_by(stride)
        .filter(|(_, lat, _)| lat.abs() < TERRAIN_SEA_LEVEL_MAX_LAT)
        .collect();
    if sampled.is_empty() && !vertices.is_empty() {
        return TerrainOffset::BeyondReference;
    }
    let mut offsets: Vec<f64> = sampled
        .into_iter()
        .filter_map(|&(lon, lat, height)| Some(height - terrain_m(lon, lat)?))
        .collect();
    offsets.sort_by(f64::total_cmp);
    let rank = (offsets.len() as f64 * GROUND_SHARE) as usize;
    offsets
        .get(rank.min(offsets.len().saturating_sub(1)))
        .map_or(TerrainOffset::Unavailable, |offset| {
            TerrainOffset::Measured(*offset)
        })
}

/// Judges the declared height convention of a mesh from the build's measured ground height
/// and the [`terrain_offset`] of the same tile. Sea-level heights written as ellipsoidal ones
/// put the mesh on the terrain; true ellipsoidal heights put it off the terrain by the local
/// geoid height, which this build has no model of, so only its plausible size is tested.
pub(in crate::city_model) fn judge_height(
    declared: HeightReference,
    ground_m: f64,
    offset: TerrainOffset,
) -> Verdict {
    let not_judged = |why: String| {
        (
            CheckStatus::NotJudged,
            format!("ground measured at {ground_m:.1} m; {declared:?} not judged: {why}"),
        )
    };
    let offset = match offset {
        TerrainOffset::Measured(offset) => offset,
        TerrainOffset::BeyondReference => {
            return not_judged(format!(
                "beyond {TERRAIN_SEA_LEVEL_MAX_LAT:.0} degrees of latitude the terrain model \
                 is not a sea-level reference to compare the mesh with"
            ));
        }
        TerrainOffset::Unavailable => {
            return not_judged(
                "no terrain height could be fetched under the tile to compare the mesh with"
                    .to_string(),
            );
        }
    };
    let measured = format!(
        "ground measured at {ground_m:.1} m, {offset:+.1} m from the sea-level terrain under \
         the same vertices"
    );
    if offset.abs() > MAX_GEOID_HEIGHT_M {
        return (
            CheckStatus::Fail,
            format!(
                "{measured}: farther apart than any geoid height, so the heights follow \
                 neither convention the scene can place"
            ),
        );
    }
    let on_terrain = offset.abs() <= HEIGHT_TOLERANCE_M;
    match (declared, on_terrain) {
        (HeightReference::SeaLevelOnEllipsoid, true) => (
            CheckStatus::Pass,
            format!("{measured}: on the terrain, as SeaLevelOnEllipsoid says"),
        ),
        (HeightReference::SeaLevelOnEllipsoid, false) => (
            CheckStatus::Fail,
            format!(
                "{measured}: SeaLevelOnEllipsoid would put the mesh on the terrain within \
                 {HEIGHT_TOLERANCE_M:.0} m; if the offset is the local geoid height, declare \
                 HeightReference::Ellipsoidal"
            ),
        ),
        (HeightReference::Ellipsoidal, false) => (
            CheckStatus::Pass,
            format!("{measured}: off the terrain by a plausible geoid height, as Ellipsoidal says"),
        ),
        (HeightReference::Ellipsoidal, true) => (
            CheckStatus::NotJudged,
            format!(
                "{measured}: Ellipsoidal not judged, because the mesh lies on the sea-level \
                 terrain, which true ellipsoidal heights do only where the geoid height is \
                 within {HEIGHT_TOLERANCE_M:.0} m of zero; check the publisher's vertical datum"
            ),
        ),
    }
}
