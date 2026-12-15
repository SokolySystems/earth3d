//! Build bounded regional elevation and imagery pyramids independently of the
//! building pipeline. Offline publication still requires per-archive grants.

use earth3d_core::{
    ArtifactKind, ArtifactRecord, GeoBbox, RegionManifest, SourceProvenance,
    coverage::imagery::USGS_IMAGERY_ONLY, ground::Window,
};
use earth3d_ingest::{
    HttpCache,
    raster::{TERRARIUM_URL, ground_image_blocking},
};
use earth3d_pack::ground::{GroundLayer, build_ground_blocking};
use std::ops::RangeInclusive;

use super::{CliError, RegionBuildArgs};

const TERRAIN_CREDIT: &str = "Mapzen Terrain Tiles, USGS 3DEP, GMTED2010 and SRTM, NOAA ETOPO1, ocean bathymetry by Scripps Institution of Oceanography (NSF awards 1043681, 1559691, 1542736). https://github.com/tilezen/joerd/blob/master/docs/attribution.md";

struct Source {
    name: &'static str,
    kind: ArtifactKind,
    layer: GroundLayer,
    levels: RangeInclusive<u8>,
    url: String,
    credit: &'static str,
    terms: &'static str,
}

fn coverage(bounds: GeoBbox, levels: RangeInclusive<u8>) -> Result<Vec<Window>, CliError> {
    let mut remaining = 256;
    let mut windows = Vec::new();
    for z in levels {
        let window = Window::new(bounds, z)
            .ok_or_else(|| CliError::Arg("invalid raster coverage".into()))?;
        if window.count() > remaining {
            return Err(CliError::Arg(
                "split ground coverage into regions of at most 256 tiles per layer".into(),
            ));
        }
        remaining -= window.count();
        windows.push(window);
    }
    Ok(windows)
}

#[derive(Default)]
pub(super) struct GroundPlan(Vec<(Vec<Window>, Source)>);

pub(super) fn plan(bounds: GeoBbox, enabled: bool) -> Result<GroundPlan, CliError> {
    if !enabled {
        return Ok(GroundPlan::default());
    }
    let usgs = USGS_IMAGERY_ONLY;
    if !usgs.coverage.first().is_some_and(|c| {
        bounds.min_lon >= c.min_lon
            && bounds.max_lon <= c.max_lon
            && bounds.min_lat >= c.min_lat
            && bounds.max_lat <= c.max_lat
    }) {
        return Err(CliError::Arg(
            "offline USGS ground requires a contiguous US region".into(),
        ));
    }
    let url = format!("{TERRARIUM_URL}/{{z}}/{{x}}/{{y}}.png");
    let sources = [
        Source {
            name: "terrain.pmtiles",
            kind: ArtifactKind::TerrainPmtiles,
            layer: GroundLayer::Terrain,
            levels: 8..=13,
            url,
            credit: TERRAIN_CREDIT,
            terms: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md",
        },
        Source {
            name: "imagery.pmtiles",
            kind: ArtifactKind::ImageryPmtiles,
            layer: GroundLayer::Imagery,
            levels: 8..=15,
            url: usgs.url_template.into(),
            credit: usgs.attribution,
            terms: "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer",
        },
    ];
    let layers = sources
        .into_iter()
        .map(|s| Ok((coverage(bounds, s.levels.clone())?, s)))
        .collect::<Result<Vec<_>, CliError>>()?;
    Ok(GroundPlan(layers))
}

impl GroundPlan {
    pub(super) fn append_blocking(
        &self,
        args: &RegionBuildArgs<'_>,
        manifest: &mut RegionManifest,
        bounds: GeoBbox,
    ) -> Result<(), CliError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let cache = HttpCache::new(args.cache_dir)?;
        for (windows, s) in &self.0 {
            append_layer_blocking(args, manifest, bounds, &cache, windows, s)?;
        }
        Ok(())
    }
}

fn append_layer_blocking(
    args: &RegionBuildArgs<'_>,
    manifest: &mut RegionManifest,
    bounds: GeoBbox,
    cache: &HttpCache,
    windows: &[Window],
    s: &Source,
) -> Result<(), CliError> {
    let images = windows
        .iter()
        .copied()
        .flat_map(Window::tiles)
        .map(|xyz| {
            ground_image_blocking(cache, &s.url, xyz, matches!(s.layer, GroundLayer::Terrain))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let stats = build_ground_blocking(
        s.layer,
        bounds,
        s.levels.clone(),
        s.credit,
        images,
        &args.out_dir.join(s.name),
    )?;
    manifest.artifacts.push(ArtifactRecord {
        kind: s.kind,
        path: s.name.into(),
        size_bytes: stats.size_bytes,
        sha256_hex: stats.sha256_hex,
        ipfs_cid: None,
    });
    manifest.sources.push(SourceProvenance {
        source: s.name.into(),
        license: s.terms.into(),
        reference: s.url.clone(),
        feature_count: stats.tile_count,
    });
    if !manifest.attribution.contains(s.credit) {
        manifest.attribution.push_str(", ");
        manifest.attribution.push_str(s.credit);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
