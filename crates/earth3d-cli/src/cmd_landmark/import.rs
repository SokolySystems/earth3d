//! Static, self-contained authoring meshes. Never resolve external URIs.

use earth3d_ingest::city_model::{LandmarkPlacement, LandmarkPrototype};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use earth3d_geom::BuildingMesh;
use earth3d_pack::glb::LandmarkSurface;
use glam::{Mat3, Mat4, Vec3};
use gltf::accessor::{DataType, Dimensions};
use gltf::mesh::{Mode, Primitive, Semantic};

use crate::CliError;

#[derive(Default)]
pub(super) struct Model {
    pub mesh: BuildingMesh,
    pub index_count: usize,
    pub parts: BTreeMap<(usize, usize), LandmarkPrototype>,
    pub surface: Option<LandmarkSurface>,
}

pub(super) fn parse(path: &Path, bytes: &[u8], instances: bool) -> Result<Model, CliError> {
    let glb = gltf::Gltf::from_slice(bytes).map_err(|source| CliError::Landmark {
        path: path.to_owned(),
        source,
    })?;
    flatten(&glb, instances)
        .map_err(|reason| CliError::Arg(format!("{}: {reason}", path.display())))
}

fn flatten(glb: &gltf::Gltf, instances: bool) -> Result<Model, &'static str> {
    let bin = glb.blob.as_deref().ok_or("expected embedded GLB data")?;
    if glb.buffers().len() != 1
        || glb
            .buffers()
            .any(|b| !matches!(b.source(), gltf::buffer::Source::Bin) || b.length() > bin.len())
        || glb.images().len() != 0
        || glb.animations().len() != 0
        || glb.skins().len() != 0
        || glb.extensions_used().next().is_some()
    {
        return Err("expected a static GLB without textures, extensions or external resources");
    }
    for a in glb.accessors() {
        let view = a.view().ok_or("missing buffer view")?;
        let stride = view.stride().unwrap_or(a.size());
        if a.sparse().is_some()
            || a.count() == 0
            || stride < a.size()
            || view.offset().saturating_add(view.length()) > bin.len()
            || a.offset()
                .saturating_add(stride.saturating_mul(a.count() - 1))
                .saturating_add(a.size())
                > view.length()
        {
            return Err("invalid or sparse accessor");
        }
    }
    let scene = glb
        .default_scene()
        .or_else(|| glb.scenes().next())
        .ok_or("missing scene")?;
    let mut stack: Vec<_> = scene.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
    let mut seen = HashSet::new();
    let mut model = Model::default();
    while let Some((node, parent)) = stack.pop() {
        if !seen.insert(node.index()) {
            return Err("cycle or repeated scene node");
        }
        let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        if !transform.is_finite()
            || transform.row(3) != glam::Vec4::W
            || !transform.determinant().is_finite()
            || transform.determinant() == 0.0
        {
            return Err("invalid affine transform");
        }
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                model.append(&primitive, bin, transform, instances)?;
                if instances {
                    model.place(mesh.index(), &primitive, bin, transform)?;
                }
            }
        }
        stack.extend(node.children().map(|child| (child, transform)));
    }
    if model.index_count == 0 {
        return Err("empty scene");
    }
    Ok(model)
}

