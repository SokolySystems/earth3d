//! Earth-centred coordinates of tile content: where a model vertex is on the globe.

use serde_json::Value;

use super::glb::Gltf;

const WGS84_A: f64 = 6_378_137.0;
const WGS84_F: f64 = 1.0 / 298.257_223_563;
const WGS84_E2: f64 = WGS84_F * (2.0 - WGS84_F);

/// WGS84 `(lon°, lat°, ellipsoidal height m)` of an earth-centred point.
pub(super) fn ecef_to_geodetic(p: [f64; 3]) -> (f64, f64, f64) {
    let [x, y, z] = p;
    let lon = y.atan2(x);
    let horizontal = x.hypot(y);
    let mut lat = z.atan2(horizontal * (1.0 - WGS84_E2));
    let mut height = 0.0;
    // Fixed-point iteration; five rounds are below a millimetre anywhere near the surface.
    for _ in 0..5 {
        let n = WGS84_A / (1.0 - WGS84_E2 * lat.sin().powi(2)).sqrt();
        height = horizontal / lat.cos() - n;
        lat = z.atan2(horizontal * (1.0 - WGS84_E2 * n / (n + height)));
    }
    (lon.to_degrees(), lat.to_degrees(), height)
}

pub(super) fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// A column-major 4×4 matrix that only translates by `t`.
pub(super) fn translation_matrix(t: [f64; 3]) -> [f64; 16] {
    let [x, y, z] = t;
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
    ]
}

pub(super) const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// Column-major product `a · b`.
pub(super) fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0; 16];
    for (i, slot) in out.iter_mut().enumerate() {
        let (col, row) = (i / 4, i % 4);
        *slot = (0..4)
            .map(|k| {
                a.get(k * 4 + row).copied().unwrap_or(0.0)
                    * b.get(col * 4 + k).copied().unwrap_or(0.0)
            })
            .sum();
    }
    out
}

/// A node's local matrix; only the `matrix` form is read, which is what city-model exporters
/// write. `None` when the node positions itself with translation / rotation / scale instead.
fn node_matrix(node: &Value) -> Option<[f64; 16]> {
    if let Some(raw) = node.get("matrix").and_then(Value::as_array) {
        let values: Vec<f64> = raw.iter().filter_map(Value::as_f64).collect();
        return values.try_into().ok();
    }
    let has_trs = ["translation", "rotation", "scale"]
        .iter()
        .any(|k| node.get(*k).is_some());
    (!has_trs).then_some(IDENTITY)
}

/// One mesh of the default scene with the matrix taking its vertices to scene space.
pub(super) struct PlacedMesh {
    pub mesh: usize,
    pub node: usize,
    pub matrix: [f64; 16],
}

/// Meshes of the default scene with their world matrices, or `None` when a node uses a
/// transform form [`node_matrix`] does not read.
pub(super) fn placed_meshes(gltf: &Gltf) -> Option<Vec<PlacedMesh>> {
    let scene = gltf.json.get("scene").and_then(Value::as_u64).unwrap_or(0);
    let roots: Vec<usize> = gltf
        .array("scenes")
        .get(usize::try_from(scene).ok()?)
        .and_then(|s| s.get("nodes"))
        .and_then(Value::as_array)
        .map(|n| n.iter().filter_map(as_index).collect())
        .unwrap_or_default();
    let nodes = gltf.array("nodes");
    let mut out = Vec::new();
    let mut stack: Vec<(usize, [f64; 16], u8)> =
        roots.into_iter().map(|n| (n, IDENTITY, 0_u8)).collect();
    while let Some((index, parent, depth)) = stack.pop() {
        let node = nodes.get(index)?;
        let world = mul(&parent, &node_matrix(node)?);
        if let Some(mesh) = node.get("mesh").and_then(as_index) {
            out.push(PlacedMesh {
                mesh,
                node: index,
                matrix: world,
            });
        }
        // A cyclic node graph is invalid glTF; the depth bound keeps one from hanging the walk.
        if depth < 32 {
            let children = node.get("children").and_then(Value::as_array);
            for child in children.into_iter().flatten().filter_map(as_index) {
                stack.push((child, world, depth.wrapping_add(1)));
            }
        }
    }
    Some(out)
}

