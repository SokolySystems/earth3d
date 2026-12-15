//! Reserve the least acceptable layer set for the whole route before
//! upgrading any one region. Charge shared artifacts once, including staging.
use std::collections::BTreeMap;

use super::super::super::{Payload, json};
use super::{Candidate, MapScope, PublishError, Region, Update, add, selection::union};

pub(super) fn fit(
    regions: Vec<Region>,
    updates: Vec<Update>,
    mut space: u64,
) -> Result<Vec<Candidate>, PublishError> {
    let mut costs = BTreeMap::new();
    let mut requests = Vec::new();
    for (region, update) in regions.into_iter().zip(updates) {
        let (receipt, publisher) = update.into_request(&mut costs);
        let payload: Payload = json(receipt.envelope.payload.as_bytes())?;
        requests.push((region, receipt, publisher, payload));
    }
    for (region, _, _, payload) in &requests {
        let floor = region.minimum_scope();
        for art in payload.project(floor)?.0.artifacts {
            if let Some(bytes) = costs.remove(&art.path) {
                space = space.saturating_sub(bytes);
            }
        }
    }
    let mut selected = Vec::new();
    for (mut region, mut receipt, publisher, payload) in requests {
        let floor = region.minimum_scope();
        let scope = upgrade(&payload, region.scope, floor, &mut costs, &mut space)?;
        region.scope = scope;
        receipt.scope = scope;
        selected.push(Candidate {
            region,
            receipt: Some(receipt),
            publisher,
        });
    }
    Ok(selected)
}

fn upgrade(
    payload: &Payload,
    target: MapScope,
    floor: MapScope,
    costs: &mut BTreeMap<String, u64>,
    space: &mut u64,
) -> Result<MapScope, PublishError> {
    use MapScope::*;
    if target == Ground {
        return Ok(Ground);
    }
    for scope in [Detailed, Scenery, City, Compact, Silhouette, Vector] {
        if union(scope, target) != target || union(scope, floor) != scope {
            continue;
        }
        let (manifest, _) = payload.project(scope)?;
        if matches!(scope, City | Silhouette)
            && scope != floor
            && !manifest
                .artifacts
                .iter()
                .any(|a| a.kind == earth3d_core::ArtifactKind::Landmark)
        {
            continue;
        }
        let mut charge = BTreeMap::new();
        for art in manifest.artifacts {
            if let Some(&bytes) = costs.get(&art.path) {
                charge.insert(art.path, bytes);
            }
        }
        let extra = charge.values().copied().try_fold(0, add)?;
        if extra <= *space {
            for name in charge.keys() {
                costs.remove(name);
            }
            *space -= extra;
            return Ok(scope);
        }
    }
    Ok(floor)
}
