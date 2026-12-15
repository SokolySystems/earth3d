//! Flight Hub logical coordinates. Drawing and hit testing share one transform.

mod chart;
#[cfg(feature = "lan")]
mod devices;

use super::{Control, Entry, Hit, MapScope, PAGE, ResourcePanel};
use indicate_instrument_scene::{
    Anchor, HAlign, LayerId, PaintMode, Rgba8, SceneError, SceneWriter, VAlign,
};
use sim_render::VectorVertex;
use thiserror::Error;

const W: f32 = 1120.;
const H: f32 = 680.;
const BASE: Rgba8 = Rgba8::rgb(10, 16, 26);
const CARD: Rgba8 = Rgba8::rgb(18, 28, 44);
const KEY: Rgba8 = Rgba8::rgb(29, 46, 68);
const ACTIVE: Rgba8 = Rgba8::rgb(32, 79, 119);
const WHITE: Rgba8 = Rgba8::rgb(235, 245, 255);
const MUTED: Rgba8 = Rgba8::rgb(163, 185, 206);
const CYAN: Rgba8 = Rgba8::rgb(118, 220, 255);
const GREEN: Rgba8 = Rgba8::rgb(126, 233, 182);
const AMBER: Rgba8 = Rgba8::rgb(255, 187, 103);
const GO: Rgba8 = Rgba8::rgb(26, 111, 83);
type Draw = Result<(), SceneError>;

/// Failure constructing a flight overlay.
#[derive(Debug, Error)]
pub enum DrawError {
    /// Writing an Indicate command failed.
    #[error("cannot compose world resources {0:?}")]
    Scene(SceneError),
    /// Tessellating the scene for the Simulate compositor failed.
    #[error("cannot tessellate world resources")]
    Mesh(#[from] sim_indicate::PanelError),
}

impl From<SceneError> for DrawError {
    fn from(value: SceneError) -> Self {
        Self::Scene(value)
    }
}

pub(super) fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for unit in ["B", "KIB", "MIB", "GIB", "TIB", "PIB"] {
        if n < 1024. {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    format!("{n:.1} EIB")
}

fn label(tier: MapScope) -> &'static str {
    match tier {
        MapScope::Ground => "TERRAIN AND IMAGERY",
        MapScope::Vector => "BUILDINGS",
        MapScope::Compact => "BUILDINGS AND MESH",
        MapScope::Scenery => "BUILDINGS AND GROUND",
        MapScope::Silhouette => "BUILDINGS AND LANDMARKS",
        MapScope::City => "MESH CITY AND LANDMARKS",
        MapScope::Detailed => "FULL CITY AND GROUND",
    }
}

fn title(region: &str, limit: usize) -> String {
    let name = region.to_ascii_uppercase().replace(['-', '_'], " ");
    if name.len() <= limit {
        return name;
    }
    let start = name.chars().take(limit - 9).collect::<String>();
    let end = name
        .chars()
        .skip(name.len().saturating_sub(6))
        .collect::<String>();
    format!("{start}...{end}")
}

struct Canvas<'a> {
    w: SceneWriter<'a>,
    scale: f32,
    offset: [f32; 2],
    cursor: Option<[f32; 2]>,
    hits: Vec<Hit>,
    busy: bool,
}

