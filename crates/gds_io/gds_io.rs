use std::path::Path;

use anyhow::Result;
use gds21::{
    GdsBoundary, GdsBox, GdsElement, GdsLibrary, GdsPath, GdsPoint, GdsStrans, GdsStruct,
    GdsStructRef,
};
use laykit::format_detection::{FileFormat, detect_format_from_file};
use laykit::{
    ExtensionScheme, OASISCell, OASISElement, OASISFile, Placement, Polygon as OasisPolygon,
    Rectangle,
};

use rlayout_core::geom::{
    LayerId, PathShape, PathType, PointI64, Polygon as CorePolygon, RectI64, Shape, Transform,
};
use rlayout_core::layout_db::{CellId, LayoutDb};

/// Scale factor from GDS i32 coordinates to our i64 coordinates.
/// GDS uses i32 database units; we promote to i64 for headroom.
const COORD_SCALE: i64 = 1;

fn gds_point_to_i64(p: &GdsPoint) -> PointI64 {
    PointI64::new(p.x as i64 * COORD_SCALE, p.y as i64 * COORD_SCALE)
}

fn i64_to_gds_point(p: &PointI64) -> GdsPoint {
    GdsPoint::new(
        (p.x / COORD_SCALE) as i32,
        (p.y / COORD_SCALE) as i32,
    )
}

/// Load a layout file (GDSII or OASIS) into a LayoutDb.
pub fn load_layout(path: &Path, db: &mut LayoutDb) -> Result<()> {
    let detected = detect_format_from_file(path)
        .map_err(|e| anyhow::anyhow!("Failed to detect file format {}: {e}", path.display()))?;

    match detected {
        FileFormat::GDSII => load_gds(path, db),
        FileFormat::OASIS => load_oasis(path, db),
        FileFormat::Unknown => {
            // Fallback to extension for files without recognizable magic bytes.
            match format_from_extension(path) {
                Some(FileFormat::GDSII) => load_gds(path, db),
                Some(FileFormat::OASIS) => load_oasis(path, db),
                _ => Err(anyhow::anyhow!(
                    "Unsupported layout format for {}",
                    path.display()
                )),
            }
        }
    }
}

/// Save the LayoutDb using file extension (`.gds`/`.oas`).
pub fn save_layout(path: &Path, db: &LayoutDb) -> Result<()> {
    match format_from_extension(path) {
        Some(FileFormat::OASIS) => save_oasis(path, db),
        _ => save_gds(path, db),
    }
}

fn format_from_extension(path: &Path) -> Option<FileFormat> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    match extension.as_str() {
        "gds" => Some(FileFormat::GDSII),
        "oas" | "oasis" => Some(FileFormat::OASIS),
        _ => None,
    }
}

/// Load a GDSII file into a LayoutDb.
pub fn load_gds(path: &Path, db: &mut LayoutDb) -> Result<()> {
    let lib = GdsLibrary::load(path)
        .map_err(|e| anyhow::anyhow!("Failed to load GDS file {}: {:?}", path.display(), e))?;

    // First pass: create all cells so references can be resolved.
    let mut cell_map: std::collections::HashMap<String, CellId> = std::collections::HashMap::new();
    for gds_struct in &lib.structs {
        let cell_id = db.add_cell(gds_struct.name.clone())?;
        cell_map.insert(gds_struct.name.clone(), cell_id);
    }

    // Second pass: populate shapes and instances.
    for gds_struct in &lib.structs {
        let cell_id = *cell_map
            .get(&gds_struct.name)
            .expect("cell was created in first pass");

        for elem in &gds_struct.elems {
            match elem {
                GdsElement::GdsBoundary(boundary) => {
                    import_boundary(boundary, cell_id, db)?;
                }
                GdsElement::GdsBox(gds_box) => {
                    import_box(gds_box, cell_id, db)?;
                }
                GdsElement::GdsPath(gds_path) => {
                    import_path(gds_path, cell_id, db)?;
                }
                GdsElement::GdsStructRef(sref) => {
                    import_struct_ref(sref, cell_id, &cell_map, db)?;
                }
                GdsElement::GdsTextElem(_) | GdsElement::GdsNode(_) | GdsElement::GdsArrayRef(_) => {
                    // MVP: skip text, nodes, and array refs
                }
            }
        }
    }

    Ok(())
}

