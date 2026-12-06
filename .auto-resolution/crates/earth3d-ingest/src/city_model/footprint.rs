//! Where a mirrored layer actually has geometry, and which generated features it therefore
//! replaces. Coverage is measured from the mirrored triangles and tile extents themselves, so
//! a generated feature the published model lacks is kept and leaves no hole.

use earth3d_core::{BridgeSpec, BuildingRecord, GeoBbox, LonLat};

use crate::trees::TreeTuple;

/// Raster cell edge. One metre resolves the gap between neighbouring buildings.
const CELL_M: f64 = 1.0;
/// Share of a generated feature's samples the mirrored geometry must cover to replace it.
pub(super) const REPLACED_SHARE: f64 = 0.5;
/// Spacing of the samples laid over a footprint or along a centreline.
const SAMPLE_STEP_M: f64 = 2.0;
/// Sample budget per feature, so a very large footprint is sampled more coarsely, not longer.
const MAX_SAMPLES_PER_AXIS: usize = 256;

/// Plan-view raster of the ground a mirrored layer's triangles stand over.
#[derive(Clone, Debug)]
pub struct FootprintRaster {
    bounds: GeoBbox,
    cols: usize,
    rows: usize,
    m_per_deg_lon: f64,
    m_per_deg_lat: f64,
    bits: Vec<u64>,
    covered: usize,
}

impl FootprintRaster {
    /// An empty raster over `bounds`.
    #[must_use]
    pub fn new(bounds: GeoBbox) -> Self {
        let m_per_deg_lat = 110_574.0;
        let m_per_deg_lon = 111_320.0 * bounds.center().lat.to_radians().cos();
        let cells = |span_deg: f64, m_per_deg: f64| {
            ((span_deg * m_per_deg / CELL_M).ceil().max(1.0)) as usize
        };
        let cols = cells(bounds.max_lon - bounds.min_lon, m_per_deg_lon);
        let rows = cells(bounds.max_lat - bounds.min_lat, m_per_deg_lat);
        Self {
            bounds,
            cols,
            rows,
            m_per_deg_lon,
            m_per_deg_lat,
            bits: vec![0; (cols * rows).div_ceil(64)],
            covered: 0,
        }
    }

    /// Covered ground in square metres.
    #[must_use]
    pub fn covered_m2(&self) -> f64 {
        self.covered as f64 * CELL_M * CELL_M
    }

    /// Fractional cell coordinates of a point (may lie outside the raster).
    fn cell_xy(&self, lon: f64, lat: f64) -> (f64, f64) {
        (
            (lon - self.bounds.min_lon) * self.m_per_deg_lon / CELL_M,
            (lat - self.bounds.min_lat) * self.m_per_deg_lat / CELL_M,
        )
    }

    fn cell_index(&self, col: i64, row: i64) -> Option<usize> {
        let (col, row) = (usize::try_from(col).ok()?, usize::try_from(row).ok()?);
        (col < self.cols && row < self.rows).then_some(row * self.cols + col)
    }

    fn set(&mut self, index: usize) {
        if let Some(word) = self.bits.get_mut(index / 64) {
            let mask = 1_u64 << (index % 64);
            if *word & mask == 0 {
                *word |= mask;
                self.covered = self.covered.wrapping_add(1);
            }
        }
    }

    fn is_set(&self, index: usize) -> bool {
        self.bits
            .get(index / 64)
            .is_some_and(|word| word & (1_u64 << (index % 64)) != 0)
    }

    /// Marks cells by index, as [`Self::triangle_cells`] gives them.
    pub(super) fn mark_cells(&mut self, cells: &[usize]) {
        for cell in cells {
            self.set(*cell);
        }
    }

    /// Share of `cells` that are covered; 0 for no cells.
    pub(super) fn share_of_cells(&self, cells: &[usize]) -> f64 {
        if cells.is_empty() {
            return 0.0;
        }
        let hits = cells.iter().filter(|c| self.is_set(**c)).count();
        hits as f64 / cells.len() as f64
    }

    /// Cells of `cells` that are not covered.
    pub(super) fn uncovered<'a>(&'a self, cells: &'a [usize]) -> impl Iterator<Item = usize> + 'a {
        cells.iter().copied().filter(|cell| !self.is_set(*cell))
    }

