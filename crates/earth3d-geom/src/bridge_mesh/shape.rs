//! Low-level quad, box, prism, extrusion and arch-infill emitters shared by bridge and tunnel meshing.

use earth3d_core::MeshSurfaceKind;
use glam::Vec3;

use crate::mesh::BuildingMesh;

/// Local right/forward basis anchored at a vertical axis, with absolute heights.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub origin: Vec3,
    pub right: Vec3,
    pub fwd: Vec3,
}

impl Frame {
    /// World point at lateral `r`, absolute height `y`, and longitudinal `f`.
    pub(crate) fn at(&self, r: f32, y: f32, f: f32) -> Vec3 {
        Vec3::new(self.origin.x, 0.0, self.origin.z) + self.right * r + self.fwd * f + Vec3::Y * y
    }
}

/// Arch intrados profile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchKind {
    /// Two-centred lancet arch with a pointed crown.
    Pointed,
    /// Semi-elliptical arch.
    Round,
}

/// Opening half-width at normalized rise `t` (`0` at the springing, `1` at the crown).
pub(crate) fn arch_half_width(kind: ArchKind, half_w: f32, rise: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        ArchKind::Round => half_w * (1.0 - t * t).max(0.0).sqrt(),
        ArchKind::Pointed => {
            let y = t * rise;
            let radius = (rise * rise + half_w * half_w) / (2.0 * half_w);
            ((radius * radius - y * y).max(0.0).sqrt() - (radius - half_w)).max(0.0)
        }
    }
}

/// Stone-filled bay with an arched opening: jambs below the springing, stepped infill above it.
pub(crate) struct ArchBay {
    /// Outer left and right edges of the filled cell (lateral).
    pub cell: (f32, f32),
    /// Lateral centre of the opening.
    pub centre: f32,
    pub half_w: f32,
    /// Absolute heights of the cell floor, springing, crown and top edge.
    pub jamb_floor: (f32, f32),
    pub spring_y: f32,
    pub apex_y: f32,
    pub top_y: f32,
    pub kind: ArchKind,
    /// Longitudinal extent of the slab.
    pub depth: (f32, f32),
}

impl ArchBay {
    /// Emits the filled cell as slabs leaving the arched opening clear.
    pub(crate) fn push(&self, mesh: &mut BuildingMesh, fr: &Frame, rgba: [u8; 4], fid: u32) {
        let (cl, cr) = self.cell;
        let (lo, hi) = (self.centre - self.half_w, self.centre + self.half_w);
        let (f0, f1) = self.depth;
        for ((a, b), floor) in [((cl, lo), self.jamb_floor.0), ((hi, cr), self.jamb_floor.1)] {
            if (b - a).abs() > 0.05 && self.spring_y > floor {
                push_slab(
                    mesh,
                    fr,
                    [
                        (a, floor),
                        (b, floor),
                        (b, self.spring_y),
                        (a, self.spring_y),
                    ],
                    (f0, f1),
                    rgba,
                    fid,
                );
            }
        }
        let steps = 10_usize;
        let rise = self.apex_y - self.spring_y;
        for k in 0..steps {
            let ta = (k as f32) / (steps as f32);
            let tb = ((k + 1) as f32) / (steps as f32);
            let (ya, yb) = (self.spring_y + rise * ta, self.spring_y + rise * tb);
            let wa = arch_half_width(self.kind, self.half_w, rise, ta);
            let wb = arch_half_width(self.kind, self.half_w, rise, tb);
            let left = [
                (cl, ya),
                (self.centre - wa, ya),
                (self.centre - wb, yb),
                (cl, yb),
            ];
            let right = [
                (self.centre + wa, ya),
                (cr, ya),
                (cr, yb),
                (self.centre + wb, yb),
            ];
            push_slab(mesh, fr, left, (f0, f1), rgba, fid);
            push_slab(mesh, fr, right, (f0, f1), rgba, fid);
        }
        if self.top_y > self.apex_y {
            let quad = [
                (cl, self.apex_y),
                (cr, self.apex_y),
                (cr, self.top_y),
                (cl, self.top_y),
            ];
            push_slab(mesh, fr, quad, (f0, f1), rgba, fid);
        }
    }
}

