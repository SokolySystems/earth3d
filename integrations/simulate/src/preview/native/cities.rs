//! One geometry representation and one pool for the entire snapshot.
use super::*;
use earth3d_core::ArtifactKind;

impl RouteCities {
    /// Admit mesh rendering only when every selected city can supply the
    /// common level. Otherwise apply the shared range limit to all footprints.
    pub fn select_format(&self, options: &NativeOptions) -> Result<BuildingFormat, PreviewError> {
        if options.preferred == BuildingFormat::Mlt
            && cfg!(feature = "mlt")
            && options.tier == CockpitDeviceTier::Desktop
            && self.regions().all(|r| {
                r.mesh
                    .as_ref()
                    .is_some_and(|(_, p)| compatible_mesh(p, u64::MAX))
            })
            && self
                .level(BuildingFormat::Mlt, 14, &options.budget)
                .is_some()
        {
            return Ok(BuildingFormat::Mlt);
        }
        if self
            .level(BuildingFormat::Mvt, 13, &options.budget)
            .is_none()
        {
            return Err(PreviewError::Levels);
        }
        Ok(BuildingFormat::Mvt)
    }

    /// Render the cities in one visual MapLibre world on the host device.
    /// Uncovered coordinates retain the shared ground. Windows and streets
    /// use the primary archive, without an additional tile stream.
    pub fn native_scenery(
        &self,
        gpu: HostGpu,
        workers: Handle,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        options: NativeOptions,
    ) -> Result<NativeScenery, PreviewError> {
        let format = self.select_format(&options)?;
        let endpoints = catalog_endpoints(&scenery);
        let windows = self.regions().all(Region::has_vector_windows);
        let (target, kind, layer) = match format {
            BuildingFormat::Mvt => {
                let target = self
                    .first
                    .footprint_zoom(options.tier, endpoints.dem_maxzoom)
                    .unwrap_or(13)
                    .max(13);
                (
                    target,
                    ArtifactKind::Pmtiles,
                    self.first.extrusions(windows),
                )
            }
            BuildingFormat::Mlt => {
                let (_, profile) = self.first.mesh.as_ref().ok_or(PreviewError::Levels)?;
                (
                    mesh_zoom(profile),
                    ArtifactKind::MeshPmtiles,
                    Region::meshes(),
                )
            }
        };
        let zoom = self
            .level(format, target, &options.budget)
            .ok_or(PreviewError::Levels)?;
        let mut style = self.style(&endpoints, layer, zoom, crate::preview::cities::TEMPLATE)?;
        lighting::configure(&mut style)?;
        let streets = self
            .regions()
            .any(|r| r.map.has_vector_layer(kind, "street_lights", zoom));
        if streets {
            streets::add_layer(&mut style, "earth3d")?;
        }
        Mount {
            style,
            loader: self.loader(&scenery, &options.budget, format, zoom)?,
            bounds: self.bounds,
            windows,
            streets,
            format,
        }
        .create(gpu, workers, size, scenery, options)
    }
}