    /// The raster with every covered cell grown by `margin` cells in each direction.
    pub(super) fn grown(&self, margin: usize) -> Self {
        let mut out = self.clone();
        for (word_index, word) in self.bits.iter().enumerate() {
            let mut rest = *word;
            while rest != 0 {
                let index = word_index * 64 + rest.trailing_zeros() as usize;
                rest &= rest - 1;
                let (col, row) = (index % self.cols, index / self.cols);
                let last_row = (row + margin).min(self.rows.saturating_sub(1));
                let last_col = (col + margin).min(self.cols.saturating_sub(1));
                for r in row.saturating_sub(margin)..=last_row {
                    for c in col.saturating_sub(margin)..=last_col {
                        out.set(r * self.cols + c);
                    }
                }
            }
        }
        out
    }

    /// Whether most of the cells of a triangle are covered.
    pub(super) fn covers_triangle(&self, corners: [(f64, f64); 3]) -> bool {
        let mut cells = Vec::new();
        self.triangle_cells(corners, &mut cells);
        self.share_of_cells(&cells) >= REPLACED_SHARE
    }

    /// Marks the cells whose centre lies inside `ring`.
    pub(super) fn mark_ring(&mut self, ring: &[LonLat]) {
        if ring.is_empty() {
            return;
        }
        let (mut min, mut max) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for p in ring {
            let (x, y) = self.cell_xy(p.lon, p.lat);
            min = (min.0.min(x), min.1.min(y));
            max = (max.0.max(x), max.1.max(y));
        }
        let clamp = |v: f64, cells: usize| v.clamp(0.0, cells as f64) as usize;
        for row in clamp(min.1.floor(), self.rows)..clamp(max.1.ceil(), self.rows) {
            for col in clamp(min.0.floor(), self.cols)..clamp(max.0.ceil(), self.cols) {
                let lon = self.bounds.min_lon + (col as f64 + 0.5) * CELL_M / self.m_per_deg_lon;
                let lat = self.bounds.min_lat + (row as f64 + 0.5) * CELL_M / self.m_per_deg_lat;
                if point_in_ring(lon, lat, ring) {
                    self.set(row * self.cols + col);
                }
            }
        }
    }

    /// Whether the cell under `(lon, lat)` is covered.
    #[must_use]
    pub fn covers(&self, lon: f64, lat: f64) -> bool {
        let (x, y) = self.cell_xy(lon, lat);
        if x < 0.0 || y < 0.0 {
            return false;
        }
        self.cell_index(x as i64, y as i64)
            .is_some_and(|index| self.is_set(index))
    }

    /// Marks the cells whose centre lies under the triangle, plus the cells of its corners so
    /// that walls, which are edge-on in plan, still register.
    pub fn mark_triangle(&mut self, corners: [(f64, f64); 3]) {
        let mut cells = Vec::new();
        self.triangle_cells(corners, &mut cells);
        self.mark_cells(&cells);
    }

    /// Appends the cells [`Self::mark_triangle`] marks. Cells may repeat.
    pub(super) fn triangle_cells(&self, corners: [(f64, f64); 3], out: &mut Vec<usize>) {
        let [a, b, c] = corners.map(|(lon, lat)| self.cell_xy(lon, lat));
        for (x, y) in [a, b, c] {
            out.extend(self.cell_index(x.floor() as i64, y.floor() as i64));
        }
        let area = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
        if area.abs() < 1e-9 {
            return;
        }
        let clamp = |v: f64, max: usize| v.clamp(0.0, max as f64) as i64;
        let (min_col, max_col) = (
            clamp(a.0.min(b.0).min(c.0).floor(), self.cols),
            clamp(a.0.max(b.0).max(c.0).ceil(), self.cols),
        );
        let (min_row, max_row) = (
            clamp(a.1.min(b.1).min(c.1).floor(), self.rows),
            clamp(a.1.max(b.1).max(c.1).ceil(), self.rows),
        );
        let edge = |p: (f64, f64), q: (f64, f64), x: f64, y: f64| {
            ((q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)) / area
        };
        for row in min_row..max_row {
            for col in min_col..max_col {
                let (x, y) = (col as f64 + 0.5, row as f64 + 0.5);
                let inside =
                    edge(a, b, x, y) >= 0.0 && edge(b, c, x, y) >= 0.0 && edge(c, a, x, y) >= 0.0;
                if inside {
                    out.extend(self.cell_index(col, row));
                }
            }
        }
    }

