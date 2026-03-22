use serde::{Deserialize, Serialize};

/// 2D point with integer coordinates (in database units, typically nanometers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PointI64 {
    pub x: i64,
    pub y: i64,
}

impl PointI64 {
    pub fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }

    pub fn translated(self, dx: i64, dy: i64) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
        }
    }
}

/// Axis-aligned rectangle with half-open representation: [x1, x2) x [y1, y2).
/// Invariant: x1 <= x2 && y1 <= y2 (enforced by constructors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RectI64 {
    pub x1: i64,
    pub y1: i64,
    pub x2: i64,
    pub y2: i64,
}

impl RectI64 {
    pub fn new(x1: i64, y1: i64, x2: i64, y2: i64) -> Self {
        Self {
            x1: x1.min(x2),
            y1: y1.min(y2),
            x2: x1.max(x2),
            y2: y1.max(y2),
        }
    }

    pub fn width(&self) -> i64 {
        self.x2 - self.x1
    }

    pub fn height(&self) -> i64 {
        self.y2 - self.y1
    }

    pub fn area(&self) -> i64 {
        self.width() * self.height()
    }

    pub fn is_empty(&self) -> bool {
        self.x1 >= self.x2 || self.y1 >= self.y2
    }

    pub fn contains_point(&self, p: PointI64) -> bool {
        p.x >= self.x1 && p.x < self.x2 && p.y >= self.y1 && p.y < self.y2
    }

    pub fn intersects(&self, other: &RectI64) -> bool {
        self.x1 < other.x2 && self.x2 > other.x1 && self.y1 < other.y2 && self.y2 > other.y1
    }

    pub fn intersection(&self, other: &RectI64) -> Option<RectI64> {
        let r = RectI64 {
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
            x2: self.x2.min(other.x2),
            y2: self.y2.min(other.y2),
        };
        if r.is_empty() { None } else { Some(r) }
    }

    pub fn union_bbox(&self, other: &RectI64) -> RectI64 {
        RectI64 {
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
            x2: self.x2.max(other.x2),
            y2: self.y2.max(other.y2),
        }
    }

    pub fn translated(&self, dx: i64, dy: i64) -> RectI64 {
        RectI64 {
            x1: self.x1 + dx,
            y1: self.y1 + dy,
            x2: self.x2 + dx,
            y2: self.y2 + dy,
        }
    }

    pub fn center(&self) -> PointI64 {
        PointI64::new((self.x1 + self.x2) / 2, (self.y1 + self.y2) / 2)
    }

    pub fn corners(&self) -> [PointI64; 4] {
        [
            PointI64::new(self.x1, self.y1),
            PointI64::new(self.x2, self.y1),
            PointI64::new(self.x2, self.y2),
            PointI64::new(self.x1, self.y2),
        ]
    }
}

/// Polygon represented as a list of vertices.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Polygon {
    pub points: Vec<PointI64>,
}

impl Polygon {
    pub fn new(points: Vec<PointI64>) -> Self {
        Self { points }
    }

    pub fn bbox(&self) -> Option<RectI64> {
        if self.points.is_empty() {
            return None;
        }
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        for p in &self.points {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        Some(RectI64::new(min_x, min_y, max_x, max_y))
    }
}

/// Geometric shape stored in the layout database.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Shape {
    Rect(RectI64),
    Polygon(Polygon),
    Path(PathShape),
}

impl Shape {
    pub fn bbox(&self) -> Option<RectI64> {
        match self {
            Shape::Rect(r) => {
                if r.is_empty() {
                    None
                } else {
                    Some(*r)
                }
            }
            Shape::Polygon(p) => p.bbox(),
            Shape::Path(p) => p.bbox(),
        }
    }
}

/// A path element (series of points with a width).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathShape {
    pub points: Vec<PointI64>,
    pub width: i64,
    pub path_type: PathType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PathType {
    Flush,
    HalfRound,
    HalfExtend,
}

impl PathShape {
    pub fn bbox(&self) -> Option<RectI64> {
        if self.points.is_empty() {
            return None;
        }
        let half_w = self.width / 2;
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        for p in &self.points {
            min_x = min_x.min(p.x - half_w);
            min_y = min_y.min(p.y - half_w);
            max_x = max_x.max(p.x + half_w);
            max_y = max_y.max(p.y + half_w);
        }
        Some(RectI64::new(min_x, min_y, max_x, max_y))
    }
}

