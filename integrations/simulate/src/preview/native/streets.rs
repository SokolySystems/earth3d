//! Ground lights share the verified MVT source with footprints. A mesh view
//! may mount that same source for points under its existing shared read limit.
use super::*;

pub(super) const STREETS: &str = "earth3d-street-intensity";

impl Region {
    pub(super) fn add_streets(
        &self,
        style: &mut Style,
        format: BuildingFormat,
        budget: &ReadBudget,
        dem_zoom: u8,
    ) -> Result<bool, PreviewError> {
        let manifest = self.map.verified().manifest();
        let Some(layer) = manifest
            .vector_layers
            .iter()
            .find(|l| l.id == "street_lights")
        else {
            return Ok(false);
        };
        let limit = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
        if self
            .layer
            .pointer("/layout/visibility")
            .and_then(Value::as_str)
            == Some("none")
            || self
                .vector_profile
                .max_tile_bytes
                .is_none_or(|n| n == 0 || n > limit)
        {
            return Ok(false);
        }
        let mesh = format == BuildingFormat::Mlt;
        let source = if mesh { "earth3d-streets" } else { "earth3d" };
        if mesh {
            let mut spec = self.source.clone();
            let zoom = dem_zoom.max(layer.minzoom).min(layer.maxzoom);
            if let Some(fields) = spec.as_object_mut() {
                fields.insert("minzoom".into(), zoom.into());
                fields.insert("maxzoom".into(), zoom.into());
            }
            style.add_source(source, serde_json::from_value(spec)?)?;
        }
        style.set_global_state(STREETS, json!(0.0));
        style.add_layer(
            json!({
                "id":"earth3d-curbs","source":source,"source-layer":"street_lights","type":"circle",
                "paint":{
                    "circle-color":["match",["get","class"],"arterial","#ffe5b4","#ffb36d"],
                    "circle-radius":2.0,
                    "circle-pitch-alignment":"viewport","circle-pitch-scale":"viewport"
                }
            }),
            None,
        )?;
        Ok(true)
    }
}
