use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;
use gpui::*;
use gpui::prelude::FluentBuilder;

use rlayout_core::edit_engine::{Command, EditEngine, SelectionItem};
use rlayout_core::geom::{LayerId, PointI64, RectI64, Shape, Transform};
use rlayout_core::layout_db::{CellId, LayoutDb, ShapeId};

use crate::viewport::Viewport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColorTheme {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy)]
struct ThemePalette {
    canvas_bg: Hsla,
    panel_bg: Hsla,
    panel_border: Hsla,
    row_border: Hsla,
    text: Hsla,
    secondary_text: Hsla,
    selected_outline: Hsla,
    instance_outline: Hsla,
    selection_fill: Hsla,
    selection_outline: Hsla,
    layer_visible_bg: Hsla,
    layer_hidden_bg: Hsla,
    layer_locked_bg: Hsla,
    layer_unlocked_bg: Hsla,
}

impl ColorTheme {
    fn palette(self) -> ThemePalette {
        match self {
            ColorTheme::Light => ThemePalette {
                canvas_bg: rgb(0xf4f1eb).into(),
                panel_bg: rgb(0xfffcf7).into(),
                panel_border: hsla(0.12, 0.10, 0.30, 0.18),
                row_border: hsla(0.12, 0.10, 0.30, 0.10),
                text: hsla(0.10, 0.18, 0.12, 1.0),
                secondary_text: hsla(0.10, 0.08, 0.34, 1.0),
                selected_outline: hsla(0.10, 0.18, 0.12, 1.0),
                instance_outline: hsla(0.58, 0.45, 0.42, 0.95),
                selection_fill: hsla(0.55, 0.48, 0.58, 0.18),
                selection_outline: hsla(0.56, 0.52, 0.40, 0.95),
                layer_visible_bg: rgb(0xcfe8d5).into(),
                layer_hidden_bg: rgb(0xf0cbc8).into(),
                layer_locked_bg: rgb(0xe9d8bc).into(),
                layer_unlocked_bg: rgb(0xc9dcec).into(),
            },
            ColorTheme::Dark => ThemePalette {
                canvas_bg: rgb(0x111317).into(),
                panel_bg: rgb(0x171a20).into(),
                panel_border: hsla(0.0, 0.0, 1.0, 0.08),
                row_border: hsla(0.0, 0.0, 1.0, 0.04),
                text: hsla(0.0, 0.0, 0.96, 1.0),
                secondary_text: hsla(0.0, 0.0, 0.82, 1.0),
                selected_outline: white(),
                instance_outline: hsla(0.55, 0.25, 0.75, 0.95),
                selection_fill: hsla(0.57, 0.65, 0.55, 0.16),
                selection_outline: hsla(0.57, 0.70, 0.75, 0.95),
                layer_visible_bg: rgb(0x223a2a).into(),
                layer_hidden_bg: rgb(0x3a2222).into(),
                layer_locked_bg: rgb(0x4a3420).into(),
                layer_unlocked_bg: rgb(0x20344a).into(),
            },
        }
    }
}

pub struct LayoutEditor {
    focus_handle: FocusHandle,
    db: LayoutDb,
    top_cell: Option<CellId>,
    engine: EditEngine,
    viewport: Viewport,
    is_panning: bool,
    pan_last_screen: Option<Point<Pixels>>,
    is_dragging_selection: bool,
    drag_anchor_layout: Option<PointI64>,
    drag_preview_dx: i64,
    drag_preview_dy: i64,
    is_box_selecting: bool,
    box_anchor_layout: Option<PointI64>,
    box_current_layout: Option<PointI64>,
    box_additive: bool,
    grid_enabled: bool,
    grid_size: i64,
    current_file: Option<PathBuf>,
    status_message: SharedString,
    color_theme: ColorTheme,
}

