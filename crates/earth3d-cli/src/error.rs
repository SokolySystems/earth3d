//! Typed error enum for `earth3d-cli`.

use std::path::PathBuf;

use thiserror::Error;

/// Unified CLI error type.
#[derive(Debug, Error)]
pub enum CliError {
    /// Invalid CLI arguments or unknown region preset.
    #[error("invalid argument: {0}")]
    Arg(String),
    /// Filesystem I/O failure.
    #[error("I/O failed at {path}: {source}")]
    Io {
        /// File path.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// Invalid authoring asset.
    #[error("cannot read landmark {path}: {source}")]
    Landmark {
        /// Input GLB.
        path: PathBuf,
        /// Parser failure.
        #[source]
        source: gltf::Error,
    },
    /// Ingestion error.
    #[error(transparent)]
    Ingest(#[from] earth3d_ingest::IngestError),
    /// 3DBAG source error.
    #[error(transparent)]
    Bag3d(#[from] earth3d_ingest::Bag3dError),
    /// Project PLATEAU source error.
    #[error(transparent)]
    Plateau(#[from] earth3d_ingest::PlateauError),
    /// Published city-model source error.
    #[error(transparent)]
    CityModel(#[from] earth3d_ingest::CityModelError),
    /// Geometry error.
    #[error(transparent)]
    Geom(#[from] earth3d_geom::GeomError),
    /// Packaging error.
    #[error(transparent)]
    Pack(#[from] earth3d_pack::PackError),
    /// Publishing error.
    #[error(transparent)]
    Publish(#[from] earth3d_publish::PublishError),
    /// Registered city-model layers failed checks against their publishers' services.
    #[error("{failed} city-model check(s) failed in {layers} layer(s); see the FAIL lines above")]
    CityModelCheck {
        /// Failed checks.
        failed: usize,
        /// Layers with at least one failed check.
        layers: usize,
    },
    /// Inspection / validation failure.
    #[error("inspection error: {0}")]
    Inspect(String),
}
