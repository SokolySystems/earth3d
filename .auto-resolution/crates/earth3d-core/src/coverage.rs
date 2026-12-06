//! Global open 3D data readiness taxonomy and regional rollout catalog (`no_std` + `alloc`).

pub mod city_model;
pub mod imagery;

use serde::{Deserialize, Serialize};

use crate::building::GeoBbox;

pub use imagery::{IMAGERY_SOURCES, ImageryScope, ImagerySource, imagery_sources_for_bbox};

/// Open-data photorealistic 3D readiness level for a city or corridor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessLevel {
    /// `L0`: Sparse footprints or no municipal heights; requires ML/satellite height inference.
    L0SparseUnverified,
    /// `L1`: Global Overture Maps / OSM footprints + Terrarium DEM + satellite basemap.
    L1GlobalBaseline,
    /// `L2`: High-resolution regional/national orthophotos + municipal heights (2.5D + aerial roofs).
    L2RegionalHighRes,
    /// `L3`: Open municipal CityGML / CityJSON LoD2 + LiDAR point clouds ready for ingestion.
    L3OpenLod2Ready,
    /// `L4`: Verified end-to-end LoD2 + bridges + high-res orthophotos + live showcase deployed.
    L4PhotorealLod2,
}

impl ReadinessLevel {
    /// Numeric readiness tier (`0..=4`).
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::L0SparseUnverified => 0,
            Self::L1GlobalBaseline => 1,
            Self::L2RegionalHighRes => 2,
            Self::L3OpenLod2Ready => 3,
            Self::L4PhotorealLod2 => 4,
        }
    }

    /// Short display badge label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::L0SparseUnverified => "L0 · Sparse / ML Needed",
            Self::L1GlobalBaseline => "L1 · Global Overture Baseline",
            Self::L2RegionalHighRes => "L2 · Regional High-Res + Aerial",
            Self::L3OpenLod2Ready => "L3 · Open Municipal LoD2 Ready",
            Self::L4PhotorealLod2 => "L4 · Live Photorealistic LoD2",
        }
    }

    /// Hex color for coverage map styling.
    #[must_use]
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::L0SparseUnverified => "#64748b",
            Self::L1GlobalBaseline => "#eab308",
            Self::L2RegionalHighRes => "#38bdf8",
            Self::L3OpenLod2Ready => "#22c55e",
            Self::L4PhotorealLod2 => "#a855f7",
        }
    }

    /// Concise capability summary for docs and CLI inspection.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::L0SparseUnverified => "Sparse OSM/Overture coverage; height inference needed.",
            Self::L1GlobalBaseline => "Overture GeoParquet + Terrarium DEM + satellite roofs.",
            Self::L2RegionalHighRes => "Regional orthophotos + municipal 2.5D heights / parts.",
            Self::L3OpenLod2Ready => "CityGML/CityJSON LoD2 roofs + LiDAR point clouds.",
            Self::L4PhotorealLod2 => "Compiled LoD2, 3D bridges, orthophotos & live viewer.",
        }
    }
}

/// Coverage catalog entry tracking regional open data sources and readiness tier.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct CoverageRegion {
    /// CLI region slug usable with `--region <id>`.
    pub id: &'static str,
    /// City or metro name.
    pub name: &'static str,
    /// ISO / country name.
    pub country: &'static str,
    /// Continent grouping.
    pub continent: &'static str,
    /// Geographic bounding box for builds.
    pub bbox: GeoBbox,
    /// Marker center `[lon, lat]`.
    pub center: [f64; 2],
    /// Current data readiness level.
    pub level: ReadinessLevel,
    /// Primary open 3D building sources.
    pub building_sources: &'static str,
    /// Open aerial orthophoto / satellite source.
    pub aerial_source: &'static str,
    /// Bridge / transport overlay source.
    pub bridge_source: &'static str,
    /// Data license summary.
    pub license: &'static str,
    /// Current pipeline verification status.
    pub status: &'static str,
}

