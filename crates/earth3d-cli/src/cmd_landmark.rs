//! Compile a local pair of authored LODs to a relocatable 3D Tiles layer.

mod import;
#[cfg(test)]
mod tests;

use std::fs;
use std::io::Read;
use std::path::Path;

use clap::{Arg, ArgMatches, Command};
use earth3d_core::enu_to_ecef_matrix;
use earth3d_pack::glb::encode_landmark_glb;
use glam::Vec3;
use serde_json::json;

use crate::{CliError, opt_str, req_path};
use import::Model;

pub(crate) fn command() -> Command {
    let required = |name: &'static str| Arg::new(name).long(name).required(true);
    Command::new("pack-landmark")
        .about("Batch two indexed, opaque, flat-colour GLBs in local Y-up metres")
        .arg(
            required("origin")
                .allow_hyphen_values(true)
                .value_name("LON,LAT,HEIGHT_M"),
        )
        .arg(required("error-m").help("Conservative coarse geometric error in metres"))
        .arg(
            Arg::new("instances")
                .long("instances")
                .action(clap::ArgAction::SetTrue)
                .help("Use EXT_mesh_gpu_instancing for repeated parts (up to 64 prototypes)"),
        )
        .arg(
            Arg::new("night-palette")
                .long("night-palette")
                .value_name("JSON")
                .help("1–8 unique [base, emission] pairs of linear RGB8 triples, up to 1024 bytes"),
        )
        .arg(required("coarse").value_name("GLB"))
        .arg(required("fine").value_name("GLB"))
        .arg(required("out-dir").help("New directory for tileset.json and both GLBs"))
}

fn load_blocking(path: &Path, instances: bool) -> Result<Model, CliError> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|source| CliError::Io {
            path: path.into(),
            source,
        })?;
    if bytes.len() as u64 > LIMIT {
        return Err(CliError::Arg(format!("{} exceeds 32 MiB", path.display())));
    }
    import::parse(path, &bytes, instances)
}

fn bounds(model: &Model) -> (Vec3, Vec3) {
    model
        .mesh
        .positions
        .iter()
        .map(|&p| Vec3::from_array(p))
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p), hi.max(p))
        })
}

fn sphere(coarse: &Model, fine: &Model, error: f64) -> Result<[f32; 4], CliError> {
    let (lo, hi) = bounds(coarse);
    let (min, max) = bounds(fine);
    if coarse.index_count >= fine.index_count
        || (lo - min).abs().max((hi - max).abs()).max_element() as f64 > error
    {
        return Err(CliError::Arg(
            "expected a simpler coarse mesh aligned within --error-m of fine extents".into(),
        ));
    }
    let center = (lo.min(min) + hi.max(max)) * 0.5;
    // Cover both representations and allow one quantization step on each axis.
    let extent = (hi.max(max) - lo.min(min)).max_element();
    let radius = coarse
        .mesh
        .positions
        .iter()
        .chain(&fine.mesh.positions)
        .map(|&p| Vec3::from_array(p).distance(center))
        .fold(0.0, f32::max)
        + 2.0 * extent / 32767.0;
    if radius <= 0.0 {
        return Err(CliError::Arg("degenerate landmark".into()));
    }
    Ok([center.x, -center.z, center.y, radius])
}

fn encode(model: Model) -> Result<Vec<u8>, CliError> {
    if !model.parts.is_empty() {
        let parts = model.parts.into_values().collect::<Vec<_>>();
        return Ok(earth3d_ingest::city_model::instance_landmark(&parts)?);
    }
    let surface = model
        .surface
        .ok_or_else(|| CliError::Arg("missing surface".into()))?;
    Ok(encode_landmark_glb(&model.mesh, surface)?)
}

