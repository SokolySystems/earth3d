//! Offline scenery controls for a Simulate vector overlay. The host draws the
//! panel and dispatches one returned job at a time to a blocking worker.

#[cfg(feature = "lan")]
mod devices;
#[cfg(feature = "lan")]
pub use devices::LocalNetwork;
mod updates;
pub use updates::UpdatePoll;
mod flight;
#[cfg(test)]
pub(crate) mod grid;
pub use flight::GroundCheck;
mod paint;
pub use paint::DrawError;
#[cfg(test)]
mod tests;

use super::{ResourceAccess, WorldResources};
use earth3d_publish::{
    PublishError,
    download::release::MapScope,
    library::{AppStorage, Library, RegionOffer, RegionStorage, TierOffer},
};
use std::{collections::BTreeMap, path::Path};

const PAGE: usize = 7;

#[derive(Default)]
struct Entry {
    saved: Option<RegionStorage>,
    tiers: Vec<TierOffer>,
    footprint: Vec<[f64; 2]>,
}

impl Entry {
    fn preferred(&self) -> Option<MapScope> {
        self.saved
            .as_ref()
            .map(|s| s.interest.scope)
            .or_else(|| self.tiers.first().map(|t| t.scope))
    }
}

enum Request {
    Updates(updates::Task),
    #[cfg(feature = "lan")]
    Review(String, bool),
    #[cfg(feature = "lan")]
    Device(Box<devices::Task>),
    Inspect,
    CheckGround(flight::Check),
    InstallRoute,
    Apply(String, MapScope, bool),
    Remove(String),
}

/// A single user operation. Does not retain publisher addresses or credentials.
pub struct PanelJob(Request, Option<std::sync::Arc<flight::Flight>>);

/// Updated panel contents, ready to move from the I/O worker to the UI.
pub struct PanelSnapshot {
    /// Network and mirror traffic over the lifetime of the host's library.
    pub traffic: earth3d_publish::library::DeliveryTraffic,
    /// Local counters for one completed or paused paired download. Archive
    /// payload excludes announcement, pairing and signed metadata traffic.
    #[cfg(feature = "lan")]
    pub device_transfer: Option<Box<earth3d_publish::library::MirrorProgress>>,
    #[cfg(feature = "lan")]
    review: Option<devices::Review>,
    delay: std::time::Duration,
    status: AppStorage,
    offers: Vec<RegionOffer>,
    coverage: Option<flight::Coverage>,
    notice: Result<String, PublishError>,
}

impl PanelJob {
    /// Read local metadata and apply at most one explicit change. The optional
    /// local index contains signed releases. Downloads, route installs and
    /// opted-in updates require separate publisher access. Offline mode
    /// declines all network work, including an outstanding invitation.
    ///
    /// # Errors
    ///
    /// Fails for invalid flight geometry or an unreadable inventory. Transfer errors
    /// accompany a fresh snapshot so a queued tier remains visible.
    pub fn run_blocking(
        self,
        library: &Library,
        index: Option<&Path>,
        access: ResourceAccess<'_>,
    ) -> Result<PanelSnapshot, PublishError> {
        let mut resources = WorldResources::load_blocking(library)?;
        let flight = self.1.clone();
        let check = match &self.0 {
            Request::CheckGround(check) => Some(check.clone()),
            _ => None,
        };
        #[cfg(feature = "lan")]
        let review = match &self.0 {
            Request::Review(region, installed) => {
                Some(devices::Review::read_blocking(library, region, *installed)?)
            }
            _ => None,
        };
        #[cfg(feature = "lan")]
        let mut device_transfer = None;
        let mut delay = updates::BACKOFF;
        let notice = self.change_blocking(
            &mut resources,
            library,
            index,
            access,
            &mut delay,
            #[cfg(feature = "lan")]
            &mut device_transfer,
        );
        let coverage = flight
            .as_ref()
            .map(|f| f.audit_blocking(library, index, check))
            .transpose()?;
        Ok(PanelSnapshot {
            traffic: library.delivery_traffic(),
            #[cfg(feature = "lan")]
            review,
            #[cfg(feature = "lan")]
            device_transfer,
            delay,
            status: resources.status_blocking()?,
            coverage,
            offers: library.catalog_blocking(index)?,
            notice,
        })
    }

