//! Use the host's local airport database only at the selected starting field.
//! Keep the compact portrayal out of signed imagery and away from the flight surface.
use super::*;
use sim_scenery::{AirportRecord, AirportSceneryExt};
mod markings;
mod relief;
#[cfg(test)]
mod tests;

const RUNWAY: &[(&str, &str)] = &[
    ("runway_turf", "#565d37"),
    ("stopway_pavement", "#414343"),
    ("runway_pavement", "#20242a"),
    ("threshold_bar", "#fffde9"),
    ("paint", "#fffde9"),
];
const FIELD: &[(&str, &str)] = &[
    ("aerodrome_ground", "#535f32"),
    ("apron", "#82827e"),
    ("taxiway_pavement", "#525251"),
    ("terminal", "#cbc9be"),
    ("hangar", "#aaa7a2"),
];

impl BaseEarth {
    /// Load one airport by Simulate code for an offline start. The resident
    /// limit covers decoded base rasters and serialized airport geometry,
    /// excluding host database, temporary allocations and renderer copies.
    /// Spare capacity admits the diagram, then runway-only as a fallback.
    /// Check [RouteScenery::airport_bytes] for a ground-only result.
    ///
    /// Remaining space admits a complete visual terrain patch from the
    /// built-in runway grades. Physics and lighting stay with the host.
    ///
    /// # Errors
    ///
    /// Rejects unknown codes, invalid coverage, failed reads and malformed data.
    pub fn airport_blocking(
        &self,
        code: &str,
        budget: &ReadBudget,
        resident_limit: u64,
    ) -> Result<RouteScenery, PreviewError> {
        self.start_blocking(code, budget, resident_limit, None)
    }

    /// Use the host's runway profiles for a bundled airport start. Pass the
    /// datum matching the simulator's active airport database. This snapshots
    /// its heights without resolving profiles against coarse visual terrain.
    /// Reload the start when the host changes profiles.
    ///
    /// # Errors
    ///
    /// As for [Self::airport_blocking].
    pub fn airport_with_datum_blocking(
        &self,
        code: &str,
        budget: &ReadBudget,
        resident_limit: u64,
        datum: &sim_scenery::RunwayDatum,
    ) -> Result<RouteScenery, PreviewError> {
        self.start_blocking(code, budget, resident_limit, Some(datum))
    }

    fn start_blocking(
        &self,
        code: &str,
        budget: &ReadBudget,
        resident_limit: u64,
        datum: Option<&sim_scenery::RunwayDatum>,
    ) -> Result<RouteScenery, PreviewError> {
        let (_, field) = sim_scenery::builtin_airport_database()
            .by_code(code)
            .ok_or_else(|| PreviewError::Airport(code.to_owned()))?;
        let mut world = self.at_blocking(field.lon_deg, field.lat_deg, budget, resident_limit)?;
        let spare = resident_limit.saturating_sub(world.ground.decoded_bytes);
        if let Some(data) = surface_blocking(field, spare)? {
            relief::grade(&mut world.ground, field, spare - data.len() as u64, datum)?;
            world.attach_airport(data, field.osm_aerodrome().is_some());
        }
        Ok(world)
    }
}

fn surface_blocking(field: &AirportRecord, limit: u64) -> Result<Option<Box<str>>, PreviewError> {
    if limit == 0 {
        return Ok(None);
    }
    let mut data = match field.osm_diagram() {
        Some(d) => d.portrayal_geojson,
        None => serde_json::from_str(&field.to_surface_geojson())?,
    };
    let Some(features) = data.get_mut("features").and_then(Value::as_array_mut) else {
        return Ok(None);
    };
    features.retain_mut(|f| {
        let Some(k) = kind(f) else {
            return false;
        };
        if !FIELD.iter().chain(RUNWAY).any(|(id, _)| *id == k) && k != "runway_centerline" {
            return false;
        }
        if let Some(props) = f.get_mut("properties").and_then(Value::as_object_mut) {
            props.retain(|k, _| k == "kind");
        }
        if let Some(coords) = f.get_mut("geometry").and_then(|g| g.get_mut("coordinates")) {
            compact(coords);
        }
        true
    });
    if features.is_empty() {
        return Ok(None);
    }
    markings::append(field, features);
    for full in [true, false] {
        if !full && let Some(items) = data.get_mut("features").and_then(Value::as_array_mut) {
            items.retain(|f| {
                kind(f).is_some_and(|k| k != "paint" && !FIELD.iter().any(|(id, _)| *id == k))
            });
            if items.is_empty() {
                return Ok(None);
            }
        }
        let bytes = serde_json::to_string(&data)?;
        if bytes.len() as u64 <= limit {
            return Ok(Some(bytes.into_boxed_str()));
        }
    }
    Ok(None)
}

fn kind(feature: &Value) -> Option<&str> {
    feature.get("properties")?.get("kind")?.as_str()
}

// The diagram can include computed corners with sub-micrometre precision.
// Six decimal places retain the paint footprint without storing those digits.
fn compact(coords: &mut Value) {
    if let Some(items) = coords.as_array_mut() {
        for item in items {
            compact(item);
        }
    } else if let Some(n) = coords.as_f64() {
        *coords = json!((n * 1e6).round() / 1e6);
    }
}

pub(super) fn add_surface(style: &mut Style, data: &str) -> Result<(), PreviewError> {
    let source = "earth3d-airport";
    let spec = Value::Object(serde_json::Map::from_iter([
        ("type".into(), json!("geojson")),
        ("maxzoom".into(), json!(17)),
        ("tolerance".into(), json!(0.1)),
        ("buffer".into(), json!(128)),
        ("data".into(), serde_json::from_str(data)?),
    ]));
    style.add_source(source, serde_json::from_value(spec)?)?;
    for (kind, color) in FIELD.iter().chain(RUNWAY) {
        style.add_layer(
            json!({
                "id":format!("airport-{kind}"),"type":"fill","source":source,
                "minzoom":9,"filter":["==",["get","kind"],kind],"paint":{"fill-color":color}
            }),
            None,
        )?;
    }
    style.add_layer(
        json!({
            "id":"airport-stripes","type":"line","source":source,"minzoom":11,
            "filter":["==",["get","kind"],"runway_centerline"],
            "paint":{"line-color":"#f6f3e5","line-width":1.2,"line-dasharray":[5,4]}
        }),
        None,
    )?;
    Ok(())
}
