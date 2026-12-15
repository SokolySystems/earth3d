//! Separate cold coverage in the fixed flight from catch-up at the final pose.
//! Presentation time drives the budget even when GPU capture runs off real time.
use super::*;
use earth3d_core::ArtifactKind;
use std::num::NonZeroU64;

const DEFAULT_RATE: u64 = 1536 << 10;

pub(super) struct Delivery {
    rate: NonZeroU64,
    end: u64,
    delivered: u64,
    rows: Vec<Value>,
}

impl Delivery {
    pub fn new(region: &Region) -> Self {
        let rate =
            cities::pacing::configured_rate().unwrap_or(NonZeroU64::new(DEFAULT_RATE).unwrap());
        let payload = region.map.tile_payload(ArtifactKind::MeshPmtiles).unwrap();
        let bytes = payload.end - payload.start;
        // Give a slow connection enough presentation time to deliver a whole
        // archive. Keep the same camera motion and original timing sample.
        let end = if rate.get() < DEFAULT_RATE {
            let delivery = bytes.saturating_mul(60).div_ceil(rate.get());
            delivery.saturating_add(90).clamp(FRAMES, 4800)
        } else {
            FRAMES
        };
        Self {
            rate,
            end,
            delivered: 0,
            rows: Vec::new(),
        }
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn constrained(&self) -> bool {
        self.rate.get() < DEFAULT_RATE
    }

    pub fn configure(&self, map: &mut NativeScenery) {
        assert!(map.set_city_streaming(CityStreaming {
            prioritize_view: true,
            bytes_per_second: Some(self.rate)
        }));
    }

    pub fn observe(&mut self, i: u64, map: &NativeScenery) {
        let a = map.city_admission().unwrap();
        self.delivered = self.delivered.saturating_add(a.released_bytes);
        let allowed = u128::from(self.rate.get()) * u128::from(i + 15) / 60;
        assert!(
            u128::from(self.delivered) <= allowed,
            "frame {i} exceeds payload rate"
        );
        let stats = map.scenery_stats().unwrap();
        let room = stats
            .budget
            .upload_bytes
            .saturating_sub(stats.budget.late_upload_reserve);
        assert!(a.estimated_bytes <= room || (a.oversized && a.released == 1));
        assert_eq!(map.frame_stats().upload_bytes, stats.upload_bytes);
        self.rows.push(json!({
            "released":a.released_bytes,"waiting":a.waiting,"limited":a.rate_limited,
            "promoted":a.promoted,"cancelled":a.cancelled,"upload":stats.upload_bytes,
            "overage":stats.upload_overage,"resident":stats.resident_bytes
        }));
    }

    pub fn report(&self) -> Value {
        json!({"bytes_per_second":self.rate,"flight_frames":FRAMES,"delivered":self.delivered,"frames":self.rows})
    }
}
