//! Offscreen camera and synchronized host timing for signed city layers.
use super::*;

pub(super) fn installation(region: &str) -> Region {
    let path = |k| PathBuf::from(std::env::var_os(k).unwrap());
    Region::open_blocking(
        &path("SIMULATE_TREE_ROOT"),
        &path("SIMULATE_TREE_TRUST"),
        region,
    )
    .unwrap()
}

pub(super) struct View {
    pub(super) name: &'static str,
    pub(super) size: [u32; 2],
    pub(super) lat: f64,
    pub(super) lon: f64,
    pub(super) altitude: f64,
    pub(super) pitch: f64,
}

impl View {
    pub(super) fn eye(&self, ns: u64) -> ConformalFrameStamp {
        let location = Geodetic::from_degrees(self.lat, self.lon, self.altitude);
        conformal_stamp_from_vehicle(
            SimInstant::from_nanos(ns),
            &VehicleState::level_flight(&location, 0., 55.),
            &CameraMount::oblique(DVec3::ZERO, 0., -self.pitch.to_radians(), 0.),
            DVec3::ZERO,
            symmetric_frustum(54_f64.to_radians(), self.size[0], self.size[1], 1., 300000.)
                .unwrap(),
            egm96_undulation_m(location.lat_rad, location.lon_rad),
        )
        .unwrap()
    }

    pub(super) fn sample(
        &self,
        preview: &mut Preview,
        gpu: &HostGpu,
        first: u64,
    ) -> (Vec<u8>, Value) {
        let before = preview.read_stats();
        let mut times = Vec::new();
        let mut peak = 0;
        let mut upload = 0;
        for frame in first..first + 60 {
            let ns = frame * 1_000_000_000 / 60;
            let start = Instant::now();
            preview
                .render(Duration::from_nanos(ns), self.eye(ns))
                .unwrap();
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            times.push(start.elapsed().as_micros());
            let amount = preview.street_upload_bytes();
            peak = peak.max(amount);
            upload += amount;
        }
        times.sort_unstable();
        let stats = preview.read_stats();
        assert!(peak <= 65536 && stats.failed == 0);
        let data = json!({"trees":preview.tree_instances(),"lights":preview.street_instances(),
            "reads":stats.reads-before.reads,"bytes":stats.bytes-before.bytes,
            "p50_us":times[29],"p95_us":times[56],"max_us":times[59],"upload_bytes":upload,"peak_bytes":peak});
        (preview.read_rgba().unwrap(), data)
    }
}