/// Load an OASIS file into a LayoutDb.
pub fn load_oasis(path: &Path, db: &mut LayoutDb) -> Result<()> {
    let oasis = OASISFile::read_from_file(path)
        .map_err(|e| anyhow::anyhow!("Failed to load OASIS file {}: {e}", path.display()))?;

    let mut cell_map: std::collections::HashMap<String, CellId> = std::collections::HashMap::new();
    for cell in &oasis.cells {
        let cell_id = db.add_cell(cell.name.clone())?;
        cell_map.insert(cell.name.clone(), cell_id);
    }

    for cell in &oasis.cells {
        let cell_id = *cell_map
            .get(&cell.name)
            .ok_or_else(|| anyhow::anyhow!("Cell '{}' missing in map", cell.name))?;

        for element in &cell.elements {
            match element {
                OASISElement::Rectangle(rect) => {
                    import_oasis_rectangle(rect, cell_id, db)?;
                }
                OASISElement::Polygon(polygon) => {
                    import_oasis_polygon(polygon, cell_id, db)?;
                }
                OASISElement::Path(path) => {
                    import_oasis_path(path, cell_id, db)?;
                }
                OASISElement::Placement(placement) => {
                    import_oasis_placement(placement, cell_id, &cell_map, db)?;
                }
                OASISElement::Trapezoid(_)
                | OASISElement::CTrapezoid(_)
                | OASISElement::Circle(_)
                | OASISElement::Text(_) => {
                    // MVP: skip currently unsupported OASIS element kinds.
                }
            }
        }
    }

    Ok(())
}

fn import_oasis_rectangle(rect: &Rectangle, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(rect.layer as u16, rect.datatype as u16);
    let width = i64::try_from(rect.width)
        .map_err(|_| anyhow::anyhow!("Rectangle width too large for i64"))?;
    let height = i64::try_from(rect.height)
        .map_err(|_| anyhow::anyhow!("Rectangle height too large for i64"))?;
    let shape = Shape::Rect(RectI64::new(rect.x, rect.y, rect.x + width, rect.y + height));
    db.add_shape(cell_id, layer, shape)?;
    Ok(())
}

fn import_oasis_polygon(polygon: &OasisPolygon, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(polygon.layer as u16, polygon.datatype as u16);
    let mut points: Vec<PointI64> = polygon
        .points
        .iter()
        .map(|(dx, dy)| PointI64::new(polygon.x + *dx, polygon.y + *dy))
        .collect();

    if let Some(rect) = try_points_to_rect(&points) {
        db.add_shape(cell_id, layer, Shape::Rect(rect))?;
    } else {
        if points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        db.add_shape(cell_id, layer, Shape::Polygon(CorePolygon::new(points)))?;
    }
    Ok(())
}

fn import_oasis_path(path: &laykit::OPath, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(path.layer as u16, path.datatype as u16);
    let points: Vec<PointI64> = path
        .points
        .iter()
        .map(|(dx, dy)| PointI64::new(path.x + *dx, path.y + *dy))
        .collect();
    let half_width = i64::try_from(path.half_width)
        .map_err(|_| anyhow::anyhow!("Path half width too large for i64"))?;
    let path_type = match path.extension_scheme {
        ExtensionScheme::HalfWidth => PathType::HalfRound,
        ExtensionScheme::Custom { .. } => PathType::HalfExtend,
        ExtensionScheme::Flush => PathType::Flush,
    };
    let shape = PathShape {
        points,
        width: half_width * 2,
        path_type,
    };
    db.add_shape(cell_id, layer, Shape::Path(shape))?;
    Ok(())
}

fn import_oasis_placement(
    placement: &Placement,
    parent_cell: CellId,
    cell_map: &std::collections::HashMap<String, CellId>,
    db: &mut LayoutDb,
) -> Result<()> {
    let cell_ref = cell_map
        .get(&placement.cell_name)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("Referenced cell '{}' not found", placement.cell_name))?;
    let transform = oasis_placement_to_transform(placement);
    db.add_instance(parent_cell, cell_ref, transform)?;
    Ok(())
}

fn oasis_placement_to_transform(placement: &Placement) -> Transform {
    let tx = placement.x;
    let ty = placement.y;

    let angle = placement.angle.unwrap_or(0.0);
    let normalized_angle = ((angle as i64 % 360) + 360) % 360;
    let (a, b, c, d) = match normalized_angle {
        0 => (1, 0, 0, 1),
        90 => (0, -1, 1, 0),
        180 => (-1, 0, 0, -1),
        270 => (0, 1, -1, 0),
        _ => (1, 0, 0, 1),
    };

    if placement.mirror {
        Transform {
            a,
            b,
            c: -c,
            d: -d,
            tx,
            ty,
        }
    } else {
        Transform { a, b, c, d, tx, ty }
    }
}

