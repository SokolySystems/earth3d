//! Coverage picker. Catalog outlines indicate offered geography. Only the
//! colour of the flight track represents the layer-specific audit or plan.

mod projection;
#[cfg(test)]
mod tests;

use super::*;
use earth3d_publish::library::route::{Gap, Report, Sample};
use projection::{Projection, spans};

const FRAME: [f32; 4] = [448., 220., 629., 256.];
const GRID: Rgba8 = Rgba8::rgb(33, 54, 73);
const EDGE: Rgba8 = Rgba8::rgb(87, 153, 192);

struct Shape {
    row: usize,
    ring: Vec<[f32; 2]>,
    area: f32,
}

fn contains_frame([x, y]: [f32; 2]) -> bool {
    let [l, t, w, h] = FRAME;
    (l..=l + w).contains(&x) && (t..=t + h).contains(&y)
}

fn gaps(report: &Report, vector: bool) -> &[Gap] {
    if vector {
        &report.vector_gaps
    } else {
        &report.ground_gaps
    }
}

fn checked_ground(
    panel: &ResourcePanel,
) -> Option<Result<&crate::panel::GroundCheck, &crate::GroundError>> {
    if panel.forecast || panel.vector {
        None
    } else {
        panel.ground_check()
    }
}

fn track_color(panel: &ResourcePanel) -> Rgba8 {
    match checked_ground(panel) {
        Some(Ok(_)) => GREEN,
        Some(Err(_)) => MUTED,
        None => CYAN,
    }
}

fn ground_failure(error: &crate::GroundError, panel: &ResourcePanel) -> String {
    use crate::GroundError::*;
    match error {
        MissingSample { index, kind } => {
            let layer = if *kind == earth3d_core::ArtifactKind::TerrainPmtiles {
                "DEM"
            } else {
                "PHOTO"
            };
            if let Some(sample) = panel.coverage.as_ref().and_then(|c| c.samples.get(*index)) {
                return format!("NO {layer} AT {:.1} KM", sample.distance_m / 1000.);
            }
            "MISSING GROUND SAMPLE"
        }
        Capacity { .. } => "GROUND EXCEEDS MEMORY LIMIT",
        InvalidTile { .. } | Image { .. } => "MISSING OR INVALID GROUND TILE",
        Archive(_) => "GROUND ARCHIVE READ FAILED",
        _ => "GROUND COVERAGE CHECK FAILED",
    }
    .into()
}

fn gap_label(gaps: &[Gap]) -> String {
    if gaps.is_empty() {
        return "NO GAPS".into();
    }
    let metres = gaps.iter().map(|gap| gap.end_m - gap.start_m).sum::<f64>();
    let count = gaps.len();
    let unit = if count == 1 { "GAP" } else { "GAPS" };
    if metres < 1000. {
        format!("{count} {unit}   {:.0} M MISSING", metres.ceil())
    } else {
        format!("{count} {unit}   {:.1} KM MISSING", metres / 1000.)
    }
}

fn shapes(panel: &ResourcePanel, projection: &Projection) -> (Vec<Shape>, bool) {
    let mut shapes = Vec::new();
    let mut budget = 3600_usize;
    let mut limited = false;
    let [x, y, w, h] = FRAME;
    let selected = panel.selected;
    for row in std::iter::once(selected).chain((0..panel.entries.len()).filter(|&r| r != selected))
    {
        let Some((_, entry)) = panel.entries.get(row) else {
            continue;
        };
        let count = entry.footprint.len();
        if count < 4 {
            continue;
        }
        if count > 513 || count > budget || shapes.len() >= 96 {
            limited = true;
            continue;
        }
        let ring: Vec<_> = entry.footprint.iter().map(|p| projection.xy(*p)).collect();
        if ring.iter().all(|p| p[0] < x)
            || ring.iter().all(|p| p[0] > x + w)
            || ring.iter().all(|p| p[1] < y)
            || ring.iter().all(|p| p[1] > y + h)
        {
            continue;
        }
        if ring
            .array_windows()
            .any(|&[a, b]| projection.crosses_seam(a, b))
        {
            limited = true;
            continue;
        }
        let area = ring
            .array_windows()
            .map(|&[[a, b], [c, d]]| a * d - b * c)
            .sum::<f32>()
            .abs()
            * 0.5;
        shapes.push(Shape { row, ring, area });
        budget -= count;
    }
    shapes.sort_by(|a, b| b.area.total_cmp(&a.area));
    (shapes, limited)
}

