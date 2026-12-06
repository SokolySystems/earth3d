//! Vertex decoding: integer-grid transform plus conversion of the declared CRS to WGS84 lon/lat.

use earth3d_core::Crs;

use super::schema::{CityJsonDoc, CityTransform};
use crate::error::IngestError;

/// Transform and CRS shared by every feature of a document or `CityJSONSequence` stream.
#[derive(Debug, Default)]
pub(super) struct Frame {
    transform: Option<CityTransform>,
    crs: Option<Crs>,
}

impl Frame {
    /// Reads `transform` and `metadata.referenceSystem` from a document or sequence header.
    pub(super) fn from_header(doc: &CityJsonDoc, context: &str) -> Result<Self, IngestError> {
        let crs = match doc
            .metadata
            .as_ref()
            .and_then(|m| m.reference_system.as_deref())
        {
            Some(text) => Some(Crs::parse(text).map_err(|err| IngestError::Json {
                context: context.to_string(),
                reason: format!("metadata.referenceSystem {text:?}: {err}"),
            })?),
            None => None,
        };
        Ok(Self {
            transform: doc.transform,
            crs,
        })
    }

    /// Fills in whatever the document does not declare itself from the sequence header.
    pub(super) fn overlaid_on(self, fallback: &Self) -> Self {
        Self {
            transform: self.transform.or(fallback.transform),
            crs: self.crs.or(fallback.crs),
        }
    }

    /// True when the document carries only framing information, as a sequence header does.
    pub(super) fn declares_anything(&self) -> bool {
        self.transform.is_some() || self.crs.is_some()
    }

    /// Decodes vertices to `[lon_deg, lat_deg, z_m]`.
    ///
    /// Without a declared CRS, coordinates must already be degrees; anything else is
    /// rejected rather than guessed.
    pub(super) fn to_lon_lat_vertices(
        &self,
        vertices: &[[f64; 3]],
        context: &str,
    ) -> Result<Vec<[f64; 3]>, IngestError> {
        let unit = self.crs.map_or(1.0, |c| c.length_unit_to_metres());
        let mut out = Vec::with_capacity(vertices.len());
        for v in vertices {
            let [x, y, z] = self.transform.map_or(*v, |t| {
                [
                    v[0] * t.scale[0] + t.translate[0],
                    v[1] * t.scale[1] + t.translate[1],
                    v[2] * t.scale[2] + t.translate[2],
                ]
            });
            let (lon, lat) = match &self.crs {
                Some(crs) => crs.to_lon_lat(x, y),
                None => (x, y),
            };
            if !(lon.abs() <= 180.0 && lat.abs() <= 90.0) {
                return Err(self.out_of_range(context, x, y, lon, lat));
            }
            out.push([lon, lat, z * unit]);
        }
        Ok(out)
    }

    fn out_of_range(&self, context: &str, x: f64, y: f64, lon: f64, lat: f64) -> IngestError {
        let reason = match &self.crs {
            Some(crs) => format!(
                "vertex ({x}, {y}) is not a valid location under declared EPSG:{} (got lon {lon}, lat {lat})",
                crs.epsg()
            ),
            None => format!(
                "no metadata.referenceSystem and vertex ({x}, {y}) is not in degrees; \
                 declare the CRS (e.g. EPSG:7415 for 3DBAG) in the file metadata"
            ),
        };
        IngestError::Json {
            context: context.to_string(),
            reason,
        }
    }
}
