//! Compact JSONL persistence for ingested intermediate datasets.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use earth3d_core::{BuildingRecord, GeoBbox, SourceProvenance};
use serde::{Deserialize, Serialize};

use crate::error::IngestError;

/// Metadata header paired with `buildings.jsonl` in an ingested region workspace.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestedDataset {
    /// Region identifier or slug.
    pub region_id: String,
    /// Bounding box of ingested records.
    pub bbox: GeoBbox,
    /// Upstream source provenance entries.
    pub sources: Vec<SourceProvenance>,
    /// Unified building records.
    pub buildings: Vec<BuildingRecord>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DatasetMeta {
    region_id: String,
    bbox: GeoBbox,
    sources: Vec<SourceProvenance>,
    building_count: usize,
}

/// Saves `dataset` into `dir/meta.json` + `dir/buildings.jsonl`.
///
/// # Errors
///
/// Returns [`IngestError`] on filesystem or JSON serialization failures.
pub fn save_dataset(dir: &Path, dataset: &IngestedDataset) -> Result<(), IngestError> {
    fs::create_dir_all(dir).map_err(|source| IngestError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    let meta = DatasetMeta {
        region_id: dataset.region_id.clone(),
        bbox: dataset.bbox,
        sources: dataset.sources.clone(),
        building_count: dataset.buildings.len(),
    };
    let meta_path = dir.join("meta.json");
    let meta_json = serde_json::to_string_pretty(&meta).map_err(|err| IngestError::Json {
        context: meta_path.display().to_string(),
        reason: err.to_string(),
    })?;
    fs::write(&meta_path, meta_json).map_err(|source| IngestError::Io {
        path: meta_path,
        source,
    })?;

    let records_path = dir.join("buildings.jsonl");
    let file = File::create(&records_path).map_err(|source| IngestError::Io {
        path: records_path.clone(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    for rec in &dataset.buildings {
        serde_json::to_writer(&mut writer, rec).map_err(|err| IngestError::Json {
            context: records_path.display().to_string(),
            reason: err.to_string(),
        })?;
        writer.write_all(b"\n").map_err(|source| IngestError::Io {
            path: records_path.clone(),
            source,
        })?;
    }
    writer.flush().map_err(|source| IngestError::Io {
        path: records_path,
        source,
    })?;
    Ok(())
}

/// Loads `IngestedDataset` from `dir/meta.json` + `dir/buildings.jsonl`.
///
/// # Errors
///
/// Returns [`IngestError`] on missing files or malformed JSON lines.
pub fn load_dataset(dir: &Path) -> Result<IngestedDataset, IngestError> {
    let meta_path = dir.join("meta.json");
    let meta_bytes = fs::read(&meta_path).map_err(|source| IngestError::Io {
        path: meta_path.clone(),
        source,
    })?;
    let meta: DatasetMeta =
        serde_json::from_slice(&meta_bytes).map_err(|err| IngestError::Json {
            context: meta_path.display().to_string(),
            reason: err.to_string(),
        })?;

    let records_path = dir.join("buildings.jsonl");
    let file = File::open(&records_path).map_err(|source| IngestError::Io {
        path: records_path.clone(),
        source,
    })?;
    let reader = BufReader::new(file);
    let mut buildings = Vec::with_capacity(meta.building_count);
    for line_res in reader.lines() {
        let line = line_res.map_err(|source| IngestError::Io {
            path: records_path.clone(),
            source,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec: BuildingRecord =
            serde_json::from_str(trimmed).map_err(|err| IngestError::Json {
                context: records_path.display().to_string(),
                reason: err.to_string(),
            })?;
        buildings.push(rec);
    }
    Ok(IngestedDataset {
        region_id: meta.region_id,
        bbox: meta.bbox,
        sources: meta.sources,
        buildings,
    })
}
