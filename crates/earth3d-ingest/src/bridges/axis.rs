//! Principal-axis fit of a bridge's vertices in a local metre frame.

/// Principal axis of a point cloud with the extents of the cloud along and across it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Axis {
    center: (f64, f64),
    dir: (f64, f64),
    /// Minimum along-axis coordinate.
    pub u0: f64,
    /// Maximum along-axis coordinate.
    pub u1: f64,
    /// Minimum across-axis coordinate.
    pub v0: f64,
    /// Maximum across-axis coordinate.
    pub v1: f64,
    /// Across-axis coordinate of the deck centre line: the mean of the fitted points, unless
    /// the axis is [`Self::centred_on`] another.
    pub v_mid: f64,
}

impl Axis {
    /// Fits the axis; `None` for fewer than two distinct points.
    pub(super) fn fit(points: &[(f64, f64)]) -> Option<Self> {
        let n = points.len() as f64;
        if points.len() < 2 {
            return None;
        }
        let cx = points.iter().map(|p| p.0).sum::<f64>() / n;
        let cy = points.iter().map(|p| p.1).sum::<f64>() / n;
        let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
        for &(x, y) in points {
            let (dx, dy) = (x - cx, y - cy);
            sxx += dx * dx;
            syy += dy * dy;
            sxy += dx * dy;
        }
        let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
        Self::through((cx, cy), (theta.cos(), theta.sin()), points)
    }

    /// The axis through `center` along the unit vector `dir`, with the extents of `points`.
    fn through(center: (f64, f64), dir: (f64, f64), points: &[(f64, f64)]) -> Option<Self> {
        let mut axis = Self {
            center,
            dir,
            u0: f64::INFINITY,
            u1: f64::NEG_INFINITY,
            v0: f64::INFINITY,
            v1: f64::NEG_INFINITY,
            v_mid: 0.0,
        };
        let mut v_sum = 0.0;
        for &p in points {
            let (u, v) = axis.to_uv(p);
            axis.u0 = axis.u0.min(u);
            axis.u1 = axis.u1.max(u);
            axis.v0 = axis.v0.min(v);
            axis.v1 = axis.v1.max(v);
            v_sum += v;
        }
        axis.v_mid = v_sum / (points.len().max(1) as f64);
        ((axis.u1 - axis.u0) > 1.0).then_some(axis)
    }

    /// This axis turned about its centre to head along the line climbing `slope` metres across
    /// it per metre along it, with the extents of `points` there.
    pub(super) fn turned(self, slope: f64, points: &[(f64, f64)]) -> Option<Self> {
        let len = 1.0_f64.hypot(slope);
        let dir = (
            (self.dir.0 - slope * self.dir.1) / len,
            (self.dir.1 + slope * self.dir.0) / len,
        );
        Self::through(self.center, dir, points)
    }

    /// This axis with the deck centre line `v` across it.
    pub(super) fn centred_on(mut self, v: f64) -> Self {
        self.v_mid = v;
        self
    }

    /// Along- and across-axis coordinates of `p`.
    pub(super) fn to_uv(self, p: (f64, f64)) -> (f64, f64) {
        let (dx, dy) = (p.0 - self.center.0, p.1 - self.center.1);
        (
            dx * self.dir.0 + dy * self.dir.1,
            -dx * self.dir.1 + dy * self.dir.0,
        )
    }

    /// Local XY of the axis-frame coordinate `(u, v)`.
    pub(super) fn to_xy(self, u: f64, v: f64) -> (f64, f64) {
        (
            self.center.0 + u * self.dir.0 - v * self.dir.1,
            self.center.1 + u * self.dir.1 + v * self.dir.0,
        )
    }

    /// Distance from `p` to the infinite line through the fitted centre along the axis.
    pub(super) fn lateral_m(self, p: (f64, f64)) -> f64 {
        self.to_uv(p).1.abs()
    }

    /// Axis direction in degrees, folded to `[0, 180)`.
    pub(super) fn angle_deg(self) -> f64 {
        self.dir.1.atan2(self.dir.0).to_degrees().rem_euclid(180.0)
    }

    /// Distance between the extreme along-axis coordinates.
    pub(super) fn length(&self) -> f64 {
        self.u1 - self.u0
    }
}