impl Model {
    fn place(
        &mut self,
        mesh: usize,
        primitive: &Primitive<'_>,
        bin: &[u8],
        matrix: Mat4,
    ) -> Result<(), &'static str> {
        let (scale, q, offset) = matrix.to_scale_rotation_translation();
        let rotation = q.normalize();
        if !scale.is_finite()
            || !rotation.is_finite()
            || scale.min_element() <= 0.0
            || !matrix.abs_diff_eq(
                Mat4::from_scale_rotation_translation(scale, rotation, offset),
                0.0001,
            )
        {
            return Err("mirrored or sheared part requires the baked profile");
        }
        let key = (mesh, primitive.index());
        if self.parts.len() >= 64 && !self.parts.contains_key(&key) {
            return Err("more than 64 prototypes, use the baked profile");
        }
        let part = match self.parts.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let reader = primitive.reader(|_| Some(bin));
                let material = primitive.material();
                let pbr = material.pbr_metallic_roughness();
                let [r, g, b, _] = pbr.base_color_factor();
                entry.insert(LandmarkPrototype {
                    positions: reader
                        .read_positions()
                        .ok_or("missing positions")?
                        .collect(),
                    normals: reader
                        .read_normals()
                        .ok_or("missing normals")?
                        .map(|n| Vec3::from_array(n).normalize().to_array())
                        .collect(),
                    indices: reader
                        .read_indices()
                        .ok_or("missing indices")?
                        .into_u32()
                        .collect(),
                    color: [r, g, b],
                    roughness: pbr.roughness_factor(),
                    metallic: pbr.metallic_factor(),
                    double_sided: material.double_sided(),
                    placements: Vec::new(),
                })
            }
        };
        part.placements.push(LandmarkPlacement {
            scale: scale.to_array(),
            rotation: rotation.to_array(),
            translation: offset.to_array(),
        });
        Ok(())
    }

    fn color(&mut self, primitive: &Primitive<'_>) -> Result<[u8; 4], &'static str> {
        let material = primitive.material();
        let pbr = material.pbr_metallic_roughness();
        let surface = LandmarkSurface {
            roughness: pbr.roughness_factor(),
            metallic: pbr.metallic_factor(),
            double_sided: material.double_sided(),
        };
        let [r, g, b, _] = pbr.base_color_factor();
        if material.alpha_mode() != gltf::material::AlphaMode::Opaque
            || material.emissive_factor() != [0.0; 3]
            || [r, g, b, surface.roughness, surface.metallic]
                .iter()
                .any(|v| !(0.0..=1.0).contains(v))
            || self.surface.replace(surface).is_some_and(|s| s != surface)
        {
            return Err(
                "expected opaque non-emissive colours with shared roughness, metallic and sidedness",
            );
        }
        Ok([r, g, b, 1.0].map(|c| (c * 255.0).round() as u8))
    }

    fn append(
        &mut self,
        primitive: &Primitive<'_>,
        bin: &[u8],
        transform: Mat4,
        instances: bool,
    ) -> Result<(), &'static str> {
        if primitive.mode() != Mode::Triangles || primitive.morph_targets().len() != 0 {
            return Err("expected static triangles");
        }
        for (semantic, a) in primitive.attributes() {
            match semantic {
                Semantic::Positions | Semantic::Normals
                    if a.dimensions() == Dimensions::Vec3 && a.data_type() == DataType::F32 => {}
                Semantic::TexCoords(_) => (),
                _ => return Err("expected float positions and normals with optional UVs"),
            }
        }
        let index = primitive.indices().ok_or("expected indexed triangles")?;
        if index.dimensions() != Dimensions::Scalar
            || !matches!(
                index.data_type(),
                DataType::U8 | DataType::U16 | DataType::U32
            )
            || !index.count().is_multiple_of(3)
            || self.index_count.saturating_add(index.count()) > 6_000_000
        {
            return Err("invalid indices or over two million triangles");
        }
        self.index_count = self.index_count.wrapping_add(index.count());
        let reader = primitive.reader(|_| Some(bin));
        let positions = reader.read_positions().ok_or("missing positions")?;
        let normals = reader.read_normals().ok_or("missing normals")?;
        let count = positions.len();
        let base = self.mesh.positions.len();
        if count != normals.len() || base + count > 2_000_000 {
            return Err("inconsistent attributes or over two million vertices");
        }
        let color = self.color(primitive)?;
        let normal_matrix = Mat3::from_mat4(transform).inverse().transpose();
        for (p, n) in positions.zip(normals) {
            let position = transform.transform_point3(Vec3::from_array(p));
            let normal = (normal_matrix * Vec3::from_array(n))
                .try_normalize()
                .ok_or("invalid normal")?;
            if !position.is_finite() || position.length() > 10_000.0 {
                return Err("expected local Y-up metres within 10 km of the anchor");
            }
            self.mesh.positions.push(position.to_array());
            // Only positions are needed for the shared tile volume of instanced parts.
            if !instances {
                self.mesh.normals.push(normal.to_array());
                self.mesh.colors.push(color);
            }
        }
        let start = self.mesh.indices.len();
        for i in reader.read_indices().ok_or("missing indices")?.into_u32() {
            if i as usize >= count {
                return Err("index outside primitive");
            }
            if !instances {
                self.mesh.indices.push(i + base as u32);
            }
        }
        if !instances && transform.determinant() < 0.0 {
            self.reverse_winding(start)?;
        }
        Ok(())
    }

    fn reverse_winding(&mut self, start: usize) -> Result<(), &'static str> {
        for triangle in self
            .mesh
            .indices
            .get_mut(start..)
            .ok_or("index range")?
            .as_chunks_mut::<3>()
            .0
        {
            triangle.swap(1, 2);
        }

        Ok(())
    }
}
