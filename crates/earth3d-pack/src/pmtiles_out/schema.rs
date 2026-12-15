//! Names, geometry and attribute schema of every MVT layer the archive can carry.

use earth3d_core::{VectorField, VectorFieldType, VectorGeometry, VectorLayerInfo};

/// Vector layers written next to `buildings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum OverlayLayer {
    Water,
    Roads,
    Bridges,
    Tunnels,
    TunnelPortals,
    Trees,
    StreetLights,
}

impl OverlayLayer {
    pub(super) const ALL: [Self; 7] = [
        Self::Water,
        Self::Roads,
        Self::Bridges,
        Self::Tunnels,
        Self::TunnelPortals,
        Self::Trees,
        Self::StreetLights,
    ];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Water => "water",
            Self::Roads => "roads",
            Self::Bridges => "bridges",
            Self::Tunnels => "tunnels",
            Self::TunnelPortals => "tunnel_portals",
            Self::Trees => "trees",
            Self::StreetLights => "street_lights",
        }
    }

    const fn geometry(self) -> VectorGeometry {
        match self {
            Self::Water => VectorGeometry::Polygon,
            Self::Roads | Self::Bridges | Self::Tunnels => VectorGeometry::Line,
            Self::TunnelPortals | Self::Trees | Self::StreetLights => VectorGeometry::Point,
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Water => "Water bodies",
            Self::Roads => {
                "Road and rail centrelines at ground level or seated on a bridge deck, split at \
                 intersections"
            }
            Self::Bridges => "Centrelines of modelled bridge structures",
            Self::Tunnels => "Centrelines of tunnelled road and rail portions",
            Self::TunnelPortals => "Tunnel mouths",
            Self::Trees => "Tree instances",
            Self::StreetLights => "Inferred curb lighting for visualization",
        }
    }

    const fn fields(self) -> &'static [Field] {
        match self {
            Self::Water => WATER_FIELDS,
            Self::Roads => ROAD_FIELDS,
            Self::Bridges => BRIDGE_FIELDS,
            Self::Tunnels => TUNNEL_FIELDS,
            Self::TunnelPortals => PORTAL_FIELDS,
            Self::Trees => TREE_FIELDS,
            Self::StreetLights => &[("class", S, "Road class driving lamp appearance")],
        }
    }
}

type Field = (&'static str, VectorFieldType, &'static str);

const S: VectorFieldType = VectorFieldType::String;
const N: VectorFieldType = VectorFieldType::Number;
const B: VectorFieldType = VectorFieldType::Boolean;

const BUILDING_FIELDS: &[Field] = &[
    ("id", S, "Source feature identifier"),
    (
        "tier",
        N,
        "Source tier, 0 (most detailed) to 3 (global baseline)",
    ),
    ("height", N, "Roof height above ground in metres"),
    (
        "min_height",
        N,
        "Height of the volume's underside above ground in metres",
    ),
    ("base_elev", N, "Ground elevation in metres"),
    (
        "skirt_m",
        N,
        "Depth of the foundation skirt below ground in metres",
    ),
    ("roof_shape", S, "Roof shape tag"),
    ("roof_height", N, "Height of the roof form in metres"),
    ("roof_rgb", S, "Roof colour as #rrggbb"),
    ("facade_rgb", S, "Facade colour as #rrggbb"),
    (
        "window_v1",
        S,
        "Inferred window profile as a hex byte, 00 disables lights",
    ),
    ("style_id", N, "Facade style identifier"),
    ("floor_h", N, "Storey height in metres"),
    ("class", S, "Building use class"),
];

const WATER_FIELDS: &[Field] = &[
    ("class", S, "ocean, river, lake, canal or pond"),
    ("salt", B, "Saltwater or tidal"),
    ("elev_m", N, "Surface elevation in metres"),
];