fn import_boundary(boundary: &GdsBoundary, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(boundary.layer as u16, boundary.datatype as u16);
    let points: Vec<PointI64> = boundary.xy.iter().map(|p| gds_point_to_i64(p)).collect();

    // Check if this is an axis-aligned rectangle (4 unique corners + closing point)
    if let Some(rect) = try_points_to_rect(&points) {
        db.add_shape(cell_id, layer, Shape::Rect(rect))?;
    } else {
        // Remove the closing point (last == first in GDS)
        let mut poly_points = points;
        if poly_points.len() > 1 && poly_points.first() == poly_points.last() {
            poly_points.pop();
        }
        db.add_shape(cell_id, layer, Shape::Polygon(CorePolygon::new(poly_points)))?;
    }
    Ok(())
}

fn import_box(gds_box: &GdsBox, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(gds_box.layer as u16, gds_box.boxtype as u16);
    let points: Vec<PointI64> = gds_box.xy.iter().map(|p| gds_point_to_i64(p)).collect();

    if let Some(rect) = try_points_to_rect(&points) {
        db.add_shape(cell_id, layer, Shape::Rect(rect))?;
    } else {
        let mut poly_points = points;
        if poly_points.len() > 1 && poly_points.first() == poly_points.last() {
            poly_points.pop();
        }
        db.add_shape(cell_id, layer, Shape::Polygon(CorePolygon::new(poly_points)))?;
    }
    Ok(())
}

fn import_path(gds_path: &GdsPath, cell_id: CellId, db: &mut LayoutDb) -> Result<()> {
    let layer = LayerId::new(gds_path.layer as u16, gds_path.datatype as u16);
    let points: Vec<PointI64> = gds_path.xy.iter().map(|p| gds_point_to_i64(p)).collect();
    let width = gds_path.width.unwrap_or(0) as i64 * COORD_SCALE;
    let path_type = match gds_path.path_type {
        Some(1) => PathType::HalfRound,
        Some(2) => PathType::HalfExtend,
        _ => PathType::Flush,
    };
    let shape = PathShape {
        points,
        width,
        path_type,
    };
    db.add_shape(cell_id, layer, Shape::Path(shape))?;
    Ok(())
}

fn import_struct_ref(
    sref: &GdsStructRef,
    parent_cell: CellId,
    cell_map: &std::collections::HashMap<String, CellId>,
    db: &mut LayoutDb,
) -> Result<()> {
    let cell_ref = cell_map
        .get(&sref.name)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("Referenced cell '{}' not found", sref.name))?;

    let transform = strans_to_transform(&sref.xy, &sref.strans);
    db.add_instance(parent_cell, cell_ref, transform)?;
    Ok(())
}

fn strans_to_transform(origin: &GdsPoint, strans: &Option<GdsStrans>) -> Transform {
    let tx = origin.x as i64 * COORD_SCALE;
    let ty = origin.y as i64 * COORD_SCALE;

    let base = match strans {
        Some(st) => {
            let angle = st.angle.unwrap_or(0.0);
            let reflected = st.reflected;

            // Only support 0, 90, 180, 270 degree rotations.
            let (a, b, c, d) = match angle as i64 % 360 {
                0 => (1, 0, 0, 1),
                90 => (0, -1, 1, 0),
                180 => (-1, 0, 0, -1),
                270 => (0, 1, -1, 0),
                _ => (1, 0, 0, 1), // fallback: treat as identity for non-90° angles
            };

            if reflected {
                // Reflection about x-axis: negate y
                Transform {
                    a,
                    b,
                    c: -c,
                    d: -d,
                    tx,
                    ty,
                }
            } else {
                Transform { a, b, c, d, tx, ty }
            }
        }
        None => Transform::translation(tx, ty),
    };

    base
}

/// Try to interpret a list of points as an axis-aligned rectangle.
/// GDS polygons/boxes have a closing point (first == last).
fn try_points_to_rect(points: &[PointI64]) -> Option<RectI64> {
    // Expect 5 points (4 corners + closing) or 4 points
    let corners = if points.len() == 5 && points.first() == points.last() {
        &points[..4]
    } else if points.len() == 4 {
        points
    } else {
        return None;
    };

    // Check axis-alignment: all x or y coordinates must match in pairs
    let xs: Vec<i64> = corners.iter().map(|p| p.x).collect();
    let ys: Vec<i64> = corners.iter().map(|p| p.y).collect();

    let mut xs_sorted = xs.clone();
    let mut ys_sorted = ys.clone();
    xs_sorted.sort();
    ys_sorted.sort();
    xs_sorted.dedup();
    ys_sorted.dedup();

    if xs_sorted.len() == 2 && ys_sorted.len() == 2 {
        Some(RectI64::new(xs_sorted[0], ys_sorted[0], xs_sorted[1], ys_sorted[1]))
    } else {
        None
    }
}