impl LayoutEditor {
    pub fn new(cx: &mut App) -> Self {
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            db: LayoutDb::new(),
            top_cell: None,
            engine: EditEngine::new(),
            viewport: Viewport::new(),
            is_panning: false,
            pan_last_screen: None,
            is_dragging_selection: false,
            drag_anchor_layout: None,
            drag_preview_dx: 0,
            drag_preview_dy: 0,
            is_box_selecting: false,
            box_anchor_layout: None,
            box_current_layout: None,
            box_additive: false,
            grid_enabled: true,
            grid_size: 100,
            current_file: None,
            status_message: "Open a GDSII or OASIS file to begin".into(),
            color_theme: ColorTheme::Light,
        };
        this.fit_view();
        this
    }

    fn fit_view(&mut self) {
        if let Some(cell_id) = self.top_cell {
            if let Some(cell) = self.db.cells.get(cell_id) {
                if let Some(bbox) = cell.bbox(&self.db) {
                    self.viewport.fit_rect(&bbox);
                }
            }
        }
    }

    fn default_file_path() -> PathBuf {
        std::env::temp_dir().join("rlayout_autosave.oas")
    }

    fn default_directory() -> PathBuf {
        self::LayoutEditor::default_file_path()
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(std::env::temp_dir)
    }

    fn set_status(&mut self, message: impl Into<SharedString>) {
        self.status_message = message.into();
    }

    fn display_file_name(&self) -> SharedString {
        self.current_file
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string().into())
            .unwrap_or_else(|| "No document".into())
    }

    fn has_document(&self) -> bool {
        self.top_cell.is_some()
    }

    fn preferred_save_extension(&self) -> &'static str {
        let Some(path) = &self.current_file else {
            return "oas";
        };
        let Some(extension) = path.extension() else {
            return "oas";
        };
        match extension.to_string_lossy().to_ascii_lowercase().as_str() {
            "oas" | "oasis" => "oas",
            "gds" => "gds",
            _ => "oas",
        }
    }

    fn suggested_save_file_name(&self, preferred_extension: &str) -> String {

        if let Some(current_file) = &self.current_file {
            let stem = current_file
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("layout");
            return format!("{stem}.{preferred_extension}");
        }

        format!("layout.{preferred_extension}")
    }

    fn normalize_save_path(&self, path: PathBuf) -> PathBuf {
        if path.extension().is_some() {
            return path;
        }
        path.with_extension(self.preferred_save_extension())
    }

    fn open_from_path(&mut self, path: PathBuf) -> Result<()> {
        let mut next_db = LayoutDb::new();
        gds_io::load_layout(&path, &mut next_db)?;
        self.db = next_db;
        self.top_cell = infer_display_cell(&self.db);
        self.engine.selection.clear();
        self.current_file = Some(path.clone());
        self.fit_view();
        self.set_status(format!("Opened {}", path.display()));
        Ok(())
    }

    fn create_new_document(&mut self) -> Result<()> {
        let mut next_db = LayoutDb::new();
        let top_cell = next_db.add_cell("TOP".to_string())?;
        self.db = next_db;
        self.top_cell = Some(top_cell);
        self.engine.selection.clear();
        self.current_file = None;
        self.viewport = Viewport::new();
        self.set_status("Created new empty layout");
        Ok(())
    }

    fn save_to_path(&mut self, path: PathBuf) -> Result<PathBuf> {
        let normalized = self.normalize_save_path(path);
        gds_io::save_layout(&normalized, &self.db)?;
        self.current_file = Some(normalized.clone());
        self.set_status(format!("Saved {}", normalized.display()));
        Ok(normalized)
    }

    fn pick_shape_at(&self, layout_pt: PointI64) -> Option<ShapeId> {
        let cell_id = self.top_cell?;
        let cell = self.db.cells.get(cell_id)?;
        for shape_id in cell.shapes.iter().rev() {
            if let Some(entry) = self.db.shapes.get(*shape_id) {
                let visible = self
                    .db
                    .layer_state(entry.layer)
                    .map(|s| s.visible)
                    .unwrap_or(true);
                if !visible {
                    continue;
                }
                if let Some(bbox) = entry.bbox() {
                    if bbox.contains_point(layout_pt) {
                        return Some(*shape_id);
                    }
                }
            }
        }
        None
    }

    fn pick_instance_at(&self, layout_pt: PointI64) -> Option<rlayout_core::layout_db::InstId> {
        let cell_id = self.top_cell?;
        let cell = self.db.cells.get(cell_id)?;
        for inst_id in cell.instances.iter().rev() {
            if let Some(inst) = self.db.instances.get(*inst_id) {
                if let Some(bbox) = inst.bbox(&self.db) {
                    if bbox.contains_point(layout_pt) {
                        return Some(*inst_id);
                    }
                }
            }
        }
        None
    }

    fn pick_item_at(&self, layout_pt: PointI64) -> Option<SelectionItem> {
        if let Some(shape_id) = self.pick_shape_at(layout_pt) {
            return Some(SelectionItem::Shape(shape_id));
        }
        self.pick_instance_at(layout_pt).map(SelectionItem::Instance)
    }

    fn snap_delta(&self, delta: i64) -> i64 {
        if !self.grid_enabled || self.grid_size <= 1 {
            return delta;
        }
        let step = self.grid_size;
        if delta >= 0 {
            ((delta + step / 2) / step) * step
        } else {
            ((delta - step / 2) / step) * step
        }
    }

    fn current_box_selection_rect(&self) -> Option<RectI64> {
        let anchor = self.box_anchor_layout?;
        let current = self.box_current_layout?;
        Some(RectI64::new(anchor.x, anchor.y, current.x, current.y))
    }

    fn apply_box_selection(&mut self, selection_rect: RectI64, additive: bool) {
        if !additive {
            self.engine.selection.clear();
        }

        let Some(cell_id) = self.top_cell else {
            return;
        };
        let Some(cell) = self.db.cells.get(cell_id) else {
            return;
        };

        for shape_id in &cell.shapes {
            let Some(entry) = self.db.shapes.get(*shape_id) else {
                continue;
            };
            let visible = self
                .db
                .layer_state(entry.layer)
                .map(|state| state.visible)
                .unwrap_or(true);
            if !visible {
                continue;
            }
            if let Some(bbox) = entry.bbox() {
                if bbox.intersects(&selection_rect) {
                    self.engine.selection.add(SelectionItem::Shape(*shape_id));
                }
            }
        }

        for inst_id in &cell.instances {
            let Some(inst) = self.db.instances.get(*inst_id) else {
                continue;
            };
            if let Some(bbox) = inst.bbox(&self.db) {
                if bbox.intersects(&selection_rect) {
                    self.engine.selection.add(SelectionItem::Instance(*inst_id));
                }
            }
        }
    }

    fn toggle_layer_visible(&mut self, layer: LayerId) {
        let visible = self
            .db
            .layer_state(layer)
            .map(|state| state.visible)
            .unwrap_or(true);
        self.db.set_layer_visible(layer, !visible);
    }

    fn toggle_layer_locked(&mut self, layer: LayerId) {
        let locked = self
            .db
            .layer_state(layer)
            .map(|state| state.locked)
            .unwrap_or(false);
        self.db.set_layer_locked(layer, !locked);
    }

    fn open_via_dialog(&mut self, cx: &mut Context<Self>) {
        let prompt_options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open layout file (.gds/.oas)".into()),
        };

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut async_cx = cx.clone();
            async move {
            let receiver = match async_cx.update(|app| app.prompt_for_paths(prompt_options)) {
                Ok(receiver) => receiver,
                Err(error) => {
                    eprintln!("Failed to show open dialog: {error:?}");
                    return;
                }
            };

            let selected_paths = match receiver.await {
                Ok(Ok(paths)) => paths,
                Ok(Err(error)) => {
                    eprintln!("Open dialog failed: {error:?}");
                    None
                }
                Err(error) => {
                    eprintln!("Open dialog cancelled/error: {error:?}");
                    None
                }
            };

            if let Some(path) = selected_paths.and_then(|mut paths| paths.drain(..).next()) {
                let _ = this.update(&mut async_cx, |this, cx| {
                    match this.open_from_path(path.clone()) {
                        Ok(()) => cx.add_recent_document(&path),
                        Err(error) => {
                            this.set_status(format!("Open failed: {error}"));
                            eprintln!("Failed to open file: {error:?}");
                        }
                    }
                    cx.notify();
                });
            }
        }})
        .detach();
    }

    fn save_as_via_dialog(&mut self, cx: &mut Context<Self>, suggested_extension: Option<&str>) {
        let base_path = self
            .current_file
            .clone()
            .unwrap_or_else(Self::default_file_path);
        let directory = base_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(Self::default_directory);
        let extension = suggested_extension.unwrap_or(self.preferred_save_extension());
        let suggested_file_name = self.suggested_save_file_name(extension);

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut async_cx = cx.clone();
            async move {
            let receiver = match async_cx.update(|app| {
                app.prompt_for_new_path(&directory, Some(suggested_file_name.as_str()))
            }) {
                Ok(receiver) => receiver,
                Err(error) => {
                    eprintln!("Failed to show save dialog: {error:?}");
                    return;
                }
            };

            let selected_path = match receiver.await {
                Ok(Ok(path)) => path,
                Ok(Err(error)) => {
                    eprintln!("Save dialog failed: {error:?}");
                    None
                }
                Err(error) => {
                    eprintln!("Save dialog cancelled/error: {error:?}");
                    None
                }
            };

            if let Some(path) = selected_path {
                let _ = this.update(&mut async_cx, |this, cx| {
                    match this.save_to_path(path) {
                        Ok(saved_path) => cx.add_recent_document(&saved_path),
                        Err(error) => {
                            this.set_status(format!("Save failed: {error}"));
                            eprintln!("Failed to save file: {error:?}");
                        }
                    }
                    cx.notify();
                });
            }
        }})
        .detach();
    }

    fn delete_selection(&mut self) {
        if self.engine.selection.is_empty() {
            return;
        }
        let shape_ids = self.engine.selection.shape_ids();
        let instance_ids = self.engine.selection.instance_ids();
        if let Err(e) = self.engine.execute(
            Command::Delete {
                shape_ids,
                instance_ids,
            },
            &mut self.db,
        ) {
            eprintln!("Delete failed: {e:?}");
        }
    }

    fn select_all(&mut self) {
        self.engine.selection.clear();
        if let Some(cell_id) = self.top_cell {
            if let Some(cell) = self.db.cells.get(cell_id) {
                for shape_id in &cell.shapes {
                    self.engine.selection.add(SelectionItem::Shape(*shape_id));
                }
                for inst_id in &cell.instances {
                    self.engine.selection.add(SelectionItem::Instance(*inst_id));
                }
            }
        }
    }

    fn set_theme(&mut self, color_theme: ColorTheme) {
        self.color_theme = color_theme;
    }
}

