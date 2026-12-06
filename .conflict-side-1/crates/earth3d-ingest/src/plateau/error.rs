//! Typed failures of the Project PLATEAU source.

use earth3d_core::GeoBbox;
use thiserror::Error;

use crate::error::IngestError;

/// Errors returned while resolving, downloading, or decoding PLATEAU building files.
#[derive(Debug, Error)]
pub enum PlateauError {
    /// The catalogue lists no building file for the requested area, e.g. because it is outside
    /// Japan or in a municipality without a published model.
    #[error(
        "the PLATEAU catalogue lists no building file for bbox {},{},{},{}; PLATEAU covers \
         only Japanese municipalities with a published 3D city model",
        .bbox.min_lon, .bbox.min_lat, .bbox.max_lon, .bbox.max_lat
    )]
    NoCoverage {
        /// Requested WGS84 area.
        bbox: GeoBbox,
    },
    /// The catalogue answered with something other than a file listing.
    #[error("unreadable PLATEAU catalogue listing {url}: {reason}")]
    Catalog {
        /// Listing URL.
        url: String,
        /// What was malformed.
        reason: String,
    },
    /// One building file could not be downloaded or parsed.
    #[error("PLATEAU building file {url} (grid square {mesh_code}): {source}")]
    File {
        /// Standard grid-square code of the file.
        mesh_code: String,
        /// File URL.
        url: String,
        /// Download or CityGML failure.
        #[source]
        source: IngestError,
    },
    /// Catalogue download failure.
    #[error(transparent)]
    Ingest(#[from] IngestError),
}
