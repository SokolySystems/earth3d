//! Share one renderer and device allocation across every region of a view.
use super::*;
pub(super) struct Mount {
    pub(super) style: Style,
    pub(super) loader: SharedLoader,
    pub(super) format: BuildingFormat,
    pub(super) bounds: [f64; 4],
    pub(super) windows: bool,
    pub(super) streets: bool,
}

impl Mount {
    pub(super) fn create(
        self,
        gpu: HostGpu,
        workers: Handle,
        size: [u32; 2],
        scenery: Arc<CatalogScenery>,
        options: NativeOptions,
    ) -> Result<NativeScenery, PreviewError> {
        let NativeOptions { tier, budget, .. } = options;
        let format = self.format;
        let assets = SharedMapAssets::with_loader(self.loader).with_asset_cache(
            maplibre::sdf::assets::AssetCache::with_budget(tier.shared_asset_cache_bytes()),
        );
        let [width, height] = size;
        let size = PhysicalSize::new(width, height)
            .ok_or(MapAdapterError::InvalidViewportSize { width, height })?;
        let _context = workers.enter();
        let settings = tier.truth_scene_settings(wgpu::TextureFormat::Rgba8UnormSrgb);
        let drapes = allocation::Drapes::new(settings.terrain_drape_size);
        let (kernel, renderer) =
            create_headless_renderer_on_host_gpu_with_shared_assets(16, 16, gpu, settings, &assets)
                .map_err(|source| MapAdapterError::RendererInit { source })?;
        let air = air::Air::default();
        let landmark = landmark::Layer::new(height);
        landmark.allocation.track_imagery(scenery.clone());
        let mut layers = plugins(
            format,
            scenery.clone(),
            self.bounds,
            self.windows,
            self.streets,
            air.clone(),
            landmark.clone(),
        );
        if format == BuildingFormat::Mlt && skyline::accepts(&self.style) {
            layers.push(Box::new(skyline::Reach));
        }
        let mut map = HeadlessMap::new(self.style, renderer, kernel, layers)
            .map_err(|source| MapAdapterError::Assemble { source })?;
        map.set_atmosphere(true);
        map.set_available_memory(tier.available_memory_bytes());
        let redraws = tier.otw_drape_budget();
        map.set_drape_budget(redraws);
        supply_catalog_dem_synchronously(&mut map, &scenery)?;
        supply_catalog_ortho_synchronously(&mut map, &scenery, allocation::ORTHO)?;
        let slot = map.register_view_slot(ViewSlotConfig {
            size,
            depth_readout: false,
        });
        drop(_context);
        Ok(NativeScenery {
            map,
            still: None,
            pacer: None,
            drapes,
            feedback: timing::Feedback::new(redraws),
            workers,
            slot,
            size,
            right: None,
            lighting: lighting::Buildings::default(),
            air,
            landmark,
            format,
            budget,
        })
    }
}

fn plugins(
    format: BuildingFormat,
    catalog: Arc<CatalogScenery>,
    bounds: [f64; 4],
    vector_windows: bool,
    streets: bool,
    air: air::Air,
    landmark: landmark::Layer,
) -> Vec<Box<dyn Plugin<HeadlessEnvironment>>> {
    let mut list: Vec<Box<dyn Plugin<HeadlessEnvironment>>> = vec![
        Box::new(RenderPlugin),
        Box::new(stereo::ViewPhases),
        Box::new(maplibre::starfield::StarfieldPlugin),
        Box::new(BackgroundPlugin),
        Box::new(RasterPlugin::<DefaultRasterTransferables>::default()),
        Box::new(VectorPlugin::<DefaultVectorTransferables>::default()),
    ];
    // Both representations use the same immutable host elevation catalog.
    list.push(Box::new(grounding::PinnedGround(catalog, format)));
    if format == BuildingFormat::Mlt {
        list.push(Box::new(maplibre::mesh::MeshPlugin::<
            DefaultVectorTransferables,
        >::default()));
    }
    if format == BuildingFormat::Mlt || vector_windows || streets {
        let mut lights = windows::Facades::new(bounds);
        if format == BuildingFormat::Mlt {
            lights = lights.with_mesh("buildings-meshes");
        }
        if vector_windows {
            lights = lights.with_vector("buildings");
        }
        if streets {
            lights = lights.with_curbs("earth3d-curbs");
        }
        list.push(Box::new(lights));
    }
    list.push(Box::new(TerrainPlugin::<DefaultDemTransferables>::default()));
    list.push(Box::new(landmark));
    list.push(Box::new(air));
    list
}
