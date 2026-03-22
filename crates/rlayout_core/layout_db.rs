use std::collections::HashMap;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use slotmap::{SlotMap, new_key_type};

use crate::geom::{LayerId, RectI64, Shape, Transform};

new_key_type! {
    /// Stable identifier for a cell in the layout database.
    pub struct CellId;
    /// Stable identifier for a shape within a cell.
    pub struct ShapeId;
    /// Stable identifier for an instance (cell reference) within a cell.
    pub struct InstId;
}

/// A shape entry stored in the database, linking a shape to its layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShapeEntry {
    pub layer: LayerId,
    pub shape: Shape,
    pub cell: CellId,
}

impl ShapeEntry {
    pub fn bbox(&self) -> Option<RectI64> {
        self.shape.bbox()
    }
}

/// An instance (reference) of another cell, with a transform.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instance {
    pub cell_ref: CellId,
    pub transform: Transform,
    pub parent_cell: CellId,
}

impl Instance {
    pub fn bbox(&self, db: &LayoutDb) -> Option<RectI64> {
        let cell = db.cells.get(self.cell_ref)?;
        let cell_bbox = cell.bbox(db)?;
        Some(self.transform.apply_rect(cell_bbox))
    }
}

/// A cell in the layout hierarchy containing shapes and instances.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cell {
    pub name: String,
    pub shapes: Vec<ShapeId>,
    pub instances: Vec<InstId>,
}

impl Cell {
    pub fn new(name: String) -> Self {
        Self {
            name,
            shapes: Vec::new(),
            instances: Vec::new(),
        }
    }

    pub fn bbox(&self, db: &LayoutDb) -> Option<RectI64> {
        let mut result: Option<RectI64> = None;

        for &shape_id in &self.shapes {
            if let Some(entry) = db.shapes.get(shape_id) {
                if let Some(bbox) = entry.bbox() {
                    result = Some(match result {
                        Some(r) => r.union_bbox(&bbox),
                        None => bbox,
                    });
                }
            }
        }

        for &inst_id in &self.instances {
            if let Some(inst) = db.instances.get(inst_id) {
                if let Some(bbox) = inst.bbox(db) {
                    result = Some(match result {
                        Some(r) => r.union_bbox(&bbox),
                        None => bbox,
                    });
                }
            }
        }

        result
    }
}

/// Layer visibility / lock state for UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerState {
    pub visible: bool,
    pub locked: bool,
    pub color: [u8; 4],
}

impl Default for LayerState {
    fn default() -> Self {
        Self {
            visible: true,
            locked: false,
            color: [200, 200, 200, 255],
        }
    }
}

/// The main layout database.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutDb {
    pub cells: SlotMap<CellId, Cell>,
    pub shapes: SlotMap<ShapeId, ShapeEntry>,
    pub instances: SlotMap<InstId, Instance>,
    pub cell_name_index: HashMap<String, CellId>,
    pub layer_states: HashMap<LayerId, LayerState>,
    pub units_per_micron: f64,
    pub version: u64,
}

impl LayoutDb {
    pub fn new() -> Self {
        Self {
            cells: SlotMap::with_key(),
            shapes: SlotMap::with_key(),
            instances: SlotMap::with_key(),
            cell_name_index: HashMap::new(),
            layer_states: HashMap::new(),
            units_per_micron: 1000.0,
            version: 0,
        }
    }

    pub fn bump_version(&mut self) {
        self.version += 1;
    }

    // -- Cell operations --

    pub fn add_cell(&mut self, name: String) -> Result<CellId> {
        if self.cell_name_index.contains_key(&name) {
            bail!("Cell '{}' already exists", name);
        }
        let cell = Cell::new(name.clone());
        let id = self.cells.insert(cell);
        self.cell_name_index.insert(name, id);
        self.bump_version();
        Ok(id)
    }

    pub fn remove_cell(&mut self, cell_id: CellId) -> Result<Cell> {
        let cell = self.cells.remove(cell_id);
        match cell {
            Some(cell) => {
                self.cell_name_index.remove(&cell.name);
                // Remove all shapes belonging to this cell
                let shape_ids: Vec<ShapeId> = cell.shapes.clone();
                for sid in shape_ids {
                    self.shapes.remove(sid);
                }
                // Remove all instances belonging to this cell
                let inst_ids: Vec<InstId> = cell.instances.clone();
                for iid in inst_ids {
                    self.instances.remove(iid);
                }
                self.bump_version();
                Ok(cell)
            }
            None => bail!("Cell not found"),
        }
    }