impl Canvas<'_> {
    fn rect(&mut self, [x, y, w, h]: [f32; 4], color: Rgba8) -> Draw {
        let [dx, dy] = self.offset;
        self.w.fill_color(color)?;
        self.w.rect(PaintMode::Fill, x + dx, y + dy, w, h)
    }

    fn text(&mut self, x: f32, y: f32, pt: f32, color: Rgba8, text: &str) -> Draw {
        self.w.fill_color(color)?;
        self.w.text(
            x + self.offset[0],
            y + self.offset[1],
            pt,
            Anchor {
                h: HAlign::Left,
                v: VAlign::Middle,
            },
            text,
        )
    }

    fn button(&mut self, rect: [f32; 4], action: Control, fill: Rgba8, text: &str) -> Draw {
        let [x, y, w, h] = rect;
        let [dx, dy] = self.offset;
        let hit = Hit {
            control: action,
            polygon: Vec::new(),
            bounds: [x + dx, y + dy, w, h].map(|v| v * self.scale),
        };
        self.rect(rect, if self.busy { KEY } else { fill })?;
        if !self.busy {
            if self.cursor.is_some_and(|p| hit.contains(p)) {
                self.w.stroke(CYAN, 2.)?;
                self.w
                    .rect(PaintMode::Stroke, x + dx + 1., y + dy + 1., w - 2., h - 2.)?;
            }
            self.hits.push(hit);
        }
        if !text.is_empty() {
            self.w.fill_color(if self.busy { MUTED } else { WHITE })?;
            self.w.text(
                x + dx + w * 0.5,
                y + dy + h * 0.5,
                12.,
                Anchor {
                    h: HAlign::Center,
                    v: VAlign::Middle,
                },
                text,
            )?;
        }
        Ok(())
    }

    fn summary(&mut self, panel: &ResourcePanel) -> Draw {
        self.text(26., 39., 22., WHITE, "WORLD RESOURCES")?;
        #[cfg(feature = "lan")]
        self.device_tab(panel)?;
        for (x, on, label) in [(623., false, "LAYERS"), (789., true, "COVERAGE")] {
            self.button(
                [x, 20., 154., 36.],
                Control::Map(on),
                if panel.map == on { ACTIVE } else { KEY },
                label,
            )?;
        }
        self.button([956., 20., 138., 36.], Control::Reload, KEY, "RELOAD")?;
        self.rect([26., 76., 1068., 78.], CARD)?;
        let Some(view) = &panel.status else {
            return Ok(());
        };
        let used = view.storage.stored_bytes;
        let quota = view.storage.quota_bytes;
        let limit = quota.map(size).unwrap_or("NO LIMIT".into());
        self.text(44., 98., 11., MUTED, "LIBRARY USAGE")?;
        self.text(44., 125., 14., WHITE, &format!("{} / {limit}", size(used)))?;
        if let Some(max) = quota {
            self.rect([26., 151., 378., 3.], KEY)?;
            let ratio = (used as f64 / max.max(1) as f64).min(1.) as f32;
            if ratio > 0. {
                self.rect(
                    [26., 151., 378. * ratio, 3.],
                    if used > max { AMBER } else { CYAN },
                )?;
            }
        }
        for (x, name, n, color) in [
            (432., "SIMULATE", view.usage.selected_bytes, WHITE),
            (652., "SHARED WITH APPS", view.usage.shared_bytes, CYAN),
            (893., "EXCLUSIVE", view.usage.exclusive_bytes, GREEN),
        ] {
            self.text(x, 98., 11., MUTED, name)?;
            self.text(x, 125., 15., color, &size(n))?;
        }
        Ok(())
    }

    fn regions(&mut self, panel: &ResourcePanel) -> Draw {
        let first = panel.selected / PAGE * PAGE;
        self.text(
            26.,
            187.,
            12.,
            CYAN,
            &format!("REGIONS   {}", panel.entries.len()),
        )?;
        if panel.entries.is_empty()
            && let Some(base) = &panel.base
        {
            self.rect([26., 211., 381., 94.], CARD)?;
            self.text(42., 233., 13., WHITE, "BASE EARTH")?;
            self.text(
                42.,
                259.,
                11.,
                GREEN,
                &format!("BUNDLED   {}   READ ONLY", size(base.archive_bytes())),
            )?;
            self.text(42., 283., 10., MUTED, "OUTSIDE LIBRARY QUOTA")?;
            return Ok(());
        }
        if first > 0 {
            self.button([251., 171., 74., 29.], Control::Previous, KEY, "PREV")?;
        }
        if first + PAGE < panel.entries.len() {
            self.button([333., 171., 74., 29.], Control::Next, KEY, "NEXT")?;
        }
        for (row, (id, entry)) in panel.entries.iter().enumerate().skip(first).take(PAGE) {
            let y = 211. + (row - first) as f32 * 57.;
            let selected = panel.selected == row;
            self.button(
                [26., y, 381., 52.],
                Control::Row(row),
                if selected { ACTIVE } else { CARD },
                "",
            )?;
            if selected {
                self.rect([26., y, 4., 52.], CYAN)?;
            }
            self.text(42., y + 17., 13., WHITE, &title(id, 30))?;
            let (state, color) = match &entry.saved {
                None => ("AVAILABLE".into(), MUTED),
                Some(r) if r.usage.missing_objects > 0 => ("MISSING FILES".into(), AMBER),
                Some(r) if r.interest.pending => ("QUEUED".into(), AMBER),
                Some(r) => (
                    format!("INSTALLED   {}", size(r.usage.selected_bytes)),
                    GREEN,
                ),
            };
            self.text(42., y + 36., 10., color, &state)?;
        }
        Ok(())
    }

    fn base_details(&mut self, base: &crate::BaseEarth) -> Draw {
        self.text(452., 206., 15., WHITE, "BASE EARTH   OFFLINE")?;
        self.text(
            452.,
            241.,
            11.,
            CYAN,
            "COARSE TERRAIN AND IMAGERY   85 S TO 85 N",
        )?;
        self.text(
            452.,
            271.,
            11.,
            MUTED,
            "ADD REGIONS FOR AIRPORT AND CITY DETAIL",
        )?;
        self.text(452., 324., 12., WHITE, "SOURCES")?;
        let mut line = String::new();
        let mut y = 355.;
        for word in base.attribution().split_whitespace() {
            if line.len() + word.len() > 70 {
                self.text(452., y, 10., MUTED, &line)?;
                y += 20.;
                if y > 582. {
                    return Ok(());
                }
                line.clear();
            }
            // Indicate rejects a whole scene on one unsupported glyph. Keep
            // the unabridged signed text available via BaseEarth::attribution.
            line.extend(word.chars().take(70).map(|c| match c.to_ascii_uppercase() {
                glyph @ ('A'..='Z' | '0'..='9' | '/' | '.' | '-') => glyph,
                'ö' | 'Ö' => 'O',
                _ => ' ',
            }));
            line.push(' ');
        }
        self.text(452., y, 10., MUTED, &line)
    }

    fn details(&mut self, panel: &ResourcePanel, online: bool) -> Draw {
        self.rect([431., 170., 663., 435.], CARD)?;
        let Some((id, entry)) = panel.entries.get(panel.selected) else {
            if let Some(base) = &panel.base {
                return self.base_details(base);
            }
            self.text(452., 206., 15., WHITE, "NO MAPS TO DISPLAY")?;
            return self.text(
                452.,
                239.,
                11.,
                MUTED,
                "LOAD A SIGNED INDEX OR A SHARED LIBRARY",
            );
        };
        self.text(452., 200., 16., WHITE, &title(id, 44))?;
        let installed = entry
            .saved
            .as_ref()
            .and_then(|s| s.interest.active.as_ref());
        let current = installed
            .map(|s| format!("ACTIVE   {}   REV {}", label(s.scope), s.revision))
            .unwrap_or("NO ACTIVE MAP".into());
        self.text(452., 229., 11., MUTED, &current)?;
        if panel.confirm {
            return self.removal(entry);
        }
        self.text(452., 268., 11., CYAN, "LAYER SET")?;
        self.text(927., 268., 11., MUTED, "PACK SIZE")?;
        for (index, tier) in entry.tiers.iter().enumerate() {
            let y = 284. + index as f32 * 38.;
            let selected = Some(tier.scope) == panel.tier;
            self.button(
                [452., y, 621., 34.],
                Control::Tier(tier.scope),
                if selected { ACTIVE } else { KEY },
                "",
            )?;
            if selected {
                self.rect([452., y, 4., 34.], CYAN)?;
            }
            self.text(470., y + 17., 12., WHITE, label(tier.scope))?;
            self.text(927., y + 17., 12., WHITE, &size(tier.archive_bytes))?;
        }
        if entry.tiers.is_empty() {
            self.text(452., 308., 12., AMBER, "NO TRUSTED RELEASE AVAILABLE")?;
        }
        if let Some(r) = &entry.saved {
            let text = format!(
                "SHARED   {}     EXCLUSIVE   {}",
                size(r.usage.shared_bytes),
                size(r.usage.exclusive_bytes)
            );
            self.text(452., 532., 11., MUTED, &text)?;
            self.button([944., 552., 129., 36.], Control::Remove, KEY, "REMOVE")?;
        }
        self.actions(panel, entry, online)
    }

    fn actions(&mut self, panel: &ResourcePanel, entry: &Entry, online: bool) -> Draw {
        let offered = entry.tiers.iter().any(|t| Some(t.scope) == panel.tier);
        let pending = entry
            .saved
            .as_ref()
            .is_some_and(|s| s.interest.pending && Some(s.interest.scope) == panel.tier);
        if pending
            && !offered
            && let Some(scope) = panel.tier
        {
            self.text(
                452.,
                345.,
                11.,
                AMBER,
                &format!("SAVED REQUEST   {}", label(scope)),
            )?;
        }
        if offered || pending {
            self.button(
                [452., 552., 194., 36.],
                Control::Local,
                GO,
                "USE LOCAL COPY",
            )?;
            if online {
                self.button(
                    [658., 552., 172., 36.],
                    Control::Download,
                    ACTIVE,
                    if pending {
                        "RETRY DOWNLOAD"
                    } else {
                        "DOWNLOAD"
                    },
                )?;
            }
        }
        Ok(())
    }

    fn removal(&mut self, entry: &Entry) -> Draw {
        let Some(saved) = &entry.saved else {
            return Ok(());
        };
        self.text(452., 300., 15., AMBER, "REMOVE FROM SIMULATE")?;
        let extra = size(saved.usage.exclusive_bytes);
        self.text(
            452.,
            340.,
            12.,
            WHITE,
            &format!("{extra} MORE ELIGIBLE FOR CLEANUP"),
        )?;
        self.text(
            452.,
            371.,
            11.,
            MUTED,
            "OTHER GAMES KEEP THEIR MAPS. NO FILES ARE DELETED.",
        )?;
        self.button(
            [452., 422., 190., 38.],
            Control::Remove,
            Rgba8::rgb(143, 62, 41),
            "CONFIRM REMOVE",
        )?;
        self.button([654., 422., 130., 38.], Control::Cancel, KEY, "CANCEL")
    }
}

