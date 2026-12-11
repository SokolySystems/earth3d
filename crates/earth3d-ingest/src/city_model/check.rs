//! Checks a registered city-model layer against its publisher's live service: what the
//! registry's offline tests cannot see and a region build would otherwise be the first to
//! find. Each check reads the service through the code a build reads it with, on one path
//! from the root tile to a leaf, so a whole check costs the publisher a handful of requests.

pub(super) mod format;
pub(super) mod rules;
mod scene;

use earth3d_core::{
    CityModelDelivery, CityModelFormat, CityModelLayer, CityModelRole, CityModelSource,
};

use self::format::tile_format;
use self::rules::{cors_allows, judge_coverage, judge_height, terrain_offset, viewer_reads};
use super::convert::{ConvertContext, convert_tile};
use super::error::{CityModelError, reset_dir};
use super::plan::{PlannedTile, TilesetPlan, plan_descent, root_summary};
use super::survey::{ground_height, is_model, tile_vertices};
use super::untextured::FeatureChoice;
use crate::error::IngestError;
use crate::http_cache::HttpCache;
use crate::raster::TerrariumDemSampler;

/// How one check of a layer came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    /// The service is what the registry entry needs it to be.
    Pass,
    /// The entry or the service has to change before a region can use the layer.
    Fail,
    /// The facts gathered do not decide the question either way.
    NotJudged,
    /// Not run, because an earlier check that feeds it failed.
    Skipped,
}

/// One check of a layer and what it found.
#[derive(Clone, Debug)]
pub struct CheckLine {
    /// Short name of the check.
    pub name: &'static str,
    /// Outcome.
    pub status: CheckStatus,
    /// What was found and, for a failure, what to change.
    pub detail: String,
}

/// Every check run on one layer, in the order run.
#[derive(Clone, Debug, Default)]
pub struct LayerCheck {
    /// Check results.
    pub lines: Vec<CheckLine>,
}

impl LayerCheck {
    /// Number of failed checks.
    #[must_use]
    pub fn failures(&self) -> usize {
        self.lines
            .iter()
            .filter(|line| line.status == CheckStatus::Fail)
            .count()
    }

    fn push(&mut self, name: &'static str, status: CheckStatus, detail: impl Into<String>) {
        self.lines.push(CheckLine {
            name,
            status,
            detail: detail.into(),
        });
    }
}

/// Origin sent to ask a publisher whom it lets read its tiles: a reserved documentation
/// domain, so a pass means any site may read them, not this project's in particular.
pub const CHECK_ORIGIN: &str = "https://example.org";

/// Zoom of the sea-level terrain tile a mesh's ground is compared with.
const TERRAIN_ZOOM: u8 = 12;

/// What a check asks of the network besides cached downloads.
pub(super) struct Probes<'a> {
    pub cache: &'a HttpCache,
    /// The `Access-Control-Allow-Origin` a URL answers a request from [`CHECK_ORIGIN`] with.
    pub allow_origin: &'a dyn Fn(&str) -> Result<Option<String>, IngestError>,
    /// Sea-level terrain height at `(lon°, lat°)`.
    pub terrain_m: &'a dyn Fn(f64, f64) -> Option<f64>,
}

/// Checks `layer` of `source` against the publisher's service. Documents and tiles are read
/// through `cache`, so a response already in it is not asked for again.
#[must_use]
pub fn check_city_model_layer(
    cache: &HttpCache,
    source: &CityModelSource,
    layer: &CityModelLayer,
) -> LayerCheck {
    let terrain = TerrariumDemSampler::new(cache.clone(), TERRAIN_ZOOM);
    check_layer(
        &Probes {
            cache,
            allow_origin: &|url| {
                cache.response_header(url, ("Origin", CHECK_ORIGIN), "Access-Control-Allow-Origin")
            },
            terrain_m: &|lon, lat| terrain.sample_elevation_m(lon, lat).map(f64::from),
        },
        source,
        layer,
    )
}