impl Canvas<'_> {
    fn grid(&mut self, projection: &Projection) -> Draw {
        let [x, y, w, h] = FRAME;
        self.rect(FRAME, BASE)?;
        let [dx, dy] = self.offset;
        self.w.stroke(GRID, 1.)?;
        for n in 1..=5 {
            let col = x + w * n as f32 / 6.;
            self.w.line(col + dx, y + dy, col + dx, y + h + dy)?;
            let [lon, _] = projection.degrees(col, y);
            let suffix = if lon < 0. { "W" } else { "E" };
            self.text(
                col - 26.,
                y + 10.,
                9.,
                MUTED,
                &format!("{:.2}{suffix}", lon.abs()),
            )?;
        }
        for n in 1..=4 {
            let row = y + h * n as f32 / 5.;
            self.w.line(x + dx, row + dy, x + w + dx, row + dy)?;
            let [_, lat] = projection.degrees(x, row);
            if lat.abs() <= 90. {
                let suffix = if lat < 0. { "S" } else { "N" };
                self.text(
                    x + 6.,
                    row - 8.,
                    9.,
                    MUTED,
                    &format!("{:.2}{suffix}", lat.abs()),
                )?;
            }
        }
        Ok(())
    }

    fn polygons(
        &mut self,
        panel: &ResourcePanel,
        projection: &Projection,
    ) -> Result<bool, SceneError> {
        let [dx, dy] = self.offset;
        let [x, y, w, h] = FRAME;
        let (shapes, limited) = shapes(panel, projection);
        let base = self.hits.len();
        for shape in shapes {
            let selected = shape.row == panel.selected;
            let mut points: Vec<_> = shape.ring.iter().map(|[u, v]| [u + dx, v + dy]).collect();
            let hit = Hit {
                control: Control::Row(shape.row),
                bounds: [x + dx, y + dy, w, h].map(|v| v * self.scale),
                polygon: points.iter().map(|&p| p.map(|v| v * self.scale)).collect(),
            };
            let hovered = self.cursor.is_some_and(|p| hit.contains(p));
            points.pop();
            self.w.fill_color(if selected {
                Rgba8::rgba(51, 159, 216, 95)
            } else {
                Rgba8::rgba(61, 116, 155, 45)
            })?;
            self.w.stroke(
                if selected {
                    WHITE
                } else if hovered {
                    CYAN
                } else {
                    EDGE
                },
                if selected { 2.5 } else { 1.2 },
            )?;
            self.w.polygon(PaintMode::FillStroke, &points)?;
            if !self.busy {
                self.hits.push(hit);
            }
        }
        // Small airport packs lie inside larger ground areas. Match the
        // visible stacking order instead of dispatching to the background.
        if let Some(hits) = self.hits.get_mut(base..) {
            hits.reverse();
        }
        Ok(limited)
    }

    fn track(
        &mut self,
        projection: &Projection,
        samples: &[Sample],
        missing: &[Gap],
        covered: Rgba8,
    ) -> Result<bool, SceneError> {
        let Some(parts) = spans(samples, missing) else {
            return Ok(false);
        };
        let [dx, dy] = self.offset;
        for part in parts {
            let a = projection.xy(part.a);
            let b = projection.xy(part.b);
            if projection.crosses_seam(a, b) {
                continue;
            }
            self.w
                .stroke(if part.missing { AMBER } else { covered }, 3.5)?;
            self.w.line(a[0] + dx, a[1] + dy, b[0] + dx, b[1] + dy)?;
        }
        for (sample, tag) in [(samples.first(), "DEP"), (samples.last(), "ARR")] {
            let Some(sample) = sample else {
                continue;
            };
            let [x, y] = projection.xy(sample.position);
            if contains_frame([x, y]) {
                self.w.fill_color(BASE)?;
                self.w.stroke(WHITE, 2.)?;
                self.w.circle(PaintMode::FillStroke, x + dx, y + dy, 4.)?;
                let [left, top, width, height] = FRAME;
                let label_x = if x > left + width - 42. {
                    x - 37.
                } else {
                    x + 9.
                };
                self.text(
                    label_x,
                    y.clamp(top + 8., top + height - 8.),
                    10.,
                    WHITE,
                    tag,
                )?;
            }
        }
        Ok(true)
    }

    fn route_status(&mut self, panel: &ResourcePanel, report: &Report, online: bool) -> Draw {
        let missing = gaps(report, panel.vector);
        let checked = checked_ground(panel);
        let color = track_color(panel);
        let using_base = matches!(checked, Some(Ok(c)) if c.used_base);
        let label = match checked {
            Some(Ok(c)) => format!("{} SAMPLES PASSED", c.samples),
            Some(Err(e)) => ground_failure(e, panel),
            None => format!("PACK EXTENTS   {}", gap_label(missing)),
        };
        let distance = format!("{:.1} KM   {label}", report.length_m / 1000.);
        self.text(
            451.,
            493.,
            12.,
            if (using_base || missing.is_empty()) && !matches!(checked, Some(Err(_))) {
                color
            } else {
                AMBER
            },
            &distance,
        )?;
        let detail = if let Some(Ok(c)) = checked {
            format!(
                "{}   {} DEM   {} PHOTO   {} DECODED",
                if c.used_base { "W/ BASE" } else { "OFFLINE" },
                c.terrain,
                c.imagery,
                size(c.decoded_bytes)
            )
        } else if panel.forecast {
            format!(
                "PLAN   {} PACKS   {} TO FETCH   {}",
                report.regions.len(),
                size(report.transfer_bytes),
                if report.fits { "FITS" } else { "OVER QUOTA" }
            )
        } else {
            format!(
                "OFFLINE   {} PACKS   {} VERIFIED",
                report.regions.len(),
                size(report.reused_bytes)
            )
        };
        self.text(451., 521., 11., MUTED, &detail)?;
        let legend = match checked {
            Some(Ok(_)) => "CHECKED",
            Some(Err(_)) => "FAILED",
            None => "EXTENT",
        };
        self.text(941., 521., 11., color, legend)?;
        self.text(
            1033.,
            521.,
            11.,
            AMBER,
            if using_base { "BASE" } else { "GAP" },
        )?;
        if !panel.forecast
            && !panel.vector
            && (panel.base.is_some() || (report.installed && missing.is_empty()))
        {
            self.button(
                [894., 551., 183., 37.],
                Control::CheckGround,
                GO,
                "CHECK TILES",
            )?;
        } else if online && panel.forecast && report.fits && !report.regions.is_empty() {
            self.button(
                [894., 551., 183., 37.],
                Control::InstallRoute,
                GO,
                "INSTALL ROUTE",
            )?;
        }
        Ok(())
    }

    pub(super) fn chart(&mut self, panel: &ResourcePanel, online: bool) -> Draw {
        self.rect([431., 170., 663., 435.], CARD)?;
        let label = panel
            .entries
            .get(panel.selected)
            .map_or("ROUTE".into(), |(name, _)| title(name, 29));
        self.text(449., 194., 14., WHITE, &label)?;
        if !panel.entries.is_empty() {
            self.button(
                [836., 179., 112., 30.],
                Control::Focus,
                KEY,
                if panel.focus { "FIT VIEW" } else { "ZOOM IN" },
            )?;
            self.button(
                [958., 179., 119., 30.],
                Control::Map(false),
                ACTIVE,
                "MANAGE",
            )?;
        }
        let Some(projection) = Projection::for_panel(panel) else {
            return self.text(451., 256., 12., MUTED, "NO SIGNED FOOTPRINTS");
        };
        self.draw_coverage(panel, online, &projection)
    }

    fn draw_coverage(
        &mut self,
        panel: &ResourcePanel,
        online: bool,
        projection: &Projection,
    ) -> Draw {
        self.grid(projection)?;
        let report = panel.coverage.as_ref().and_then(|c| {
            if panel.forecast {
                c.forecast.as_ref().and_then(|plan| plan.as_ref().ok())
            } else {
                c.installed.as_ref().ok()
            }
        });
        self.w.save()?;
        let [dx, dy] = self.offset;
        let [x, y, w, h] = FRAME;
        self.w.clip_rect(x + dx, y + dy, w, h)?;
        let limited = self.polygons(panel, projection)?;
        let mut plotted = true;
        if let (Some(view), Some(report)) = (&panel.coverage, report) {
            plotted = self.track(
                projection,
                &view.samples,
                gaps(report, panel.vector),
                track_color(panel),
            )?;
        }
        self.w.restore()?;
        if limited || !plotted {
            self.text(
                861.,
                493.,
                10.,
                AMBER,
                if !plotted {
                    "ROUTE HIDDEN"
                } else {
                    "LIMITED OUTLINES"
                },
            )?;
        }
        self.route_controls(panel, report, online)
    }

    fn route_controls(
        &mut self,
        panel: &ResourcePanel,
        report: Option<&Report>,
        online: bool,
    ) -> Draw {
        let Some(view) = &panel.coverage else {
            self.text(
                451.,
                507.,
                12.,
                CYAN,
                "SELECT AN OUTLINE TO CHOOSE A REGION",
            )?;
            return self.text(451., 543., 11., MUTED, "OUTLINES SHOW SIGNED PACK EXTENTS");
        };
        for (x, vector, label) in [(450., false, "GROUND"), (591., true, "BUILDINGS")] {
            self.button(
                [x, 551., 134., 37.],
                Control::Layer(vector),
                if panel.vector == vector { ACTIVE } else { KEY },
                label,
            )?;
        }
        if view.forecast.is_some() {
            self.button(
                [733., 551., 154., 37.],
                Control::Forecast,
                KEY,
                if panel.forecast {
                    "SHOW OFFLINE"
                } else {
                    "SHOW PLAN"
                },
            )?;
        }
        match report {
            Some(r) => self.route_status(panel, r, online),
            None => self.text(
                451.,
                506.,
                12.,
                AMBER,
                if panel.forecast {
                    "PLAN UNAVAILABLE"
                } else {
                    "OFFLINE VERIFICATION FAILED"
                },
            ),
        }
    }
}