    fn change_blocking(
        self,
        resources: &mut WorldResources<'_>,
        library: &Library,
        index: Option<&Path>,
        access: ResourceAccess<'_>,
        delay: &mut std::time::Duration,
        #[cfg(feature = "lan")] device_transfer: &mut Option<
            Box<earth3d_publish::library::MirrorProgress>,
        >,
    ) -> Result<String, PublishError> {
        let (region, tier, download) = match self.0 {
            Request::Updates(task) => {
                return task.run_blocking(
                    library,
                    access,
                    delay,
                    #[cfg(feature = "lan")]
                    device_transfer,
                );
            }
            #[cfg(feature = "lan")]
            Request::Review(..) => return Ok(String::new()),
            #[cfg(feature = "lan")]
            Request::Device(task) => {
                return task.run_blocking(resources, library, access, device_transfer);
            }
            Request::CheckGround(..) => return Ok("LOCAL GROUND CHECK   NO DOWNLOAD".into()),
            Request::Inspect => {
                return Ok(if self.1.is_some() {
                    "LINES SHOW COVERAGE BY SIGNED PACK EXTENT"
                } else {
                    ""
                }
                .into());
            }
            Request::InstallRoute => {
                return match self.1 {
                    Some(flight) => flight.install_blocking(library, index, access),
                    None => Ok("NO ROUTE SELECTED".into()),
                };
            }
            Request::Remove(region) => {
                resources.remove_blocking(&region)?;
                return Ok("REMOVED FROM SIMULATE. ARCHIVES KEPT IN LIBRARY".into());
            }
            Request::Apply(region, tier, download) => (region, tier, download),
        };
        let access = if download {
            access
        } else {
            ResourceAccess::Offline
        };
        if download && !matches!(access, ResourceAccess::Publisher { .. }) {
            return Ok("DOWNLOAD PAUSED BY HOST".into());
        }
        resources.request_blocking(&region, tier)?;
        let Some(step) = resources.step_blocking(access) else {
            return Ok("NO QUEUED REQUEST".into());
        };
        let Some(update) = step.result? else {
            return Ok("REQUEST REMOVED".into());
        };
        let Some(progress) = update.progress else {
            return Ok("REQUEST SAVED. LAYERS NOT AVAILABLE LOCALLY".into());
        };
        Ok(match progress.next_bytes {
            Some(bytes) => format!("PAUSED. NEXT PART NEEDS {bytes} BYTES"),
            None => format!(
                "INSTALLED AND VERIFIED. {} TRANSFERRED",
                paint::size(progress.transferred_bytes)
            ),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Follow(bool),
    PauseActive,
    #[cfg(feature = "lan")]
    Device(devices::Action),
    Row(usize),
    Previous,
    Next,
    Tier(MapScope),
    Local,
    Download,
    Remove,
    Cancel,
    Reload,
    Map(bool),
    Focus,
    Layer(bool),
    Forecast,
    CheckGround,
    InstallRoute,
}

struct Hit {
    bounds: [f32; 4],
    polygon: Vec<[f32; 2]>,
    control: Control,
}

impl Hit {
    fn contains(&self, [x, y]: [f32; 2]) -> bool {
        let [left, top, w, h] = self.bounds;
        if !(left..left + w).contains(&x) || !(top..top + h).contains(&y) {
            return false;
        }
        self.polygon.is_empty()
            || self
                .polygon
                .array_windows()
                .fold(false, |inside, &[[ax, ay], [bx, by]]| {
                    inside ^ ((ay > y) != (by > y) && x < ax + (bx - ax) * (y - ay) / (by - ay))
                })
    }
}

/// Retained interaction state. Only committed subscriptions and explicit
/// requests survive closing this view. No network work runs in the draw loop.
#[derive(Default)]
pub struct ResourcePanel {
    traffic: earth3d_publish::library::DeliveryTraffic,
    updates: updates::Schedule,
    #[cfg(feature = "lan")]
    devices: devices::Devices,
    entries: Vec<(String, Entry)>,
    status: Option<AppStorage>,
    selected: usize,
    map: bool,
    focus: bool,
    vector: bool,
    forecast: bool,
    flight: Option<std::sync::Arc<flight::Flight>>,
    coverage: Option<flight::Coverage>,
    ground_budget: Option<(crate::ReadBudget, u64)>,
    base: Option<crate::BaseEarth>,
    tier: Option<MapScope>,
    confirm: bool,
    busy: bool,
    notice: String,
    hits: Vec<Hit>,
    vertices: Vec<sim_render::VectorVertex>,
}

impl ResourcePanel {
    fn start(&mut self, request: Request) -> Option<PanelJob> {
        if self.busy {
            return None;
        }
        self.busy = true;
        self.confirm = false;
        self.hits.clear();
        Some(PanelJob(request, self.flight.clone()))
    }

    /// Load the panel on first display or after external library changes.
    /// Returns None while a previous job is outstanding.
    pub fn reload(&mut self) -> Option<PanelJob> {
        self.start(Request::Inspect)
    }

    /// Apply the worker result. On failure, return the detailed error for
    /// host diagnostics. The on-screen message never contains paths or URLs.
    pub fn finish(&mut self, result: Result<PanelSnapshot, PublishError>) -> Option<PublishError> {
        self.busy = false;
        let checking = self.updates.active.is_some();
        self.updates.finish(&result);
        #[cfg(feature = "lan")]
        let result = {
            let mut result = result;
            if result.is_err() {
                self.devices.review = None;
            }
            self.devices
                .finished(result.as_mut().ok().and_then(|s| s.review.take()));
            result
        };
        self.hits.clear();
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(e) => {
                self.notice = "LIBRARY UNAVAILABLE. CHECK STORAGE AND RELOAD".into();
                self.entries.clear();
                self.coverage = None;
                self.status = None;
                return Some(e);
            }
        };
        self.traffic = snapshot.traffic;
        self.coverage = snapshot.coverage;
        if self.coverage.as_ref().is_none_or(|c| c.forecast.is_none()) {
            self.forecast = false;
        }
        let selected = self.entries.get(self.selected).map(|(id, _)| id);
        let mut rows = BTreeMap::<String, Entry>::new();
        let mut status = snapshot.status;
        for row in status.regions.drain(..) {
            let region = row.interest.region.clone();
            rows.entry(region).or_default().saved = Some(row);
        }
        for offer in snapshot.offers {
            let row = rows.entry(offer.region).or_default();
            row.tiers = offer.tiers;
            row.footprint = offer.footprint;
        }
        self.selected = rows
            .keys()
            .position(|s| Some(s) == selected)
            .unwrap_or_default();
        let draft = self.tier.filter(|tier| {
            checking
                && selected.is_some_and(|name| {
                    rows.get(name)
                        .is_some_and(|e| e.tiers.iter().any(|t| t.scope == *tier))
                })
        });
        self.updates.reconcile(&rows);
        self.entries = rows.into_iter().collect();
        self.status = Some(status);
        self.choose(self.selected);
        self.tier = draft.or(self.tier);
        self.report(snapshot.notice, checking)
    }

    fn report(
        &mut self,
        notice: Result<String, PublishError>,
        checking: bool,
    ) -> Option<PublishError> {
        match notice {
            Ok(text) => {
                self.notice = if !text.is_empty() {
                    text
                } else if !self.entries.is_empty() {
                    "SELECT A REGION AND A LAYER SET".into()
                } else if self.base.is_some() {
                    "BASE EARTH READY   NO REGIONAL PACKS".into()
                } else {
                    "NO REGIONAL PACKS".into()
                };
                None
            }
            Err(e) => {
                self.notice = match &e {
                    PublishError::Release(msg) if msg.contains("quota exceeded") => {
                        "QUOTA EXCEEDED. SELECT A SMALLER LAYER SET"
                    }
                    PublishError::Release(msg)
                        if msg.contains("automatic update publisher changed") =>
                    {
                        "PUBLISHER CHANGED. STOP AND RESELECT AUTOMATIC UPDATES"
                    }
                    _ if checking => "AUTOMATIC UPDATE FAILED. RETRY IN FIVE MINUTES",
                    _ => "CHANGE FAILED. CHECK SOURCE AND RETRY",
                }
                .into();
                Some(e)
            }
        }
    }

    fn choose(&mut self, row: usize) {
        self.selected = row;
        self.tier = self.entries.get(row).and_then(|(_, e)| e.preferred());
        self.confirm = false;
    }

    /// Whether moving the pointer changes the highlighted control. The host
    /// can reuse the same vertex buffer for motion inside a single control.
    #[must_use]
    pub fn hover_changed(&self, old: Option<[f32; 2]>, new: Option<[f32; 2]>) -> bool {
        self.hits
            .iter()
            .any(|h| old.is_some_and(|p| h.contains(p)) != new.is_some_and(|p| h.contains(p)))
    }

    /// Hit-test a primary click in the same physical pixels as the last draw.
    /// Redraw after every click. Dispatch a returned job before calling finish.
    pub fn click(&mut self, pixel: [f32; 2]) -> Option<PanelJob> {
        let control = self.hits.iter().find(|h| h.contains(pixel))?.control;
        self.hits.clear();
        self.notice.clear();
        match control {
            Control::PauseActive => self.updates.pause_active(),
            Control::Follow(on) => {
                let (name, _) = self.entries.get(self.selected)?;
                self.updates.reset(name);
                let task = if on {
                    updates::Task::Follow(name.clone(), self.tier?)
                } else {
                    updates::Task::Pause(name.clone())
                };
                return self.start(Request::Updates(task));
            }
            #[cfg(feature = "lan")]
            Control::Device(action) => return self.click_device(action),
            Control::Reload => return self.reload(),
            Control::Map(enabled) => {
                self.map = enabled;
                self.confirm = false;
            }
            Control::Focus => self.focus = !self.focus,
            Control::Layer(vector) => self.vector = vector,
            Control::Forecast => self.forecast = !self.forecast,
            Control::CheckGround => {
                let (budget, limit) = match &self.ground_budget {
                    Some(limits) => limits.clone(),
                    None => (crate::ReadBudget::new(2, 512 << 10)?, 64 << 20),
                };
                return self.start(Request::CheckGround(flight::Check {
                    budget,
                    limit,
                    base: self.base.clone(),
                }));
            }
            Control::InstallRoute => {
                self.forecast = false;
                return self.start(Request::InstallRoute);
            }
            Control::Row(row) => self.choose(row),
            Control::Next => self.choose((self.selected / PAGE + 1) * PAGE),
            Control::Previous => self.choose((self.selected / PAGE).saturating_sub(1) * PAGE),
            Control::Tier(tier) => self.tier = Some(tier),
            Control::Remove if !self.confirm => self.confirm = true,
            Control::Cancel => self.confirm = false,
            Control::Remove => {
                let (name, _) = self.entries.get(self.selected)?;
                return self.start(Request::Remove(name.clone()));
            }
            Control::Local | Control::Download => {
                let (name, _) = self.entries.get(self.selected)?;
                return self.start(Request::Apply(
                    name.clone(),
                    self.tier?,
                    control == Control::Download,
                ));
            }
        }
        None
    }
}
