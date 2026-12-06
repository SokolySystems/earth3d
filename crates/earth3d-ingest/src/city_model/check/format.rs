//! What a published tile is: its container and the glTF flavour of the models inside, as far
//! as a viewer or the mirror has to know before trying to read it.

use serde_json::Value;

use crate::city_model::container::{InstancedGltf, unwrap_tile};
use crate::city_model::error::CityModelError;
use crate::city_model::glb::Gltf;
use crate::city_model::legacy_gltf::LegacyGltf;

/// Outer format of a tile payload, from its magic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::city_model) enum Container {
    /// Batched 3D model.
    B3dm,
    /// Instanced 3D model.
    I3dm,
    /// Composite of other tiles.
    Cmpt,
    /// A bare binary glTF.
    Glb,
    /// Anything else, by its magic as text.
    Other(String),
}

impl Container {
    fn of(bytes: &[u8]) -> Self {
        match bytes.get(..4) {
            Some(b"b3dm") => Self::B3dm,
            Some(b"i3dm") => Self::I3dm,
            Some(b"cmpt") => Self::Cmpt,
            Some(b"glTF") => Self::Glb,
            Some(magic) => Self::Other(String::from_utf8_lossy(magic).escape_default().to_string()),
            None => Self::Other("fewer than four bytes".to_string()),
        }
    }

    /// Name of the container as publishers write it.
    pub(in crate::city_model) fn name(&self) -> &str {
        match self {
            Self::B3dm => "b3dm",
            Self::I3dm => "i3dm",
            Self::Cmpt => "cmpt",
            Self::Glb => "glb",
            Self::Other(magic) => magic,
        }
    }
}

/// The glTF flavour of one model inside a tile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::city_model) struct ModelFormat {
    /// Binary glTF container version.
    pub version: u32,
    /// `extensionsUsed`.
    pub used: Vec<String>,
    /// `extensionsRequired`.
    pub required: Vec<String>,
}

/// Container and models of one tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::city_model) struct TileFormat {
    pub container: Container,
    /// Models held in the tile, composites unwrapped.
    pub models: Vec<ModelFormat>,
    /// Instanced models the tile names by URI instead of holding.
    pub external_models: usize,
    /// Inner payloads that are not glTF models (vector, point cloud).
    pub other_payloads: usize,
}

fn names(json: &Value, key: &str) -> Vec<String> {
    json.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect()
}

fn model_format(glb: &[u8], url: &str) -> Result<ModelFormat, CityModelError> {
    let version = glb
        .get(4..8)
        .and_then(|raw| <[u8; 4]>::try_from(raw).ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| CityModelError::content(url, "truncated glTF header"))?;
    Ok(match version {
        1 => ModelFormat {
            version,
            used: LegacyGltf::parse(glb, url)?.extensions_used(),
            required: Vec::new(),
        },
        2 => {
            let gltf = Gltf::parse(glb, url)?;
            ModelFormat {
                version,
                used: names(&gltf.json, "extensionsUsed"),
                required: names(&gltf.json, "extensionsRequired"),
            }
        }
        _ => ModelFormat {
            version,
            ..ModelFormat::default()
        },
    })
}

/// Reads the format of the tile payload `bytes` fetched from `url`.
///
/// # Errors
///
/// [`CityModelError`] when the payload is not the container its magic claims, or a model in
/// it is not the glTF its header claims.
pub(in crate::city_model) fn tile_format(
    bytes: &[u8],
    url: &str,
) -> Result<TileFormat, CityModelError> {
    let container = Container::of(bytes);
    if container == Container::Glb {
        return Ok(TileFormat {
            container,
            models: vec![model_format(bytes, url)?],
            external_models: 0,
            other_payloads: 0,
        });
    }
    let payloads = unwrap_tile(bytes, url)?;
    let mut models = Vec::new();
    let mut external_models = 0_usize;
    for model in &payloads.batched {
        models.push(model_format(model.glb, url)?);
    }
    for model in &payloads.instanced {
        match &model.model {
            InstancedGltf::Embedded(glb) => models.push(model_format(glb, url)?),
            InstancedGltf::Uri(_) => external_models = external_models.wrapping_add(1),
        }
    }
    Ok(TileFormat {
        container,
        models,
        external_models,
        other_payloads: payloads.skipped,
    })
}

/// Compression a viewer needs a decoder for, by the extension that declares it.
const DECODED: [(&str, &str); 3] = [
    ("KHR_draco_mesh_compression", "Draco geometry"),
    ("KHR_texture_basisu", "KTX2 textures"),
    ("EXT_meshopt_compression", "meshopt geometry"),
];

impl TileFormat {
    /// One line for a contributor: container, glTF versions, compression and extensions.
    pub(in crate::city_model) fn describe(&self) -> String {
        let mut versions: Vec<u32> = self.models.iter().map(|m| m.version).collect();
        versions.sort_unstable();
        versions.dedup();
        let all = |pick: fn(&ModelFormat) -> &Vec<String>| {
            let mut out: Vec<&str> = self
                .models
                .iter()
                .flat_map(|m| pick(m).iter().map(String::as_str))
                .collect();
            out.sort_unstable();
            out.dedup();
            out
        };
        let (used, required) = (all(|m| &m.used), all(|m| &m.required));
        let mut parts = vec![self.container.name().to_string()];
        parts.extend(versions.iter().map(|v| format!("glTF {v}.0")));
        parts.extend(
            DECODED
                .iter()
                .filter(|(extension, _)| used.contains(extension))
                .map(|(_, what)| (*what).to_string()),
        );
        if self.external_models > 0 {
            parts.push(format!("{} model(s) by URI", self.external_models));
        }
        if self.other_payloads > 0 {
            parts.push(format!("{} non-glTF payload(s)", self.other_payloads));
        }
        let list = |names: &[&str]| match names {
            [] => "none".to_string(),
            names => names.join(" "),
        };
        format!(
            "{}; extensionsUsed: {}; extensionsRequired: {}",
            parts.join(", "),
            list(&used),
            list(&required)
        )
    }
}