fn as_index(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

/// Applies a column-major matrix to a point.
pub(super) fn transform(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    let at = |i: usize| m.get(i).copied().unwrap_or(0.0);
    let [x, y, z] = p;
    [
        at(0) * x + at(4) * y + at(8) * z + at(12),
        at(1) * x + at(5) * y + at(9) * z + at(13),
        at(2) * x + at(6) * y + at(10) * z + at(14),
    ]
}

/// glTF is Y-up; 3D Tiles places content in a Z-up frame, turning `(x, y, z)` into
/// `(x, -z, y)` before the tile transform.
pub(super) fn y_up_to_z_up(p: [f64; 3]) -> [f64; 3] {
    [p[0], -p[2], p[1]]
}

/// Inverse of [`y_up_to_z_up`].
pub(super) fn z_up_to_y_up(p: [f64; 3]) -> [f64; 3] {
    [p[0], p[2], -p[1]]
}

/// One triangle primitive of the default scene, placed.
pub(super) struct PlacedPrimitive {
    pub mesh: usize,
    pub primitive: usize,
    /// Vertex positions in the tile's Z-up frame, metres from the tile origin.
    pub vertices: Vec<[f64; 3]>,
    /// Vertex indices of each triangle.
    pub triangles: Vec<[usize; 3]>,
}

impl PlacedPrimitive {
    /// The vertices as `(lon°, lat°)` for a tile whose origin is the earth-centred `origin`.
    pub(super) fn lon_lat(&self, origin: [f64; 3]) -> Vec<(f64, f64)> {
        self.vertices
            .iter()
            .map(|v| {
                let (lon, lat, _) = ecef_to_geodetic(add3(origin, *v));
                (lon, lat)
            })
            .collect()
    }
}

/// Vertex triples of a primitive: its index accessor, or consecutive vertices without one.
pub(super) fn primitive_triangles(gltf: &Gltf, prim: &Value, vertices: usize) -> Vec<[usize; 3]> {
    let indices: Vec<usize> = match prim.get("indices").and_then(as_index) {
        Some(acc) => gltf
            .read_accessor(acc)
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r.first().map(|v| *v as usize))
            .collect(),
        None => (0..vertices).collect(),
    };
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
        .filter(|tri| tri.iter().all(|v| *v < vertices))
        .collect()
}

/// Whether a primitive draws triangles: mode 4, the default and the only one with an area.
pub(super) fn is_triangles(prim: &Value) -> bool {
    prim.get("mode").and_then(Value::as_u64).unwrap_or(4) == 4
}

/// Triangle primitives of every mesh in the default scene. Empty when the asset cannot be
/// placed.
pub(super) fn placed_primitives(gltf: &Gltf) -> Vec<PlacedPrimitive> {
    let mut out = Vec::new();
    for placed in placed_meshes(gltf).unwrap_or_default() {
        let prims = gltf
            .array("meshes")
            .get(placed.mesh)
            .and_then(|m| m.get("primitives"))
            .and_then(Value::as_array);
        for (primitive, prim) in prims.into_iter().flatten().enumerate() {
            if !is_triangles(prim) {
                continue;
            }
            let Some(positions) = prim
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(as_index)
                .and_then(|i| gltf.read_accessor(i))
            else {
                continue;
            };
            let vertices: Vec<[f64; 3]> = positions
                .iter()
                .map(|row| {
                    let local = [0, 1, 2].map(|i| f64::from(row.get(i).copied().unwrap_or(0.0)));
                    y_up_to_z_up(transform(&placed.matrix, local))
                })
                .collect();
            let triangles = primitive_triangles(gltf, prim, vertices.len());
            out.push(PlacedPrimitive {
                mesh: placed.mesh,
                primitive,
                vertices,
                triangles,
            });
        }
    }
    out
}

/// Triangles of every mesh in the default scene as `(lon°, lat°)` corners, for content whose
/// tile origin is the earth-centred point `origin`. Empty when the asset cannot be placed.
pub(super) fn triangles_lon_lat(gltf: &Gltf, origin: [f64; 3]) -> Vec<[(f64, f64); 3]> {
    let mut out = Vec::new();
    for placed in placed_primitives(gltf) {
        let corners = placed.lon_lat(origin);
        for tri in &placed.triangles {
            if let [Some(a), Some(b), Some(c)] = tri.map(|v| corners.get(v).copied()) {
                out.push([a, b, c]);
            }
        }
    }
    out
}

/// Reads a JSON array of three numbers.
pub(super) fn vec3(value: &Value) -> Option<[f64; 3]> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}