    pub fn cell_by_name(&self, name: &str) -> Option<CellId> {
        self.cell_name_index.get(name).copied()
    }

    // -- Shape operations --

    pub fn add_shape(
        &mut self,
        cell_id: CellId,
        layer: LayerId,
        shape: Shape,
    ) -> Result<ShapeId> {
        if !self.cells.contains_key(cell_id) {
            bail!("Cell not found");
        }
        let entry = ShapeEntry {
            layer,
            shape,
            cell: cell_id,
        };
        let shape_id = self.shapes.insert(entry);
        self.cells
            .get_mut(cell_id)
            .expect("cell existence checked above")
            .shapes
            .push(shape_id);
        self.ensure_layer(layer);
        self.bump_version();
        Ok(shape_id)
    }

    pub fn remove_shape(&mut self, shape_id: ShapeId) -> Result<ShapeEntry> {
        let entry = self.shapes.remove(shape_id);
        match entry {
            Some(entry) => {
                if let Some(cell) = self.cells.get_mut(entry.cell) {
                    cell.shapes.retain(|&id| id != shape_id);
                }
                self.bump_version();
                Ok(entry)
            }
            None => bail!("Shape not found"),
        }
    }

    pub fn move_shape(&mut self, shape_id: ShapeId, dx: i64, dy: i64) -> Result<()> {
        let entry = self
            .shapes
            .get_mut(shape_id)
            .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
        entry.shape = match &entry.shape {
            Shape::Rect(r) => Shape::Rect(r.translated(dx, dy)),
            Shape::Polygon(p) => {
                let mut new_poly = p.clone();
                for pt in &mut new_poly.points {
                    pt.x += dx;
                    pt.y += dy;
                }
                Shape::Polygon(new_poly)
            }
            Shape::Path(p) => {
                let mut new_path = p.clone();
                for pt in &mut new_path.points {
                    pt.x += dx;
                    pt.y += dy;
                }
                Shape::Path(new_path)
            }
        };
        self.bump_version();
        Ok(())
    }

    // -- Instance operations --

    pub fn add_instance(
        &mut self,
        parent_cell: CellId,
        cell_ref: CellId,
        transform: Transform,
    ) -> Result<InstId> {
        if !self.cells.contains_key(parent_cell) {
            bail!("Parent cell not found");
        }
        if !self.cells.contains_key(cell_ref) {
            bail!("Referenced cell not found");
        }
        let inst = Instance {
            cell_ref,
            transform,
            parent_cell,
        };
        let inst_id = self.instances.insert(inst);
        self.cells
            .get_mut(parent_cell)
            .expect("parent cell existence checked above")
            .instances
            .push(inst_id);
        self.bump_version();
        Ok(inst_id)
    }

    pub fn remove_instance(&mut self, inst_id: InstId) -> Result<Instance> {
        let inst = self.instances.remove(inst_id);
        match inst {
            Some(inst) => {
                if let Some(cell) = self.cells.get_mut(inst.parent_cell) {
                    cell.instances.retain(|&id| id != inst_id);
                }
                self.bump_version();
                Ok(inst)
            }
            None => bail!("Instance not found"),
        }
    }

    pub fn move_instance(&mut self, inst_id: InstId, dx: i64, dy: i64) -> Result<()> {
        let inst = self
            .instances
            .get_mut(inst_id)
            .ok_or_else(|| anyhow::anyhow!("Instance not found"))?;
        inst.transform.tx += dx;
        inst.transform.ty += dy;
        self.bump_version();
        Ok(())
    }

    // -- Layer operations --

    fn ensure_layer(&mut self, layer: LayerId) {
        self.layer_states.entry(layer).or_default();
    }

    pub fn layers(&self) -> Vec<LayerId> {
        let mut layers: Vec<LayerId> = self.layer_states.keys().copied().collect();
        layers.sort();
        layers
    }

    pub fn layer_state(&self, layer: LayerId) -> Option<&LayerState> {
        self.layer_states.get(&layer)
    }

    pub fn set_layer_visible(&mut self, layer: LayerId, visible: bool) {
        self.layer_states.entry(layer).or_default().visible = visible;
    }

    pub fn set_layer_locked(&mut self, layer: LayerId, locked: bool) {
        self.layer_states.entry(layer).or_default().locked = locked;
    }

    pub fn set_layer_color(&mut self, layer: LayerId, color: [u8; 4]) {
        self.layer_states.entry(layer).or_default().color = color;
    }

    // -- Query operations --

