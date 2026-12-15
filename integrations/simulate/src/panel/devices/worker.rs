use super::*;
use crate::{
    ResourceAccess, WorldResources,
    lan::{LanError, OfferLimits},
};
use earth3d_core::ArtifactKind;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(10);

enum Operation {
    Send {
        release: String,
        kind: ArtifactKind,
        bytes: u64,
        limits: OfferLimits,
    },
    Get(SocketAddr),
}

pub(in crate::panel) struct Task {
    device: Device,
    events: mpsc::SyncSender<LinkEvent>,
    region: String,
    operation: Operation,
}

impl Task {
    pub(super) fn create(
        action: Action,
        host: &LocalNetwork,
        review: &Review,
        device: Device,
        events: mpsc::SyncSender<LinkEvent>,
    ) -> Option<Self> {
        let operation = match action {
            Action::Invite if !review.receive && review.unmetered && host.ready() => {
                let options = review.options.as_ref()?;
                let layer = options.layers.get(review.selected)?;
                Operation::Send {
                    release: options.release_id.clone(),
                    kind: layer.kind,
                    bytes: layer.bytes,
                    limits: OfferLimits {
                        address: host.address?.into(),
                        conditions: host.conditions,
                        lifetime: Duration::from_secs(review.minutes * 60),
                        rate: review.rate << 20,
                        block_timeout: DEADLINE,
                    },
                }
            }
            Action::Join if review.receive => Operation::Get(review.destination()?),
            _ => return None,
        };
        Some(Self {
            device,
            events,
            region: review.region.clone(),
            operation,
        })
    }

    pub(in crate::panel) fn run_blocking(
        self,
        resources: &mut WorldResources<'_>,
        lib: &Library,
        access: ResourceAccess<'_>,
    ) -> Result<String, PublishError> {
        let emit = |e| {
            self.events.try_send(e).ok();
        };
        let size = super::super::paint::size;
        match self.operation {
            Operation::Send {
                release,
                kind,
                bytes,
                limits,
            } if !matches!(access, ResourceAccess::Offline) => {
                let share =
                    lib.allow_local_share_blocking(APP, &self.region, &release, kind, bytes)?;
                match self.device.offer_blocking(share, limits, emit) {
                    Ok(sent) => Ok(format!("SHARING ENDED   {} SENT", size(sent))),
                    Err(LanError::Archive(error)) => Err(error),
                    Err(_) => Ok("SHARING STOPPED   NO ACTIVE LISTENER".into()),
                }
            }
            Operation::Get(address) => {
                let ResourceAccess::Publisher {
                    base,
                    transfer_bytes,
                } = access
                else {
                    return Ok("DOWNLOAD PAUSED BY HOST".into());
                };
                let Ok(mut mirror) = self.device.join_blocking(address, DEADLINE, emit) else {
                    return Ok("PAIRING ENDED   DOWNLOAD NOT STARTED".into());
                };
                let Some(step) = resources.step_with_mirror_blocking(
                    &self.region,
                    base,
                    transfer_bytes,
                    &mut mirror,
                ) else {
                    return Ok("NO SAVED REQUEST".into());
                };
                if matches!(&step.result, Err(PublishError::DownloadCancelled)) {
                    return Ok("DOWNLOAD STOPPED".into());
                }
                let Some(report) = step.result? else {
                    return Ok("REQUEST REMOVED".into());
                };
                let status = if report.progress.next_bytes.is_some() {
                    "PAUSED"
                } else {
                    "VERIFIED"
                };
                Ok(format!(
                    "{status}   DEVICE {}   SOURCE {}",
                    size(report.accepted_bytes),
                    size(report.publisher_bytes)
                ))
            }
            _ => Ok("DEVICES DISABLED BY HOST".into()),
        }
    }
}
