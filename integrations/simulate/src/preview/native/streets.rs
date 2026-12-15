//! Prefer the selected archive. Only mesh packs without embedded lighting
//! may mount the signed footprint archive as an additional source.
use super::*;

use earth3d_maplibre::STREETS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Disabled,
    Primary,
    Footprints(u8),
}

impl Region {
    pub(in crate::preview) fn mesh_has_streets(&self) -> bool {
        self.mesh.as_ref().is_some_and(|(_, profile)| {
            self.map.has_vector_layer(
                earth3d_core::ArtifactKind::MeshPmtiles,
                "street_lights",
                mesh_zoom(profile),
            )
        })
    }

    fn street_source(&self, format: BuildingFormat, budget: &ReadBudget, dem_zoom: u8) -> Source {
        if self
            .layer
            .pointer("/layout/visibility")
            .and_then(Value::as_str)
            == Some("none")
        {
            return Source::Disabled;
        }
        if format == BuildingFormat::Mlt && self.mesh_has_streets() {
            return Source::Primary;
        }
        let Some(layer) = self
            .map
            .verified()
            .manifest()
            .vector_layers
            .iter()
            .find(|l| l.id == "street_lights")
        else {
            return Source::Disabled;
        };
        let limit = u64::from(budget.capacity_bytes()).min(transport::MAX_RANGE);
        if self
            .vector_profile
            .max_tile_bytes
            .is_none_or(|n| n == 0 || n > limit)
        {
            return Source::Disabled;
        }
        match format {
            BuildingFormat::Mvt => Source::Primary,
            BuildingFormat::Mlt => {
                Source::Footprints(dem_zoom.max(layer.minzoom).min(layer.maxzoom))
            }
        }
    }

    pub(super) fn add_streets(
        &self,
        style: &mut Style,
        format: BuildingFormat,
        budget: &ReadBudget,
        dem_zoom: u8,
    ) -> Result<Source, PreviewError> {
        let route = self.street_source(format, budget, dem_zoom);
        let source = match route {
            Source::Disabled => return Ok(route),
            Source::Primary => "earth3d",
            Source::Footprints(zoom) => {
                let mut spec = self.source.clone();
                if let Some(fields) = spec.as_object_mut() {
                    fields.insert("tiles".into(), json!([regional::STREETS]));
                    fields.insert("minzoom".into(), zoom.into());
                    fields.insert("maxzoom".into(), zoom.into());
                }
                let name = "earth3d-streets";
                style.add_source(name, serde_json::from_value(spec)?)?;
                name
            }
        };
        add_layer(style, source)?;
        Ok(route)
    }
}

pub(super) fn add_layer(style: &mut Style, source: &str) -> Result<(), PreviewError> {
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
    Ok(())
}
