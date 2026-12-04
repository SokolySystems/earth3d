use super::*;
use earth3d_core::{FootprintPolygon, Lod2Mesh, MeshSurfaceKind};

fn rect_footprint(lon: f64, lat: f64, d: f64) -> FootprintPolygon {
    FootprintPolygon {
        exterior: vec![
            LonLat {
                lon: lon - d,
                lat: lat - d,
            },
            LonLat {
                lon: lon + d,
                lat: lat - d,
            },
            LonLat {
                lon: lon + d,
                lat: lat + d,
            },
            LonLat {
                lon: lon - d,
                lat: lat + d,
            },
        ],
        interiors: Vec::new(),
    }
}

fn base_rec(id: &str, tier: SourceTier, height_m: f32, has_lod2: bool) -> BuildingRecord {
    BuildingRecord {
        id: id.to_string(),
        parent_id: None,
        is_part: false,
        has_parts: false,
        tier,
        source: "test".to_string(),
        footprint: rect_footprint(-74.013, 40.713, 0.0002),
        height_m,
        min_height_m: 0.0,
        ground_elev_m: 2.0,
        skirt_depth_m: 3.0,
        num_floors: None,
        floor_height_m: 3.7,
        roof_shape: RoofShape::Flat,
        roof_height_m: 0.0,
        roof_direction_deg: None,
        roof_rgb: [128, 128, 132],
        facade_rgb: None,
        facade_style_id: FACADE_STYLE_COMMERCIAL_GLASS,
        class: BuildingClass::Unknown,
        explicit_lod2: has_lod2.then(|| Lod2Mesh {
            vertices: vec![[-74.013, 40.713, 0.0]],
            triangles: vec![[0, 0, 0]],
            surface_kinds: vec![MeshSurfaceKind::Wall],
        }),
    }
}

#[test]
fn drops_overlapping_municipal_25d_when_lod2_matches() {
    let lod2 = base_rec(
        "nyc_bin_1088469",
        SourceTier::Tier1MunicipalLod2,
        547.7,
        true,
    );
    let m25 = base_rec("nyc:1114961", SourceTier::Tier1MunicipalLod2, 429.2, false);
    let (fused, _) = fuse_buildings(vec![lod2, m25]);
    assert_eq!(fused.len(), 1);
    assert_eq!(
        fused.first().map(|r| r.id.as_str()),
        Some("nyc_bin_1088469")
    );
    assert_eq!(
        fused.first().map(|r| r.facade_style_id),
        Some(FACADE_STYLE_COMMERCIAL_GLASS)
    );
}

#[test]
fn deduplicates_offset_centroid_via_bbox_overlap() {
    let mut lod2 = base_rec(
        "nyc_bin_1088469",
        SourceTier::Tier1MunicipalLod2,
        547.7,
        true,
    );
    lod2.footprint = rect_footprint(-74.01286, 40.71286, 0.00055);
    let mut m25 = base_rec("nyc:1114961", SourceTier::Tier1MunicipalLod2, 429.3, false);
    m25.footprint = rect_footprint(-74.01317, 40.71301, 0.00038);
    let (fused, _) = fuse_buildings(vec![lod2, m25]);
    assert_eq!(fused.len(), 1);
    assert_eq!(
        fused.first().map(|r| r.id.as_str()),
        Some("nyc_bin_1088469")
    );
}

#[test]
fn taller_post_capture_municipal_25d_supersedes_stale_lod2() {
    let stale_lod2 = base_rec("nyc_bin_old", SourceTier::Tier1MunicipalLod2, 80.0, true);
    let new_25d = base_rec(
        "nyc:new_tower",
        SourceTier::Tier1MunicipalLod2,
        320.0,
        false,
    );
    let (fused, _) = fuse_buildings(vec![stale_lod2, new_25d]);
    assert_eq!(fused.len(), 1);
    assert_eq!(fused.first().map(|r| r.id.as_str()), Some("nyc:new_tower"));
    assert_eq!(
        fused.first().map(|r| r.facade_style_id),
        Some(FACADE_STYLE_COMMERCIAL_GLASS)
    );
}
