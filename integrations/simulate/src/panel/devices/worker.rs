use super::*;
use crate::{
    ResourceAccess, WorldResources,
    lan::{LanError, OfferLimits},
};
use earth3d_core::ArtifactKind;
use earth3d_publish::library::MirrorProgress;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(10);

enum Operation {
    Send {
        release: String,
        kind: ArtifactKind,
        bytes: u64,
        limits: OfferLimits,
        visible: bool,
    },
    Find(Ipv4Addr),
    Receive(Target),
}

enum Target {
    Direct(SocketAddr),
    Pair(Nearby),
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
            Action::Invite | Action::Advertise
                if !review.receive && review.unmetered && host.ready() =>
            {
                let options = review.options.as_ref()?;
                let layer = options.layers.get(review.selected)?;
                Operation::Send {
                    visible: action == Action::Advertise,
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
            Action::Find if review.receive => Operation::Find(host.address?),
            Action::Pair(index) if review.receive => {
                Operation::Receive(Target::Pair(review.nearby.as_ref()?.get(index)?.clone()))
            }
            Action::Join if review.receive => {
                Operation::Receive(Target::Direct(review.destination()?))
            }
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
        transfer: &mut Option<Box<MirrorProgress>>,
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
                visible,
            } if !matches!(access, ResourceAccess::Offline) => {
                let share =
                    lib.allow_local_share_blocking(APP, &self.region, &release, kind, bytes)?;
                let outcome = if visible {
                    self.device.offer_visible_blocking(share, limits, emit)
                } else {
                    self.device.offer_blocking(share, limits, emit)
                };
                match outcome {
                    Ok(sent) => Ok(format!("SHARING ENDED   {} SENT", size(sent))),
                    Err(LanError::Archive(error)) => Err(error),
                    Err(_) => Ok("SHARING STOPPED   NO ACTIVE LISTENER".into()),
                }
            }
            Operation::Find(interface) if matches!(access, ResourceAccess::Publisher { .. }) => {
                match self.device.find_blocking(interface, emit) {
                    Ok(()) => Ok("SEARCH COMPLETE".into()),
                    Err(_) => Ok("SEARCH STOPPED   TRY A DIRECT ADDRESS".into()),
                }
            }
            Operation::Receive(target) => {
                let ResourceAccess::Publisher {
                    base,
                    transfer_bytes,
                } = access
                else {
                    return Ok("DOWNLOAD PAUSED BY HOST".into());
                };
                let result = match target {
                    Target::Direct(address) => self.device.join_blocking(address, DEADLINE, emit),
                    Target::Pair(found) => self.device.join_nearby_blocking(found, DEADLINE, emit),
                };
                let Ok(mut mirror) = result else {
                    return Ok("PAIRING ENDED   DOWNLOAD NOT STARTED".into());
                };
                download_blocking(
                    resources,
                    &self.region,
                    base,
                    transfer_bytes,
                    &mut mirror,
                    transfer,
                )
            }
            _ => Ok("DEVICES DISABLED BY HOST".into()),
        }
    }
}

fn download_blocking(
    resources: &mut WorldResources<'_>,
    region: &str,
    base: &str,
    transfer_bytes: u64,
    mirror: &mut crate::lan::Joined,
    transfer: &mut Option<Box<MirrorProgress>>,
) -> Result<String, PublishError> {
    let size = super::super::paint::size;
    let Some(step) = resources.step_with_mirror_blocking(region, base, transfer_bytes, mirror)
    else {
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
    let notice = format!(
        "{status}   DEVICE {}   SOURCE {}",
        size(report.accepted_bytes),
        size(report.publisher_bytes)
    );
    *transfer = Some(Box::new(report));
    Ok(notice)
}