    /// Share of `points` standing on covered ground; 0 for no points.
    fn covered_share(&self, points: &[(f64, f64)]) -> f64 {
        if points.is_empty() {
            return 0.0;
        }
        let hits = points.iter().filter(|p| self.covers(p.0, p.1)).count();
        hits as f64 / points.len() as f64
    }

    /// Samples spaced [`SAMPLE_STEP_M`] apart inside `ring`.
    fn ring_samples(&self, ring: &[LonLat]) -> Vec<(f64, f64)> {
        let (mut min, mut max) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
        for p in ring {
            min = (min.0.min(p.lon), min.1.min(p.lat));
            max = (max.0.max(p.lon), max.1.max(p.lat));
        }
        let steps = |span_deg: f64, m_per_deg: f64| {
            ((span_deg * m_per_deg / SAMPLE_STEP_M).ceil() as usize).clamp(1, MAX_SAMPLES_PER_AXIS)
        };
        let (nx, ny) = (
            steps(max.0 - min.0, self.m_per_deg_lon),
            steps(max.1 - min.1, self.m_per_deg_lat),
        );
        let mut out = Vec::new();
        for iy in 0..ny {
            for ix in 0..nx {
                let lon = min.0 + (max.0 - min.0) * (ix as f64 + 0.5) / nx as f64;
                let lat = min.1 + (max.1 - min.1) * (iy as f64 + 0.5) / ny as f64;
                if point_in_ring(lon, lat, ring) {
                    out.push((lon, lat));
                }
            }
        }
        out
    }

    /// Samples spaced [`SAMPLE_STEP_M`] apart along `line`.
    fn line_samples(&self, line: &[LonLat]) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = line.first().map(|p| (p.lon, p.lat)).into_iter().collect();
        for pair in line.windows(2) {
            let [a, b] = pair else { continue };
            let length =
                ((b.lon - a.lon) * self.m_per_deg_lon).hypot((b.lat - a.lat) * self.m_per_deg_lat);
            let steps = ((length / SAMPLE_STEP_M).ceil() as usize).clamp(1, MAX_SAMPLES_PER_AXIS);
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                out.push((a.lon + (b.lon - a.lon) * t, a.lat + (b.lat - a.lat) * t));
            }
        }
        out
    }

    /// Whether mirrored geometry stands over most of the building's footprint.
    #[must_use]
    pub fn replaces_building(&self, building: &BuildingRecord) -> bool {
        let samples = self.ring_samples(&building.footprint.exterior);
        self.covered_share(&samples) >= REPLACED_SHARE
    }

    /// Whether mirrored geometry stands under most of the bridge's centreline.
    #[must_use]
    pub fn replaces_bridge(&self, bridge: &BridgeSpec) -> bool {
        let samples = self.line_samples(&bridge.centerline);
        self.covered_share(&samples) >= REPLACED_SHARE
    }
}

fn point_in_ring(lon: f64, lat: f64, ring: &[LonLat]) -> bool {
    let Some(mut prev) = ring.last() else {
        return false;
    };
    let mut inside = false;
    for cur in ring {
        if (cur.lat > lat) != (prev.lat > lat)
            && lon < (prev.lon - cur.lon) * (lat - cur.lat) / (prev.lat - cur.lat) + cur.lon
        {
            inside = !inside;
        }
        prev = cur;
    }
    inside
}

/// Removes the generated buildings a mirrored building layer replaces; returns how many.
pub fn drop_replaced_buildings(
    buildings: &mut Vec<BuildingRecord>,
    mirrored: &FootprintRaster,
) -> usize {
    let before = buildings.len();
    buildings.retain(|b| !mirrored.replaces_building(b));
    before - buildings.len()
}

/// Removes the generated bridges a mirrored bridge layer replaces; returns how many.
pub fn drop_replaced_bridges(bridges: &mut Vec<BridgeSpec>, mirrored: &FootprintRaster) -> usize {
    let before = bridges.len();
    bridges.retain(|b| !mirrored.replaces_bridge(b));
    before - bridges.len()
}

/// Removes the generated trees standing inside a mirrored tree tile; returns how many. A
/// published tree layer is an inventory, so inside a tile it mirrored the inventory is the
/// whole answer and a scattered guess beside it would only double the trees.
pub fn drop_replaced_trees(trees: &mut Vec<TreeTuple>, mirrored_tiles: &[GeoBbox]) -> usize {
    let before = trees.len();
    trees.retain(|t| {
        !mirrored_tiles
            .iter()
            .any(|tile| tile.contains_point(t[0], t[1]))
    });
    before - trees.len()
}
