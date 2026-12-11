//! A large tile tree spread over linked tileset documents: every document small, and the
//! tiles a viewer reaches through the links the same tiles standing in the same places.

use std::collections::HashMap;

use earth3d_core::{BoundingVolume, TileContent, TilesetTile};

use crate::city_model::documents::{Part, split_documents};
use crate::city_model::frame::translation_matrix;

const FANOUT: usize = 4;
const MAX: usize = 50;

/// A full tree where every tile has a model and stands one step from its parent.
fn tree(depth: usize, next: &mut u32) -> TilesetTile {
    let id = *next;
    *next = next.wrapping_add(1);
    TilesetTile {
        bounding_volume: BoundingVolume {
            region: [0.0, 0.0, 0.1, 0.1, 0.0, f64::from(id)],
        },
        geometric_error: depth as f64,
        refine: (id == 0).then(|| "REPLACE".to_string()),
        transform: Some(translation_matrix([f64::from(id), 1.0, 0.0])),
        content: Some(TileContent {
            uri: format!("tiles/{id}.glb"),
        }),
        children: if depth == 0 {
            Vec::new()
        } else {
            (0..FANOUT).map(|_| tree(depth - 1, next)).collect()
        },
    }
}

fn is_link(tile: &TilesetTile) -> bool {
    tile.content
        .as_ref()
        .is_some_and(|c| c.uri.ends_with(".json"))
}

/// Tiles one document lists at and below `tile`.
fn listed(tile: &TilesetTile) -> usize {
    1 + tile.children.iter().map(listed).sum::<usize>()
}

/// Every model reached from `tile`, through links into `parts`, with where it stands.
fn models(
    tile: &TilesetTile,
    parts: &HashMap<&str, &TilesetTile>,
    mut at: [f64; 3],
    out: &mut Vec<(String, [f64; 3])>,
) {
    if let Some(m) = tile.transform {
        at = [at[0] + m[12], at[1] + m[13], at[2] + m[14]];
    }
    match &tile.content {
        Some(content) if is_link(tile) => {
            let part = parts.get(content.uri.as_str()).expect("a linked part");
            models(part, parts, at, out);
        }
        Some(content) => out.push((content.uri.clone(), at)),
        None => {}
    }
    for child in &tile.children {
        models(child, parts, at, out);
    }
}

fn sorted(mut found: Vec<(String, [f64; 3])>) -> Vec<(String, [f64; 3])> {
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

#[test]
fn a_large_tree_is_spread_over_small_documents_that_lead_to_the_same_tiles() {
    let mut root = tree(5, &mut 0);
    let whole = listed(&root);
    assert_eq!(whole, 1365);
    let mut before = Vec::new();
    models(&root, &HashMap::new(), [0.0; 3], &mut before);

    let parts: Vec<Part> = split_documents(&mut root, MAX);

    assert!(listed(&root) <= MAX, "root lists {}", listed(&root));
    assert!(!parts.is_empty());
    for part in &parts {
        // Each child tree was itself brought under the limit before its parent was split.
        assert!(listed(&part.root) <= 1 + FANOUT * MAX, "{}", part.name);
        assert_eq!(
            part.root.refine.as_deref(),
            Some("REPLACE"),
            "{}",
            part.name
        );
        assert!(part.root.content.is_none() && part.root.transform.is_none());
        assert!(
            !part.name.contains('/'),
            "tile addresses are relative to the part"
        );
    }
    let by_name: HashMap<&str, &TilesetTile> =
        parts.iter().map(|p| (p.name.as_str(), &p.root)).collect();
    assert_eq!(by_name.len(), parts.len(), "part names are distinct");
    let mut after = Vec::new();
    models(&root, &by_name, [0.0; 3], &mut after);
    assert_eq!(sorted(after), sorted(before));
}

#[test]
fn a_tree_under_the_limit_stays_in_one_document() {
    let mut root = tree(2, &mut 0);
    let untouched = root.clone();
    assert!(split_documents(&mut root, MAX).is_empty());
    assert_eq!(root, untouched);
}
