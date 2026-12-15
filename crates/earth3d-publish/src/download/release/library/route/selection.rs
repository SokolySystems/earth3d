//! Local discovery never follows URLs from catalogs or flight plans. A
//! download uses only the caller's publisher and signed relative object names.

use super::super::super::{Payload, Usage, json};
use super::super::{
    installation::{self, Admission, Receipt},
    io, selection_blocking, staging, storage,
};
use super::{Library, MapScope, Options, PublishError, Region, Source, Track, reject};
use earth3d_core::{ArtifactKind, RegionManifest};
use std::path::Path;

pub(super) struct Candidate {
    pub region: Region,
    pub receipt: Option<Receipt>,
    pub publisher: Option<String>,
}

pub(super) fn select_blocking(
    lib: &Library,
    app: &str,
    source: Source<'_>,
    options: Options,
    track: &mut Track,
) -> Result<Vec<Candidate>, PublishError> {
    let mut matches = Vec::new();
    match source {
        Source::Installed => {
            matches = installed_blocking(lib, app, options, track)?;
        }
        Source::Plan(index) | Source::Download { index, .. } => {
            let publisher = match source {
                Source::Download { publisher, .. } => {
                    if publisher.is_empty() || publisher.contains(['?', '#']) {
                        return Err(reject("invalid route publisher directory"));
                    }
                    Some(publisher.trim_end_matches('/'))
                }
                _ => None,
            };
            if !index.is_dir() {
                return Err(reject("expected a local signed release index"));
            }
            for name in storage::directories_blocking(index)? {
                let Some(mut receipt) = local_blocking(index, &name)? else {
                    continue;
                };
                let verified =
                    receipt.verify_blocking(&name, &lib.keys(&name), Admission::Installed)?;
                let Some(approach) = track.include(verified.manifest())? else {
                    continue;
                };
                let requested = if approach {
                    options.approach
                } else {
                    options.cruise
                };
                let slot = lib.slot_blocking(app, &name)?;
                let existing = selection_blocking(&slot, &name)?.map(|s| s.receipt.scope);
                let payload: Payload = json(receipt.envelope.payload.as_bytes())?;
                let available = available(&payload, requested)?;
                receipt.scope = union(existing.unwrap_or(MapScope::Vector), available);
                let region = Region {
                    region: name.clone(),
                    revision: verified.revision(),
                    release_id: verified.id().to_owned(),
                    approach,
                    requested,
                    scope: receipt.scope,
                    existing,
                    transfer_bytes: 0,
                };
                matches.push(Candidate {
                    region,
                    receipt: Some(receipt),
                    publisher: publisher.map(|base| format!("{base}/{name}")),
                });
            }
        }
    }
    matches.sort_by_key(|item| !item.region.approach);
    Ok(matches)
}

fn local_blocking(index: &Path, name: &str) -> Result<Option<Receipt>, PublishError> {
    let dir = index.join(name);
    staging::validate_destination_blocking(&dir, "release.json")?;
    let path = dir.join("release.json");
    if !path.try_exists().map_err(|e| io(&path, e))? {
        return Ok(None);
    }
    let local = path
        .to_str()
        .ok_or_else(|| reject("expected UTF-8 release path"))?;
    let envelope = installation::fetch_release_blocking(&format!("file://{local}"))?;
    Ok(Some(Receipt {
        scope: MapScope::Vector,
        envelope,
    }))
}

// Each representable scope includes the vector fallback. A route may add a
// layer to a user's subscribed region, but cannot trade away an existing one.
pub(super) fn union(a: MapScope, b: MapScope) -> MapScope {
    use MapScope::*;
    match (a, b) {
        (Vector, s) | (s, Vector) => s,
        (Scenery, Scenery) => Scenery,
        (Detailed, _) | (_, Detailed) | (Scenery, _) | (_, Scenery) => Detailed,
        (Compact, Compact) => Compact,
        (Silhouette, Silhouette) => Silhouette,
        _ => City,
    }
}

fn available(payload: &Payload, requested: MapScope) -> Result<MapScope, PublishError> {
    use MapScope::*;
    let manifest: RegionManifest = json(payload.manifest.as_bytes())?;
    let allows = |kind| {
        manifest
            .artifacts
            .iter()
            .any(|a| a.kind == kind && payload.policy.allows(a, Usage::Offline))
    };
    let ground = allows(ArtifactKind::TerrainPmtiles) && allows(ArtifactKind::ImageryPmtiles);
    let mesh = allows(ArtifactKind::MeshPmtiles);
    let landmarks = allows(ArtifactKind::Landmark);
    Ok(match requested {
        Detailed if mesh && ground => Detailed,
        Detailed | Scenery if ground => Scenery,
        Detailed | City if mesh && landmarks => City,
        Detailed | City | Compact if mesh => Compact,
        Detailed | City | Silhouette if landmarks => Silhouette,
        _ => Vector,
    })
}

fn installed_blocking(
    lib: &Library,
    app: &str,
    options: Options,
    track: &mut Track,
) -> Result<Vec<Candidate>, PublishError> {
    let mut matches = Vec::new();
    for sub in lib.subscriptions_blocking(app)? {
        let slot = lib.slot_blocking(app, &sub.region)?;
        let verified =
            installation::read_selection_blocking(&slot, &lib.keys(&sub.region), &sub.region)?;
        if let Some(approach) = track.include(verified.manifest())? {
            matches.push(Candidate {
                region: Region {
                    region: sub.region,
                    revision: verified.revision(),
                    release_id: verified.id().to_owned(),
                    approach,
                    requested: if approach {
                        options.approach
                    } else {
                        options.cruise
                    },
                    scope: verified.scope,
                    existing: Some(verified.scope),
                    transfer_bytes: 0,
                },
                receipt: None,
                publisher: None,
            });
        }
    }
    Ok(matches)
}