/// The deepest tile with a model on a planned path, and how many tiles lie above it.
fn leaf_of(root: &PlannedTile) -> Option<(&PlannedTile, usize)> {
    let (mut found, mut tile, mut depth) = (None, root, 0_usize);
    loop {
        if is_model(tile) {
            found = Some((tile, depth));
        }
        match tile.children.first() {
            Some(child) => tile = child,
            None => return found,
        }
        depth = depth.wrapping_add(1);
    }
}

pub(super) fn check_layer(
    probes: &Probes<'_>,
    source: &CityModelSource,
    layer: &CityModelLayer,
) -> LayerCheck {
    if layer.format == CityModelFormat::I3s {
        return scene::check_scene_layer(probes, source, layer);
    }
    let mut out = LayerCheck::default();
    let url = layer.tileset_url;
    // Browsers read the publisher's server for an upstream layer always, and for a rehosted
    // one until its copy is whole; only the first cannot do without it.
    let upstream = layer.delivery != CityModelDelivery::Mirror;
    let cors_required = layer.delivery == CityModelDelivery::Upstream;
    let converted = layer.delivery == CityModelDelivery::Mirror;
    let mesh = layer.role == CityModelRole::Mesh;
    let root = match root_summary(probes.cache, url) {
        Ok(root) => root,
        Err(err) => {
            out.push("tileset", CheckStatus::Fail, err.to_string());
            let mut rest = vec!["coverage", "content"];
            if upstream {
                rest.insert(0, "cors");
            }
            if mesh {
                rest.push("height");
            }
            for name in rest {
                out.push(name, CheckStatus::Skipped, "the root tileset was not read");
            }
            return out;
        }
    };
    let centre = root.extent.center();
    let plan = plan_descent(probes.cache, url, (centre.lon, centre.lat), converted);
    let leaf = plan.as_ref().ok().and_then(|plan| leaf_of(&plan.root));
    let (status, detail) = tileset_verdict(root.version.as_deref(), &plan, leaf);
    out.push("tileset", status, detail);
    if upstream {
        out.lines
            .push(cors_line(probes, cors_required, "root tileset", url));
    }
    let coverage = judge_coverage(source.coverage, &root.extent);

    let (Ok(plan), Some((leaf, _))) = (&plan, leaf) else {
        let why = "no leaf tile was reached";
        if upstream {
            out.push("cors", CheckStatus::Skipped, why);
        }
        out.push("coverage", coverage.0, coverage.1);
        out.push("content", CheckStatus::Skipped, why);
        if mesh {
            out.push("height", CheckStatus::Skipped, why);
        }
        return out;
    };
    let leaf_url = leaf.content_url.as_deref().unwrap_or_default();
    if upstream {
        out.lines
            .push(cors_line(probes, cors_required, "leaf tile", leaf_url));
    }
    out.push("coverage", coverage.0, coverage.1);
    out.lines
        .push(content_line(probes.cache, source, layer, leaf_url));
    if mesh {
        out.lines.push(height_line(probes, source, plan, leaf));
    }
    out
}

fn tileset_verdict(
    version: Option<&str>,
    plan: &Result<TilesetPlan, CityModelError>,
    leaf: Option<(&PlannedTile, usize)>,
) -> (CheckStatus, String) {
    let version = version.unwrap_or("unstated");
    match (plan, leaf) {
        (Err(err), _) => (
            CheckStatus::Fail,
            format!("the root document reads, but the walk to a leaf failed: {err}"),
        ),
        (Ok(_), None) => (
            CheckStatus::Fail,
            "the root document reads, but no tile with a model was found walking toward the \
             root tile's centre; the build's planner reads explicit tile trees with `content` \
             and `children`"
                .to_string(),
        ),
        (Ok(_), Some((leaf, depth))) => (
            CheckStatus::Pass,
            format!(
                "asset.version {version} (reported, not enforced); the build's planner read \
                 the root and one path to a leaf {depth} tiles down, {}; tiles off that path \
                 were not read",
                leaf.content_url.as_deref().unwrap_or_default()
            ),
        ),
    }
}

