//! Reuse signed building outlines. Only wall fragments coincident with
//! the host's final depth can emit light, including after a coverage change.
use super::*;
use fast_mvt::{MvtCoord, MvtGeometry, MvtLazyFeature, MvtLazyLayer, MvtValueRef};
use sim_maplibre::globe_ned_between_geodetic;
use std::sync::atomic::Ordering::Relaxed;

pub(super) const PER_BUILDING: usize = 12;
pub(super) const RANGE_M: f32 = 4500.;

impl Plan {
    // Separate origins keep quarter-metre coordinates local during long
    // flights. The route router assigns one source per XYZ, even on overlaps.
    pub(super) fn facades(&self, regions: &[&Region], mut used: u64) -> Vec<Tiles> {
        let mut layers = Vec::new();
        if !regions.first().is_some_and(|r| r.otw_windows) {
            return layers;
        }
        let mut occupied = std::collections::BTreeSet::new();
        let mut buildings = 0;
        for &region in regions {
            let Some(mut tiles) = self.instances(&[region], Kind::Windows, used, buildings) else {
                continue;
            };
            tiles.cells.retain(|k, _| !occupied.contains(k));
            if tiles.cells.is_empty() || occupied.len() + tiles.cells.len() > 256 {
                continue;
            }
            occupied.extend(tiles.cells.keys().copied());
            used += tiles.payload;
            buildings += tiles.capacity / PER_BUILDING;
            layers.push(tiles);
        }
        layers
    }
}

impl Region {
    /// Request night windows for subsequent exterior views. Disabled by
    /// default. Trees and curb lights have priority in the street budget.
    /// Walls must lie within 8 km per axis of their regional origin.
    /// At most twelve exterior edges of each footprint receive windows.
    pub fn set_otw_windows(&mut self, enabled: bool) {
        self.otw_windows = enabled;
    }
}

impl RouteCities {
    /// Request visual windows on compatible signed building layers.
    /// Each city uses the same limits as [Region::set_otw_windows].
    pub fn set_otw_windows(&mut self, enabled: bool) {
        self.first.set_otw_windows(enabled);
    }
}

impl Preview {
    /// Toggle emission without reloading the admitted facade instances.
    pub fn set_window_lights(&mut self, enabled: bool) {
        self.enable_layer(Kind::Windows, enabled);
    }

    /// Submitted wall segments, before frustum, distance and depth rejection.
    #[must_use]
    pub fn window_segments(&self) -> u32 {
        self.instances(Kind::Windows)
    }
}

struct Profile {
    code: u8,
    base: f64,
    height: f64,
}

