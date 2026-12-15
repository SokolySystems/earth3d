//! A route lives only in the host and the worker. The signed index and the
//! installed archive audit are separate so forecast gaps never imply availability.

use super::{Library, PanelJob, PublishError, ResourceAccess, ResourcePanel, paint};
use crate::{Ground, GroundError, ReadBudget, resources::APP};
use earth3d_publish::library::route::{Options, Report, Sample, Source, Waypoint, samples};
use std::{path::Path, sync::Arc};

pub(super) struct Flight {
    points: Vec<Waypoint>,
    options: Options,
}

#[derive(Clone)]
pub(super) struct Check {
    pub budget: ReadBudget,
    pub limit: u64,
    pub base: Option<crate::BaseEarth>,
}

pub(super) struct Coverage {
    pub samples: Vec<Sample>,
    pub ground: Option<Result<GroundCheck, GroundError>>,
    pub installed: Result<Report, PublishError>,
    pub forecast: Option<Result<Report, PublishError>>,
}

/// Decoded ground payload and successful host queries for one installed route.
/// The worker releases the temporary catalog before handing back the snapshot.
#[derive(Debug)]
pub struct GroundCheck {
    /// The read-only base fills gaps in regional ground coverage.
    pub used_base: bool,
    /// Distinct elevation tiles mounted.
    pub terrain: usize,
    /// Distinct imagery tiles mounted.
    pub imagery: usize,
    /// Bytes of decoded raster payload, excluding renderer and codec overhead.
    pub decoded_bytes: u64,
    /// Centreline positions with finite height and imagery luminance.
    pub samples: usize,
}

impl Flight {
    pub fn audit_blocking(
        &self,
        library: &Library,
        index: Option<&Path>,
        check: Option<Check>,
    ) -> Result<Coverage, PublishError> {
        let samples = samples(&self.points)?;
        let inspect = |source| library.route_blocking(APP, &self.points, self.options, source);
        let mut ground = None;
        let installed = if let Some(Check {
            budget,
            limit,
            base,
        }) = check
        {
            library
                .open_route_blocking(APP, &self.points, self.options)
                .map(|(report, maps)| {
                    let base = base.as_ref().and_then(|b| b.fallback(&report));
                    if base.is_some() || (report.installed && report.ground_gaps.is_empty()) {
                        let points = samples.iter().map(|s| s.position).collect::<Vec<_>>();
                        ground = Some(
                            Ground::from_track_blocking(
                                maps.iter().chain(base),
                                &points,
                                &budget,
                                limit,
                                None,
                            )
                            .map(|g| GroundCheck {
                                used_base: base.is_some(),
                                terrain: g.scenery.elevation_tiles().count(),
                                imagery: g.scenery.imagery_tiles().count(),
                                decoded_bytes: g.decoded_bytes,
                                samples: points.len(),
                            }),
                        );
                    }
                    report
                })
        } else {
            inspect(Source::Installed)
        };
        Ok(Coverage {
            samples,
            ground,
            installed,
            forecast: index.map(|path| inspect(Source::Plan(path))),
        })
    }

    pub fn install_blocking(
        &self,
        library: &Library,
        index: Option<&Path>,
        access: ResourceAccess<'_>,
    ) -> Result<String, PublishError> {
        let (
            Some(index),
            ResourceAccess::Publisher {
                base,
                transfer_bytes,
            },
        ) = (index, access)
        else {
            return Ok("ROUTE DOWNLOAD PAUSED BY HOST".into());
        };
        let report = library.route_blocking(
            APP,
            &self.points,
            self.options,
            Source::Download {
                index,
                publisher: base,
                transfer_bytes,
            },
        )?;
        Ok(match report.next_bytes {
            Some(next) => format!(
                "PAUSED   {} FETCHED   NEXT {next} BYTES",
                paint::size(report.transferred_bytes)
            ),
            None if report.installed => format!(
                "{} REGIONS INSTALLED   {} FETCHED",
                report.regions.len(),
                paint::size(report.transferred_bytes)
            ),
            None => "NO MATCHING REGIONS".into(),
        })
    }
}

impl ResourcePanel {
    /// Share the host archive read pool and set the Check Tiles decoded byte limit.
    /// The default panel uses a separate two-read, 512 KiB pool and 64 MiB of rasters.
    #[must_use]
    pub fn with_ground_budget(budget: ReadBudget, decoded_bytes: u64) -> Self {
        Self {
            ground_budget: Some((budget, decoded_bytes)),
            ..Self::default()
        }
    }

    /// Attach the same authenticated installation used by the flight renderer.
    /// The base stays outside subscription and disk quota totals.
    #[must_use]
    pub fn with_base_earth(mut self, base: crate::BaseEarth) -> Self {
        self.base = Some(base);
        if let Some(coverage) = &mut self.coverage {
            coverage.ground = None;
        }
        self
    }

    /// Last explicit local tile check. Reloading the library or changing route
    /// or subscriptions invalidates it. Signed coverage alone gives None.
    #[must_use]
    pub fn ground_check(&self) -> Option<Result<&GroundCheck, &GroundError>> {
        self.coverage.as_ref()?.ground.as_ref().map(Result::as_ref)
    }

    /// Bind the current Simulate EFB route without copying fix names or IDs.
    /// Returns None while another operation is outstanding. Submit again after
    /// completion when the host flight plan has changed.
    pub fn load_flight(
        &mut self,
        plan: &sim_maplibre::FlightPlan,
        options: Options,
    ) -> Option<PanelJob> {
        self.load_route(crate::route::waypoints(plan), options)
    }

    /// Show a local route on the coverage map. The worker reads signed metadata
    /// and verifies the installed route without requesting publisher data.
    /// Returns None when busy. Pass an empty vector to clear route data.
    pub fn load_route(&mut self, points: Vec<Waypoint>, options: Options) -> Option<PanelJob> {
        if self.busy {
            return None;
        }
        self.flight = (!points.is_empty()).then(|| Arc::new(Flight { points, options }));
        self.map = true;
        self.coverage = None;
        self.forecast = false;
        self.focus = false;
        self.reload()
    }
}
