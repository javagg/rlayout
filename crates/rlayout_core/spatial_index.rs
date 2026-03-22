use rstar::{AABB, RTree, RTreeObject, PointDistance};

use crate::geom::RectI64;
use crate::layout_db::{InstId, ShapeId};

/// An item stored in the spatial index, representing either a shape or an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialItem {
    Shape(ShapeId, RectI64),
    Instance(InstId, RectI64),
}

impl SpatialItem {
    pub fn bbox(&self) -> RectI64 {
        match self {
            SpatialItem::Shape(_, r) => *r,
            SpatialItem::Instance(_, r) => *r,
        }
    }

    pub fn shape_id(&self) -> Option<ShapeId> {
        match self {
            SpatialItem::Shape(id, _) => Some(*id),
            SpatialItem::Instance(_, _) => None,
        }
    }

    pub fn instance_id(&self) -> Option<InstId> {
        match self {
            SpatialItem::Shape(_, _) => None,
            SpatialItem::Instance(id, _) => Some(*id),
        }
    }
}

impl RTreeObject for SpatialItem {
    type Envelope = AABB<[i64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        let r = self.bbox();
        AABB::from_corners([r.x1, r.y1], [r.x2, r.y2])
    }
}

impl PointDistance for SpatialItem {
    fn distance_2(&self, point: &[i64; 2]) -> i64 {
        let r = self.bbox();
        let dx = if point[0] < r.x1 {
            r.x1 - point[0]
        } else if point[0] > r.x2 {
            point[0] - r.x2
        } else {
            0
        };
        let dy = if point[1] < r.y1 {
            r.y1 - point[1]
        } else if point[1] > r.y2 {
            point[1] - r.y2
        } else {
            0
        };
        dx * dx + dy * dy
    }
}

/// Spatial index for a single cell, using an R-tree.
#[derive(Debug)]
pub struct CellSpatialIndex {
    tree: RTree<SpatialItem>,
}

impl CellSpatialIndex {
    pub fn new() -> Self {
        Self {
            tree: RTree::new(),
        }
    }

    /// Build from a list of items (bulk loading is more efficient).
    pub fn from_items(items: Vec<SpatialItem>) -> Self {
        Self {
            tree: RTree::bulk_load(items),
        }
    }

    pub fn insert(&mut self, item: SpatialItem) {
        self.tree.insert(item);
    }

    pub fn remove(&mut self, item: &SpatialItem) -> bool {
        self.tree.remove(item).is_some()
    }

    /// Query all items whose bounding box intersects the given viewport rectangle.
    pub fn query_viewport(&self, viewport: &RectI64) -> Vec<SpatialItem> {
        let envelope = AABB::from_corners([viewport.x1, viewport.y1], [viewport.x2, viewport.y2]);
        self.tree
            .locate_in_envelope_intersecting(&envelope)
            .cloned()
            .collect()
    }

    /// Find items at a specific point (for hit-testing / click selection).
    pub fn query_point(&self, x: i64, y: i64) -> Vec<SpatialItem> {
        let envelope = AABB::from_corners([x, y], [x + 1, y + 1]);
        self.tree
            .locate_in_envelope_intersecting(&envelope)
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }
}

impl Default for CellSpatialIndex {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::RectI64;
    use slotmap::SlotMap;
    use crate::layout_db::ShapeId;

    fn make_shape_id() -> ShapeId {
        let mut sm: SlotMap<ShapeId, ()> = SlotMap::with_key();
        sm.insert(())
    }

    #[test]
    fn insert_and_query() {
        let mut index = CellSpatialIndex::new();
        let sid = make_shape_id();
        let rect = RectI64::new(10, 10, 50, 50);
        index.insert(SpatialItem::Shape(sid, rect));

        let results = index.query_viewport(&RectI64::new(0, 0, 100, 100));
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].shape_id(), Some(sid));

        let results = index.query_viewport(&RectI64::new(60, 60, 100, 100));
        assert!(results.is_empty());
    }

    #[test]
    fn point_query() {
        let mut index = CellSpatialIndex::new();
        let sid = make_shape_id();
        let rect = RectI64::new(10, 10, 50, 50);
        index.insert(SpatialItem::Shape(sid, rect));

        let results = index.query_point(25, 25);
        assert_eq!(results.len(), 1);

        let results = index.query_point(5, 5);
        assert!(results.is_empty());
    }

    #[test]
    fn bulk_load() {
        let mut sm: SlotMap<ShapeId, ()> = SlotMap::with_key();
        let items: Vec<SpatialItem> = (0..100)
            .map(|i| {
                let sid = sm.insert(());
                let x = (i % 10) * 100;
                let y = (i / 10) * 100;
                SpatialItem::Shape(sid, RectI64::new(x, y, x + 50, y + 50))
            })
            .collect();
        let index = CellSpatialIndex::from_items(items);
        assert_eq!(index.len(), 100);

        let results = index.query_viewport(&RectI64::new(0, 0, 150, 150));
        assert!(!results.is_empty());
    }
}