/// Save the LayoutDb to a GDSII file.
pub fn save_gds(path: &Path, db: &LayoutDb) -> Result<()> {
    let mut lib = GdsLibrary::new("rlayout_output");

    for (cell_id, cell) in &db.cells {
        let mut gds_struct = GdsStruct::new(cell.name.clone());

        // Export shapes
        for &shape_id in &cell.shapes {
            let entry = match db.shapes.get(shape_id) {
                Some(e) => e,
                None => continue,
            };
            match &entry.shape {
                Shape::Rect(r) => {
                    let boundary = rect_to_gds_boundary(r, entry.layer);
                    gds_struct.elems.push(GdsElement::GdsBoundary(boundary));
                }
                Shape::Polygon(poly) => {
                    let boundary = polygon_to_gds_boundary(poly, entry.layer);
                    gds_struct.elems.push(GdsElement::GdsBoundary(boundary));
                }
                Shape::Path(path_shape) => {
                    let gds_path = path_to_gds_path(path_shape, entry.layer);
                    gds_struct.elems.push(GdsElement::GdsPath(gds_path));
                }
            }
        }

        // Export instances
        for &inst_id in &cell.instances {
            let inst = match db.instances.get(inst_id) {
                Some(i) => i,
                None => continue,
            };
            let ref_cell = match db.cells.get(inst.cell_ref) {
                Some(c) => c,
                None => continue,
            };
            let sref = transform_to_gds_sref(&ref_cell.name, &inst.transform);
            gds_struct.elems.push(GdsElement::GdsStructRef(sref));
        }

        let _ = cell_id;
        lib.structs.push(gds_struct);
    }

    lib.save(path)
        .map_err(|e| anyhow::anyhow!("Failed to save GDS file {}: {:?}", path.display(), e))?;
    Ok(())
}

/// Save the LayoutDb to an OASIS file.
pub fn save_oasis(path: &Path, db: &LayoutDb) -> Result<()> {
    let mut oasis = OASISFile::new();
    if db.units_per_micron > 0.0 {
        oasis.unit = 1e-6 / db.units_per_micron;
    }

    for (_, cell) in &db.cells {
        let mut oasis_cell = OASISCell {
            name: cell.name.clone(),
            elements: Vec::new(),
        };

        for &shape_id in &cell.shapes {
            let entry = match db.shapes.get(shape_id) {
                Some(e) => e,
                None => continue,
            };

            match &entry.shape {
                Shape::Rect(r) => {
                    let width = u64::try_from(r.width())
                        .map_err(|_| anyhow::anyhow!("Rectangle width out of range"))?;
                    let height = u64::try_from(r.height())
                        .map_err(|_| anyhow::anyhow!("Rectangle height out of range"))?;
                    oasis_cell.elements.push(OASISElement::Rectangle(Rectangle {
                        layer: entry.layer.layer as u32,
                        datatype: entry.layer.datatype as u32,
                        x: r.x1,
                        y: r.y1,
                        width,
                        height,
                        repetition: None,
                        properties: Vec::new(),
                    }));
                }
                Shape::Polygon(poly) => {
                    let Some(origin) = poly.points.first() else {
                        continue;
                    };
                    let points: Vec<(i64, i64)> = poly
                        .points
                        .iter()
                        .map(|point| (point.x - origin.x, point.y - origin.y))
                        .collect();
                    oasis_cell.elements.push(OASISElement::Polygon(OasisPolygon {
                        layer: entry.layer.layer as u32,
                        datatype: entry.layer.datatype as u32,
                        x: origin.x,
                        y: origin.y,
                        points,
                        repetition: None,
                        properties: Vec::new(),
                    }));
                }
                Shape::Path(path_shape) => {
                    let Some(origin) = path_shape.points.first() else {
                        continue;
                    };
                    let points: Vec<(i64, i64)> = path_shape
                        .points
                        .iter()
                        .map(|point| (point.x - origin.x, point.y - origin.y))
                        .collect();
                    let half_width = path_shape.width / 2;
                    let half_width = u64::try_from(half_width)
                        .map_err(|_| anyhow::anyhow!("Path width out of range"))?;
                    let extension_scheme = match path_shape.path_type {
                        PathType::Flush => ExtensionScheme::Flush,
                        PathType::HalfRound => ExtensionScheme::HalfWidth,
                        PathType::HalfExtend => ExtensionScheme::Custom {
                            start: i64::try_from(half_width).map_err(|_| {
                                anyhow::anyhow!("Path extension start out of range")
                            })?,
                            end: i64::try_from(half_width).map_err(|_| {
                                anyhow::anyhow!("Path extension end out of range")
                            })?,
                        },
                    };
                    oasis_cell.elements.push(OASISElement::Path(laykit::OPath {
                        layer: entry.layer.layer as u32,
                        datatype: entry.layer.datatype as u32,
                        x: origin.x,
                        y: origin.y,
                        half_width,
                        extension_scheme,
                        points,
                        repetition: None,
                        properties: Vec::new(),
                    }));
                }
            }
        }

        for &inst_id in &cell.instances {
            let inst = match db.instances.get(inst_id) {
                Some(instance) => instance,
                None => continue,
            };
            let ref_cell = match db.cells.get(inst.cell_ref) {
                Some(reference) => reference,
                None => continue,
            };
            let (mirror, angle) = transform_to_oasis_placement(&inst.transform);
            oasis_cell.elements.push(OASISElement::Placement(Placement {
                cell_name: ref_cell.name.clone(),
                x: inst.transform.tx,
                y: inst.transform.ty,
                magnification: None,
                angle,
                mirror,
                repetition: None,
                properties: Vec::new(),
            }));
        }

        oasis.cells.push(oasis_cell);
    }

    oasis
        .write_to_file(path)
        .map_err(|e| anyhow::anyhow!("Failed to save OASIS file {}: {e}", path.display()))?;
    Ok(())
}

