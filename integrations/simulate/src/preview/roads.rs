//! OTW asphalt shares the building source and MapLibre's terrain drape.
//! Camera-dependent paint keeps apparent widths independent of the archive zoom.
use super::*;

impl Region {
    /// Opt into approximate road widths in subsequent OTW previews. MapLibre
    /// charges the extra lines to its vector and drape pools. Dense or
    /// unpinned sources fall back to the original imagery.
    pub fn set_otw_roads(&mut self, enabled: bool) {
        self.otw_roads = enabled;
    }
}

impl RouteCities {
    /// Opt into visual road surfaces for the whole route. Long routes with
    /// large changes in Mercator scale keep the original imagery.
    pub fn set_otw_roads(&mut self, enabled: bool) {
        self.first.set_otw_roads(enabled);
    }
}

pub(super) fn add<'a>(
    style: &mut Style,
    mut regions: impl Iterator<Item = &'a Region>,
    zoom: Option<u8>,
) -> Result<(), PreviewError> {
    let (Some(first), Some(z)) = (regions.next(), zoom) else {
        return Ok(());
    };
    if !first.otw_roads
        || first
            .layer
            .pointer("/layout/visibility")
            .and_then(Value::as_str)
            == Some("none")
    {
        return Ok(());
    }
    let mut bounds = (90_f64, -90_f64);
    let mut count = 0usize;
    for region in std::iter::once(first).chain(regions) {
        if !region
            .map
            .has_vector_layer(earth3d_core::ArtifactKind::Pmtiles, "roads", z)
        {
            continue;
        }
        let m = region.map.verified().manifest();
        let Some(info) = m.vector_layers.iter().find(|l| l.id == "roads") else {
            return Ok(());
        };
        count = count.saturating_add(info.feature_count);
        bounds = (bounds.0.min(m.bounds[1]), bounds.1.max(m.bounds[3]));
    }
    if let Some(scale) = scale(bounds, count) {
        for layer in layers(scale) {
            style.add_layer(layer, None)?;
        }
    }
    Ok(())
}

fn scale((south, north): (f64, f64), count: usize) -> Option<f64> {
    if !(1..=65_536).contains(&count) || !south.is_finite() || !north.is_finite() || south > north {
        return None;
    }
    // One style drives all cities. Avoid applying a midlatitude approximation
    // to polar roads or stretching surfaces across a continent.
    let cos = |lat: f64| lat.to_radians().cos();
    let mid = cos((south + north) * 0.5);
    if south < -85.
        || north > 85.
        || [south, north, 0_f64.clamp(south, north)]
            .iter()
            .any(|&lat| (cos(lat) / mid - 1.).abs() > 0.08)
    {
        return None;
    }
    Some(512. / (std::f64::consts::TAU * 6_378_137. * mid))
}

fn layers(scale: f64) -> Vec<Value> {
    // Feature widths are baked at tessellation zoom. Separate paint bands
    // let MapLibre evaluate the pixel scale at the changing camera zoom.
    let pixels = |metres: f64| {
        let px = scale * metres;
        json!([
            "interpolate",
            ["exponential", 2],
            ["zoom"],
            0,
            px,
            22,
            px * 2_f64.powi(22)
        ])
    };
    let ground = json!([
        "all",
        [
            "match",
            ["get", "class"],
            ["motorway", "arterial", "local"],
            true,
            false
        ],
        ["==", ["get", "level"], 0],
        ["==", ["get", "bridge"], false],
        ["==", ["get", "on_structure"], false]
    ]);
    // Reserve the edges of nominal carriageways for kerbs. Full-width
    // round caps otherwise merge neighbouring lanes on divided streets.
    let mut result = vec![];
    for (lo, hi, width) in [(2, 8, 6), (8, 13, 10), (13, 19, 15), (19, 32, 22)] {
        result.push(json!({
            "id":format!("earth3d-asphalt-{width}"),"source":"earth3d","source-layer":"roads","type":"line",
            "filter":["all",ground,[">",["get","width_m"],lo],["<=",["get","width_m"],hi]],
            "layout":{"line-join":"round","line-cap":"round"},
            "paint":{"line-color":"#303237","line-width":pixels(f64::from(width)*0.8),"line-opacity":0.94}
        }));
    }
    // Only an explicitly tagged, one-way pair has an unambiguous divider.
    result.push(json!({
        "id":"earth3d-lane-divider","source":"earth3d","source-layer":"roads","type":"line",
        "filter":["all",ground,["==",["get","lanes_tagged"],true],["==",["get","oneway"],true],
            ["==",["get","lanes"],2],[">",["get","width_m"],5],["<=",["get","width_m"],13]],
        "paint":{"line-color":"#dad5c8","line-width":pixels(0.25),"line-dasharray":[12,24]}
    }));
    result
}

#[cfg(test)]
mod tests;
