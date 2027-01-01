//! Frames (origin, z, x) in mm and unit vectors, and their comparison.

/// Tolerance for "the same frame" in check mode and when deciding a re-point: 1e-9 mm on the
/// origin and 1e-9 on each component of z and x.
pub const TOL: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: [f64; 3],
    pub z: [f64; 3],
    pub x: [f64; 3],
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

pub fn norm(a: [f64; 3]) -> f64 {
    dist(a, [0.0; 3])
}

pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How far apart two frames are: origin distance (mm) and the larger of the z and x
/// direction differences (length of the difference vector).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deviation {
    pub origin_mm: f64,
    pub direction: f64,
}

impl Deviation {
    pub fn within(&self, tol: f64) -> bool {
        self.origin_mm <= tol && self.direction <= tol
    }
}

impl Frame {
    pub fn deviation(&self, other: &Frame) -> Deviation {
        Deviation {
            origin_mm: dist(self.origin, other.origin),
            direction: dist(self.z, other.z).max(dist(self.x, other.x)),
        }
    }

    /// z and x are unit vectors (to 1e-6) and square to each other (to 1e-6).
    pub fn is_valid(&self) -> bool {
        (norm(self.z) - 1.0).abs() < 1e-6 && (norm(self.x) - 1.0).abs() < 1e-6 && dot(self.z, self.x).abs() < 1e-6
    }
}
