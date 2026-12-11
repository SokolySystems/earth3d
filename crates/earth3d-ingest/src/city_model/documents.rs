//! Spreads a mirrored layer's tile tree over several tileset documents, so a viewer reads a
//! small root document first and each further part when its tiles come into view.

use earth3d_core::{BoundingVolume, TileContent, TilesetTile};

/// Most tiles a document lists before the tiles under one of its tiles move to a document
/// of their own. A tile takes about 400 bytes, so the root document of any layer stays
/// under a megabyte.
pub(super) const MAX_DOCUMENT_TILES: usize = 1500;

/// A part of a tree moved out of the root document.
pub(super) struct Part {
    /// File name beside the root document, which is what tile addresses inside it are
    /// relative to.
    pub name: String,
    /// Geometric error of the tile the part hangs under.
    pub geometric_error: f64,
    pub root: TilesetTile,
}

/// Moves subtrees of `root` into parts until no tile's document lists more than `max_tiles`
/// below it, leaving in place of each a tile whose content is the part. Returns the parts.
pub(super) fn split_documents(root: &mut TilesetTile, max_tiles: usize) -> Vec<Part> {
    let mut parts = Vec::new();
    let refine = root.refine.clone().unwrap_or_else(|| "REPLACE".to_string());
    shrink(root, &refine, max_tiles, &mut parts);
    parts
}

/// Returns how many tiles the document holding `tile` lists at and below it.
fn shrink(tile: &mut TilesetTile, inherited: &str, max: usize, parts: &mut Vec<Part>) -> usize {
    let refine = tile.refine.clone().unwrap_or_else(|| inherited.to_string());
    let mut listed = 1_usize;
    for child in &mut tile.children {
        listed = listed.saturating_add(shrink(child, &refine, max, parts));
    }
    if listed <= max || tile.children.is_empty() {
        return listed;
    }
    let name = format!("part-{}.json", parts.len());
    let region = tile.bounding_volume.region;
    // Neither the link nor the part's root has a transform, so the children keep standing
    // on this tile's origin.
    let link = TilesetTile {
        bounding_volume: BoundingVolume { region },
        geometric_error: tile.geometric_error,
        refine: None,
        transform: None,
        content: Some(TileContent { uri: name.clone() }),
        children: Vec::new(),
    };
    let children = std::mem::replace(&mut tile.children, vec![link]);
    parts.push(Part {
        name,
        geometric_error: tile.geometric_error,
        root: TilesetTile {
            bounding_volume: BoundingVolume { region },
            geometric_error: tile.geometric_error,
            // A document's root has no parent to take its refinement from.
            refine: Some(refine),
            transform: None,
            content: None,
            children,
        },
    });
    2
}