impl ArchBay {
    /// Emits the opening itself as a thin panel (used for dark recessed niches).
    pub(crate) fn push_opening(
        &self,
        mesh: &mut BuildingMesh,
        fr: &Frame,
        floor_y: f32,
        rgba: [u8; 4],
        fid: u32,
    ) {
        let (c, w) = (self.centre, self.half_w);
        let rect = [
            (c - w, floor_y),
            (c + w, floor_y),
            (c + w, self.spring_y),
            (c - w, self.spring_y),
        ];
        push_slab(mesh, fr, rect, self.depth, rgba, fid);
        let steps = 8_usize;
        let rise = self.apex_y - self.spring_y;
        for k in 0..steps {
            let ta = (k as f32) / (steps as f32);
            let tb = ((k + 1) as f32) / (steps as f32);
            let (ya, yb) = (self.spring_y + rise * ta, self.spring_y + rise * tb);
            let wa = arch_half_width(self.kind, w, rise, ta);
            let wb = arch_half_width(self.kind, w, rise, tb);
            let quad = [(c - wa, ya), (c + wa, ya), (c + wb, yb), (c - wb, yb)];
            push_slab(mesh, fr, quad, self.depth, rgba, fid);
        }
    }
}

/// Darkens (`d > 0`) or lightens (`d < 0`) the colour channels while keeping the style alpha.
pub(crate) fn shade(c: [u8; 4], d: i16) -> [u8; 4] {
    let f = |v: u8| (i16::from(v) - d).clamp(0, 255) as u8;
    [f(c[0]), f(c[1]), f(c[2]), c[3]]
}

/// Extrudes a lateral/height quad through `depth = (f0, f1)` along the frame's forward axis.
pub(crate) fn push_slab(
    mesh: &mut BuildingMesh,
    fr: &Frame,
    quad: [(f32, f32); 4],
    depth: (f32, f32),
    rgba: [u8; 4],
    fid: u32,
) {
    let pts = quad.map(|(r, y)| (fr.at(r, y, depth.0), fr.at(r, y, depth.1)));
    push_extrusion(mesh, pts, rgba, fid);
}

/// Extrudes a longitudinal/height quad through `width = (r0, r1)` along the frame's lateral axis.
pub(crate) fn push_side_slab(
    mesh: &mut BuildingMesh,
    fr: &Frame,
    quad: [(f32, f32); 4],
    width: (f32, f32),
    rgba: [u8; 4],
    fid: u32,
) {
    let pts = quad.map(|(f, y)| (fr.at(width.0, y, f), fr.at(width.1, y, f)));
    push_extrusion(mesh, pts, rgba, fid);
}

/// Closed prism through a quad given as four `(near, far)` corner pairs.
pub(crate) fn push_extrusion(
    mesh: &mut BuildingMesh,
    pts: [(Vec3, Vec3); 4],
    rgba: [u8; 4],
    fid: u32,
) {
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let front = pts.map(|p| p.0);
    let back = pts.map(|p| p.1);
    push_quad(mesh, front, uv, rgba, MeshSurfaceKind::Wall, fid);
    push_quad(mesh, back, uv, rgba, MeshSurfaceKind::Wall, fid);
    for i in 0..4_usize {
        let j = (i + 1) % 4;
        if let (Some(&(a0, a1)), Some(&(b0, b1))) = (pts.get(i), pts.get(j)) {
            push_quad(mesh, [a0, b0, b1, a1], uv, rgba, MeshSurfaceKind::Wall, fid);
        }
    }
}

/// Axis-aligned-in-frame box centred at `center` with the given extents.
#[allow(clippy::too_many_arguments)]
pub(crate) fn push_oriented_box(
    mesh: &mut BuildingMesh,
    center: Vec3,
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
    size_r: f32,
    size_u: f32,
    size_f: f32,
    rgba: [u8; 4],
    fid: u32,
) {
    push_box(
        mesh,
        center,
        (right, up, fwd),
        (size_r, size_u, size_f),
        rgba,
        fid,
        true,
    );
}

/// Box standing on `up` without its top and bottom faces, for columns whose ends are buried
/// in the footing above and the pier cap below.
pub(crate) fn push_column(
    mesh: &mut BuildingMesh,
    center: Vec3,
    frame: (Vec3, Vec3, Vec3),
    size: (f32, f32, f32),
    rgba: [u8; 4],
    fid: u32,
) {
    push_box(mesh, center, frame, size, rgba, fid, false);
}

