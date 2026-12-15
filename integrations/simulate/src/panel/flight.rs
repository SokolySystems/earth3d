//! A route lives only in the host and the worker. The signed index and the
//! installed archive audit are separate so forecast gaps never imply availability.

use super::{Library, PanelJob, PublishError, ResourceAccess, ResourcePanel, paint};
use crate::resources::APP;
use earth3d_publish::library::route::{Options, Report, Sample, Source, Waypoint, samples};
use std::{path::Path, sync::Arc};

pub(super) struct Flight {
    points: Vec<Waypoint>,
    options: Options,
}

pub(super) struct Coverage {
    pub samples: Vec<Sample>,
    pub installed: Result<Report, PublishError>,
    pub forecast: Option<Result<Report, PublishError>>,
}

impl Flight {
    pub fn audit_blocking(
        &self,
        library: &Library,
        index: Option<&Path>,
    ) -> Result<Coverage, PublishError> {
        let samples = samples(&self.points)?;
        let inspect = |source| library.route_blocking(APP, &self.points, self.options, source);
        Ok(Coverage {
            samples,
            installed: inspect(Source::Installed),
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
