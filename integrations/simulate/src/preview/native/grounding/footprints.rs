//! The renderer limits the number of terrain-relative vertices processed
//! per frame. Dense blocks can exceed that limit in just one tile. Compute
//! rigid building heights once, before the first upload.
use super::{CatalogScenery, DemSource, MapContext, dem_source, sample};
use maplibre::{
    style::layer::ElevationDatum,
    vector::{
        AvailableVectorLayerBucket, VectorLayerBucket, VectorLayerBucketComponent,
        tessellation::{pack_extrusion_code, unpack_datum_pair},
    },
};

pub(super) fn prepare(ctx: &mut MapContext, catalog: &CatalogScenery) {
    let tiles = &mut ctx.world.tiles;
    let incoming: Vec<_> = tiles
        .pyramid_of::<VectorLayerBucketComponent>()
        .coords_coarse_to_fine()
        .filter(|&id| {
            tiles
                .query::<&VectorLayerBucketComponent>(id)
                .is_some_and(needs_ground)
        })
        .collect();
    if incoming.is_empty() {
        return;
    }
    let Some(source) = dem_source(&ctx.style) else {
        return;
    };
    for id in incoming {
        let Some(component) = tiles.query_mut::<&mut VectorLayerBucketComponent>(id) else {
            continue;
        };
        for layer in &mut component.layers {
            if let VectorLayerBucket::AvailableLayer(bucket) = layer {
                if bucket.style_layer_id == "earth3d-curbs" {
                    lamps(bucket, catalog, &source);
                } else {
                    anchor(bucket, catalog, &source);
                }
            }
        }
    }
}

fn needs_ground(component: &VectorLayerBucketComponent) -> bool {
    component.uploaded_stamp.is_none()
        && component.layers.iter().any(|layer| match layer {
            VectorLayerBucket::AvailableLayer(b) => {
                matches!(b.style_layer_id.as_str(), "buildings" | "earth3d-curbs")
            }
            VectorLayerBucket::Missing(_) => false,
        })
}

// MapLibre refreshes the elevation slot against whichever DEM is drawn.
// Our lamp shader owns the unused circle blur and next-radius fields.
// A negative radius marks the pinned height in the blur field.
fn lamps(bucket: &mut AvailableVectorLayerBucket, catalog: &CatalogScenery, source: &DemSource) {
    if bucket.buffer.prepacked_gpu().is_some() || bucket.buffer.shared_geometry_key().is_some() {
        return;
    }
    for group in bucket
        .buffer
        .vertices
        .chunk_by_mut(|a, b| a.position == b.position)
    {
        if let Some(v) = group.first()
            && let Some(height) = sample(catalog, source, bucket.coords, v.position)
            && height.abs() < 30_000.
        {
            for vertex in group {
                vertex.distance = height;
                vertex.edge_distance = -1.;
            }
        }
    }
}

fn anchor(bucket: &mut AvailableVectorLayerBucket, catalog: &CatalogScenery, source: &DemSource) {
    let Some(values) = offsets(bucket, catalog, source) else {
        return;
    };
    let mut vertices = bucket.buffer.vertices.iter_mut();
    for (&n, offset) in bucket.feature_indices.iter().zip(values) {
        for v in vertices.by_ref().take(n as usize) {
            v.distance += offset;
            v.elevation += offset;
            v.corner_code += datum_offset();
        }
    }
}

// Keep the renderer's zoom interpolation and overscale bits. Only the
// datum pair changes from centroid-relative (zero) to absolute.
fn datum_offset() -> f32 {
    let pair = ElevationDatum::pack_pair(ElevationDatum::Msl, ElevationDatum::Msl);
    pack_extrusion_code(0., 0, pair) - pack_extrusion_code(0., 0, 0)
}

// Validate every span before mutating any vertex. A mixed datum, lossy
// repack, or missing DEM sample leaves the whole tile on the dynamic path.
fn offsets(
    bucket: &AvailableVectorLayerBucket,
    catalog: &CatalogScenery,
    source: &DemSource,
) -> Option<Vec<f32>> {
    if bucket.style_layer_id != "buildings"
        || bucket.buffer.prepacked_gpu().is_some()
        || bucket.buffer.shared_geometry_key().is_some()
        || bucket.feature_indices.is_empty()
    {
        return None;
    }
    let mut vertices = bucket.buffer.vertices.as_slice();
    let mut offsets = Vec::with_capacity(bucket.feature_indices.len());
    for &count in &bucket.feature_indices {
        if count == 0 {
            offsets.push(0.);
            continue;
        }
        let (span, rest) = vertices.split_at_checked(count as usize)?;
        vertices = rest;
        let mut pos = [0., 0.];
        for v in span {
            if !v.corner_code.is_finite()
                || v.corner_code < 0.
                || unpack_datum_pair(v.corner_code)
                    != (ElevationDatum::CentroidAgl, ElevationDatum::CentroidAgl)
                || v.corner_code + datum_offset() - datum_offset() != v.corner_code
            {
                return None;
            }
            pos[0] += v.position[0];
            pos[1] += v.position[1];
        }
        let center = pos.map(|x| x / count as f32);
        offsets.push(sample(catalog, source, bucket.coords, center)?);
    }
    vertices.is_empty().then_some(offsets)
}

#[cfg(test)]
mod tests;
