//! Build bounded regional elevation and imagery pyramids independently of the
//! building pipeline. Offline publication still requires per-archive grants.

use earth3d_core::{
    ArtifactKind, ArtifactRecord, GeoBbox, RegionManifest, SourceProvenance,
    coverage::imagery::USGS_IMAGERY_ONLY, ground::Window,
};
use earth3d_ingest::{
    HttpCache,
    raster::{TERRARIUM_URL, ground_image_blocking, three_dep},
};
use earth3d_pack::ground::{GroundLayer, build_ground_blocking};
use std::{ops::RangeInclusive, path::Path};
pub(crate) mod earth;
mod standalone;
pub(crate) use standalone::{command, run_blocking};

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
    pyramid(bounds, 8..=13, 8..=15)
}

fn pyramid(
    bounds: GeoBbox,
    terrain: RangeInclusive<u8>,
    imagery: RangeInclusive<u8>,
) -> Result<GroundPlan, CliError> {
    if terrain.is_empty() || imagery.is_empty() || *terrain.end() > 13 || *imagery.end() > 15 {
        return Err(CliError::Arg("invalid ground zoom range".into()));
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
            levels: terrain,
            url,
            credit: TERRAIN_CREDIT,
            terms: "https://github.com/tilezen/joerd/blob/master/docs/attribution.md",
        },
        Source {
            name: "imagery.pmtiles",
            kind: ArtifactKind::ImageryPmtiles,
            layer: GroundLayer::Imagery,
            levels: imagery,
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
        self.write_blocking(
            args.cache_dir,
            args.out_dir,
            args.usgs_3dep,
            manifest,
            bounds,
        )
    }

    fn write_blocking(
        &self,
        cache_dir: &Path,
        out_dir: &Path,
        use_3dep: bool,
        manifest: &mut RegionManifest,
        bounds: GeoBbox,
    ) -> Result<(), CliError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let cache = HttpCache::new(cache_dir)?;
        for (windows, s) in &self.0 {
            append_layer_blocking(out_dir, use_3dep, manifest, bounds, &cache, windows, s)?;
        }
        Ok(())
    }
}

fn append_layer_blocking(
    out_dir: &Path,
    use_3dep: bool,
    manifest: &mut RegionManifest,
    bounds: GeoBbox,
    cache: &HttpCache,
    windows: &[Window],
    s: &Source,
) -> Result<(), CliError> {
    let terrain = matches!(s.layer, GroundLayer::Terrain);
    let mut detail = 0usize;
    let images = windows
        .iter()
        .copied()
        .flat_map(Window::tiles)
        .map(|xyz| {
            if terrain && use_3dep && xyz.0 >= 12 {
                detail = detail.wrapping_add(1);
                three_dep::tile_blocking(xyz)
            } else {
                ground_image_blocking(cache, &s.url, xyz, terrain)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut credit = s.credit.to_owned();
    if detail > 0 {
        credit.push_str(
            ", USGS The National Map 3DEP 1/3 arc-second DEM, resampled to EGM96 at z12–13",
        );
        manifest.sources.push(SourceProvenance {
            source: "usgs-3dep-13".into(),
            license: "https://www.usgs.gov/faqs/are-usgs-reportspublications-copyrighted".into(),
            reference: three_dep::ROOT.into(),
            feature_count: detail,
        });
    }
    store_blocking(out_dir, manifest, bounds, s, images, &credit, detail)
}

fn store_blocking(
    out_dir: &Path,
    manifest: &mut RegionManifest,
    bounds: GeoBbox,
    s: &Source,
    images: Vec<Vec<u8>>,
    credit: &str,
    detail: usize,
) -> Result<(), CliError> {
    let stats = build_ground_blocking(
        s.layer,
        bounds,
        s.levels.clone(),
        credit,
        images,
        &out_dir.join(s.name),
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
        feature_count: stats.tile_count - detail,
    });
    if !manifest.attribution.contains(credit) {
        if !manifest.attribution.is_empty() {
            manifest.attribution.push_str(", ");
        }
        manifest.attribution.push_str(credit);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
