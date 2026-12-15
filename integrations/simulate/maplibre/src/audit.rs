//! Per-frame geometry diagnostics for hosts exercising the mesh facade shader.
//! Records actual indexed draw calls, after resource and pipeline checks.
use maplibre::{coords::WorldTileCoords, render::frame_signals::EyeInFrame, tcs::world::World};
use std::{cell::RefCell, ops::Range};

/// A draw in one view. Index offsets are relative to the resident layer.
pub struct MeshDraw {
    /// View number within this frame.
    pub eye: usize,
    /// Mesh source cell.
    pub tile: WorldTileCoords,
    /// Range passed to the render pass, excluding the pool base offset.
    pub indices: Range<u32>,
}

/// Mesh submissions and the view cells selected for each eye, including
/// cells outside the zoom range of the installed source.
#[derive(Default)]
pub struct Frame {
    /// View cells for each slot, indexed by eye.
    pub targets: Vec<Vec<WorldTileCoords>>,
    /// Indexed draws from all slots.
    pub draws: Vec<MeshDraw>,
}

#[derive(Default)]
pub(crate) struct Recorder(RefCell<Option<Frame>>);

fn eye(world: &World) -> usize {
    world.resources.get::<EyeInFrame>().map_or(0, |v| v.index)
}

pub(crate) fn covering(world: &World) {
    use maplibre::render::{eventually::Eventually, tile_view_pattern::WgpuTileViewPattern};
    if let Some(observer) = world.resources.get::<Recorder>()
        && let Some(frame) = observer.0.borrow_mut().as_mut()
        && let Some(Eventually::Initialized(pattern)) =
            world.resources.get::<Eventually<WgpuTileViewPattern>>()
    {
        let index = eye(world);
        frame
            .targets
            .resize_with(frame.targets.len().max(index.saturating_add(1)), Vec::new);
        if let Some(slot) = frame.targets.get_mut(index) {
            slot.extend(pattern.iter().map(|t| t.coords()));
        }
    }
}

/// Arm the facade observer for one submission. Returns false if the plugin
/// has no mesh layer or a recording is already active.
#[must_use]
pub fn begin(world: &World) -> bool {
    let Some(recorder) = world.resources.get::<Recorder>() else {
        return false;
    };
    let mut active = recorder.0.borrow_mut();
    if active.is_some() {
        return false;
    }
    *active = Some(Frame::default());
    true
}

/// Collect the submission and disable recording until the next call to [`begin`].
#[must_use]
pub fn finish(world: &World) -> Option<Frame> {
    world.resources.get::<Recorder>()?.0.take()
}

pub(crate) fn record(world: &World, tile: WorldTileCoords, indices: Range<u32>) {
    if let Some(observer) = world.resources.get::<Recorder>()
        && let Some(frame) = observer.0.borrow_mut().as_mut()
    {
        frame.draws.push(MeshDraw {
            eye: eye(world),
            tile,
            indices,
        });
    }
}
