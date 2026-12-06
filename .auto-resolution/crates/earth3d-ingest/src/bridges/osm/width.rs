//! Deck width from the ways a bridge carries (carriageways, tram, cycle and foot ways).

use crate::bridges::axis::Axis;
use crate::bridges::typology::class_width_m;
use crate::local_frame::LocalFrame;
use crate::osm_infra::OsmWay;

/// Ends of a span fan out into ramps; only this central share of the axis decides the width.
const CENTRAL_MARGIN: f64 = 0.2;
/// Longest sampling step; short spans are sampled finer so they still yield a cross-section.
const SAMPLE_STEP_M: f64 = 10.0;
/// Ways that wander laterally more than this are ramps diverging from the main axis.
const MAX_LATERAL_STD_M: f64 = 8.0;
const MIN_SAMPLES: usize = 3;
const MIN_WIDTH_M: f32 = 5.0;
const MAX_WIDTH_M: f32 = 80.0;

/// Ways whose edges are further apart than this belong to different structures.
pub(super) const MAX_GAP_M: f64 = 6.0;
/// Ways of another kind than the deck's main one widen it when together they run along at least
/// this share of the central span: a sidewalk does, a station platform or a road passing a
/// footbridge for a stretch does not.
const MIN_OCCUPANCY: f64 = 0.5;
/// A track or platform widens a deck when the ways in its own lane run along at least this
/// share of the length of the busiest lane: a siding or the approach of a neighbouring line
/// alongside for a stretch does not. Carriageways and paths stay whole, since the pieces of one
/// are mapped with differing widths along the same deck.
const MIN_LANE_SHARE: f64 = 0.25;
const PATH_CLASSES: [&str; 6] = [
    "footway",
    "cycleway",
    "path",
    "pedestrian",
    "bridleway",
    "steps",
];

/// What a carried way is for; a deck is built for one of these and may take others along.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Road,
    Path,
    Track,
    Platform,
}

impl Kind {
    fn of(way: &OsmWay) -> Self {
        match (way.tag("highway"), way.tag("railway")) {
            (Some(h), _) if PATH_CLASSES.contains(&h) => Self::Path,
            (Some(_), _) => Self::Road,
            (None, Some("platform")) => Self::Platform,
            (None, _) => Self::Track,
        }
    }
}

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Carried {
    way_id: i64,
    v: f64,
    width: f64,
    /// Sampled length inside the central span, used to pick the dominant contiguous group.
    len: f64,
    /// Metres of the way inside the central span.
    run: f64,
    kind: Kind,
}

impl Carried {
    fn lo(&self) -> f64 {
        self.v - self.width * 0.5
    }
    fn hi(&self) -> f64 {
        self.v + self.width * 0.5
    }
    /// Whether this and `other` are entries of one way.
    pub(super) fn same_way(&self, other: &Self) -> bool {
        self.way_id == other.way_id
    }
    /// Whether this is the cross-section entry of `way`.
    pub(super) fn is(&self, way: &OsmWay) -> bool {
        self.way_id == way.id
    }
}

/// Outer-edge span of the carried ways in the central part of the bridge; link ramps and ways that
/// wander laterally are not part of the cross-section.
pub(super) fn deck_width(deck_ways: &[&OsmWay], axis: &Axis, frame: &LocalFrame) -> f32 {
    let through: Vec<&OsmWay> = deck_ways.iter().copied().filter(|w| !is_ramp(w)).collect();
    straight_width(&through, axis, frame).unwrap_or(MIN_WIDTH_M)
}

