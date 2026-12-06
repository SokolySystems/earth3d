//! What the Overture `base/land` and `base/land_use` classes say about trees.

use earth3d_core::{FootprintPolygon, LonLat};

/// Polygon classes that carry trees without mapping them one by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StandClass {
    /// Mapped woodland: closed canopy.
    Wood,
    /// Public park: groves and avenues between lawns and paths.
    Park,
    /// Garden: planted like a park at a smaller scale.
    Garden,
    /// Cemetery: scattered specimen trees between the graves.
    Cemetery,
}

impl StandClass {
    /// Placement order. A denser class claims its ground first, so a wood inside a park keeps
    /// its canopy and the park fills in around it.
    pub(crate) const DENSEST_FIRST: [Self; 4] =
        [Self::Wood, Self::Park, Self::Garden, Self::Cemetery];

    /// Mean distance between neighbouring trunks. Crowns are drawn 6-12 m across, so 9 m closes
    /// a canopy, 14 m leaves about half the ground open and 18 m reads as single trees.
    pub(crate) fn spacing_m(self) -> f64 {
        match self {
            Self::Wood => 9.0,
            Self::Park | Self::Garden => 14.0,
            Self::Cemetery => 18.0,
        }
    }

    /// Whether mapped open ground (lawns, pitches, plazas) inside the polygon stays bare. A wood
    /// is itself the more specific statement about its ground.
    pub(crate) fn yields_to_open_ground(self) -> bool {
        self != Self::Wood
    }
}

/// What one mapped feature contributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TreeFeature {
    /// A single tree at a point.
    Tree,
    /// A line of trees.
    TreeRow,
    /// A polygon to scatter trees over.
    Stand(StandClass),
    /// A polygon mapped as something that is not tree-covered.
    OpenGround,
}

/// Reading of an Overture `base/land` `(subtype, class)` pair.
pub(crate) fn classify_land(subtype: &str, class: &str) -> Option<TreeFeature> {
    match (subtype, class) {
        ("tree", "tree") => Some(TreeFeature::Tree),
        ("tree", "tree_row") => Some(TreeFeature::TreeRow),
        ("forest", _) => Some(TreeFeature::Stand(StandClass::Wood)),
        // Scrub is left out: it shades into young woodland, so it neither carries trees of its
        // own nor rules out forest cover seen over it.
        ("grass" | "sand" | "rock" | "wetland", _) => Some(TreeFeature::OpenGround),
        _ => None,
    }
}

/// Reading of an Overture `base/land_use` `(subtype, class)` pair. Zones that merely contain
/// green space (residential, education, protected areas, a whole golf course or recreation
/// ground) say nothing either way.
pub(crate) fn classify_land_use(subtype: &str, class: &str) -> Option<TreeFeature> {
    match (subtype, class) {
        ("park", "park") => Some(TreeFeature::Stand(StandClass::Park)),
        ("horticulture", "garden") => Some(TreeFeature::Stand(StandClass::Garden)),
        ("cemetery", _) => Some(TreeFeature::Stand(StandClass::Cemetery)),
        ("recreation", "recreation_ground") | ("golf", "golf_course") => None,
        ("agriculture", "meadow" | "farmland")
        | (
            "recreation" | "pedestrian" | "golf" | "managed" | "construction" | "transportation"
            | "horticulture" | "park",
            _,
        ) => Some(TreeFeature::OpenGround),
        _ => None,
    }
}

/// Tree evidence of one region.
#[derive(Clone, Debug, Default)]
pub(crate) struct TreeEvidence {
    /// Individually mapped trees.
    pub trees: Vec<LonLat>,
    /// Mapped tree rows.
    pub rows: Vec<Vec<LonLat>>,
    /// Polygons carrying trees.
    pub stands: Vec<(StandClass, FootprintPolygon)>,
    /// Polygons mapped as open ground.
    pub open_ground: Vec<FootprintPolygon>,
}