    pub fn shapes_in_cell(&self, cell_id: CellId) -> Vec<ShapeId> {
        self.cells
            .get(cell_id)
            .map(|c| c.shapes.clone())
            .unwrap_or_default()
    }

    pub fn shapes_in_cell_on_layer(&self, cell_id: CellId, layer: LayerId) -> Vec<ShapeId> {
        self.cells
            .get(cell_id)
            .map(|c| {
                c.shapes
                    .iter()
                    .filter(|&&sid| {
                        self.shapes
                            .get(sid)
                            .map(|e| e.layer == layer)
                            .unwrap_or(false)
                    })
                    .copied()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Re-insert a shape entry that was previously removed (for undo).
    /// Returns the new ShapeId assigned to the restored shape.
    pub fn restore_shape(
        &mut self,
        cell_id: CellId,
        entry: ShapeEntry,
    ) -> Result<ShapeId> {
        if !self.cells.contains_key(cell_id) {
            bail!("Cell not found for shape restore");
        }
        let layer = entry.layer;
        let restored_entry = ShapeEntry {
            cell: cell_id,
            ..entry
        };
        let new_id = self.shapes.insert(restored_entry);
        if let Some(cell) = self.cells.get_mut(cell_id) {
            cell.shapes.push(new_id);
        }
        self.ensure_layer(layer);
        self.bump_version();
        Ok(new_id)
    }

    /// Re-insert an instance that was previously removed (for undo).
    /// Returns the new InstId assigned to the restored instance.
    pub fn restore_instance(&mut self, inst: Instance) -> Result<InstId> {
        let parent = inst.parent_cell;
        if !self.cells.contains_key(parent) {
            bail!("Parent cell not found for instance restore");
        }
        let new_id = self.instances.insert(inst);
        if let Some(cell) = self.cells.get_mut(parent) {
            cell.instances.push(new_id);
        }
        self.bump_version();
        Ok(new_id)
    }
}

impl Default for LayoutDb {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{RectI64, Shape};

    #[test]
    fn add_and_query_shapes() {
        let mut db = LayoutDb::new();
        let cell = db.add_cell("TOP".into()).unwrap();
        let layer = LayerId::new(1, 0);
        let shape = Shape::Rect(RectI64::new(0, 0, 100, 100));
        let sid = db.add_shape(cell, layer, shape).unwrap();

        assert_eq!(db.shapes_in_cell(cell).len(), 1);
        assert_eq!(db.shapes_in_cell_on_layer(cell, layer), vec![sid]);
        assert_eq!(
            db.shapes_in_cell_on_layer(cell, LayerId::new(2, 0)),
            Vec::<ShapeId>::new()
        );
    }

    #[test]
    fn move_shape_updates_coords() {
        let mut db = LayoutDb::new();
        let cell = db.add_cell("TOP".into()).unwrap();
        let layer = LayerId::new(1, 0);
        let shape = Shape::Rect(RectI64::new(0, 0, 100, 100));
        let sid = db.add_shape(cell, layer, shape).unwrap();

        db.move_shape(sid, 50, 25).unwrap();

        let moved = &db.shapes.get(sid).unwrap().shape;
        match moved {
            Shape::Rect(r) => {
                assert_eq!(r.x1, 50);
                assert_eq!(r.y1, 25);
                assert_eq!(r.x2, 150);
                assert_eq!(r.y2, 125);
            }
            _ => panic!("Expected rect"),
        }
    }

    #[test]
    fn remove_shape() {
        let mut db = LayoutDb::new();
        let cell = db.add_cell("TOP".into()).unwrap();
        let layer = LayerId::new(1, 0);
        let sid = db
            .add_shape(cell, layer, Shape::Rect(RectI64::new(0, 0, 10, 10)))
            .unwrap();

        db.remove_shape(sid).unwrap();
        assert!(db.shapes.get(sid).is_none());
        assert_eq!(db.shapes_in_cell(cell).len(), 0);
    }

    #[test]
    fn version_increments() {
        let mut db = LayoutDb::new();
        let v0 = db.version;
        db.add_cell("A".into()).unwrap();
        assert!(db.version > v0);
    }

    #[test]
    fn add_instance() {
        let mut db = LayoutDb::new();
        let parent = db.add_cell("TOP".into()).unwrap();
        let child = db.add_cell("SUB".into()).unwrap();
        let iid = db
            .add_instance(parent, child, Transform::identity())
            .unwrap();
        assert_eq!(db.cells.get(parent).unwrap().instances.len(), 1);
        assert_eq!(db.instances.get(iid).unwrap().cell_ref, child);
    }
}