/// `axis` laid on the cross-section [`deck_width`] measures: turned to the heading the ways of
/// the cross-section share, where they run along at least [`MIN_OCCUPANCY`] of the central
/// span, and centred between its outer edges. The axis fitted through every vertex leans
/// towards the ramps and approaches at its ends and lies where the vertices are densest, which
/// is beside the deck as readily as on it. Kept as fitted unless more of the carried ways then
/// lie on the deck, none runs along beside it, and the mapped `supports` lie no further from
/// its centre line: where ways cross or part, the cross-section is that of some of them only,
/// and the supports stand under the deck whichever ways it is measured from.
pub(super) fn seated_axis(
    deck_ways: &[&OsmWay],
    supports: &[(f64, f64)],
    axis: &Axis,
    frame: &LocalFrame,
) -> Axis {
    let through: Vec<&OsmWay> = deck_ways.iter().copied().filter(|w| !is_ramp(w)).collect();
    let straight: (&dyn Fn(f64) -> f64, f64) = (&|_| 0.0, MAX_LATERAL_STD_M);
    let carried = carried_ways(&through, axis, frame, straight);
    let points: Vec<(f64, f64)> = deck_ways
        .iter()
        .flat_map(|w| w.geom.iter().map(|p| frame.to_xy(*p)))
        .collect();
    let headed = Some(coverage(&carried, axis))
        .filter(|share| *share >= MIN_OCCUPANCY)
        .and_then(|_| shared_slope(&through, &carried, axis, frame))
        .and_then(|slope| axis.turned(slope, &points))
        .unwrap_or(*axis);
    let Some((lo, hi)) = carried_span(&through, &headed, frame, straight) else {
        return *axis;
    };
    // A way running along the turned axis beside the cross-section measured there is a deck
    // of its own, which one deck laid on its neighbour would abandon.
    let along = through
        .iter()
        .filter_map(|w| central_lateral(w, &headed, frame, straight));
    if along.into_iter().any(|c| c.v < lo || c.v > hi) {
        return *axis;
    }
    let seated = headed.centred_on(0.5 * (lo + hi));
    let off_supports = |ax: &Axis| -> f64 {
        let off = |p: &(f64, f64)| (ax.to_uv(*p).1 - ax.v_mid).abs();
        supports.iter().map(off).sum()
    };
    if on_deck_m(&through, &seated, frame) > on_deck_m(&through, axis, frame)
        && off_supports(&seated) <= off_supports(axis)
    {
        seated
    } else {
        *axis
    }
}

