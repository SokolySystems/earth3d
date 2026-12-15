//! Select regional subscriptions locally along a flight plan. Only the
//! resulting region and layer choices become ordinary library subscriptions.
//! A publisher can infer requested areas from archive URLs, but receives no
//! waypoints, altitude profile or flight identifiers.

mod geometry;
mod input;
mod quota;
mod selection;

use std::path::Path;

use super::{
    Library, MapScope, OpenMap, PublishError, create_dir_blocking, identifier, reject,
    update::{Objects, Update, add},
};
use geometry::Track;
pub(super) use geometry::checked_ring;
pub use geometry::{Sample, centreline, samples};
pub use input::read_geojson_blocking;
use selection::Candidate;
use serde::Serialize;

/// Position of a flight-plan fix. Identifiers and times are unnecessary.
#[derive(Clone, Copy, Debug)]
pub struct Waypoint {
    /// Longitude in degrees.
    pub lon_deg: f64,
    /// Latitude in degrees.
    pub lat_deg: f64,
    /// Planned ellipsoid height in metres, if known.
    pub altitude_m: Option<f64>,
}

/// Region selection distances and preferred offline layers.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Horizontal distance to either side of the flight path.
    pub corridor_m: f64,
    /// Detailed radius around the first position.
    pub departure_m: f64,
    /// Detailed radius around the last position.
    pub arrival_m: f64,
    /// Request approach detail on short chords whose interpolated ellipsoid
    /// height is below this threshold. Unknown heights use cruise detail.
    pub low_altitude_m: f64,
    /// Preferred scope en route.
    pub cruise: MapScope,
    /// Preferred scope at either end and during low flight.
    pub approach: MapScope,
    /// Allow a smaller scope when necessary to fit the shared disk quota.
    /// Existing subscriptions and vector coverage take priority over upgrades.
    pub fit_quota: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            corridor_m: 20_000.,
            departure_m: 30_000.,
            arrival_m: 50_000.,
            low_altitude_m: 1_500.,
            cruise: MapScope::Vector,
            approach: MapScope::Detailed,
            fit_quota: false,
        }
    }
}

/// Input to a route operation. The index is a local snapshot of signed
/// `<region>/release.json` documents. It needs no archive files for planning.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    /// Check only the app's signed, installed archives without network access.
    Installed,
    /// Estimate additional bytes without changing the library or contacting a publisher.
    Plan(&'a Path),
    /// Install the selected regions and keep them for ordinary library refresh.
    Download {
        /// Same local metadata layout as [`Self::Plan`].
        index: &'a Path,
        /// Base directory or HTTPS origin containing per-region subdirectories.
        publisher: &'a str,
        /// One allowance across all selected archives. Metadata is local.
        transfer_bytes: u64,
    },
}

/// Uncovered interval on the route centreline. Distances are from the first fix.
#[derive(Debug, Serialize)]
pub struct Gap {
    /// Start distance in metres.
    pub start_m: f64,
    /// End distance in metres.
    pub end_m: f64,
}

/// One intersecting signed release. Availability refers to declared regional
/// footprints, not to individual tiles inside a sparse archive.
#[derive(Debug, Serialize)]
pub struct Region {
    /// Library region slug.
    pub region: String,
    /// Signed revision selected for this region.
    pub revision: u64,
    /// Immutable signed release identity.
    pub release_id: String,
    /// Whether the region intersects a terminal radius or low chord.
    pub approach: bool,
    /// Desired scope before considering availability and existing subscriptions.
    pub requested: MapScope,
    /// Actual scope after considering grants and existing subscriptions.
    pub scope: MapScope,
    /// The app's current scope, protected against a route downgrade.
    pub existing: Option<MapScope>,
    /// Extra payload after reuse, charged to the first region using each object.
    pub transfer_bytes: u64,
}

impl Region {
    fn minimum_scope(&self) -> MapScope {
        self.existing.unwrap_or(if self.scope == MapScope::Ground {
            MapScope::Ground
        } else {
            MapScope::Vector
        })
    }
}

