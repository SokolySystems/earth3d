//! Bridge- and tunnel-flagged portions of Overture segments, for structure layers that derive
//! decks, bores and portals from the transport network.

use earth3d_core::road::slice_polyline;
use earth3d_core::{LonLat, RoadClass};

use super::rules::{Piece, SegmentRules};

/// Which structure a flagged portion belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortionKind {
    /// `is_bridge` range.
    Bridge,
    /// `is_tunnel` range or a range with `level < 0`.
    Tunnel,
}

/// One bridge or tunnel portion of an Overture road / rail segment.
#[derive(Clone, Debug, PartialEq)]
pub struct FlaggedPortion {
    /// Upstream segment id (suffixed `#n` when the segment has several portions).
    pub id: String,
    /// `names.primary` of the segment, if any.
    pub name: Option<String>,
    /// Bridge or tunnel.
    pub kind: PortionKind,
    /// Render bucket (subway and other underground rail map to [`RoadClass::Rail`]).
    pub class: RoadClass,
    /// Raw Overture `class` (e.g. `motorway`, `subway`).
    pub overture_class: String,
    /// Paved / track width in metres (Overture `width_rules`, else class default).
    pub width_m: f32,
    /// Overture `level_rules` value over the portion (`0` when absent).
    pub level: i32,
    /// Exact sub-polyline of the flagged range (not densified).
    pub points: Vec<LonLat>,
    /// Ground elevation per point when a DEM was supplied, else empty.
    pub elev_m: Vec<f32>,
}

/// Fields of one segment row shared by all its portions.
pub(super) struct RowInfo<'a> {
    pub id: &'a str,
    pub name: Option<&'a str>,
    pub subtype: &'a str,
    pub overture_class: Option<&'a str>,
    pub default_width_m: f32,
}

fn structure_class(subtype: &str, class: Option<&str>) -> Option<RoadClass> {
    RoadClass::from_overture(subtype, class).or((subtype == "rail").then_some(RoadClass::Rail))
}

/// Appends every bridge / tunnel portion of `line` to `out`.
pub(super) fn push_flagged(
    line: &[LonLat],
    row: &RowInfo<'_>,
    rules: &SegmentRules,
    out: &mut Vec<FlaggedPortion>,
) {
    let Some(class) = structure_class(row.subtype, row.overture_class) else {
        return;
    };
    for (piece, is_tunnel) in rules.flagged_pieces() {
        let points = slice_or_whole(line, piece);
        if points.len() < 2 {
            continue;
        }
        let width_m = rules
            .width_at(piece)
            .map_or(row.default_width_m, |w| (w as f32).clamp(1.0, 40.0));
        out.push(FlaggedPortion {
            id: format!("{}#{}", row.id, out.len()),
            name: row.name.map(str::to_string),
            kind: if is_tunnel {
                PortionKind::Tunnel
            } else {
                PortionKind::Bridge
            },
            class,
            overture_class: row.overture_class.unwrap_or("unknown").to_string(),
            width_m,
            level: rules.level_at(piece),
            points,
            elev_m: Vec::new(),
        });
    }
}

fn slice_or_whole(line: &[LonLat], piece: Piece) -> Vec<LonLat> {
    if piece.t0 <= 0.0 && piece.t1 >= 1.0 {
        line.to_vec()
    } else {
        slice_polyline(line, piece.t0, piece.t1)
    }
}
