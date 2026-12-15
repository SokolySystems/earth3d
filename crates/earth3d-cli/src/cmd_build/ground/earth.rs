//! A separate, immutable base outside the region subscription index.
use super::{ArtifactKind, CliError, GroundLayer, Source, standalone, store_blocking};
use crate::{parse_u8, req_path};
use clap::{Arg, ArgMatches, Command};
use earth3d_ingest::raster::earth::{Layer, pyramid_blocking};

pub(crate) fn command() -> Command {
    Command::new("build-earth")
        .about("Compile local ETOPO and Blue Marble into a Web Mercator base using GDAL")
        .arg(
            Arg::new("etopo")
                .long("etopo")
                .required(true)
                .help("ETOPO 2022 global 60 arc-second surface GeoTIFF"),
        )
        .arg(
            Arg::new("blue-marble")
                .long("blue-marble")
                .required(true)
                .help("June 2004 unshaded 21600 × 10800 NASA JPEG"),
        )
        .arg(
            Arg::new("natural-earth")
                .long("natural-earth")
                .help("Directory with Natural Earth ne_10m_{land,lakes,glaciated_areas}.zip for a z9 surface mask"),
        )
        .arg(
            Arg::new("modis")
                .long("modis")
                .requires("natural-earth")
                .help("Rolf Simoes 2021 MODIS MCD12Q1 T1 GeoTIFF, CC BY-SA 4.0"),
        )
        .arg(
            Arg::new("max-zoom")
                .long("max-zoom")
                .default_value("6")
                .help("Highest level, 1 through 6"),
        )
        .arg(
            Arg::new("out-dir")
                .long("out-dir")
                .required(true)
                .help("New output directory"),
        )
}

pub(crate) fn run_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let max = parse_u8(m, "max-zoom")?;
    if !(1..=6).contains(&max) {
        return Err(CliError::Arg("base zoom must be 1 through 6".into()));
    }
    let bounds = earth3d_core::tile_bounds(0, 0, 0);
    let out = req_path(m, "out-dir")?;
    let layers = [
        (Layer::Elevation, "etopo", Source {
            name: "terrain.pmtiles",
            kind: ArtifactKind::TerrainPmtiles,
            layer: GroundLayer::Terrain,
            levels: 0..=max,
            url: "https://www.ngdc.noaa.gov/mgg/global/relief/ETOPO2022/data/60s/60s_surface_elev_gtif/ETOPO_2022_v1_60s_N90W180_surface.tif".into(),
            credit: "NOAA NCEI, ETOPO 2022 (doi.org/10.25921/fd45-gt74), 60 arc-second surface, visual relief in EGM96 metres with negative elevations clamped to sea level",
            terms: "https://www.ncei.noaa.gov/products/etopo-global-relief-model",
        }),
        (Layer::Color, "blue-marble", Source {
            name: "imagery.pmtiles",
            kind: ArtifactKind::ImageryPmtiles,
            layer: GroundLayer::Imagery,
            levels: 0..=max,
            url: "https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-base/june/world.200406.3x21600x10800.jpg".into(),
            credit: "NASA Earth Observatory, Blue Marble Next Generation, June 2004, Reto Stöckli",
            terms: "https://www.nasa.gov/nasa-brand-center/images-and-media/",
        })
    ];
    standalone::build_blocking("base-earth".into(), bounds, &out, |dir, manifest| {
        for (layer, arg, source) in layers {
            let file = req_path(m, arg)?;
            let scratch = tempfile::tempdir_in(dir).map_err(|source| CliError::Io {
                path: dir.into(),
                source,
            })?;
            let tiles = pyramid_blocking(&file, scratch.path(), layer, max)?;
            store_blocking(dir, manifest, bounds, &source, tiles, source.credit, 0)?;
        }
        if m.contains_id("natural-earth") {
            let input = req_path(m, "natural-earth")?;
            let tiles = earth3d_ingest::raster::earth::cover::masks_blocking(&input)?;
            let zoom = earth3d_core::ground::COVER_ZOOM;
            let source = Source {
                name: "cover.pmtiles",
                kind: ArtifactKind::CoverPmtiles,
                layer: GroundLayer::Cover,
                levels: zoom..=zoom,
                url: "https://www.naturalearthdata.com/downloads/10m-physical-vectors/".into(),
                credit: "Made with Natural Earth (1:10m land, lakes and glaciated areas)",
                terms: "https://www.naturalearthdata.com/about/terms-of-use/",
            };
            store_blocking(dir, manifest, bounds, &source, tiles, source.credit, 0)?;
            manifest.license = "See per-source terrain, imagery and cover terms".into();
        }
        if m.contains_id("modis") {
            let input = req_path(m, "modis")?;
            let scratch = tempfile::tempdir_in(dir).map_err(|source| CliError::Io {
                path: dir.into(),
                source,
            })?;
            let tiles =
                earth3d_ingest::raster::earth::igbp::tiles_blocking(&input, scratch.path())?;
            let zoom = earth3d_core::ground::igbp::ZOOM;
            let source = Source {
                name: "igbp.pmtiles",
                kind: ArtifactKind::IgbpPmtiles,
                layer: GroundLayer::Igbp,
                levels: zoom..=zoom,
                url: "https://doi.org/10.5281/zenodo.8367523".into(),
                credit: "MODIS MCD12Q1 Global Mosaics, Rolf Simoes (doi.org/10.5281/zenodo.8367523), 2021 T1 resampled to Web Mercator, CC BY-SA 4.0 (creativecommons.org/licenses/by-sa/4.0/)",
                terms: "CC-BY-SA-4.0",
            };
            store_blocking(dir, manifest, bounds, &source, tiles, source.credit, 0)?;
        }
        Ok(())
    })
}