/// Route coverage and quota forecast. A fully transferred selection may still
/// contain geographic gaps. Use [`Source::Installed`] to audit offline availability.
#[derive(Debug, Serialize)]
pub struct Report {
    /// WGS84 track length.
    pub length_m: f64,
    /// Centreline gaps in the union of signed footprints, using chords up to 2 km.
    pub gaps: Vec<Gap>,
    /// Centreline outside every selected paired terrain and imagery footprint.
    pub ground_gaps: Vec<Gap>,
    /// Centreline outside every selected city vector footprint.
    pub vector_gaps: Vec<Gap>,
    /// Selected regional subscriptions, terminal and low-altitude packs first.
    pub regions: Vec<Region>,
    /// Sum of unique selected objects before reuse.
    pub selected_bytes: u64,
    /// Verified local bytes including reusable chunks.
    pub reused_bytes: u64,
    /// Missing archive bytes before any transfer in this call.
    pub transfer_bytes: u64,
    /// Peak library archive bytes including staging.
    pub peak_bytes: u64,
    /// Library-wide disk quota.
    pub quota_bytes: Option<u64>,
    /// True when the whole selection can be admitted within the disk quota.
    pub fits: bool,
    /// Bytes fetched in this call.
    pub transferred_bytes: u64,
    /// Next indivisible range size if paused for the transfer allowance.
    pub next_bytes: Option<u64>,
    /// True for checked installed selections or completed downloads.
    pub installed: bool,
}

impl Library {
    /// Resolve a local flight plan on a blocking worker. A download checks the
    /// union quota before fetching and stages all payloads before switching
    /// any per-region receipt. Repeat with the same input to resume.
    ///
    /// # Errors
    ///
    /// Rejects invalid routes, invalid release metadata, unavailable required
    /// layers, failed transfers and downloads that exceed disk quota.
    pub fn route_blocking(
        &self,
        app: &str,
        waypoints: &[Waypoint],
        options: Options,
        source: Source<'_>,
    ) -> Result<Report, PublishError> {
        self.resolve_blocking(app, waypoints, options, source, drop)
    }

    /// Audit installed releases and retain the verified file handles in report
    /// order. Consumers can decode the same snapshot without reopening each
    /// subscription or hashing every archive twice. The caller must check gaps.
    ///
    /// # Errors
    ///
    /// Rejects invalid route settings and unavailable or untrusted subscriptions.
    pub fn open_route_blocking(
        &self,
        app: &str,
        waypoints: &[Waypoint],
        options: Options,
    ) -> Result<(Report, Vec<OpenMap>), PublishError> {
        let mut maps = Vec::new();
        let report = self.resolve_blocking(app, waypoints, options, Source::Installed, |map| {
            maps.push(map)
        })?;
        Ok((report, maps))
    }

    fn resolve_blocking(
        &self,
        app: &str,
        waypoints: &[Waypoint],
        options: Options,
        source: Source<'_>,
        mut opened: impl FnMut(OpenMap),
    ) -> Result<Report, PublishError> {
        identifier(app)?;
        if [options.approach, options.cruise].contains(&MapScope::Ground) {
            return Err(reject(
                "choose a city preference, standalone ground is included automatically",
            ));
        }
        if !options.low_altitude_m.is_finite()
            || [options.corridor_m, options.departure_m, options.arrival_m]
                .iter()
                .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(reject("invalid flight corridor settings"));
        }
        let mut track = Track::new(waypoints, options)?;
        let _writer = matches!(source, Source::Download { .. })
            .then(|| self.writer_blocking())
            .transpose()?;
        let matches = selection::select_blocking(self, app, source, options, &mut track)?;
        let (stored, quota_bytes) = self.budget_blocking()?;
        let mut report = Report {
            length_m: track.length,
            gaps: Vec::new(),
            ground_gaps: Vec::new(),
            vector_gaps: Vec::new(),
            regions: Vec::new(),
            selected_bytes: 0,
            reused_bytes: 0,
            transfer_bytes: 0,
            peak_bytes: stored,
            quota_bytes,
            fits: true,
            transferred_bytes: 0,
            next_bytes: None,
            installed: matches!(source, Source::Installed) && !matches.is_empty(),
        };
        let mut updates = report.forecast_blocking(self, app, matches, stored, &mut opened)?;
        if options.fit_quota
            && !report.fits
            && let Some(limit) = quota_bytes
        {
            let candidates = quota::fit(
                std::mem::take(&mut report.regions),
                updates,
                limit.saturating_sub(stored),
            )?;
            updates = report.forecast_blocking(self, app, candidates, stored, &mut opened)?;
        }
        report.gaps = track.gaps(&report.regions, |_| true);
        report.ground_gaps = track.gaps(&report.regions, |s| {
            matches!(s, MapScope::Ground | MapScope::Scenery | MapScope::Detailed)
        });
        report.vector_gaps = track.gaps(&report.regions, |s| s != MapScope::Ground);
        if let Source::Download { transfer_bytes, .. } = source {
            report.install_blocking(self, app, updates, transfer_bytes)?;
        }
        Ok(report)
    }
}