fn cors_line(probes: &Probes<'_>, required: bool, what: &str, url: &str) -> CheckLine {
    let (status, detail) = match (probes.allow_origin)(url) {
        Err(err) => (CheckStatus::Fail, format!("{what}: {err}")),
        Ok(header) if cors_allows(header.as_deref(), CHECK_ORIGIN) => (
            CheckStatus::Pass,
            format!(
                "{what} answers Origin {CHECK_ORIGIN} with Access-Control-Allow-Origin: {}",
                header.unwrap_or_default()
            ),
        ),
        Ok(header) => (
            CheckStatus::Fail,
            format!(
                "{what} {url} answers Origin {CHECK_ORIGIN} with {}; a browser on another site \
                 cannot read it, so the layer cannot be `Upstream`: ask the publisher to allow \
                 any origin, or register the layer as `Rehost` if its licence allows \
                 redistribution, or as `Mirror` if its tiles convert",
                header.map_or(
                    "no Access-Control-Allow-Origin".to_string(),
                    |value| format!("Access-Control-Allow-Origin: {value}")
                )
            ),
        ),
    };
    let (status, detail) = match status {
        CheckStatus::Fail if !required => (
            CheckStatus::NotJudged,
            format!(
                "{detail}. A `Rehost` layer does without it once copied; until then its \
                 regions show nothing of it"
            ),
        ),
        other => (other, detail),
    };
    CheckLine {
        name: "cors",
        status,
        detail,
    }
}

/// Runs the mirror's converter on the tile at `url`, in a directory of its own inside the
/// cache that is gone again afterwards.
fn mirror_converts(
    cache: &HttpCache,
    source: &CityModelSource,
    url: &str,
) -> Result<String, CityModelError> {
    let dir = cache.root().join("city-model-check");
    reset_dir(&dir)?;
    let ctx = ConvertContext {
        cache,
        layer_dir: &dir,
        copyright: source.attribution,
        choice: &FeatureChoice::default(),
        i3s: None,
    };
    let converted = convert_tile(&ctx, url, "tiles/leaf.glb", false);
    std::fs::remove_dir_all(&dir).ok();
    match converted? {
        Some(tile) => Ok(format!(
            "the mirror converts it ({} features, {} bytes of glTF 2.0)",
            tile.features,
            tile.glb.len()
        )),
        None => Err(CityModelError::Unsupported {
            url: url.to_string(),
            feature: "a tile with nothing that has a glTF form".to_string(),
        }),
    }
}

fn content_line(
    cache: &HttpCache,
    source: &CityModelSource,
    layer: &CityModelLayer,
    url: &str,
) -> CheckLine {
    let described = cache
        .get_bytes(url)
        .map_err(CityModelError::from)
        .and_then(|bytes| tile_format(&bytes, url));
    let (status, detail) = match described {
        Err(err) => (CheckStatus::Fail, err.to_string()),
        Ok(format) => {
            let handled = match layer.delivery {
                CityModelDelivery::Mirror => {
                    mirror_converts(cache, source, url).map_err(|err| err.to_string())
                }
                CityModelDelivery::Upstream | CityModelDelivery::Rehost => {
                    viewer_reads(&format).map(|()| "the viewer reads it".to_string())
                }
            };
            match handled {
                Ok(how) => (CheckStatus::Pass, format!("{}; {how}", format.describe())),
                Err(why) => (CheckStatus::Fail, format!("{}; {why}", format.describe())),
            }
        }
    };
    CheckLine {
        name: "content",
        status,
        detail,
    }
}

fn height_line(
    probes: &Probes<'_>,
    source: &CityModelSource,
    plan: &TilesetPlan,
    leaf: &PlannedTile,
) -> CheckLine {
    let (status, detail) = match ground_height(probes.cache, leaf, plan.up_axis) {
        Err(err) => (CheckStatus::Fail, err.to_string()),
        Ok(None) => (
            CheckStatus::Fail,
            "the build's height survey reads no vertex of the leaf tile, so a region would \
             record the mesh's ground as unknown and leave its camera presets at height 0"
                .to_string(),
        ),
        Ok(Some(ground_m)) => {
            // The tile is in the cache and its vertices were read a moment ago.
            let vertices = tile_vertices(probes.cache, leaf, plan.up_axis).unwrap_or_default();
            judge_height(
                source.height_reference,
                ground_m,
                terrain_offset(&vertices, probes.terrain_m),
            )
        }
    };
    CheckLine {
        name: "height",
        status,
        detail,
    }
}
