//! Group only adjacent payloads admitted together. The frame thread never
//! waits for a read permit or a worker, even if every receiver is dropped.
use super::{Arc, ByteRange, Request, SourceFetchError};
use crate::budget::Reservation;
use tokio::sync::OnceCell;

type Read = (Vec<u8>, Reservation);

pub(in crate::transport) struct Batch {
    range: ByteRange,
    data: OnceCell<Read>,
}

impl Batch {
    // Any surviving consumer can initiate the read. Pin the reservation
    // until the last consumer has taken its owned slice or cancelled.
    pub(in crate::transport) async fn slice<F>(
        &self,
        url: &str,
        range: ByteRange,
        read: impl FnOnce(ByteRange) -> F,
    ) -> Result<Vec<u8>, SourceFetchError>
    where
        F: Future<Output = Result<Read, SourceFetchError>>,
    {
        let missing = || SourceFetchError::not_found(url);
        let start = range
            .offset
            .checked_sub(self.range.offset)
            .ok_or_else(missing)?;
        let end = start.checked_add(range.length).ok_or_else(missing)?;
        if end > self.range.length {
            return Err(missing());
        }
        let (bytes, _) = self.data.get_or_try_init(|| read(self.range)).await?;
        bytes
            .get(start as usize..end as usize)
            .map(<[u8]>::to_vec)
            .ok_or_else(missing)
    }
}

pub(super) fn release(mut requests: Vec<Request>) {
    if requests.len() < 2 {
        for request in requests {
            request.ready.send(request.grant).ok();
        }
        return;
    }
    // The archive URL contains the verified digest. Offset adjacency alone
    // cannot distinguish street data from meshes or two cities on a route.
    let mut slots: Vec<_> = requests.iter_mut().collect();
    slots.sort_unstable_by(|a, b| a.archive.cmp(&b.archive).then(a.offset.cmp(&b.offset)));
    let mut rest = slots.as_mut_slice();
    while let Some((first, tail)) = rest.split_first_mut() {
        let mut length = first.length;
        let mut limit = first.limit;
        let mut count = 1usize;
        for next in tail {
            limit = limit.min(next.limit);
            if next.archive != first.archive
                || next.release != first.release
                || first.offset.checked_add(length) != Some(next.offset)
                || next.length > limit.saturating_sub(length)
            {
                break;
            }
            length += next.length;
            count = count.wrapping_add(1);
        }
        let range = ByteRange {
            offset: first.offset,
            length,
        };
        let (run, remaining) = rest.split_at_mut(count);
        if count > 1 {
            let batch = Arc::new(Batch {
                range,
                data: OnceCell::new(),
            });
            for slot in run {
                slot.grant.batch = Some(batch.clone());
            }
        }
        rest = remaining;
    }
    for request in requests {
        request.ready.send(request.grant).ok();
    }
}