impl Report {
    fn forecast_blocking(
        &mut self,
        lib: &Library,
        app: &str,
        matches: Vec<Candidate>,
        stored: u64,
        opened: &mut impl FnMut(OpenMap),
    ) -> Result<Vec<Update>, PublishError> {
        self.peak_bytes = stored;
        self.selected_bytes = 0;
        self.reused_bytes = 0;
        self.transfer_bytes = 0;
        let mut objects = Objects::default();
        let mut updates = Vec::new();
        for candidate in matches {
            if let Some(update) = self.assess_blocking(lib, app, candidate, &mut objects, opened)? {
                updates.push(update);
            }
        }
        self.fits = (self.peak_bytes == stored && self.transfer_bytes == 0)
            || self
                .quota_bytes
                .is_none_or(|limit| self.peak_bytes <= limit);
        Ok(updates)
    }

    fn assess_blocking(
        &mut self,
        lib: &Library,
        app: &str,
        candidate: Candidate,
        objects: &mut Objects,
        opened: &mut impl FnMut(OpenMap),
    ) -> Result<Option<Update>, PublishError> {
        let Candidate {
            mut region,
            receipt,
            publisher,
        } = candidate;
        let name = &region.region;
        let update = if let Some(receipt) = receipt {
            let dir = lib.slot_blocking(app, name)?;
            let update = lib.assess_blocking(
                &dir,
                name,
                receipt,
                publisher,
                objects,
                (self.peak_bytes, self.quota_bytes),
            )?;
            self.peak_bytes = update.plan.peak_bytes;
            self.selected_bytes = add(self.selected_bytes, update.plan.selected_bytes)?;
            self.reused_bytes = add(self.reused_bytes, update.plan.reused_bytes)?;
            self.transfer_bytes = add(self.transfer_bytes, update.plan.transfer_bytes)?;
            region.transfer_bytes = update.plan.transfer_bytes;
            Some(update)
        } else {
            let active = lib.open_blocking(app, name)?;
            if active.verified().id() != region.release_id
                || active.verified().scope != region.scope
            {
                return Err(reject(format!(
                    "subscription changed during route audit for {name}"
                )));
            }
            for art in &active.verified().manifest().artifacts {
                if objects.insert(art)? {
                    self.selected_bytes = add(self.selected_bytes, art.size_bytes)?;
                }
            }
            self.reused_bytes = self.selected_bytes;
            opened(active);
            None
        };
        self.regions.push(region);
        Ok(update)
    }

    fn install_blocking(
        &mut self,
        lib: &Library,
        app: &str,
        updates: Vec<Update>,
        limit: u64,
    ) -> Result<(), PublishError> {
        if !self.fits {
            return Err(reject(format!(
                "route exceeds archive quota at {} bytes",
                self.peak_bytes
            )));
        }
        let objects = lib.objects();
        create_dir_blocking(&objects)?;
        let mut transfer = super::mirror::Transfer::publisher(limit);
        for update in &updates {
            self.next_bytes = update.fetch_blocking(&objects, &mut transfer, &lib.publisher)?;
            self.transferred_bytes = limit - transfer.remaining;
            if self.next_bytes.is_some() {
                return Ok(());
            }
        }
        for (region, update) in self.regions.iter().zip(updates) {
            let name = &region.region;
            update.activate_blocking(&lib.slot_blocking(app, name)?, name, &lib.keys(name))?;
        }
        self.installed = !self.regions.is_empty();
        Ok(())
    }
}