/// Box whose two `up`-axis end caps are optional; slender members skip them because the ends
/// are hidden by joints or too small to see.
fn push_box(
    mesh: &mut BuildingMesh,
    center: Vec3,
    (right, up, fwd): (Vec3, Vec3, Vec3),
    (size_r, size_u, size_f): (f32, f32, f32),
    rgba: [u8; 4],
    fid: u32,
    caps: bool,
) {
    let hr = right.normalize_or_zero() * (size_r * 0.5);
    let hu = up.normalize_or_zero() * (size_u * 0.5);
    let hf = fwd.normalize_or_zero() * (size_f * 0.5);
    let bot = [
        center - hr - hf - hu,
        center + hr - hf - hu,
        center + hr + hf - hu,
        center - hr + hf - hu,
    ];
    let top = [
        center - hr - hf + hu,
        center + hr - hf + hu,
        center + hr + hf + hu,
        center - hr + hf + hu,
    ];
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for i in 0_usize..4 {
        let next = if i == 3 { 0 } else { i.wrapping_add(1) };
        if let (Some(&a0), Some(&a1), Some(&b1), Some(&b0)) =
            (bot.get(i), bot.get(next), top.get(next), top.get(i))
        {
            push_quad(mesh, [a0, a1, b1, b0], uv, rgba, MeshSurfaceKind::Wall, fid);
        }
    }
    if !caps {
        return;
    }
    push_quad(mesh, top, uv, rgba, MeshSurfaceKind::Roof, fid);
    push_quad(
        mesh,
        [bot[3], bot[2], bot[1], bot[0]],
        uv,
        rgba,
        MeshSurfaceKind::Wall,
        fid,
    );
}

/// Square-ish beam from `a` to `b` with cross-section `wx` by `wz`.
pub(crate) fn push_prism(
    mesh: &mut BuildingMesh,
    a: Vec3,
    b: Vec3,
    wx: f32,
    wz: f32,
    rgba: [u8; 4],
    fid: u32,
) {
    let axis = b - a;
    let len = axis.length();
    if len < 0.05 {
        return;
    }
    let dir = axis / len;
    let ref_up = if dir.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
    let r_ax = dir.cross(ref_up).normalize_or_zero();
    let f_ax = r_ax.cross(dir).normalize_or_zero();
    let caps = wx.max(wz) > SLENDER_MAX_M;
    push_box(
        mesh,
        (a + b) * 0.5,
        (r_ax, dir, f_ax),
        (wx, len, wz),
        rgba,
        fid,
        caps,
    );
}

/// Members up to this thickness are drawn without end caps.
const SLENDER_MAX_M: f32 = 0.9;

/// Long-run railing between `a` and `b`: the top and the face away from `outer_sgn` (the side
/// whose sign matches the outer edge is left to the fascia), without end caps or an underside.
pub(crate) fn push_rail(
    mesh: &mut BuildingMesh,
    (a, b): (Vec3, Vec3),
    (wx, wz): (f32, f32),
    outer_sgn: f32,
    rgba: [u8; 4],
    fid: u32,
) {
    let axis = b - a;
    if axis.length() < 0.05 {
        return;
    }
    let dir = axis.normalize_or_zero();
    let r_ax = dir.cross(Vec3::Y).normalize_or_zero();
    let f_ax = r_ax.cross(dir).normalize_or_zero();
    let (hr, hf) = (r_ax * (wx * 0.5), f_ax * (wz * 0.5));
    let corners = [(-1.0_f32, 1.0_f32), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
    let at = |p: Vec3, c: (f32, f32)| p + hr * c.0 + hf * c.1;
    let uv = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for (i, c0) in corners.iter().enumerate() {
        let Some(c1) = corners.get((i + 1) % 4) else {
            continue;
        };
        // Faces: top (c0->c1 at +f), +r side, bottom (skipped), -r side.
        let outer = (i == 1 && outer_sgn > 0.0) || (i == 3 && outer_sgn < 0.0);
        if i == 2 || outer {
            continue;
        }
        let q = [at(a, *c0), at(b, *c0), at(b, *c1), at(a, *c1)];
        push_quad(mesh, q, uv, rgba, MeshSurfaceKind::Wall, fid);
    }
}

/// Appends one flat-shaded quad (two triangles).
pub(crate) fn push_quad(
    mesh: &mut BuildingMesh,
    q: [Vec3; 4],
    uvs: [[f32; 2]; 4],
    rgba: [u8; 4],
    kind: MeshSurfaceKind,
    fid: u32,
) {
    let normal = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
    let n_arr = if normal == Vec3::ZERO {
        [0.0, 1.0, 0.0]
    } else {
        [normal.x, normal.y, normal.z]
    };
    let Ok(base) = u32::try_from(mesh.positions.len()) else {
        return;
    };
    for (p, uv) in q.into_iter().zip(uvs) {
        mesh.positions.push([p.x, p.y, p.z]);
        mesh.normals.push(n_arr);
        mesh.colors.push(rgba);
        mesh.uvs.push(uv);
        mesh.feature_ids.push(fid);
    }
    mesh.indices
        .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    mesh.surface_kinds.push(kind);
    mesh.surface_kinds.push(kind);
}