fn save_blocking(directory: &Path, files: [(&str, Vec<u8>); 3]) -> Result<(), CliError> {
    fs::create_dir(directory).map_err(|source| CliError::Io {
        path: directory.into(),
        source,
    })?;
    let mut created = Vec::new();
    for (name, bytes) in files {
        use std::io::Write;
        let path = directory.join(name);
        let result = fs::File::create_new(&path).and_then(|mut f| {
            created.push(path.clone());
            f.write_all(&bytes)
        });
        if let Err(source) = result {
            for file in created {
                fs::remove_file(file).ok();
            }
            fs::remove_dir(directory).ok();
            return Err(CliError::Io { path, source });
        }
    }
    Ok(())
}

fn night_palette(input: &str) -> Result<Vec<[[u8; 3]; 2]>, CliError> {
    let invalid = || {
        CliError::Arg(
            "expected 1–8 unique linear RGB8 keys in --night-palette, e.g. [[[5,23,43],[247,146,38]]]"
                .into(),
        )
    };
    if input.len() > 1024 {
        return Err(invalid());
    }
    let pairs: Vec<[[u8; 3]; 2]> = serde_json::from_str(input).map_err(|_| invalid())?;
    let mut seen = std::collections::BTreeSet::new();
    if !(1..=8).contains(&pairs.len()) || !pairs.iter().all(|[base, _]| seen.insert(*base)) {
        return Err(invalid());
    }
    Ok(pairs)
}

pub(crate) fn run_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let origin = opt_str(m, "origin")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_default();
    let &[lon, lat, height] = origin.as_slice() else {
        return Err(CliError::Arg("expected --origin lon,lat,height_m".into()));
    };
    if !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) || !height.is_finite() {
        return Err(CliError::Arg("invalid WGS84 origin".into()));
    }
    let error = opt_str(m, "error-m")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|e| e.is_finite() && *e > 0.0)
        .ok_or_else(|| CliError::Arg("expected positive finite --error-m".into()))?;
    let palette = opt_str(m, "night-palette").map(night_palette).transpose()?;
    let instances = m.get_flag("instances");
    let coarse = load_blocking(&req_path(m, "coarse")?, instances)?;
    let fine = load_blocking(&req_path(m, "fine")?, instances)?;
    let volume = json!({"sphere":sphere(&coarse,&fine,error)?});
    let mut root = serde_json::Map::new();
    root.insert(
        "transform".into(),
        json!(enu_to_ecef_matrix(lon, lat, height)),
    );
    root.insert("boundingVolume".into(), volume.clone());
    root.insert("geometricError".into(), json!(error));
    root.insert("refine".into(), json!("REPLACE"));
    root.insert("content".into(), json!({"uri":"coarse.glb"}));
    root.insert(
        "children".into(),
        json!([{"boundingVolume":volume,"geometricError":0,"content":{"uri":"fine.glb"}}]),
    );
    if let Some(pairs) = palette {
        root.insert("extras".into(), json!({"earth3d_night_palette":pairs}));
    }
    let tileset = json!({
        "asset":{"version":"1.1","gltfUpAxis":"Y"},
        "geometricError":error,
        "root":root
    });
    save_blocking(
        &req_path(m, "out-dir")?,
        [
            ("coarse.glb", encode(coarse)?),
            ("fine.glb", encode(fine)?),
            ("tileset.json", tileset.to_string().into_bytes()),
        ],
    )
}

pub(crate) fn register() -> Command {
    let required = |name: &'static str| Arg::new(name).long(name).required(true);
    Command::new("register-landmark")
        .about(
            "Record dist/landmarks/<id> from pack-landmark --instances for offline policy review",
        )
        .arg(required("dist"))
        .arg(required("id"))
        .arg(required("license"))
        .arg(required("credit"))
        .arg(required("reference"))
}

pub(crate) fn register_blocking(m: &ArgMatches) -> Result<(), CliError> {
    let sha = earth3d_publish::download::release::register_landmark_blocking(
        &req_path(m, "dist")?,
        opt_str(m, "id").unwrap_or_default(),
        opt_str(m, "license").unwrap_or_default(),
        opt_str(m, "reference").unwrap_or_default(),
        opt_str(m, "credit").unwrap_or_default(),
    )?;
    crate::cmd_release::output_blocking(&json!({"manifest_sha256":sha}))
}