fn transform_to_oasis_placement(transform: &Transform) -> (bool, Option<f64>) {
    match (transform.a, transform.b, transform.c, transform.d) {
        (1, 0, 0, 1) => (false, None),
        (0, -1, 1, 0) => (false, Some(90.0)),
        (-1, 0, 0, -1) => (false, Some(180.0)),
        (0, 1, -1, 0) => (false, Some(270.0)),
        (1, 0, 0, -1) => (true, None),
        (0, -1, -1, 0) => (true, Some(90.0)),
        (-1, 0, 0, 1) => (true, Some(180.0)),
        (0, 1, 1, 0) => (true, Some(270.0)),
        _ => (false, None),
    }
}

fn rect_to_gds_boundary(r: &RectI64, layer: LayerId) -> GdsBoundary {
    let points = vec![
        i64_to_gds_point(&PointI64::new(r.x1, r.y1)),
        i64_to_gds_point(&PointI64::new(r.x2, r.y1)),
        i64_to_gds_point(&PointI64::new(r.x2, r.y2)),
        i64_to_gds_point(&PointI64::new(r.x1, r.y2)),
        i64_to_gds_point(&PointI64::new(r.x1, r.y1)), // closing point
    ];
    GdsBoundary {
        layer: layer.layer as i16,
        datatype: layer.datatype as i16,
        xy: points,
        elflags: None,
        plex: None,
        properties: Vec::new(),
    }
}

fn polygon_to_gds_boundary(poly: &CorePolygon, layer: LayerId) -> GdsBoundary {
    let mut points: Vec<GdsPoint> = poly.points.iter().map(|p| i64_to_gds_point(p)).collect();
    // Add closing point
    if let Some(first) = poly.points.first() {
        points.push(i64_to_gds_point(first));
    }
    GdsBoundary {
        layer: layer.layer as i16,
        datatype: layer.datatype as i16,
        xy: points,
        elflags: None,
        plex: None,
        properties: Vec::new(),
    }
}

fn path_to_gds_path(path_shape: &PathShape, layer: LayerId) -> GdsPath {
    let points: Vec<GdsPoint> = path_shape.points.iter().map(|p| i64_to_gds_point(p)).collect();
    let path_type = match path_shape.path_type {
        PathType::Flush => Some(0),
        PathType::HalfRound => Some(1),
        PathType::HalfExtend => Some(2),
    };
    GdsPath {
        layer: layer.layer as i16,
        datatype: layer.datatype as i16,
        xy: points,
        width: Some((path_shape.width / COORD_SCALE) as i32),
        path_type,
        begin_extn: None,
        end_extn: None,
        elflags: None,
        plex: None,
        properties: Vec::new(),
    }
}