/// Metres of `ways` lying on the deck drawn along the centre line of `axis`.
fn on_deck_m(ways: &[&OsmWay], axis: &Axis, frame: &LocalFrame) -> f64 {
    let half = 0.5 * f64::from(straight_width(ways, axis, frame).unwrap_or(MIN_WIDTH_M));
    let mut on = 0.0;
    for pair in ways.iter().flat_map(|w| w.geom.windows(2)) {
        let [a, b] = pair else { continue };
        let (a, b) = (frame.to_xy(*a), frame.to_xy(*b));
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (seg / sample_step_m(axis)).ceil().max(1.0) as usize;
        for k in 0..steps {
            let t = (k as f64 + 0.5) / (steps as f64);
            let (_, v) = axis.to_uv((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            if (v - axis.v_mid).abs() <= half {
                on += seg / steps as f64;
            }
        }
    }
    on
}

/// Metres the ways of `carried` among `ways` drift across `axis` per metre along it, each
/// about its own mean: the long ways decide, whatever offsets they run at.
fn shared_slope(
    ways: &[&OsmWay],
    carried: &[Carried],
    axis: &Axis,
    frame: &LocalFrame,
) -> Option<f64> {
    let (mut across, mut along) = (0.0, 0.0);
    for way in ways.iter().filter(|w| carried.iter().any(|c| c.is(w))) {
        let (samples, _) = central_samples(way, axis, frame);
        let n = samples.len().max(1) as f64;
        let mean_u = samples.iter().map(|s| s.0).sum::<f64>() / n;
        let mean_v = samples.iter().map(|s| s.1).sum::<f64>() / n;
        for (u, v) in samples {
            across += (u - mean_u) * (v - mean_v);
            along += (u - mean_u).powi(2);
        }
    }
    (along > 0.0).then(|| across / along)
}

/// Whether `way` is a link road: a ramp joining carriageways rather than one of them.
pub(super) fn is_ramp(way: &OsmWay) -> bool {
    way.tag("highway").is_some_and(|h| h.ends_with("_link"))
}

/// Whether `way` is a carriageway or track a structure is built for, as opposed to a ramp
/// reaching it or a path taken along.
pub(super) fn is_through(way: &OsmWay) -> bool {
    !is_ramp(way) && Kind::of(way) != Kind::Path
}

/// Deck width measured from the straight axis, or `None` when no way holds a constant offset
/// from it across the central part of the bridge.
pub(super) fn straight_width(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
) -> Option<f32> {
    carried_span(deck_ways, axis, frame, (&|_| 0.0, MAX_LATERAL_STD_M))
        .map(|(lo, hi)| width_of(lo, hi))
}

/// Deck width covering the lateral extent `lo..hi`.
pub(super) fn width_of(lo: f64, hi: f64) -> f32 {
    ((hi - lo) as f32).clamp(MIN_WIDTH_M, MAX_WIDTH_M)
}

/// Lateral extent of the carried ways across the central part of the bridge, measured from the
/// line lying `datum(u)` beside the axis at along-axis coordinate `u`; `None` when no way keeps
/// within `wander_m` (standard deviation) of a constant offset from that line there.
pub(super) fn carried_span(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
    line: (&dyn Fn(f64) -> f64, f64),
) -> Option<(f64, f64)> {
    let carried = carried_ways(deck_ways, axis, frame, line);
    (!carried.is_empty()).then(|| span(&carried))
}

/// The ways making up the cross-section measured from the line `datum`, as [`carried_span`]
/// measures it; empty when no way keeps a constant offset from that line.
pub(super) fn carried_ways(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
    (datum, wander_m): (&dyn Fn(f64) -> f64, f64),
) -> Vec<Carried> {
    dominant(
        deck_ways
            .iter()
            .filter_map(|w| central_lateral(w, axis, frame, (datum, wander_m)))
            .collect(),
    )
}

/// The ways making up the cross-section [`straight_width`] measures.
pub(super) fn straight_ways(
    deck_ways: &[&OsmWay],
    axis: &Axis,
    frame: &LocalFrame,
) -> Vec<Carried> {
    carried_ways(deck_ways, axis, frame, (&|_| 0.0, MAX_LATERAL_STD_M))
}

/// Whether `way` keeps a constant offset from the straight axis, so that the cross-section
/// measured there accounts for it.
pub(super) fn holds_axis(way: &OsmWay, axis: &Axis, frame: &LocalFrame) -> bool {
    central_lateral(way, axis, frame, (&|_| 0.0, MAX_LATERAL_STD_M)).is_some()
}

/// Lateral extent of the contiguous run of ways (no gap above [`MAX_GAP_M`]) carrying the most
/// length, so a neighbouring street or structure that merely lies close is not counted.
#[cfg(test)]
fn dominant_span(carried: Vec<Carried>) -> (f64, f64) {
    span(&dominant(carried))
}

/// The contiguous run of ways (no gap above [`MAX_GAP_M`]) carrying the most length.
fn dominant(mut carried: Vec<Carried>) -> Vec<Carried> {
    carried.sort_by(|a, b| a.lo().total_cmp(&b.lo()));
    let mut best = (0, 0, f64::NEG_INFINITY);
    let (mut start, mut hi, mut len) = (0, f64::NEG_INFINITY, 0.0);
    for (i, c) in carried.iter().enumerate() {
        if i > start && c.lo() - hi > MAX_GAP_M {
            if len > best.2 {
                best = (start, i, len);
            }
            (start, hi, len) = (i, f64::NEG_INFINITY, 0.0);
        }
        hi = hi.max(c.hi());
        len += c.len;
    }
    if len > best.2 {
        best = (start, carried.len(), len);
    }
    carried.drain(best.0..best.1).collect()
}

/// Outer edges of `carried`.
pub(super) fn span<'a>(carried: impl IntoIterator<Item = &'a Carried>) -> (f64, f64) {
    carried
        .into_iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), c| {
            (lo.min(c.lo()), hi.max(c.hi()))
        })
}