const ROAD_FIELDS: &[Field] = &[
    (
        "class",
        S,
        "motorway, arterial, local, service, pedestrian or rail",
    ),
    ("width_m", N, "Paved width in metres"),
    (
        "lanes",
        N,
        "Marked lanes in both directions; 0 when the class carries none",
    ),
    (
        "lanes_backward",
        N,
        "Lanes running against the line direction",
    ),
    (
        "lanes_tagged",
        B,
        "Lane count comes from a source tag, not the class default",
    ),
    (
        "oneway",
        B,
        "Motor traffic travels only along the line direction",
    ),
    (
        "level",
        N,
        "Vertical order among crossing ways, 0 at ground",
    ),
    ("bridge", B, "Flagged as a bridge in the source"),
    ("on_structure", B, "Seated on a modelled bridge deck"),
    (
        "osm_way_id",
        N,
        "OpenStreetMap way the piece derives from, when known",
    ),
];

const BRIDGE_FIELDS: &[Field] = &[
    ("id", S, "Source feature identifier"),
    ("name", S, "Name, when the source has one"),
    ("style", S, "Structural typology"),
    ("material", S, "stone, steel or concrete"),
    ("width_m", N, "Deck width in metres"),
    ("clearance_m", N, "Mid-span deck elevation in metres"),
    ("tower_height_m", N, "Tower top elevation in metres"),
    ("deck_levels", N, "Stacked roadway decks"),
    ("level", N, "Vertical order of the ways on the top deck"),
];

const TUNNEL_FIELDS: &[Field] = &[
    ("name", S, "Name, when the source has one"),
    (
        "class",
        S,
        "motorway, arterial, local, service, pedestrian or rail",
    ),
    ("width_m", N, "Paved or track width in metres"),
    ("lanes", N, "Tagged lane count, when known"),
    (
        "level",
        N,
        "Vertical order among crossing ways, negative below ground",
    ),
];

const PORTAL_FIELDS: &[Field] = &[
    ("id", S, "Source-derived identifier"),
    ("name", S, "Tunnel name"),
    ("style", S, "Portal typology"),
    (
        "heading_deg",
        N,
        "Azimuth into the tunnel, degrees clockwise from north",
    ),
    ("width_m", N, "Mouth width across all bores in metres"),
    ("height_m", N, "Clear headwall height in metres"),
    ("bore_count", N, "Separate traffic bores"),
    (
        "approach_len_m",
        N,
        "Length of the open approach cutting in metres",
    ),
];

const TREE_FIELDS: &[Field] = &[
    ("radius_m", N, "Crown radius in metres"),
    ("elev_m", N, "Ground elevation in metres"),
];

fn layer_info(
    id: &str,
    description: &str,
    geometry: VectorGeometry,
    fields: &[Field],
    (minzoom, maxzoom): (u8, u8),
    feature_count: usize,
) -> VectorLayerInfo {
    VectorLayerInfo {
        id: id.to_string(),
        description: description.to_string(),
        geometry,
        minzoom,
        maxzoom,
        feature_count,
        fields: fields
            .iter()
            .map(|&(name, kind, description)| VectorField {
                name: name.to_string(),
                kind,
                description: description.to_string(),
            })
            .collect(),
    }
}

pub(super) const BUILDINGS_LAYER: &str = "buildings";

pub(super) fn buildings_info(zooms: (u8, u8), feature_count: usize) -> VectorLayerInfo {
    layer_info(
        BUILDINGS_LAYER,
        "Building and building-part footprints with extrusion heights",
        VectorGeometry::Polygon,
        BUILDING_FIELDS,
        zooms,
        feature_count,
    )
}

pub(super) fn overlay_info(
    layer: OverlayLayer,
    zooms: (u8, u8),
    feature_count: usize,
) -> VectorLayerInfo {
    layer_info(
        layer.name(),
        layer.description(),
        layer.geometry(),
        layer.fields(),
        zooms,
        feature_count,
    )
}

/// `TileJSON` `vector_layers` array for the archive metadata.
pub(super) fn tilejson_vector_layers(layers: &[VectorLayerInfo]) -> serde_json::Value {
    layers
        .iter()
        .map(|layer| {
            let fields: serde_json::Map<String, serde_json::Value> = layer
                .fields
                .iter()
                .map(|f| (f.name.clone(), f.kind.tilejson_name().into()))
                .collect();
            serde_json::json!({
                "id": layer.id,
                "description": layer.description,
                "minzoom": layer.minzoom,
                "maxzoom": layer.maxzoom,
                "fields": fields,
            })
        })
        .collect()
}