fn transform_to_gds_sref(cell_name: &str, transform: &Transform) -> GdsStructRef {
    let origin = GdsPoint::new(
        (transform.tx / COORD_SCALE) as i32,
        (transform.ty / COORD_SCALE) as i32,
    );

    // Determine angle from the 2x2 matrix
    let angle = match (transform.a, transform.b, transform.c, transform.d) {
        (1, 0, 0, 1) => 0.0,
        (0, -1, 1, 0) => 90.0,
        (-1, 0, 0, -1) => 180.0,
        (0, 1, -1, 0) => 270.0,
        _ => 0.0,
    };

    // Check for reflection
    let reflected = match (transform.a, transform.b, transform.c, transform.d) {
        (_, _, c, d) if c == 0 && d == -1 => true,
        (_, _, c, d) if c == -1 && d == 0 => true,
        _ => false,
    };

    let strans = if angle != 0.0 || reflected {
        Some(GdsStrans {
            reflected,
            abs_mag: false,
            abs_angle: false,
            mag: None,
            angle: if angle != 0.0 { Some(angle) } else { None },
        })
    } else {
        None
    };

    GdsStructRef {
        name: cell_name.to_string(),
        xy: origin,
        strans,
        elflags: None,
        plex: None,
        properties: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlayout_core::geom::{LayerId, RectI64, Shape};
    use rlayout_core::layout_db::LayoutDb;

    #[test]
    fn roundtrip_simple_rect() {
        let mut db = LayoutDb::new();
        let cell = db.add_cell("TOP".into()).unwrap();
        let layer = LayerId::new(1, 0);
        db.add_shape(cell, layer, Shape::Rect(RectI64::new(0, 0, 100, 200)))
            .unwrap();

        let tmp = std::env::temp_dir().join("rlayout_test_roundtrip.gds");
        save_gds(&tmp, &db).unwrap();

        let mut db2 = LayoutDb::new();
        load_gds(&tmp, &mut db2).unwrap();

        let cell2 = db2.cell_by_name("TOP").unwrap();
        let shapes = db2.shapes_in_cell(cell2);
        assert_eq!(shapes.len(), 1);
        let entry = db2.shapes.get(shapes[0]).unwrap();
        assert_eq!(entry.layer, layer);
        match &entry.shape {
            Shape::Rect(r) => {
                assert_eq!(*r, RectI64::new(0, 0, 100, 200));
            }
            other => panic!("Expected Rect, got {:?}", other),
        }

        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn try_rect_detection() {
        let points = vec![
            PointI64::new(0, 0),
            PointI64::new(100, 0),
            PointI64::new(100, 50),
            PointI64::new(0, 50),
            PointI64::new(0, 0),
        ];
        let rect = try_points_to_rect(&points);
        assert_eq!(rect, Some(RectI64::new(0, 0, 100, 50)));
    }

    #[test]
    fn non_rect_polygon() {
        let points = vec![
            PointI64::new(0, 0),
            PointI64::new(100, 0),
            PointI64::new(50, 50),
            PointI64::new(0, 0),
        ];
        assert!(try_points_to_rect(&points).is_none());
    }

    #[test]
    fn load_oasis_rect_via_generic_loader() {
        let mut oasis = OASISFile::new();
        oasis.cells.push(OASISCell {
            name: "TOP".to_string(),
            elements: vec![OASISElement::Rectangle(Rectangle {
                layer: 5,
                datatype: 2,
                x: 10,
                y: 20,
                width: 90,
                height: 40,
                repetition: None,
                properties: Vec::new(),
            })],
        });

        let tmp = std::env::temp_dir().join("rlayout_test_load_oasis.oas");
        oasis.write_to_file(&tmp).unwrap();

        let mut db = LayoutDb::new();
        load_layout(&tmp, &mut db).unwrap();

        let top = db.cell_by_name("TOP").unwrap();
        let shapes = db.shapes_in_cell(top);
        assert_eq!(shapes.len(), 1);

        let entry = db.shapes.get(shapes[0]).unwrap();
        assert_eq!(entry.layer, LayerId::new(5, 2));
        match &entry.shape {
            Shape::Rect(rect) => {
                assert_eq!(*rect, RectI64::new(10, 20, 100, 60));
            }
            other => panic!("Expected Rect, got {:?}", other),
        }

        std::fs::remove_file(&tmp).ok();
    }
}