/// Share of the central span of `axis` along which the busiest lane of `carried` runs.
pub(super) fn coverage(carried: &[Carried], axis: &Axis) -> f64 {
    let central = (1.0 - 2.0 * CENTRAL_MARGIN) * axis.length();
    let lane = |c: &Carried| -> f64 {
        let beside = carried.iter().filter(|o| o.lo() <= c.v && c.v <= o.hi());
        beside.map(|o| o.run).sum()
    };
    carried.iter().map(lane).fold(0.0, f64::max) / central.max(f64::MIN_POSITIVE)
}

/// Outer edges of the ways of the kind running furthest along the central span of `axis`,
/// and of every other kind running along at least [`MIN_OCCUPANCY`] of that span, without the
/// rail lanes running along less than [`MIN_LANE_SHARE`] of the busiest lane.
pub(super) fn settled_span(carried: &[Carried], axis: &Axis) -> (f64, f64) {
    settled(carried, (1.0 - 2.0 * CENTRAL_MARGIN) * axis.length())
}

fn settled(carried: &[Carried], central: f64) -> (f64, f64) {
    let run = |kind: Kind| -> f64 {
        let of_kind = carried.iter().filter(|c| c.kind == kind);
        of_kind.map(|c| c.run).sum()
    };
    let main = carried
        .iter()
        .map(|c| c.kind)
        .max_by(|a, b| run(*a).total_cmp(&run(*b)));
    let kept: Vec<&Carried> = carried
        .iter()
        .filter(|c| Some(c.kind) == main || run(c.kind) >= MIN_OCCUPANCY * central)
        .collect();
    let lane = |c: &Carried| -> f64 {
        let beside = kept
            .iter()
            .filter(|o| o.kind == c.kind && o.lo() <= c.v && c.v <= o.hi());
        beside.map(|o| o.run).sum()
    };
    let busiest = kept
        .iter()
        .map(|c| lane(c))
        .fold(0.0, f64::max)
        .min(central);
    span(kept.iter().copied().filter(|c| {
        !matches!(c.kind, Kind::Track | Kind::Platform) || lane(c) >= MIN_LANE_SHARE * busiest
    }))
}

fn central_lateral(
    way: &OsmWay,
    axis: &Axis,
    frame: &LocalFrame,
    (datum, wander_m): (&dyn Fn(f64) -> f64, f64),
) -> Option<Carried> {
    let (samples, run) = central_samples(way, axis, frame);
    if samples.len() < MIN_SAMPLES {
        return None;
    }
    let n = samples.len() as f64;
    let offset = |(u, v): &(f64, f64)| v - datum(*u);
    let mean = samples.iter().map(offset).sum::<f64>() / n;
    let std = (samples
        .iter()
        .map(|s| (offset(s) - mean).powi(2))
        .sum::<f64>()
        / n)
        .sqrt();
    (std <= wander_m).then(|| Carried {
        way_id: way.id,
        v: mean,
        width: f64::from(class_width_m(way)),
        len: n * sample_step_m(axis),
        run,
        kind: Kind::of(way),
    })
}

/// Spacing of the samples of a way along `axis`.
fn sample_step_m(axis: &Axis) -> f64 {
    (axis.length() / 8.0).clamp(1.0, SAMPLE_STEP_M)
}

/// Along- and across-axis coordinates of `way` at samples inside the central span of `axis`,
/// and the metres of the way lying there.
fn central_samples(way: &OsmWay, axis: &Axis, frame: &LocalFrame) -> (Vec<(f64, f64)>, f64) {
    let len = axis.length();
    let step = sample_step_m(axis);
    let mut samples: Vec<(f64, f64)> = Vec::new();
    let mut run = 0.0;
    for pair in way.geom.windows(2) {
        let [a, b] = pair else { continue };
        let (a, b) = (frame.to_xy(*a), frame.to_xy(*b));
        let seg = (b.0 - a.0).hypot(b.1 - a.1);
        let steps = (seg / step).ceil().max(1.0) as usize;
        for k in 0..steps {
            let t = (k as f64) / (steps as f64);
            let (u, v) = axis.to_uv((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            if u - axis.u0 >= CENTRAL_MARGIN * len && axis.u1 - u >= CENTRAL_MARGIN * len {
                samples.push((u, v));
                run += seg / steps as f64;
            }
        }
    }
    (samples, run)
}