fn number(value: MvtValueRef<'_>) -> Option<f64> {
    let n = match value {
        MvtValueRef::Float(n) => f64::from(n),
        MvtValueRef::Double(n) => n,
        MvtValueRef::Int(n) | MvtValueRef::SInt(n) => n as f64,
        MvtValueRef::UInt(n) => n as f64,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

fn profile(feature: &MvtLazyFeature<'_, '_>) -> Option<Profile> {
    let (mut code, mut top, mut base, mut roof) = (None, None, 0., 0.);
    for prop in feature.properties() {
        let (name, value) = prop.ok()?;
        match name {
            "window_v1" => {
                let MvtValueRef::String(s) = value else {
                    return None;
                };
                if s.len() != 2 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                code = u8::from_str_radix(s, 16)
                    .ok()
                    .filter(|c| (1..=240).contains(c));
            }
            "height" => top = number(value),
            "min_height" => base = number(value)?,
            "roof_height" => roof = number(value)?,
            _ => {}
        }
    }
    let height = top? - base - roof;
    if !(0.0..=2000.).contains(&base) || roof < 0. || !(2.5..=2000.).contains(&height) {
        return None;
    }
    Some(Profile {
        code: code?,
        base,
        height,
    })
}

struct Frame<'a> {
    origin: &'a Geodetic,
    key: Key,
    extent: f64,
    ground: &'a CatalogScenery,
    radius_sq: f64,
}

impl Frame<'_> {
    fn geo(&self, p: MvtCoord) -> Option<Geodetic> {
        tiles::geodetic(self.key, [p.x, p.y], self.extent)
    }

    // Pack two quarter-metre endpoints, a shared MSL-based local elevation,
    // height in sixteenths and the signed window profile into 16 bytes.
    fn vertex(&self, p: MvtCoord, base: f64) -> Option<(u32, f32)> {
        let mut pt = self.geo(p)?;
        pt.height_m = base;
        let ned = globe_ned_between_geodetic(RenderBody::EARTH, self.origin, 0., &pt, 0.)?;
        let pack = |m: f64| {
            let v = (m * 4.).round();
            (f64::from(i16::MIN)..=f64::from(i16::MAX))
                .contains(&v)
                .then_some(v as i16 as u16 as u32)
        };
        let xy = pack(ned.y)? | (pack(ned.x)? << 16);
        ned.is_finite().then_some((xy, -ned.z as f32))
    }

    fn append(&mut self, feature: &MvtLazyFeature<'_, '_>, rows: &mut Vec<Instance>) -> Option<()> {
        if feature.geom_type_value() != Some(3) || feature.geometry_commands().len() > 8192 {
            return None;
        }
        let material = profile(feature)?;
        let polygons = match feature.geometry().ok()? {
            MvtGeometry::Polygon(p) => vec![p],
            MvtGeometry::MultiPolygon(p) => p.0,
            _ => return None,
        };
        let mut edges = Vec::new();
        for p in &polygons {
            for line in p.exterior().lines() {
                let (a, b) = (line.start, line.end);
                let boundary = |x: i32, y: i32| x == y && (x == 0 || f64::from(x) == self.extent);
                if boundary(a.x, b.x) || boundary(a.y, b.y) {
                    continue;
                }
                let len = (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y));
                edges.push((len, a, b));
            }
        }
        // Bound complex towers without giving short roof notches priority.
        edges.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let anchor = self.geo(edges.first()?.1)?;
        let base = self.ground.orthometric_ground_height_m(&anchor).ok()??.0 + material.base;
        let top = (material.height * 16.).round() as u32 | (u32::from(material.code) << 16);
        for (_, a, b) in edges.into_iter().take(PER_BUILDING) {
            let (Some((a, z)), Some((b, w))) = (self.vertex(a, base), self.vertex(b, base)) else {
                continue;
            };
            if a == b {
                continue;
            }
            let base = (z + w) * 0.5;
            let extent_z = f64::from(base)
                .abs()
                .max((f64::from(base) + material.height).abs());
            for xy in [a, b] {
                let east = f64::from(xy as i16) * 0.25;
                let north = f64::from((xy >> 16) as i16) * 0.25;
                self.radius_sq = self
                    .radius_sq
                    .max(east * east + north * north + extent_z * extent_z);
            }
            let data = [a, b, base.to_bits(), top];
            rows.push(data.map(u32::to_le_bytes).as_flattened().try_into().ok()?);
        }
        Some(())
    }
}

impl Tiles {
    // A tile's outermost encoded vertex bounds every point in its triangles.
    // Cull whole cities before allocating or submitting a GPU pass.
    pub(super) fn in_range(&self, distance: f64) -> bool {
        if self.kind != Kind::Windows {
            return true;
        }
        let radius = self.wall_radius_m.load(Relaxed);
        radius != 0 && distance <= radius as f64 + f64::from(RANGE_M)
    }

    pub(super) fn walls(
        &self,
        key: Key,
        ground: &CatalogScenery,
        layer: &MvtLazyLayer<'_>,
        extent: f64,
    ) -> Option<Vec<Instance>> {
        // The manifest counts buildings, while adjacent tiles can each
        // contain a clipped fragment. Each ring needs at least two command
        // words per vertex even with an implicit closing edge. Charge that
        // bound so a small fragment cannot consume a whole tower's quota.
        let max = layer
            .features()
            .flatten()
            .try_fold(0usize, |sum, feature| {
                let pairs = feature.geometry_commands().len() / 2;
                sum.checked_add(pairs.min(PER_BUILDING))
            })?;
        self.remaining
            .try_update(Relaxed, Relaxed, |n| n.checked_sub(max))
            .ok()?;
        let mut frame = Frame {
            radius_sq: 0.,
            origin: &self.origin,
            key,
            extent,
            ground,
        };
        let mut rows = Vec::with_capacity(max);
        for feature in layer.features().flatten() {
            frame.append(&feature, &mut rows);
        }
        if !rows.is_empty() {
            self.wall_radius_m
                .fetch_max(frame.radius_sq.sqrt().ceil() as usize + 1, Relaxed);
        }
        Some(rows)
    }
}
