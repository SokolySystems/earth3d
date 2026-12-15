use super::*;
use crate::library::route::{Options, Report, Source as RouteSource, Waypoint};
mod tests;

const SECOND: &str = "z-neighbor";

fn fix(lon_deg: f64, lat_deg: f64, altitude_m: f64) -> Waypoint {
    Waypoint {
        lon_deg,
        lat_deg,
        altitude_m: Some(altitude_m),
    }
}

fn local() -> [Waypoint; 2] {
    [fix(-74., 40.75, 300.), fix(-73.95, 40.75, 500.)]
}

fn narrow() -> Options {
    Options {
        corridor_m: 0.,
        departure_m: 0.,
        arrival_m: 0.,
        ..Options::default()
    }
}

impl Shared {
    fn plan_route(&self, fixes: &[Waypoint], options: Options) -> Report {
        self.library
            .route_blocking(
                SIM,
                fixes,
                options,
                RouteSource::Plan(Path::new(&self.base)),
            )
            .unwrap()
    }

    fn install_route(&self, options: Options, transfer_bytes: u64) -> Result<Report, PublishError> {
        self.library.route_blocking(
            SIM,
            &local(),
            options,
            RouteSource::Download {
                index: Path::new(&self.base),
                publisher: &self.base,
                transfer_bytes,
            },
        )
    }

    fn neighbor(&self, bounds: [f64; 4], footprint: Vec<[f64; 2]>) -> PathBuf {
        let dir = Path::new(&self.base).join(SECOND);
        fs::create_dir(&dir).unwrap();
        let mut manifest: RegionManifest =
            json(&fs::read(self.site.dist.join("manifest.json")).unwrap()).unwrap();
        manifest.region_id = SECOND.to_owned();
        manifest.bounds = bounds;
        manifest.footprint = footprint;
        for art in &mut manifest.artifacts {
            let mut data = fs::read(self.site.dist.join(&art.path)).unwrap();
            if art.kind == ArtifactKind::MeshPmtiles {
                data.push(1);
                art.sha256_hex = digest(&data);
                art.size_bytes = data.len() as u64;
            }
            fs::write(dir.join(&art.path), data).unwrap();
        }
        let raw = serde_json::to_vec(&manifest).unwrap();
        fs::write(dir.join("manifest.json"), &raw).unwrap();
        let mut policy = self.site.policy.clone();
        policy["manifest_sha256"] = json!(digest(&raw));
        policy["region_id"] = json!(SECOND);
        let path = self.site._temp.path().join("neighbor-policy.json");
        fs::write(&path, policy.to_string()).unwrap();
        let (_, key) = sign_release_blocking(&dir, &path, &self.site.key).unwrap();
        let trust = json!({"region_id":SECOND,"min_revision":1,"keys":[key]});
        fs::write(
            self.site.trust.with_file_name(format!("{SECOND}.json")),
            trust.to_string(),
        )
        .unwrap();
        dir
    }
}
