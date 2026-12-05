//! Table of open imagery tile services, ordered base → detail: one global satellite mosaic
//! under per-country (and optional per-city) orthophoto services. Entries are data-source
//! configuration only; builds still probe each service before advertising it.

use alloc::vec::Vec;

use crate::building::GeoBbox;

/// Administrative scope an imagery service is published for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageryScope {
    /// Worldwide mosaic; the base under every national and regional service.
    Global,
    /// National service, ISO 3166-1 alpha-2 country code.
    Country(&'static str),
    /// City / regional service, `(country code, region name)`.
    Region(&'static str, &'static str),
}

/// One open, CORS-enabled XYZ imagery tile service.
#[derive(Clone, Copy, Debug)]
pub struct ImagerySource {
    /// Stable identifier.
    pub id: &'static str,
    /// Publishing jurisdiction.
    pub scope: ImageryScope,
    /// Tile URL with `{z}`, `{x}`, `{y}` placeholders.
    pub url_template: &'static str,
    /// Lowest zoom the service answers.
    pub min_zoom: u8,
    /// Highest zoom the service answers with real imagery (higher levels return 404).
    pub max_zoom: u8,
    /// Areas with imagery; a build uses the source when its bbox intersects any of them.
    pub coverage: &'static [GeoBbox],
    /// Attribution notice required by the provider.
    pub attribution: &'static str,
}

impl ImagerySource {
    /// First coverage box intersecting `bbox`, if any.
    #[must_use]
    pub fn coverage_for(&self, bbox: &GeoBbox) -> Option<GeoBbox> {
        self.coverage.iter().copied().find(|c| c.intersects(bbox))
    }
}

const fn bbox(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> GeoBbox {
    GeoBbox {
        min_lon,
        min_lat,
        max_lon,
        max_lat,
    }
}

/// EOX Sentinel-2 cloudless 2016, a 10 m global mosaic (native detail ends at z14). The
/// service metadata releases this edition under CC BY 4.0; the editions from 2018 on are
/// CC BY-NC-SA and must not replace it.
pub const EOX_S2CLOUDLESS_2016: ImagerySource = ImagerySource {
    id: "eox-s2cloudless-2016",
    scope: ImageryScope::Global,
    url_template: "https://tiles.maps.eox.at/wmts/1.0.0/s2cloudless_3857/default/g/{z}/{y}/{x}.jpg",
    min_zoom: 0,
    max_zoom: 14,
    coverage: &[bbox(-180.0, -90.0, 180.0, 90.0)],
    attribution: "EOxCloudless https://cloudless.eox.at by EOX IT Services GmbH (Contains modified Copernicus Sentinel data 2016) CC BY 4.0",
};

/// USGS National Map orthoimagery; tiles exist only over the US (404 elsewhere).
pub const USGS_IMAGERY_ONLY: ImagerySource = ImagerySource {
    id: "usgs-imagery-only",
    scope: ImageryScope::Country("US"),
    url_template: "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z}/{y}/{x}",
    min_zoom: 0,
    max_zoom: 16,
    coverage: &[
        bbox(-125.0, 24.4, -66.9, 49.5),
        bbox(-170.0, 51.0, -129.9, 71.5),
        bbox(-160.3, 18.8, -154.7, 22.3),
        bbox(-67.3, 17.8, -65.2, 18.6),
    ],
    attribution: "USDA, USGS The National Map: Orthoimagery",
};

/// NYC OTI 2024 6-inch orthophotos (`tiles.arcgis.com` cache serves through z20).
pub const NYC_ORTHOS_2024: ImagerySource = ImagerySource {
    id: "nyc-orthos-2024",
    scope: ImageryScope::Region("US", "New York City"),
    url_template: "https://tiles.arcgis.com/tiles/yG5s3afENB5iO9fj/arcgis/rest/services/NYC_Orthos_2024/MapServer/tile/{z}/{y}/{x}",
    min_zoom: 0,
    max_zoom: 20,
    coverage: &[bbox(-74.2761, 40.4889, -73.6905, 40.9283)],
    attribution: "NYC Office of Technology and Innovation, 2024 Orthoimagery",
};

/// PDOK Luchtfoto actual high-resolution RGB orthophoto WMTS (Netherlands).
pub const PDOK_LUCHTFOTO_HR: ImagerySource = ImagerySource {
    id: "pdok-luchtfoto-hr",
    scope: ImageryScope::Country("NL"),
    url_template: "https://service.pdok.nl/hwh/luchtfotorgb/wmts/v1_0/Actueel_orthoHR/EPSG:3857/{z}/{x}/{y}.jpeg",
    min_zoom: 0,
    max_zoom: 21,
    coverage: &[bbox(3.2, 50.7, 7.3, 53.6)],
    attribution: "Beeldmateriaal.nl / PDOK (CC-BY 4.0)",
};

/// GSI seamless aerial photo tiles (Japan), usable with a source credit under the GSI content
/// terms (PDL 1.0). Zooms below 14 are satellite mosaics with their own credit lines, and the
/// coverage stops north of the Okinotorishima tiles that carry Axelspace GRUS imagery.
pub const GSI_SEAMLESSPHOTO: ImagerySource = ImagerySource {
    id: "gsi-seamlessphoto",
    scope: ImageryScope::Country("JP"),
    url_template: "https://cyberjapandata.gsi.go.jp/xyz/seamlessphoto/{z}/{x}/{y}.jpg",
    min_zoom: 14,
    max_zoom: 18,
    coverage: &[
        bbox(130.8, 32.7, 142.1, 41.6),
        bbox(139.3, 41.3, 145.9, 45.6),
        bbox(128.6, 31.0, 132.0, 34.65),
        bbox(122.9, 24.0, 131.4, 31.0),
    ],
    attribution: "地理院タイル (国土地理院 / GSI Japan) https://maps.gsi.go.jp/development/ichiran.html",
};

/// All registered imagery services: the global base, national layers, then regional detail
/// layers.
pub const IMAGERY_SOURCES: &[ImagerySource] = &[
    EOX_S2CLOUDLESS_2016,
    USGS_IMAGERY_ONLY,
    PDOK_LUCHTFOTO_HR,
    GSI_SEAMLESSPHOTO,
    NYC_ORTHOS_2024,
];

/// Imagery services covering `bbox`, ordered base → detail; never empty, because the global
/// base covers every bbox.
#[must_use]
pub fn imagery_sources_for_bbox(bbox: &GeoBbox) -> Vec<&'static ImagerySource> {
    IMAGERY_SOURCES
        .iter()
        .filter(|s| s.coverage_for(bbox).is_some())
        .collect()
}

#[cfg(test)]
mod tests;
