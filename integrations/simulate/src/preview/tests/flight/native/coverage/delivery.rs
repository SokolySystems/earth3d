//! Separate cold coverage in the fixed flight from catch-up at the final pose.
//! Presentation time drives the budget even when GPU capture runs off real time.
use super::*;
use earth3d_core::ArtifactKind;
use std::num::NonZeroU64;

const DEFAULT_RATE: u64 = 1536 << 10;

pub(super) struct Delivery {
    rate: NonZeroU64,
    pub(super) flight_frames: u64,
    pub(super) limit: crate::SceneryBudget,
    end: u64,
    delivered: u64,
    cache_limit: u32,
    shared: bool,
    reserve_skyline: crate::SkylineReserve,
    target: Option<Duration>,
    rows: Vec<Value>,
}

impl Delivery {
    pub fn new(region: &Region) -> Self {
        let rate =
            cities::pacing::configured_rate().unwrap_or(NonZeroU64::new(DEFAULT_RATE).unwrap());
        let laps = std::env::var("SIMULATE_MESH_LAPS")
            .map(|v| v.parse::<std::num::NonZeroU8>().unwrap().get())
            .unwrap_or(1);
        let flight_frames = u64::from(laps) * FRAMES;
        let mut limit = cities::pacing::LIMIT;
        if let Ok(mib) = std::env::var("SIMULATE_MESH_RESIDENT_MIB") {
            limit.resident_bytes =
                u64::from(mib.parse::<std::num::NonZeroU32>().unwrap().get()) << 20;
            limit.adaptive_drapes = true;
        }
        if let Ok(mib) = std::env::var("SIMULATE_FIRST_LAP_RESERVE_MIB") {
            assert!(laps > 1);
            limit.reserved_bytes = u64::from(mib.parse::<u32>().unwrap()) << 20;
            assert!(limit.reserved_bytes < limit.resident_bytes);
        }
        let payload = region.map.tile_payload(ArtifactKind::MeshPmtiles).unwrap();
        let bytes = payload.end - payload.start;
        // Give a slow connection enough presentation time to deliver a whole
        // archive. Keep the same camera motion and original timing sample.
        let end = if rate.get() < DEFAULT_RATE {
            let delivery = bytes.saturating_mul(60).div_ceil(rate.get());
            delivery.saturating_add(90).min(4800).max(flight_frames)
        } else {
            flight_frames
        };
        Self {
            rate,
            flight_frames,
            limit,
            end,
            delivered: 0,
            target: std::env::var("SIMULATE_SCENERY_TARGET_US")
                .ok()
                .map(|v| Duration::from_micros(v.parse::<NonZeroU64>().unwrap().get())),
            reserve_skyline: match std::env::var("SIMULATE_SKYLINE_RESERVE").as_deref() {
                Ok("1") => crate::SkylineReserve::All,
                Ok("approaching") => crate::SkylineReserve::Approaching,
                _ => crate::SkylineReserve::Off,
            },
            shared: std::env::var("SIMULATE_SHARED_RESIDENCY").is_ok_and(|v| v == "1"),
            cache_limit: std::env::var("SIMULATE_CITY_CACHE_BYTES")
                .map(|v| v.parse().unwrap())
                .unwrap_or(0),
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
        map.set_scenery_time_budget(self.target);
        if self.shared {
            assert!(map.set_shared_residency(self.cache_limit));
        } else {
            assert!(map.set_city_cache_bytes(self.cache_limit));
        }
        assert!(map.set_city_skyline_policy(self.reserve_skyline));
        assert!(map.set_city_streaming(CityStreaming {
            prioritize_view: true,
            bytes_per_second: Some(self.rate)
        }));
    }

    pub fn prepare(&self, i: u64, map: &mut NativeScenery) {
        if i == FRAMES && self.limit.reserved_bytes > 0 {
            map.set_scenery_budget(Some(crate::SceneryBudget {
                reserved_bytes: 0,
                ..self.limit
            }));
        }
    }

    pub fn observe(
        &mut self,
        i: u64,
        map: &mut NativeScenery,
        submit: Duration,
        elapsed: Duration,
    ) {
        let frame = map.frame_stats();
        let pace = map.scenery_pace();
        if self.target.is_some() {
            assert!(map.report_scenery_time(frame.host_frame, elapsed));
            assert!(!map.report_scenery_time(frame.host_frame, elapsed));
        }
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
        assert_eq!(frame.upload_bytes, stats.upload_bytes);
        assert!(a.cache_bytes <= u64::from(self.cache_limit));
        assert!(a.reused <= a.released);
        let graphics = stats
            .pools
            .bytes()
            .saturating_add(map.landmark_stats().resident_bytes);
        assert_eq!(stats.read_reserve, if self.shared { 2 << 20 } else { 0 });
        assert_eq!(stats.landmark_bytes, map.landmark_stats().resident_bytes);
        let host = if i < FRAMES {
            self.limit.reserved_bytes
        } else {
            0
        };
        assert_eq!(stats.budget.reserved_bytes, host);
        let committed = graphics
            .saturating_add(host)
            .saturating_add(u64::from(stats.read_reserve));
        assert_eq!(
            stats.shared_cache_bytes,
            if self.shared { a.cache_bytes } else { 0 }
        );
        assert_eq!(
            stats.resident_bytes,
            committed.saturating_add(stats.shared_cache_bytes)
        );
        assert_eq!(
            stats.resident_overage,
            stats
                .resident_bytes
                .saturating_sub(stats.budget.resident_bytes)
        );
        assert!(stats.shared_cache_limit <= self.cache_limit);
        assert!(
            u64::from(stats.shared_cache_limit)
                <= stats.budget.resident_bytes.saturating_sub(committed)
        );
        let reads = map.read_stats();
        self.rows.push(json!({
            "graphics":graphics,"host":host, "read_reserve":stats.read_reserve,"shared_limit":stats.shared_cache_limit,
            "archive_reads":reads.reads, "archive_bytes":reads.bytes,
            "cached":a.cache_bytes, "hits":a.reused,"reused":a.reused_bytes,
            "stalled_reuse_bytes":a.stalled_reuse_bytes,
            "released":a.released_bytes,"waiting":a.waiting,"limited":a.rate_limited,"skyline_hold":a.skyline_hold,
            "promoted":a.promoted,"cancelled":a.cancelled,"upload":stats.upload_bytes,
            "overage":stats.upload_overage,"resident":stats.resident_bytes,
            "submit_us":submit.as_micros(), "poll_us":(elapsed-submit).as_micros(),
            "stages_us":frame.cpu().as_micros(),"gpu_last_us":frame.gpu.map(|d|d.as_micros()),
            "draws":frame.draws,"redraws":frame.drape_redraws,"prefetch":frame.prefetch_drapes,
            "pace":format!("{pace:?}"),"host_frame":frame.host_frame,
            "render_wait_us":elapsed.as_micros(),"drape_edge":stats.pools.drape_edge,
            "imagery":stats.pools.imagery,"resident_overage":stats.resident_overage
        }));
    }

    pub fn export_trace(&self, map: &mut NativeScenery, out: &std::path::Path, enabled: bool) {
        let Some(trace) = map.take_frame_trace() else {
            assert!(!enabled);
            return;
        };
        assert!(enabled);
        assert_eq!(trace.frames.len(), self.rows.len());
        for (frame, row) in trace.frames.iter().zip(&self.rows) {
            assert_eq!(frame.frame, row["host_frame"].as_u64().unwrap());
        }
        assert!(map.take_frame_trace().unwrap().frames.is_empty());
        map.set_frame_trace_capacity(0);
        assert!(map.take_frame_trace().is_none());
        std::fs::write(
            out.join("maplibre.json"),
            serde_json::to_vec(&trace).unwrap(),
        )
        .unwrap();
    }

    pub fn report(&self) -> Value {
        json!({"target_us":self.target.map(|d|d.as_micros()),"bytes_per_second":self.rate,"flight_frames":self.flight_frames,
            "resident_limit":self.limit.resident_bytes,"adaptive_drapes":self.limit.adaptive_drapes,
            "reserve_skyline":self.reserve_skyline != crate::SkylineReserve::Off,
            "skyline_policy":format!("{:?}", self.reserve_skyline), "shared":self.shared,"cache_limit":self.cache_limit,"delivered":self.delivered,"frames":self.rows})
    }
}
