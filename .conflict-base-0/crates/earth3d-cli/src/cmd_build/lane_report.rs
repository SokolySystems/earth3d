//! Build-log report of where each carriageway's painted lanes come from.

use earth3d_core::road::polyline_length_m;
use earth3d_core::{LaneSource, RoadClass, RoadSegment};

/// Carriageway length (metres) by lane evidence.
#[derive(Clone, Copy, Default)]
struct Lengths {
    tagged: f64,
    width: f64,
    continuity: f64,
    class_default: f64,
}

impl Lengths {
    fn add(&mut self, source: LaneSource, len_m: f64) {
        match source {
            LaneSource::Tagged => self.tagged += len_m,
            LaneSource::Width => self.width += len_m,
            LaneSource::Continuity => self.continuity += len_m,
            LaneSource::ClassDefault => self.class_default += len_m,
        }
    }

    fn total(&self) -> f64 {
        self.tagged + self.width + self.continuity + self.class_default
    }

    fn plus(self, other: Self) -> Self {
        Self {
            tagged: self.tagged + other.tagged,
            width: self.width + other.width,
            continuity: self.continuity + other.continuity,
            class_default: self.class_default + other.class_default,
        }
    }

    /// `x.x km (yy.y%)` of this class's length.
    fn share(&self, part_m: f64) -> String {
        let total = self.total();
        let pct = if total > 0.0 {
            100.0 * part_m / total
        } else {
            0.0
        };
        format!("{:.1} km ({pct:.1}%)", part_m / 1000.0)
    }

    fn breakdown(&self) -> String {
        format!(
            "tagged {}, inferred from width {}, inferred from continuity {}, class default {}",
            self.share(self.tagged),
            self.share(self.width),
            self.share(self.continuity),
            self.share(self.class_default)
        )
    }
}

/// Prints how much carriageway is painted from tagged lanes, from a mapped width, from the
/// lanes of a connected piece of the same street, and from the class default. Service ways are
/// reported apart: without lane tags they are painted bare, which is not a guess.
pub(super) fn print_lane_coverage(roads: &[RoadSegment]) {
    const MARKED: [(RoadClass, &str); 3] = [
        (RoadClass::Motorway, "motorway"),
        (RoadClass::Arterial, "arterial"),
        (RoadClass::Local, "local"),
    ];
    let mut marked = [Lengths::default(); 3];
    let mut service = Lengths::default();
    for road in roads {
        let len = polyline_length_m(&road.points);
        if road.class == RoadClass::Service {
            service.add(road.lanes.source, len);
        } else if let Some(slot) = MARKED
            .iter()
            .position(|(c, _)| *c == road.class)
            .and_then(|i| marked.get_mut(i))
        {
            slot.add(road.lanes.source, len);
        }
    }
    let all = marked
        .iter()
        .fold(Lengths::default(), |acc, c| acc.plus(*c));
    println!(
        "lane coverage of {:.1} km of marked carriageway: {}",
        all.total() / 1000.0,
        all.breakdown()
    );
    for ((_, name), lengths) in MARKED.iter().zip(marked) {
        println!(
            "  {name} ({:.1} km): {}",
            lengths.total() / 1000.0,
            lengths.breakdown()
        );
    }
    println!(
        "  service ({:.1} km): tagged {}, unmarked by class {}",
        service.total() / 1000.0,
        service.share(service.tagged),
        service.share(service.total() - service.tagged)
    );
}
