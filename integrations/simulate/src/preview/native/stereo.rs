//! One MapLibre update and tile selection for a synchronized pair of visual views.
use super::*;
use maplibre::{render::frame_signals::EyeInFrame, tcs::world::World};

pub(super) fn eye_index(world: &World) -> usize {
    world
        .resources
        .get::<EyeInFrame>()
        .map_or(0, |eye| eye.index)
}

pub(super) struct ViewPhases;

impl Plugin<HeadlessEnvironment> for ViewPhases {
    fn build(
        &self,
        schedule: &mut maplibre::schedule::Schedule,
        _: std::rc::Rc<maplibre::kernel::Kernel<HeadlessEnvironment>>,
        _: &mut World,
        _: &mut maplibre::render::Renderer,
    ) -> Result<(), maplibre::plugin::PluginError> {
        use maplibre::{
            context::MapContext,
            render::render_phase::{LayerItem, RenderPhase, TileMaskItem, TranslucentItem},
            schedule::RenderStageLabel,
        };
        // Cleanup runs once per pair. StereoReuse shares the covering and
        // buffers, but Queue appends commands for each eye. Left-eye masks
        // and draws would otherwise run again against the right attachment.
        schedule.add_system_to_stage(RenderStageLabel::Prepare, |ctx: &mut MapContext| {
            if eye_index(&ctx.world) != 0
                && let Some((layers, masks, translucent)) = ctx.world.resources.query_mut::<(
                    &mut RenderPhase<LayerItem>,
                    &mut RenderPhase<TileMaskItem>,
                    &mut RenderPhase<TranslucentItem>,
                )>()
            {
                layers.clear();
                masks.clear();
                translucent.clear();
            }
            Ok(())
        })?;
        Ok(())
    }
}

impl NativeScenery {
    /// Submit the two nearby eyes of one headset pose. The right eye reuses
    /// the left eye's terrain and tile coverage, so unrelated cameras need
    /// independent scenes. The landmark budget applies to the combined frame.
    pub fn render_stereo(
        &mut self,
        timestamp: Duration,
        left: ConformalFrameStamp,
        right: ConformalFrameStamp,
    ) -> Result<(), MapAdapterError> {
        self.render_views(timestamp, left, Some(right))
    }

    /// Right color attachment only after a successful stereo submission.
    pub fn right_color_view(&self) -> Option<&wgpu::TextureView> {
        self.map.view_slot_color_view(self.right?)
    }

    /// Read the second attachment of the last pair for offline diagnostics.
    pub fn read_right_rgba_blocking(&self) -> Result<Vec<u8>, PreviewError> {
        self.read_slot_blocking(self.right.ok_or(PreviewError::NoFrame)?)
    }

    pub(super) fn render_views(
        &mut self,
        timestamp: Duration,
        left: ConformalFrameStamp,
        right: Option<ConformalFrameStamp>,
    ) -> Result<(), MapAdapterError> {
        self.still = None;
        let result = self.submit(timestamp, left, right);
        if result.is_ok() {
            let stats = self.map.last_frame_stats();
            self.feedback.submitted(stats.host_frame, timestamp);
            let landmarks = self.landmark_stats();
            self.landmark
                .allocation
                .finish(stats.upload_bytes, landmarks, self.pacer.as_mut());
        }
        if (right.is_none() || result.is_err())
            && let Some(slot) = self.right.take()
        {
            self.map.remove_view_slot(slot);
        }
        result
    }

    fn submit(
        &mut self,
        timestamp: Duration,
        left: ConformalFrameStamp,
        right: Option<ConformalFrameStamp>,
    ) -> Result<(), MapAdapterError> {
        validate_pair(&left, right.as_ref())?;
        if let Some(redraws) = self.feedback.changed_budget() {
            self.map.set_drape_budget(redraws);
        }
        let _context = self.workers.enter();
        let budget = self.landmark.allocation.budget();
        let last = self.landmark.allocation.last();
        let shared = self.landmark.allocation.shared();
        if let Some(pacer) = &mut self.pacer {
            pacer.advance(
                budget,
                last.map_or(0, |s| s.upload_overage),
                timestamp,
                [Some(&left), right.as_ref()],
            );
        }
        let reduced = self.scenery_pace() == SceneryPace::Reduced;
        self.drapes
            .apply(&mut self.map, timestamp, budget, last, shared, reduced);
        let anchor = left.external_view.anchor.position;
        let daylight = self
            .lighting
            .apply(&mut self.map, anchor.latitude, anchor.longitude);
        self.landmark
            .update(&left, right.as_ref(), daylight, self.lighting.sun());
        let depth = self.air.update(&left, right.as_ref(), daylight);
        let mut slots = vec![ViewSlotEntry {
            slot: self.slot,
            view: SlotView::External(left.external_view),
            policy: CoveringPolicy::Independent,
        }];
        if let Some(eye) = right {
            // MapLibre caches attachment preparation across same-sized views.
            // A depth policy change in the primary can otherwise leave the
            // second slot with its previous readout (or none during rain).
            if let Some(slot) = self.right
                && self.map.view_slot_depth_texture(slot).is_some() != depth
            {
                self.map.remove_view_slot(slot);
                self.right = None;
            }
            let slot = *self.right.get_or_insert_with(|| {
                self.map.register_view_slot(ViewSlotConfig {
                    size: self.size,
                    depth_readout: depth,
                })
            });
            slots.push(ViewSlotEntry {
                slot,
                view: SlotView::External(eye.external_view),
                policy: CoveringPolicy::StereoReuse(self.slot),
            });
        }
        for entry in &slots {
            self.map
                .set_view_slot_depth_readout(entry.slot, depth)
                .map_err(|source| MapAdapterError::MultiView { source })?;
        }
        self.map
            .run_multi_view_frame(MultiViewFrame {
                timestamp,
                opaque_environment: true,
                request_overscan: TruthSceneConfig::default().request_overscan,
                slots,
            })
            .map_err(|source| MapAdapterError::MultiView { source })
    }
}

fn validate_pair(
    left: &ConformalFrameStamp,
    right: Option<&ConformalFrameStamp>,
) -> Result<(), MapAdapterError> {
    if right.is_some_and(|r| {
        r.instant != left.instant
            || r.render_body != left.render_body
            || r.physics_ellipsoid != left.physics_ellipsoid
    }) {
        return Err(MapAdapterError::InvalidPose {
            detail: "stereo eyes require the same simulation instant and body",
        });
    }
    Ok(())
}