/// Global open 3D data readiness catalog spanning `L0`..`L4`.
pub const GLOBAL_COVERAGE_CATALOG: &[CoverageRegion] = &[
    CoverageRegion {
        id: "nyc-manhattan",
        name: "Whole Manhattan & 7 Bridges",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -74.028,
            min_lat: 40.692,
            max_lon: -73.908,
            max_lat: 40.880,
        },
        center: [-73.968, 40.786],
        level: ReadinessLevel::L4PhotorealLod2,
        building_sources: "NYC CityGML DA12-DA14 LoD2 + Overture + NYC 5zhs-2jue + Overture Canopy",
        aerial_source: "NYC OTI 2024 6-in Orthophotos + USGS ImageryOnly + Terrarium DEM",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "NYC Open Data + ODbL-1.0 + CC0",
        status: "Live Deployed",
    },
    CoverageRegion {
        id: "nyc-lower",
        name: "Lower Manhattan & Bridges",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -74.022,
            min_lat: 40.698,
            max_lon: -73.988,
            max_lat: 40.730,
        },
        center: [-74.006, 40.713],
        level: ReadinessLevel::L4PhotorealLod2,
        building_sources: "NYC CityGML DA_WISE_GML LoD2 + Overture + NYC 5zhs-2jue",
        aerial_source: "NYC OTI 2024 6-in Orthophotos + USGS NAIP",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "NYC Open Data + ODbL-1.0 + CC0",
        status: "Live Deployed",
    },
    CoverageRegion {
        id: "nyc-harbor",
        name: "NYC Harbor, Midtown & Hoboken",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -74.048,
            min_lat: 40.696,
            max_lon: -73.952,
            max_lat: 40.772,
        },
        center: [-73.990, 40.745],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + NYC Open Data 5zhs-2jue",
        aerial_source: "NYC OTI 2024 6-in + USGS ImageryOnly",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0 + NYC Open Data + CC0",
        status: "Live Deployed",
    },
    CoverageRegion {
        id: "nl-amsterdam",
        name: "Amsterdam (3D BAG)",
        country: "Netherlands",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: 4.865,
            min_lat: 52.350,
            max_lon: 4.930,
            max_lat: 52.390,
        },
        center: [4.895, 52.370],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "3D BAG CityJSON LoD2.2 (TU Delft) + Overture",
        aerial_source: "PDOK Luchtfoto 8cm Beeldmateriaal",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "CC-BY-4.0 + ODbL-1.0",
        status: "CityJSON Ready",
    },
    CoverageRegion {
        id: "jp-tokyo",
        name: "Tokyo Chiyoda & Minato (PLATEAU)",
        country: "Japan",
        continent: "Asia",
        bbox: GeoBbox {
            min_lon: 139.735,
            min_lat: 35.625,
            max_lon: 139.785,
            max_lat: 35.690,
        },
        center: [139.760, 35.660],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "MLIT Project PLATEAU CityGML LoD2 + Overture",
        aerial_source: "GSI Seamless Ortho Photo + SENTINEL-2",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "CC-BY-4.0 / MLIT Open + ODbL-1.0",
        status: "CityGML Ready",
    },
    CoverageRegion {
        id: "ch-zurich",
        name: "Zurich (SwissBUILDINGS3D)",
        country: "Switzerland",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: 8.510,
            min_lat: 47.355,
            max_lon: 8.565,
            max_lat: 47.395,
        },
        center: [8.541, 47.376],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "swisstopo swissBUILDINGS3D 3.0 CityGML + Overture",
        aerial_source: "swisstopo SWISSIMAGE 10cm",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "swisstopo Open Data + ODbL-1.0",
        status: "CityGML Ready",
    },
    CoverageRegion {
        id: "de-berlin",
        name: "Berlin Mitte (FIS-Broker LoD2)",
        country: "Germany",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: 13.350,
            min_lat: 52.500,
            max_lon: 13.430,
            max_lat: 52.535,
        },
        center: [13.388, 52.518],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "Berlin Geoportal LoD2 CityGML + Overture",
        aerial_source: "Berlin DOP20 RGBI TrueOrtho",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "dl-de/by-2-0 + ODbL-1.0",
        status: "CityGML Ready",
    },
    CoverageRegion {
        id: "fi-helsinki",
        name: "Helsinki Harbor (Kalasatama LoD2)",
        country: "Finland",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: 24.915,
            min_lat: 60.155,
            max_lon: 24.990,
            max_lat: 60.195,
        },
        center: [24.945, 60.172],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "Helsinki 3D+ CityGML / CityJSON LoD2 + Overture",
        aerial_source: "MML Ortophoto + Helsinki TrueOrtho",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "CC-BY-4.0 + ODbL-1.0",
        status: "LoD2 Adapter",
    },
    CoverageRegion {
        id: "fr-paris",
        name: "Paris Central (IGN BD TOPO)",
        country: "France",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: 2.310,
            min_lat: 48.842,
            max_lon: 2.375,
            max_lat: 48.875,
        },
        center: [2.342, 48.858],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "IGN BD TOPO + LiDAR HD roofer + Overture",
        aerial_source: "IGN BD ORTHO 20cm",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "Etalab Open License 2.0 + ODbL-1.0",
        status: "Roofer Ready",
    },
    CoverageRegion {
        id: "ca-montreal",
        name: "Montreal Downtown (CityGML LoD2)",
        country: "Canada",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -73.595,
            min_lat: 45.490,
            max_lon: -73.545,
            max_lat: 45.525,
        },
        center: [-73.567, 45.505],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "Ville de Montreal 3D CityGML + Overture",
        aerial_source: "NRCan / Quebec Ortho",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "CC-BY-4.0 + ODbL-1.0",
        status: "CityGML Ready",
    },
    CoverageRegion {
        id: "sg-singapore",
        name: "Singapore Marina Bay",
        country: "Singapore",
        continent: "Asia",
        bbox: GeoBbox {
            min_lon: 103.840,
            min_lat: 1.270,
            max_lon: 103.875,
            max_lat: 1.300,
        },
        center: [103.856, 1.284],
        level: ReadinessLevel::L3OpenLod2Ready,
        building_sources: "Overture Maps + OSM 3D parts",
        aerial_source: "OneMap / Sentinel-2 + SLA",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0 + SG Open Data",
        status: "Intake Planned",
    },
    CoverageRegion {
        id: "us-sf",
        name: "San Francisco & Golden Gate",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -122.490,
            min_lat: 37.780,
            max_lon: -122.385,
            max_lat: 37.835,
        },
        center: [-122.419, 37.795],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + DataSF + USGS 3DEP",
        aerial_source: "USGS ImageryOnly / NAIP",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0 + CC0",
        status: "CLI Ready",
    },
    CoverageRegion {
        id: "us-chicago",
        name: "Chicago Loop",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -87.645,
            min_lat: 41.868,
            max_lon: -87.610,
            max_lat: 41.895,
        },
        center: [-87.628, 41.882],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + Chicago Open Data",
        aerial_source: "USGS ImageryOnly / NAIP",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0 + CC0",
        status: "CLI Ready",
    },
    CoverageRegion {
        id: "us-delaware",
        name: "Delaware / Philadelphia Approach",
        country: "United States",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -75.790,
            min_lat: 39.450,
            max_lon: -75.400,
            max_lat: 39.840,
        },
        center: [-75.550, 39.740],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + FirstMap DE LiDAR",
        aerial_source: "USGS ImageryOnly / NAIP",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0 + CC0",
        status: "CLI Ready",
    },
    CoverageRegion {
        id: "gb-london",
        name: "London Financial & Tower Bridge",
        country: "United Kingdom",
        continent: "Europe",
        bbox: GeoBbox {
            min_lon: -0.105,
            min_lat: 51.498,
            max_lon: -0.065,
            max_lat: 51.522,
        },
        center: [-0.085, 51.511],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + OSM 3D + EA LiDAR",
        aerial_source: "DEFRA Aerial + Sentinel-2",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "OGL-UK-3.0 + ODbL-1.0",
        status: "CLI Ready",
    },
    CoverageRegion {
        id: "au-sydney",
        name: "Sydney CBD & Harbour",
        country: "Australia",
        continent: "Oceania",
        bbox: GeoBbox {
            min_lon: 151.195,
            min_lat: -33.880,
            max_lon: 151.225,
            max_lat: -33.850,
        },
        center: [151.210, -33.864],
        level: ReadinessLevel::L2RegionalHighRes,
        building_sources: "Overture Maps + ELVIS NSW LiDAR",
        aerial_source: "NSW Spatial Services SIX Maps",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "CC-BY-4.0 + ODbL-1.0",
        status: "CLI Ready",
    },
    CoverageRegion {
        id: "br-saopaulo",
        name: "Sao Paulo Centro",
        country: "Brazil",
        continent: "South America",
        bbox: GeoBbox {
            min_lon: -46.655,
            min_lat: -23.565,
            max_lon: -46.615,
            max_lat: -23.535,
        },
        center: [-46.635, -23.550],
        level: ReadinessLevel::L1GlobalBaseline,
        building_sources: "Overture Maps Global Release",
        aerial_source: "Sentinel-2 Cloudless / Terrarium DEM",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0",
        status: "Global Baseline",
    },
    CoverageRegion {
        id: "in-mumbai",
        name: "Mumbai Nariman Point",
        country: "India",
        continent: "Asia",
        bbox: GeoBbox {
            min_lon: 72.815,
            min_lat: 18.918,
            max_lon: 72.845,
            max_lat: 18.948,
        },
        center: [72.828, 18.932],
        level: ReadinessLevel::L1GlobalBaseline,
        building_sources: "Overture Maps Global Release",
        aerial_source: "Sentinel-2 Cloudless / Terrarium DEM",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0",
        status: "Global Baseline",
    },
    CoverageRegion {
        id: "za-capetown",
        name: "Cape Town Bowl & Waterfront",
        country: "South Africa",
        continent: "Africa",
        bbox: GeoBbox {
            min_lon: 18.405,
            min_lat: -33.935,
            max_lon: 18.440,
            max_lat: -33.902,
        },
        center: [18.423, -33.918],
        level: ReadinessLevel::L1GlobalBaseline,
        building_sources: "Overture Maps Global Release",
        aerial_source: "City of Cape Town Aerial / Terrarium",
        bridge_source: "OSM Overpass bridges + supports (data-derived) + Overture",
        license: "ODbL-1.0",
        status: "Global Baseline",
    },
    CoverageRegion {
        id: "gl-nuuk",
        name: "Nuuk Harbor (Sparse Height Frontier)",
        country: "Greenland",
        continent: "North America",
        bbox: GeoBbox {
            min_lon: -51.755,
            min_lat: 64.165,
            max_lon: -51.685,
            max_lat: 64.195,
        },
        center: [-51.720, 64.180],
        level: ReadinessLevel::L0SparseUnverified,
        building_sources: "OSM Footprints (sparse heights -> ML needed)",
        aerial_source: "ArcticDEM + Sentinel-2",
        bridge_source: "None",
        license: "ODbL-1.0 + CC-BY-4.0",
        status: "Height Inference Gap",
    },
];

/// Looks up a global coverage catalog entry by slug.
#[must_use]
pub fn find_coverage_region(id: &str) -> Option<&'static CoverageRegion> {
    GLOBAL_COVERAGE_CATALOG.iter().find(|r| r.id == id)
}
