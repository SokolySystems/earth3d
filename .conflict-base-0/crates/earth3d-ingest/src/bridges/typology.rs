//! Structural typology, material, and dimensional defaults read from OSM tags and mapped supports.

use earth3d_core::{BridgeMaterial, BridgeStyle};

use crate::osm_infra::OsmWay;

/// What the mapper declared about the structure, before it is reconciled with mapped pylons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Declared {
    Suspension,
    CableStayed,
    Arch,
    Truss,
    Beam,
    /// Floating pontoons carry no 3D structure.
    Floating,
}

/// Strongest declaration among all member ways: approach ramps tagged as plain viaducts must not
/// downgrade a span that another way declares suspension or truss.
pub(super) fn declared(ways: &[&OsmWay]) -> Option<Declared> {
    ways.iter()
        .flat_map(|w| [w.tag("bridge:structure"), w.tag("bridge")])
        .flatten()
        .filter_map(parse_declared)
        .max_by_key(|d| rank(*d))
}

/// Whether `way` declares a form with members of its own (cables, an arch rib, a truss), which
/// only the part of a line built that way has; a girder declaration says nothing a neighbouring
/// span could not share.
pub(super) fn declares_form(way: &OsmWay) -> bool {
    matches!(
        declared(&[way]),
        Some(Declared::Suspension | Declared::CableStayed | Declared::Arch | Declared::Truss)
    )
}

const fn rank(d: Declared) -> u8 {
    match d {
        Declared::Floating => 0,
        Declared::Beam => 1,
        Declared::Arch => 2,
        Declared::Truss => 3,
        Declared::CableStayed => 4,
        Declared::Suspension => 5,
    }
}

fn parse_declared(v: &str) -> Option<Declared> {
    match v {
        "suspension" => Some(Declared::Suspension),
        "cable-stayed" | "cable_stayed" | "cablestayed" => Some(Declared::CableStayed),
        "arch" => Some(Declared::Arch),
        "truss" | "cantilever" => Some(Declared::Truss),
        "beam" | "viaduct" | "movable" | "girder" | "humpback" | "simple-suspension"
        | "simple_suspension" | "aqueduct" | "covered" => Some(Declared::Beam),
        "floating" => Some(Declared::Floating),
        _ => None,
    }
}

/// Reconciles the declaration with the mapped pylon count; `None` skips the bridge.
///
/// A suspension span needs two towers and a cable-stayed span at least one, so the pylon count
/// overrides a contradicting tag. Without a declaration the pylon count alone decides, and the
/// caller falls back to terrain analysis when it is zero.
pub(super) fn resolve(declared: Option<Declared>, pylons: usize) -> Option<Resolved> {
    match declared {
        Some(Declared::Floating) => None,
        Some(Declared::Suspension) if pylons == 1 => {
            Some(Resolved::Style(BridgeStyle::CableStayed))
        }
        Some(Declared::Suspension | Declared::CableStayed) if pylons == 0 => {
            Some(Resolved::NeedsTerrain)
        }
        Some(Declared::Suspension) => Some(Resolved::Style(BridgeStyle::SteelSuspension)),
        Some(Declared::CableStayed) => Some(Resolved::Style(BridgeStyle::CableStayed)),
        Some(Declared::Arch) => Some(Resolved::Style(BridgeStyle::Arch)),
        Some(Declared::Truss) => Some(Resolved::Style(BridgeStyle::Truss)),
        Some(Declared::Beam) => Some(Resolved::Style(BridgeStyle::Beam)),
        None => Some(match pylons {
            0 => Resolved::NeedsTerrain,
            1 => Resolved::Style(BridgeStyle::CableStayed),
            _ => Resolved::Style(BridgeStyle::SteelSuspension),
        }),
    }
}

/// Outcome of [`resolve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Resolved {
    Style(BridgeStyle),
    /// No usable declaration or pylon; pick Beam/Arch/CableStayed from the terrain profile.
    NeedsTerrain,
}

/// Parses a stone/steel/concrete material tag.
pub(super) fn parse_material(v: &str) -> Option<BridgeMaterial> {
    match v {
        "stone" | "granite" | "masonry" | "brick" | "sandstone" => Some(BridgeMaterial::Stone),
        "steel" | "metal" | "iron" | "aluminium" => Some(BridgeMaterial::Steel),
        "concrete" | "reinforced_concrete" => Some(BridgeMaterial::Concrete),
        _ => None,
    }
}

/// Material when untagged: long-span and truss structures are steel, the rest concrete.
pub(super) fn default_material(style: BridgeStyle) -> BridgeMaterial {
    match style {
        BridgeStyle::MasonrySuspension => BridgeMaterial::Stone,
        BridgeStyle::SteelSuspension | BridgeStyle::Truss | BridgeStyle::CableStayed => {
            BridgeMaterial::Steel
        }
        BridgeStyle::Arch | BridgeStyle::Beam => BridgeMaterial::Concrete,
    }
}

/// Stone suspension spans get masonry portal towers; every other suspension span is open steel.
pub(super) fn suspension_for(material: BridgeMaterial) -> BridgeStyle {
    if material == BridgeMaterial::Stone {
        BridgeStyle::MasonrySuspension
    } else {
        BridgeStyle::SteelSuspension
    }
}

/// Parses a leading number from tags such as `"41"` or `"41 m"`.
pub(super) fn parse_metres(v: &str) -> Option<f32> {
    let end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    v.get(..end)?
        .parse::<f32>()
        .ok()
        .filter(|x| x.is_finite() && *x > 0.0)
}

/// Default carriageway or track width in metres by OSM `highway` / `railway` class.
pub(super) fn class_width_m(way: &OsmWay) -> f32 {
    if let Some(w) = way.tag("width").and_then(parse_metres) {
        return w.clamp(1.5, 40.0);
    }
    if let Some(lanes) = way.tag("lanes").and_then(parse_metres) {
        return (lanes * 3.5 + 1.0).clamp(3.0, 40.0);
    }
    match way.tag("highway") {
        Some("motorway" | "trunk") => 11.0,
        Some("primary" | "secondary" | "motorway_link" | "trunk_link") => 9.0,
        Some("tertiary" | "residential" | "unclassified" | "primary_link" | "secondary_link") => {
            7.5
        }
        Some("service" | "living_street") => 5.0,
        Some(_) => 3.0,
        None => 8.0,
    }
}
