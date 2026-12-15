use super::*;
use crate::library::{Library, Source};
mod tests;

const SIM: &str = "simulate";
const BAG: &str = "flightbag";

struct Shared {
    site: Site,
    library: Library,
    base: String,
}

impl Shared {
    fn new() -> Self {
        let mut site = Site::new();
        let root = site._temp.path();
        let parent = root.join("publisher");
        let keys = root.join("keys");
        fs::create_dir(&parent).unwrap();
        fs::create_dir(&keys).unwrap();
        fs::rename(&site.dist, parent.join(REGION)).unwrap();
        site.dist = parent.join(REGION);
        site.trust = keys.join(format!("{REGION}.json"));
        let (_, public) = site.sign().unwrap();
        site.trust(&[&public], 1);
        let library = Library::new(&root.join("library"), &keys);
        Self {
            site,
            library,
            base: parent.to_string_lossy().into_owned(),
        }
    }

    fn source(&self) -> Source<'_> {
        Source::Publisher(&self.base)
    }
}
mod landmarks;
mod resume;
mod route;
