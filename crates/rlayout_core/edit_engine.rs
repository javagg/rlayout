use std::collections::HashSet;

use anyhow::{Result, bail};

use crate::geom::{RectI64, Shape};
use crate::layout_db::{LayoutDb, ShapeEntry, ShapeId, InstId, Instance};

/// A selectable item in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectionItem {
    Shape(ShapeId),
    Instance(InstId),
}

/// The current selection set.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    items: HashSet<SelectionItem>,
}

impl Selection {
    pub fn new() -> Self {
        Self {
            items: HashSet::new(),
        }
    }

    pub fn add(&mut self, item: SelectionItem) {
        self.items.insert(item);
    }

    pub fn remove(&mut self, item: &SelectionItem) {
        self.items.remove(item);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn contains(&self, item: &SelectionItem) -> bool {
        self.items.contains(item)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &HashSet<SelectionItem> {
        &self.items
    }

    pub fn shape_ids(&self) -> Vec<ShapeId> {
        self.items
            .iter()
            .filter_map(|item| match item {
                SelectionItem::Shape(id) => Some(*id),
                _ => None,
            })
            .collect()
    }

    pub fn instance_ids(&self) -> Vec<InstId> {
        self.items
            .iter()
            .filter_map(|item| match item {
                SelectionItem::Instance(id) => Some(*id),
                _ => None,
            })
            .collect()
    }
}

// -- Action-based undo/redo system --

/// A reversible action on the undo/redo stack. Contains all data needed
/// for both forward and reverse application.
/// IDs that change across undo/redo (due to SlotMap re-insertion) are mutable.
#[derive(Debug, Clone)]
enum Action {
    Move {
        shape_ids: Vec<ShapeId>,
        instance_ids: Vec<InstId>,
        dx: i64,
        dy: i64,
    },
    /// Forward: remove `removed_live_ids`, create shapes from `created_data`
    /// Reverse: remove `created_live_ids`, restore from `removed_data`
    Swap {
        removed_live_ids: Vec<ShapeId>,
        removed_data: Vec<ShapeEntry>,
        removed_inst_live_ids: Vec<InstId>,
        removed_inst_data: Vec<Instance>,
        created_live_ids: Vec<ShapeId>,
        created_data: Vec<ShapeEntry>,
    },
}

/// Public command type for users of the API.
#[derive(Debug, Clone)]
pub enum Command {
    Move {
        shape_ids: Vec<ShapeId>,
        instance_ids: Vec<InstId>,
        dx: i64,
        dy: i64,
    },
    Delete {
        shape_ids: Vec<ShapeId>,
        instance_ids: Vec<InstId>,
    },
    BooleanUnion {
        shape_ids: Vec<ShapeId>,
    },
    BooleanSubtract {
        a_shape_ids: Vec<ShapeId>,
        b_shape_ids: Vec<ShapeId>,
    },
}

/// The edit engine managing command execution and undo/redo.
#[derive(Debug)]
pub struct EditEngine {
    undo_stack: Vec<Action>,
    redo_stack: Vec<Action>,
    pub selection: Selection,
}

impl EditEngine {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection: Selection::new(),
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Execute a command and push it onto the undo stack.
    pub fn execute(&mut self, command: Command, db: &mut LayoutDb) -> Result<()> {
        let action = build_and_apply(command, db)?;
        self.undo_stack.push(action);
        self.redo_stack.clear();
        Ok(())
    }

    pub fn undo(&mut self, db: &mut LayoutDb) -> Result<()> {
        let mut action = self
            .undo_stack
            .pop()
            .ok_or_else(|| anyhow::anyhow!("Nothing to undo"))?;
        apply_reverse(&mut action, db)?;
        self.redo_stack.push(action);
        Ok(())
    }

    pub fn redo(&mut self, db: &mut LayoutDb) -> Result<()> {
        let mut action = self
            .redo_stack
            .pop()
            .ok_or_else(|| anyhow::anyhow!("Nothing to redo"))?;
        apply_forward(&mut action, db)?;
        self.undo_stack.push(action);
        Ok(())
    }
}

impl Default for EditEngine {
    fn default() -> Self {
        Self::new()
    }
}

fn build_and_apply(command: Command, db: &mut LayoutDb) -> Result<Action> {
    match command {
        Command::Move {
            shape_ids,
            instance_ids,
            dx,
            dy,
        } => {
            for &sid in &shape_ids {
                db.move_shape(sid, dx, dy)?;
            }
            for &iid in &instance_ids {
                db.move_instance(iid, dx, dy)?;
            }
            Ok(Action::Move {
                shape_ids,
                instance_ids,
                dx,
                dy,
            })
        }
        Command::Delete {
            shape_ids,
            instance_ids,
        } => {
            let mut removed_data = Vec::with_capacity(shape_ids.len());
            for &sid in &shape_ids {
                removed_data.push(db.remove_shape(sid)?);
            }
            let mut removed_inst_data = Vec::with_capacity(instance_ids.len());
            for &iid in &instance_ids {
                removed_inst_data.push(db.remove_instance(iid)?);
            }
            Ok(Action::Swap {
                removed_live_ids: shape_ids,
                removed_data,
                removed_inst_live_ids: instance_ids,
                removed_inst_data,
                created_live_ids: Vec::new(),
                created_data: Vec::new(),
            })
        }
        Command::BooleanUnion { shape_ids } => execute_boolean_union(shape_ids, db),
        Command::BooleanSubtract {
            a_shape_ids,
            b_shape_ids,
        } => execute_boolean_subtract(a_shape_ids, b_shape_ids, db),
    }
}

fn apply_forward(action: &mut Action, db: &mut LayoutDb) -> Result<()> {
    match action {
        Action::Move {
            shape_ids,
            instance_ids,
            dx,
            dy,
        } => {
            for &sid in shape_ids.iter() {
                db.move_shape(sid, *dx, *dy)?;
            }
            for &iid in instance_ids.iter() {
                db.move_instance(iid, *dx, *dy)?;
            }
            Ok(())
        }
        Action::Swap {
            removed_live_ids,
            removed_data,
            removed_inst_live_ids,
            removed_inst_data,
            created_live_ids,
            created_data,
        } => {
            let mut fresh_removed = Vec::with_capacity(removed_live_ids.len());
            for &sid in removed_live_ids.iter() {
                fresh_removed.push(db.remove_shape(sid)?);
            }
            *removed_data = fresh_removed;

            let mut fresh_inst = Vec::with_capacity(removed_inst_live_ids.len());
            for &iid in removed_inst_live_ids.iter() {
                fresh_inst.push(db.remove_instance(iid)?);
            }
            *removed_inst_data = fresh_inst;

            let mut new_created_ids = Vec::with_capacity(created_data.len());
            for entry in created_data.iter() {
                let new_id = db.restore_shape(entry.cell, entry.clone())?;
                new_created_ids.push(new_id);
            }
            *created_live_ids = new_created_ids;
            Ok(())
        }
    }
}

fn apply_reverse(action: &mut Action, db: &mut LayoutDb) -> Result<()> {
    match action {
        Action::Move {
            shape_ids,
            instance_ids,
            dx,
            dy,
        } => {
            for &sid in shape_ids.iter() {
                db.move_shape(sid, -*dx, -*dy)?;
            }
            for &iid in instance_ids.iter() {
                db.move_instance(iid, -*dx, -*dy)?;
            }
            Ok(())
        }
        Action::Swap {
            removed_live_ids,
            removed_data,
            removed_inst_live_ids,
            removed_inst_data,
            created_live_ids,
            created_data,
        } => {
            let mut fresh_created = Vec::with_capacity(created_live_ids.len());
            for &sid in created_live_ids.iter() {
                fresh_created.push(db.remove_shape(sid)?);
            }
            *created_data = fresh_created;
            created_live_ids.clear();

            let mut new_removed_ids = Vec::with_capacity(removed_data.len());
            for entry in removed_data.iter() {
                let new_id = db.restore_shape(entry.cell, entry.clone())?;
                new_removed_ids.push(new_id);
            }
            *removed_live_ids = new_removed_ids;

            let mut new_inst_ids = Vec::with_capacity(removed_inst_data.len());
            for inst in removed_inst_data.iter() {
                let new_id = db.restore_instance(inst.clone())?;
                new_inst_ids.push(new_id);
            }
            *removed_inst_live_ids = new_inst_ids;
            Ok(())
        }
    }
}

// -- Boolean operations (rect-only) --

const MAX_BOOLEAN_INPUT: usize = 20_000;

/// Sweep-line rect union: merge overlapping axis-aligned rectangles into a
/// minimal set of non-overlapping rectangles.
pub fn rect_union(rects: &[RectI64]) -> Vec<RectI64> {
    if rects.is_empty() {
        return Vec::new();
    }

    // Collect x-coordinate events
    #[derive(Debug, Clone, Copy)]
    struct Event {
        x: i64,
        y1: i64,
        y2: i64,
        is_start: bool,
    }

    let mut events: Vec<Event> = Vec::with_capacity(rects.len() * 2);
    for r in rects {
        if r.is_empty() {
            continue;
        }
        events.push(Event {
            x: r.x1,
            y1: r.y1,
            y2: r.y2,
            is_start: true,
        });
        events.push(Event {
            x: r.x2,
            y1: r.y1,
            y2: r.y2,
            is_start: false,
        });
    }

    events.sort_by(|a, b| a.x.cmp(&b.x).then(a.is_start.cmp(&b.is_start).reverse()));

    // Active y-intervals tracked as sorted list of (y1, y2, count)
    let mut active: Vec<(i64, i64)> = Vec::new();
    let mut result: Vec<RectI64> = Vec::new();
    let mut prev_x = events.first().map_or(0, |e| e.x);
    let mut prev_merged: Vec<(i64, i64)> = Vec::new();

    let mut i = 0;
    while i < events.len() {
        let current_x = events[i].x;

        // Emit strips for the interval [prev_x, current_x) using previous merged intervals
        if current_x > prev_x && !prev_merged.is_empty() {
            for &(y1, y2) in &prev_merged {
                result.push(RectI64::new(prev_x, y1, current_x, y2));
            }
        }

        // Process all events at this x
        while i < events.len() && events[i].x == current_x {
            let ev = events[i];
            if ev.is_start {
                active.push((ev.y1, ev.y2));
            } else {
                if let Some(pos) = active.iter().position(|&(y1, y2)| y1 == ev.y1 && y2 == ev.y2) {
                    active.swap_remove(pos);
                }
            }
            i += 1;
        }

        // Merge active y-intervals
        active.sort_by_key(|&(y1, _)| y1);
        prev_merged.clear();
        for &(y1, y2) in &active {
            if let Some(last) = prev_merged.last_mut() {
                if y1 <= last.1 {
                    last.1 = last.1.max(y2);
                    continue;
                }
            }
            prev_merged.push((y1, y2));
        }
        prev_x = current_x;
    }

    merge_adjacent_rects(&mut result);
    result
}

/// Merge adjacent rectangles that share the same y-span and are contiguous in x
/// (post-processing to reduce fragmentation).
fn merge_adjacent_rects(rects: &mut Vec<RectI64>) {
    if rects.len() <= 1 {
        return;
    }
    rects.sort_by(|a, b| a.y1.cmp(&b.y1).then(a.y2.cmp(&b.y2)).then(a.x1.cmp(&b.x1)));

    let mut merged: Vec<RectI64> = Vec::with_capacity(rects.len());
    for &r in rects.iter() {
        if let Some(last) = merged.last_mut() {
            if last.y1 == r.y1 && last.y2 == r.y2 && last.x2 >= r.x1 {
                last.x2 = last.x2.max(r.x2);
                continue;
            }
        }
        merged.push(r);
    }
    *rects = merged;
}

/// Subtract rectangles B from rectangle A, returning the remaining pieces of A.
/// Single rect-rect subtraction produces at most 4 result rects.
fn rect_subtract_single(a: RectI64, b: &RectI64) -> Vec<RectI64> {
    if !a.intersects(b) {
        return vec![a];
    }
    let mut result = Vec::with_capacity(4);

    // Top strip (above b)
    if a.y2 > b.y2 {
        result.push(RectI64::new(a.x1, b.y2, a.x2, a.y2));
    }
    // Bottom strip (below b)
    if a.y1 < b.y1 {
        result.push(RectI64::new(a.x1, a.y1, a.x2, b.y1));
    }
    // Left strip (within y overlap)
    let oy1 = a.y1.max(b.y1);
    let oy2 = a.y2.min(b.y2);
    if oy1 < oy2 {
        if a.x1 < b.x1 {
            result.push(RectI64::new(a.x1, oy1, b.x1, oy2));
        }
        // Right strip (within y overlap)
        if a.x2 > b.x2 {
            result.push(RectI64::new(b.x2, oy1, a.x2, oy2));
        }
    }

    result.retain(|r| !r.is_empty());
    result
}

/// Subtract a set of B-rectangles from a set of A-rectangles.
pub fn rect_subtract(a_rects: &[RectI64], b_rects: &[RectI64]) -> Vec<RectI64> {
    let mut current = a_rects.to_vec();

    for b in b_rects {
        let mut next = Vec::new();
        for a in &current {
            next.extend(rect_subtract_single(*a, b));
        }
        current = next;
    }

    merge_adjacent_rects(&mut current);
    current
}

fn execute_boolean_union(shape_ids: Vec<ShapeId>, db: &mut LayoutDb) -> Result<Action> {
    if shape_ids.is_empty() {
        bail!("No shapes selected for boolean union");
    }
    if shape_ids.len() > MAX_BOOLEAN_INPUT {
        bail!(
            "Too many shapes for boolean union (max: {}, got: {})",
            MAX_BOOLEAN_INPUT,
            shape_ids.len()
        );
    }

    // Validate all shapes are rects, same cell, same layer
    let first_entry = db
        .shapes
        .get(shape_ids[0])
        .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
    let cell_id = first_entry.cell;
    let layer = first_entry.layer;

    let mut rects = Vec::with_capacity(shape_ids.len());
    for &sid in &shape_ids {
        let entry = db
            .shapes
            .get(sid)
            .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
        if entry.cell != cell_id {
            bail!("Boolean union requires all shapes in the same cell");
        }
        if entry.layer != layer {
            bail!("Boolean union requires all shapes on the same layer");
        }
        match &entry.shape {
            Shape::Rect(r) => rects.push(*r),
            _ => bail!("Boolean union MVP only supports rectangles"),
        }
    }

    let union_result = rect_union(&rects);

    // Save input shapes for undo
    let mut removed_data = Vec::new();
    for &sid in &shape_ids {
        let entry = db.remove_shape(sid)?;
        removed_data.push(entry);
    }

    // Create output shapes
    let mut created_live_ids = Vec::new();
    let mut created_data = Vec::new();
    for r in &union_result {
        let sid = db.add_shape(cell_id, layer, Shape::Rect(*r))?;
        created_live_ids.push(sid);
        created_data.push(db.shapes.get(sid).expect("just inserted").clone());
    }

    Ok(Action::Swap {
        removed_live_ids: shape_ids,
        removed_data,
        removed_inst_live_ids: Vec::new(),
        removed_inst_data: Vec::new(),
        created_live_ids,
        created_data,
    })
}

fn execute_boolean_subtract(
    a_shape_ids: Vec<ShapeId>,
    b_shape_ids: Vec<ShapeId>,
    db: &mut LayoutDb,
) -> Result<Action> {
    if a_shape_ids.is_empty() {
        bail!("No A-shapes selected for boolean subtract");
    }
    if b_shape_ids.is_empty() {
        bail!("No B-shapes selected for boolean subtract");
    }
    let total = a_shape_ids.len() + b_shape_ids.len();
    if total > MAX_BOOLEAN_INPUT {
        bail!(
            "Too many shapes for boolean subtract (max: {}, got: {})",
            MAX_BOOLEAN_INPUT,
            total
        );
    }

    // Validate all are rects, same cell, same layer
    let first = db
        .shapes
        .get(a_shape_ids[0])
        .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
    let cell_id = first.cell;
    let layer = first.layer;

    let mut a_rects = Vec::with_capacity(a_shape_ids.len());
    for &sid in &a_shape_ids {
        let entry = db
            .shapes
            .get(sid)
            .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
        if entry.cell != cell_id || entry.layer != layer {
            bail!("Boolean subtract requires all shapes in the same cell and layer");
        }
        match &entry.shape {
            Shape::Rect(r) => a_rects.push(*r),
            _ => bail!("Boolean subtract MVP only supports rectangles"),
        }
    }

    let mut b_rects = Vec::with_capacity(b_shape_ids.len());
    for &sid in &b_shape_ids {
        let entry = db
            .shapes
            .get(sid)
            .ok_or_else(|| anyhow::anyhow!("Shape not found"))?;
        if entry.cell != cell_id || entry.layer != layer {
            bail!("Boolean subtract requires all shapes in the same cell and layer");
        }
        match &entry.shape {
            Shape::Rect(r) => b_rects.push(*r),
            _ => bail!("Boolean subtract MVP only supports rectangles"),
        }
    }

    let subtract_result = rect_subtract(&a_rects, &b_rects);

    // Save all input shapes for undo (both A and B)
    let mut all_ids = Vec::with_capacity(a_shape_ids.len() + b_shape_ids.len());
    let mut removed_data = Vec::with_capacity(a_shape_ids.len() + b_shape_ids.len());
    for &sid in &a_shape_ids {
        let entry = db.remove_shape(sid)?;
        removed_data.push(entry);
        all_ids.push(sid);
    }
    for &sid in &b_shape_ids {
        let entry = db.remove_shape(sid)?;
        removed_data.push(entry);
        all_ids.push(sid);
    }

    // Create output shapes (only A \ B results)
    let mut created_live_ids = Vec::new();
    let mut created_data = Vec::new();
    for r in &subtract_result {
        let sid = db.add_shape(cell_id, layer, Shape::Rect(*r))?;
        created_live_ids.push(sid);
        created_data.push(db.shapes.get(sid).expect("just inserted").clone());
    }

    Ok(Action::Swap {
        removed_live_ids: all_ids,
        removed_data,
        removed_inst_live_ids: Vec::new(),
        removed_inst_data: Vec::new(),
        created_live_ids,
        created_data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{LayerId, RectI64, Shape};
    use crate::layout_db::LayoutDb;

    fn setup_db_with_rects(rects: &[RectI64]) -> (LayoutDb, Vec<ShapeId>) {
        let mut db = LayoutDb::new();
        let cell = db.add_cell("TOP".into()).unwrap();
        let layer = LayerId::new(1, 0);
        let sids: Vec<ShapeId> = rects
            .iter()
            .map(|r| db.add_shape(cell, layer, Shape::Rect(*r)).unwrap())
            .collect();
        (db, sids)
    }

    #[test]
    fn move_and_undo() {
        let (mut db, sids) = setup_db_with_rects(&[RectI64::new(0, 0, 100, 100)]);
        let mut engine = EditEngine::new();

        engine
            .execute(
                Command::Move {
                    shape_ids: sids.clone(),
                    instance_ids: vec![],
                    dx: 50,
                    dy: 25,
                },
                &mut db,
            )
            .unwrap();

        let shape = &db.shapes.get(sids[0]).unwrap().shape;
        assert_eq!(*shape, Shape::Rect(RectI64::new(50, 25, 150, 125)));

        engine.undo(&mut db).unwrap();
        let shape = &db.shapes.get(sids[0]).unwrap().shape;
        assert_eq!(*shape, Shape::Rect(RectI64::new(0, 0, 100, 100)));
    }

    #[test]
    fn delete_and_undo() {
        let (mut db, sids) = setup_db_with_rects(&[
            RectI64::new(0, 0, 100, 100),
            RectI64::new(200, 200, 300, 300),
        ]);
        let mut engine = EditEngine::new();
        let cell = db.cell_by_name("TOP").unwrap();

        assert_eq!(db.shapes_in_cell(cell).len(), 2);

        engine
            .execute(
                Command::Delete {
                    shape_ids: vec![sids[0]],
                    instance_ids: vec![],
                },
                &mut db,
            )
            .unwrap();

        assert_eq!(db.shapes_in_cell(cell).len(), 1);
        assert!(db.shapes.get(sids[0]).is_none());

        engine.undo(&mut db).unwrap();
        assert_eq!(db.shapes_in_cell(cell).len(), 2);
    }

    #[test]
    fn redo_after_undo() {
        let (mut db, sids) = setup_db_with_rects(&[RectI64::new(0, 0, 100, 100)]);
        let mut engine = EditEngine::new();

        engine
            .execute(
                Command::Move {
                    shape_ids: sids.clone(),
                    instance_ids: vec![],
                    dx: 10,
                    dy: 10,
                },
                &mut db,
            )
            .unwrap();

        engine.undo(&mut db).unwrap();
        let shape = &db.shapes.get(sids[0]).unwrap().shape;
        assert_eq!(*shape, Shape::Rect(RectI64::new(0, 0, 100, 100)));

        engine.redo(&mut db).unwrap();
        let shape = &db.shapes.get(sids[0]).unwrap().shape;
        assert_eq!(*shape, Shape::Rect(RectI64::new(10, 10, 110, 110)));
    }

    #[test]
    fn rect_union_non_overlapping() {
        let result = rect_union(&[
            RectI64::new(0, 0, 10, 10),
            RectI64::new(20, 20, 30, 30),
        ]);
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn rect_union_overlapping() {
        let result = rect_union(&[
            RectI64::new(0, 0, 20, 20),
            RectI64::new(10, 10, 30, 30),
        ]);
        // Should produce a merged set covering the L-shape
        let total_area: i64 = result.iter().map(|r| r.area()).sum();
        // Original union area = 2*400 - 100 = 700
        assert_eq!(total_area, 700);
    }

    #[test]
    fn rect_union_fully_contained() {
        let result = rect_union(&[
            RectI64::new(0, 0, 100, 100),
            RectI64::new(10, 10, 50, 50),
        ]);
        let total_area: i64 = result.iter().map(|r| r.area()).sum();
        assert_eq!(total_area, 10000);
    }

    #[test]
    fn rect_subtract_no_overlap() {
        let result = rect_subtract(
            &[RectI64::new(0, 0, 10, 10)],
            &[RectI64::new(20, 20, 30, 30)],
        );
        assert_eq!(result.len(), 1);
        assert_eq!(result[0], RectI64::new(0, 0, 10, 10));
    }

    #[test]
    fn rect_subtract_full_cover() {
        let result = rect_subtract(
            &[RectI64::new(10, 10, 20, 20)],
            &[RectI64::new(0, 0, 100, 100)],
        );
        assert!(result.is_empty());
    }

    #[test]
    fn rect_subtract_partial() {
        let result = rect_subtract(
            &[RectI64::new(0, 0, 100, 100)],
            &[RectI64::new(25, 25, 75, 75)],
        );
        let total_area: i64 = result.iter().map(|r| r.area()).sum();
        assert_eq!(total_area, 100 * 100 - 50 * 50);
    }

    #[test]
    fn boolean_union_command() {
        let (mut db, sids) = setup_db_with_rects(&[
            RectI64::new(0, 0, 20, 20),
            RectI64::new(10, 0, 30, 20),
        ]);
        let mut engine = EditEngine::new();
        let cell = db.cell_by_name("TOP").unwrap();

        engine
            .execute(Command::BooleanUnion { shape_ids: sids }, &mut db)
            .unwrap();

        let shapes: Vec<_> = db.shapes_in_cell(cell);
        assert_eq!(shapes.len(), 1);
        let shape = &db.shapes.get(shapes[0]).unwrap().shape;
        assert_eq!(*shape, Shape::Rect(RectI64::new(0, 0, 30, 20)));
    }

    #[test]
    fn boolean_union_undo() {
        let (mut db, sids) = setup_db_with_rects(&[
            RectI64::new(0, 0, 20, 20),
            RectI64::new(10, 0, 30, 20),
        ]);
        let mut engine = EditEngine::new();
        let cell = db.cell_by_name("TOP").unwrap();

        engine
            .execute(Command::BooleanUnion { shape_ids: sids }, &mut db)
            .unwrap();

        assert_eq!(db.shapes_in_cell(cell).len(), 1);

        engine.undo(&mut db).unwrap();
        assert_eq!(db.shapes_in_cell(cell).len(), 2);
    }

    #[test]
    fn selection_basics() {
        let mut sel = Selection::new();
        let (_, sids) = setup_db_with_rects(&[RectI64::new(0, 0, 10, 10)]);
        let item = SelectionItem::Shape(sids[0]);
        sel.add(item);
        assert!(sel.contains(&item));
        assert_eq!(sel.len(), 1);
        sel.remove(&item);
        assert!(sel.is_empty());
    }
}