impl Render for LayoutEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wb = _window.bounds();
        self.viewport
            .set_size(f64::from(wb.size.width), f64::from(wb.size.height));

        let viewport = self.viewport.clone();
        let db = self.db.clone();
        let top_cell = self.top_cell;
        let selected: HashSet<SelectionItem> = self.engine.selection.items().clone();
        let drag_active = self.is_dragging_selection;
        let drag_dx = self.drag_preview_dx;
        let drag_dy = self.drag_preview_dy;
        let box_selection_rect = self.current_box_selection_rect();
        let grid_enabled = self.grid_enabled;
        let grid_size = self.grid_size;
        let layers = self.db.layers();
        let current_file_name = self.display_file_name();
        let status_message = self.status_message.clone();
        let has_document = self.has_document();
        let theme_palette = self.color_theme.palette();
        let canvas_background = theme_palette.canvas_bg;
        let panel_background = theme_palette.panel_bg;
        let panel_border = theme_palette.panel_border;
        let row_border = theme_palette.row_border;
        let text_color = theme_palette.text;
        let secondary_text_color = theme_palette.secondary_text;
        let selected_outline = theme_palette.selected_outline;
        let instance_outline = theme_palette.instance_outline;
        let selection_fill = theme_palette.selection_fill;
        let selection_outline = theme_palette.selection_outline;
        let layer_visible_bg = theme_palette.layer_visible_bg;
        let layer_hidden_bg = theme_palette.layer_hidden_bg;
        let layer_locked_bg = theme_palette.layer_locked_bg;
        let layer_unlocked_bg = theme_palette.layer_unlocked_bg;

        let canvas_area = div()
            .flex_1()
            .h_full()
            .bg(canvas_background)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle);
                    let layout_pt = this.viewport.point_to_layout(event.position);
                    let hit = this.pick_item_at(layout_pt);
                    let shift = event.modifiers.shift;

                    if !shift && hit.is_some_and(|item| this.engine.selection.contains(&item)) {
                        this.is_dragging_selection = true;
                        this.drag_anchor_layout = Some(layout_pt);
                        this.drag_preview_dx = 0;
                        this.drag_preview_dy = 0;
                        cx.notify();
                        return;
                    }

                    if hit.is_none() {
                        this.is_box_selecting = true;
                        this.box_anchor_layout = Some(layout_pt);
                        this.box_current_layout = Some(layout_pt);
                        this.box_additive = shift;
                        this.is_dragging_selection = false;
                        this.drag_anchor_layout = None;
                        this.drag_preview_dx = 0;
                        this.drag_preview_dy = 0;
                        cx.notify();
                        return;
                    }

                    this.is_dragging_selection = false;
                    this.drag_anchor_layout = None;
                    this.drag_preview_dx = 0;
                    this.drag_preview_dy = 0;
                    this.is_box_selecting = false;
                    this.box_anchor_layout = None;
                    this.box_current_layout = None;

                    if !shift {
                        this.engine.selection.clear();
                    }
                    if let Some(item) = hit {
                        if shift && this.engine.selection.contains(&item) {
                            this.engine.selection.remove(&item);
                        } else {
                            this.engine.selection.add(item);
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle);
                    this.is_panning = true;
                    this.pan_last_screen = Some(event.position);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle);
                    this.is_panning = true;
                    this.pan_last_screen = Some(event.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if this.is_dragging_selection && event.pressed_button == Some(MouseButton::Left) {
                    if let Some(anchor) = this.drag_anchor_layout {
                        let current = this.viewport.point_to_layout(event.position);
                        this.drag_preview_dx = this.snap_delta(current.x - anchor.x);
                        this.drag_preview_dy = this.snap_delta(current.y - anchor.y);
                        cx.notify();
                    }
                    return;
                }

                if this.is_box_selecting && event.pressed_button == Some(MouseButton::Left) {
                    this.box_current_layout = Some(this.viewport.point_to_layout(event.position));
                        cx.notify();
                    return;
                }

                if !this.is_panning {
                    return;
                }
                if let Some(last) = this.pan_last_screen {
                    let dx = f32::from(event.position.x) - f32::from(last.x);
                    let dy = f32::from(event.position.y) - f32::from(last.y);
                    this.viewport.pan(dx, dy);
                    this.pan_last_screen = Some(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    if this.is_dragging_selection {
                        let dx = this.drag_preview_dx;
                        let dy = this.drag_preview_dy;
                        if dx != 0 || dy != 0 {
                            let shape_ids = this.engine.selection.shape_ids();
                            let instance_ids = this.engine.selection.instance_ids();
                            if let Err(error) = this.engine.execute(
                                Command::Move {
                                    shape_ids,
                                    instance_ids,
                                    dx,
                                    dy,
                                },
                                &mut this.db,
                            ) {
                                eprintln!("Move failed: {error:?}");
                            }
                        }
                    }

                    if this.is_box_selecting {
                        if let Some(selection_rect) = this.current_box_selection_rect() {
                            this.apply_box_selection(selection_rect, this.box_additive);
                        }
                    }

                    this.is_dragging_selection = false;
                    this.drag_anchor_layout = None;
                    this.drag_preview_dx = 0;
                    this.drag_preview_dy = 0;
                    this.is_box_selecting = false;
                    this.box_anchor_layout = None;
                    this.box_current_layout = None;
                    this.box_additive = false;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.is_panning = false;
                    this.pan_last_screen = None;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                    this.is_panning = false;
                    this.pan_last_screen = None;
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _window, cx| {
                let d = event.delta.pixel_delta(px(18.0));
                let factor = if f32::from(d.y) < 0.0 { 1.1 } else { 1.0 / 1.1 };
                this.viewport
                    .zoom_at(f32::from(event.position.x), f32::from(event.position.y), factor);
                cx.notify();
            }))
            .child(
                canvas(
                    move |_bounds, _window, _cx| (),
                    move |canvas_bounds, _, window, _cx| {
                        window.paint_quad(fill(canvas_bounds, canvas_background));

                        if let Some(cell_id) = top_cell {
                            let mut active_stack = Vec::new();
                            paint_cell_hierarchy(
                                window,
                                &viewport,
                                &db,
                                cell_id,
                                Transform::identity(),
                                &selected,
                                drag_active,
                                drag_dx,
                                drag_dy,
                                selected_outline,
                                instance_outline,
                                &mut active_stack,
                            );
                        }

                        if let Some(selection_rect) = box_selection_rect {
                            let x1 = viewport.layout_to_screen_x(selection_rect.x1 as f64);
                            let y1 = viewport.layout_to_screen_y(selection_rect.y2 as f64);
                            let x2 = viewport.layout_to_screen_x(selection_rect.x2 as f64);
                            let y2 = viewport.layout_to_screen_y(selection_rect.y1 as f64);
                            let rect_bounds = gpui::bounds(
                                point(x1, y1),
                                size(
                                    px((f32::from(x2) - f32::from(x1)).abs()),
                                    px((f32::from(y2) - f32::from(y1)).abs()),
                                ),
                            );
                            window.paint_quad(fill(rect_bounds, selection_fill));
                            window.paint_quad(outline(rect_bounds, selection_outline, BorderStyle::Dashed));
                        }
                    },
                )
                .size_full(),
            )
            .when(!has_document, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_6()
                                .py_5()
                                .bg(panel_background)
                                .border_1()
                                .border_color(panel_border)
                                .text_color(text_color)
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child("No document open")
                                .child(
                                    div()
                                        .text_color(secondary_text_color)
                                    .child("Use File > New to create an empty layout."),
                                )
                                .child(
                                    div()
                                        .text_color(secondary_text_color)
                                    .child("Use File > Open Layout... to load a GDSII or OASIS file."),
                                ),
                        ),
                )
            });

        let layer_panel = div()
            .w(px(240.0))
            .h_full()
            .flex()
            .flex_col()
            .bg(panel_background)
            .text_color(text_color)
            .border_l_1()
            .border_color(panel_border)
            .child(
                div()
                    .p_2()
                    .border_b_1()
                    .border_color(panel_border)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(current_file_name)
                    .child(div().text_color(secondary_text_color).child(if has_document {
                        format!(
                            "Layers  grid:{} {}",
                            grid_size,
                            if grid_enabled { "on" } else { "off" }
                        )
                    } else {
                        "No active layout".to_string()
                    }))
                    .child(status_message),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .children(layers.into_iter().map(|layer| {
                        let state = self.db.layer_state(layer).cloned();
                        let visible = state.as_ref().map(|s| s.visible).unwrap_or(true);
                        let locked = state.as_ref().map(|s| s.locked).unwrap_or(false);
                        let fill_color = layer_color(layer);

                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .border_b_1()
                            .border_color(row_border)
                            .child(
                                div()
                                    .w(px(14.0))
                                    .h(px(14.0))
                                    .bg(fill_color),
                            )
                            .child(format!("L{}:{}", layer.layer, layer.datatype))
                            .child(
                                div()
                                    .ml_auto()
                                    .px_2()
                                    .py_1()
                                    .bg(if visible { layer_visible_bg } else { layer_hidden_bg })
                                    .child(if visible { "V" } else { "H" })
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        this.toggle_layer_visible(layer);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .bg(if locked { layer_locked_bg } else { layer_unlocked_bg })
                                    .child(if locked { "L" } else { "U" })
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        this.toggle_layer_locked(layer);
                                        cx.notify();
                                    })),
                            )
                    })),
            );

        div()
            .size_full()
            .flex()
            .flex_row()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &crate::Undo, _window, cx| {
                if let Err(e) = this.engine.undo(&mut this.db) {
                    eprintln!("Undo failed: {e:?}");
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::Redo, _window, cx| {
                if let Err(e) = this.engine.redo(&mut this.db) {
                    eprintln!("Redo failed: {e:?}");
                }
                cx.notify();
            }))
            .on_action(cx.listener(
                |this, _: &crate::DeleteSelected, _window, cx| {
                    this.delete_selection();
                    this.engine.selection.clear();
                    cx.notify();
                },
            ))
            .on_action(cx.listener(|this, _: &crate::ZoomIn, _window, cx| {
                this.viewport.zoom_at(
                    (this.viewport.width as f32) * 0.5,
                    (this.viewport.height as f32) * 0.5,
                    1.2,
                );
                cx.notify();
            }))
            .on_action(cx.listener(
                |this, _: &crate::ZoomOut, _window, cx| {
                    this.viewport.zoom_at(
                        (this.viewport.width as f32) * 0.5,
                        (this.viewport.height as f32) * 0.5,
                        1.0 / 1.2,
                    );
                    cx.notify();
                },
            ))
            .on_action(cx.listener(|this, _: &crate::ZoomFit, _window, cx| {
                this.fit_view();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::SelectAll, _window, cx| {
                this.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(
                |this, _: &crate::DeselectAll, _window, cx| {
                    this.engine.selection.clear();
                    cx.notify();
                },
            ))
            .on_action(cx.listener(|this, _: &crate::NewFile, _window, cx| {
                if let Err(error) = this.create_new_document() {
                    this.set_status(format!("New failed: {error}"));
                    eprintln!("Failed to create new document: {error:?}");
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::OpenFile, _window, cx| {
                this.open_via_dialog(cx);
            }))
            .on_action(cx.listener(|this, _: &crate::SaveFile, _window, cx| {
                if let Some(path) = this.current_file.clone() {
                    match this.save_to_path(path) {
                        Ok(saved_path) => cx.add_recent_document(&saved_path),
                        Err(error) => {
                            this.set_status(format!("Save failed: {error}"));
                            eprintln!("Failed to save file: {error:?}");
                        }
                    }
                    cx.notify();
                } else {
                    this.save_as_via_dialog(cx, None);
                }
            }))
            .on_action(cx.listener(|this, _: &crate::SaveFileAs, _window, cx| {
                this.save_as_via_dialog(cx, None);
            }))
            .on_action(cx.listener(|this, _: &crate::SaveFileAsGds, _window, cx| {
                this.save_as_via_dialog(cx, Some("gds"));
            }))
            .on_action(cx.listener(|this, _: &crate::SaveFileAsOasis, _window, cx| {
                this.save_as_via_dialog(cx, Some("oas"));
            }))
            .on_action(cx.listener(|this, _: &crate::SetLightTheme, _window, cx| {
                this.set_theme(ColorTheme::Light);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::SetDarkTheme, _window, cx| {
                this.set_theme(ColorTheme::Dark);
                cx.notify();
            }))
            .child(canvas_area)
            .child(layer_panel)
    }
}

impl Focusable for LayoutEditor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn infer_display_cell(db: &LayoutDb) -> Option<CellId> {
    let mut referenced_cells = HashSet::new();
    for (_, instance) in &db.instances {
        referenced_cells.insert(instance.cell_ref);
    }

    db.cells
        .keys()
        .filter(|cell_id| !referenced_cells.contains(cell_id))
        .max_by_key(|cell_id| {
            db.cells
                .get(*cell_id)
                .and_then(|cell| cell.bbox(db))
                .map(|bbox| bbox.area())
                .unwrap_or(-1)
        })
        .or_else(|| db.cells.keys().next())
}

fn paint_cell_hierarchy(
    window: &mut Window,
    viewport: &Viewport,
    db: &LayoutDb,
    cell_id: CellId,
    parent_transform: Transform,
    selected: &HashSet<SelectionItem>,
    drag_active: bool,
    drag_dx: i64,
    drag_dy: i64,
    selected_outline: Hsla,
    instance_outline: Hsla,
    active_stack: &mut Vec<CellId>,
) {
    if active_stack.contains(&cell_id) {
        return;
    }
    active_stack.push(cell_id);

    let Some(cell) = db.cells.get(cell_id) else {
        active_stack.pop();
        return;
    };

    for shape_id in &cell.shapes {
        let Some(entry) = db.shapes.get(*shape_id) else {
            continue;
        };
        let visible = db
            .layer_state(entry.layer)
            .map(|state| state.visible)
            .unwrap_or(true);
        if !visible {
            continue;
        }

        let shape_transform = if drag_active && selected.contains(&SelectionItem::Shape(*shape_id)) {
            Transform::translation(drag_dx, drag_dy).compose(&parent_transform)
        } else {
            parent_transform
        };

        paint_shape(
            window,
            viewport,
            &entry.shape,
            shape_transform,
            layer_color(entry.layer),
            selected.contains(&SelectionItem::Shape(*shape_id)),
            selected_outline,
        );
    }

    for inst_id in &cell.instances {
        let Some(instance) = db.instances.get(*inst_id) else {
            continue;
        };

        let instance_transform = if drag_active && selected.contains(&SelectionItem::Instance(*inst_id)) {
            Transform::translation(drag_dx, drag_dy)
                .compose(&parent_transform.compose(&instance.transform))
        } else {
            parent_transform.compose(&instance.transform)
        };

        paint_cell_hierarchy(
            window,
            viewport,
            db,
            instance.cell_ref,
            instance_transform,
            selected,
            drag_active,
            drag_dx,
            drag_dy,
            selected_outline,
            instance_outline,
            active_stack,
        );

        if let Some(ref_cell) = db.cells.get(instance.cell_ref) {
            if let Some(ref_bbox) = ref_cell.bbox(db) {
                let bbox = instance_transform.apply_rect(ref_bbox);
                paint_rect_outline(
                    window,
                    viewport,
                    bbox,
                    if selected.contains(&SelectionItem::Instance(*inst_id)) {
                        selected_outline
                    } else {
                        instance_outline
                    },
                    BorderStyle::Dashed,
                );
            }
        }
    }

    active_stack.pop();
}

fn paint_shape(
    window: &mut Window,
    viewport: &Viewport,
    shape: &Shape,
    transform: Transform,
    color: Hsla,
    is_selected: bool,
    selected_outline: Hsla,
) {
    match shape {
        Shape::Rect(rect) => {
            let points = rect
                .corners()
                .into_iter()
                .map(|point| transform.apply_point(point))
                .collect::<Vec<_>>();
            paint_filled_polygon(window, viewport, &points, color);
        }
        Shape::Polygon(poly) => {
            if poly.points.len() >= 2 {
                let points = poly
                    .points
                    .iter()
                    .map(|point| transform.apply_point(*point))
                    .collect::<Vec<_>>();
                paint_filled_polygon(window, viewport, &points, color);
            }
        }
        Shape::Path(path_shape) => {
            if path_shape.points.len() >= 2 {
                let points = path_shape
                    .points
                    .iter()
                    .map(|point| transform.apply_point(*point))
                    .collect::<Vec<_>>();
                let stroke_width = f32::from(
                    viewport.layout_length_to_screen(path_shape.width.max(1) as f64),
                )
                .max(1.0);
                let mut builder = PathBuilder::stroke(px(stroke_width));
                builder.move_to(screen_point(viewport, points[0]));
                for point in points.iter().skip(1) {
                    builder.line_to(screen_point(viewport, *point));
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }

    if is_selected {
        if let Some(bbox) = shape.bbox() {
            paint_rect_outline(
                window,
                viewport,
                transform.apply_rect(bbox),
                selected_outline,
                BorderStyle::Solid,
            );
        }
    }
}

fn paint_filled_polygon(
    window: &mut Window,
    viewport: &Viewport,
    points: &[PointI64],
    color: Hsla,
) {
    if points.len() < 2 {
        return;
    }

    let mut builder = PathBuilder::fill();
    builder.move_to(screen_point(viewport, points[0]));
    for point in points.iter().skip(1) {
        builder.line_to(screen_point(viewport, *point));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_rect_outline(
    window: &mut Window,
    viewport: &Viewport,
    rect: RectI64,
    color: Hsla,
    border_style: BorderStyle,
) {
    let x1 = viewport.layout_to_screen_x(rect.x1 as f64);
    let y1 = viewport.layout_to_screen_y(rect.y2 as f64);
    let x2 = viewport.layout_to_screen_x(rect.x2 as f64);
    let y2 = viewport.layout_to_screen_y(rect.y1 as f64);
    let rect_bounds = gpui::bounds(
        point(x1, y1),
        size(
            px((f32::from(x2) - f32::from(x1)).abs()),
            px((f32::from(y2) - f32::from(y1)).abs()),
        ),
    );
    window.paint_quad(outline(rect_bounds, color, border_style));
}

fn screen_point(viewport: &Viewport, point_i64: PointI64) -> gpui::Point<Pixels> {
    point(
        viewport.layout_to_screen_x(point_i64.x as f64),
        viewport.layout_to_screen_y(point_i64.y as f64),
    )
}

fn layer_color(layer: LayerId) -> Hsla {
    let h = ((layer.layer as f32 * 0.113) + (layer.datatype as f32 * 0.071)).fract();
    hsla(h, 0.72, 0.56, 1.0)
}

#[cfg(test)]
mod tests {
    use super::infer_display_cell;
    use rlayout_core::geom::{RectI64, Shape, Transform};
    use rlayout_core::layout_db::LayoutDb;

    #[test]
    fn infer_display_cell_prefers_unreferenced_root() {
        let mut db = LayoutDb::new();
        let leaf = db.add_cell("leaf".to_string()).unwrap();
        let top = db.add_cell("top".to_string()).unwrap();

        db.add_shape(
            leaf,
            rlayout_core::geom::LayerId::new(1, 0),
            Shape::Rect(RectI64::new(0, 0, 100, 100)),
        )
        .unwrap();
        db.add_instance(top, leaf, Transform::translation(500, 600))
            .unwrap();

        assert_eq!(infer_display_cell(&db), Some(top));
    }
}