impl ResourcePanel {
    /// Draw a full overlay using Flight Hub glyphs and the Simulate vector pipeline.
    /// Supply a cursor in physical pixels and enable downloads only while the host
    /// permits them. Reuse the returned triangles until the panel changes.
    ///
    /// # Errors
    ///
    /// Returns a scene or tessellation error if Indicate cannot construct the frame.
    pub fn draw(
        &mut self,
        pixels: [u32; 2],
        cursor: Option<[f32; 2]>,
        online: bool,
    ) -> Result<&[VectorVertex], DrawError> {
        #[cfg(feature = "lan")]
        self.devices.poll(online);
        let [width, height] = pixels.map(|v| v.max(1) as f32);
        let scale = (width / W).min(height / H);
        let (dw, dh) = (width / scale, height / scale);
        let capacity_kib = if self.map { 128 } else { 48 };
        let mut data = vec![0; capacity_kib * 1024];
        let mut canvas = Canvas {
            w: SceneWriter::new(&mut data)?,
            scale,
            offset: [(dw - W) / 2., (dh - H) / 2.],
            cursor,
            hits: Vec::new(),
            busy: self.busy,
        };
        canvas.w.begin_layer(LayerId::Background)?;
        canvas.w.fill_color(BASE)?;
        canvas.w.rect(PaintMode::Fill, 0., 0., dw, dh)?;
        canvas.contents(self, online)?;
        canvas.w.end_layer(LayerId::Background)?;
        let hits = canvas.hits;
        let len = canvas.w.finish();
        sim_indicate::tessellate_scene_cmds_into(
            data.get(..len).unwrap_or_default(),
            dw,
            dh,
            pixels[0].max(1),
            pixels[1].max(1),
            &mut self.vertices,
        )?;
        self.hits = hits;
        Ok(&self.vertices)
    }
}

impl Canvas<'_> {
    fn contents(&mut self, panel: &ResourcePanel, online: bool) -> Draw {
        #[cfg(feature = "lan")]
        if panel.devices.open() {
            return self.device_screen(panel, online);
        }
        self.summary(panel)?;
        self.regions(panel)?;
        if panel.map {
            self.chart(panel, online)?;
        } else {
            self.details(panel, online)?;
        }
        let mode = if online {
            "DOWNLOADS ENABLED"
        } else {
            "LOCAL ONLY"
        };
        self.text(26., 642., 12., CYAN, mode)?;
        let message = if self.busy {
            "CHECKING RESOURCES..."
        } else {
            &panel.notice
        };
        self.text(300., 642., 12., WHITE, message)
    }
}