/// Affine transform for instances (supports 90-degree rotations + mirror + translation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Transform {
    /// 2x2 matrix entries (only allow 0, 1, -1 for 90° rotations)
    pub a: i64,
    pub b: i64,
    pub c: i64,
    pub d: i64,
    /// Translation
    pub tx: i64,
    pub ty: i64,
}

impl Transform {
    pub fn identity() -> Self {
        Self {
            a: 1,
            b: 0,
            c: 0,
            d: 1,
            tx: 0,
            ty: 0,
        }
    }

    pub fn translation(tx: i64, ty: i64) -> Self {
        Self {
            a: 1,
            b: 0,
            c: 0,
            d: 1,
            tx,
            ty,
        }
    }

    pub fn apply_point(&self, p: PointI64) -> PointI64 {
        PointI64 {
            x: self.a * p.x + self.b * p.y + self.tx,
            y: self.c * p.x + self.d * p.y + self.ty,
        }
    }

    pub fn apply_rect(&self, r: RectI64) -> RectI64 {
        let corners = r.corners();
        let transformed: Vec<PointI64> = corners.iter().map(|c| self.apply_point(*c)).collect();
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        for p in &transformed {
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
        }
        RectI64::new(min_x, min_y, max_x, max_y)
    }

    pub fn compose(&self, other: &Transform) -> Transform {
        Transform {
            a: self.a * other.a + self.b * other.c,
            b: self.a * other.b + self.b * other.d,
            c: self.c * other.a + self.d * other.c,
            d: self.c * other.b + self.d * other.d,
            tx: self.a * other.tx + self.b * other.ty + self.tx,
            ty: self.c * other.tx + self.d * other.ty + self.ty,
        }
    }
}

/// Layer identifier (layer number + datatype).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LayerId {
    pub layer: u16,
    pub datatype: u16,
}

impl LayerId {
    pub fn new(layer: u16, datatype: u16) -> Self {
        Self { layer, datatype }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_basics() {
        let r = RectI64::new(10, 20, 50, 40);
        assert_eq!(r.width(), 40);
        assert_eq!(r.height(), 20);
        assert_eq!(r.area(), 800);
        assert!(!r.is_empty());
    }

    #[test]
    fn rect_normalized_on_construction() {
        let r = RectI64::new(50, 40, 10, 20);
        assert_eq!(r.x1, 10);
        assert_eq!(r.y1, 20);
        assert_eq!(r.x2, 50);
        assert_eq!(r.y2, 40);
    }

    #[test]
    fn rect_contains_point() {
        let r = RectI64::new(0, 0, 100, 100);
        assert!(r.contains_point(PointI64::new(50, 50)));
        assert!(r.contains_point(PointI64::new(0, 0)));
        assert!(!r.contains_point(PointI64::new(100, 100))); // half-open
        assert!(!r.contains_point(PointI64::new(-1, 50)));
    }

    #[test]
    fn rect_intersection() {
        let a = RectI64::new(0, 0, 100, 100);
        let b = RectI64::new(50, 50, 150, 150);
        let inter = a.intersection(&b).unwrap();
        assert_eq!(inter, RectI64::new(50, 50, 100, 100));

        let c = RectI64::new(200, 200, 300, 300);
        assert!(a.intersection(&c).is_none());
    }

    #[test]
    fn transform_identity() {
        let t = Transform::identity();
        let p = PointI64::new(10, 20);
        assert_eq!(t.apply_point(p), p);
    }

    #[test]
    fn transform_translation() {
        let t = Transform::translation(5, -3);
        let p = PointI64::new(10, 20);
        assert_eq!(t.apply_point(p), PointI64::new(15, 17));
    }

    #[test]
    fn transform_compose() {
        let t1 = Transform::translation(10, 20);
        let t2 = Transform::translation(5, 5);
        let composed = t1.compose(&t2);
        let p = PointI64::new(0, 0);
        assert_eq!(composed.apply_point(p), PointI64::new(15, 25));
    }
}
