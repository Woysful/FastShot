//! Fullscreen editor: select a region of the frozen frame and draw on it.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use ab_glyph::FontVec;
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Event, Id, ImeEvent, Key, Modifiers, Order, Pos2, Rect, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, ViewportCommand, pos2, vec2,
};
use image::{RgbaImage, imageops};

use crate::annotate::{self, Annotation, Patch, Pt, Shape};
use crate::theme::{ACCENT, BORDER, INK, PANEL};

const SWATCHES: [Color32; 6] = [
    Color32::from_rgb(255, 59, 71),
    Color32::from_rgb(255, 214, 10),
    Color32::from_rgb(48, 209, 88),
    Color32::from_rgb(40, 150, 255),
    Color32::WHITE,
    Color32::BLACK,
];

pub enum Outcome {
    Copy(RgbaImage),
    Save(RgbaImage),
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Select,
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Marker,
    Text,
    Pixelate,
    Blur,
}

const TOOLS: [(Tool, Key, &str); 10] = [
    (Tool::Select, Key::V, "Select (V)"),
    (Tool::Pen, Key::P, "Pencil (P)"),
    (Tool::Line, Key::L, "Line (L)"),
    (Tool::Arrow, Key::A, "Arrow (A)"),
    (Tool::Rect, Key::R, "Rectangle (R)"),
    (Tool::Ellipse, Key::E, "Ellipse (E)"),
    (Tool::Marker, Key::M, "Highlighter (M)"),
    (Tool::Text, Key::T, "Text (T)"),
    (Tool::Pixelate, Key::X, "Pixelate (X)"),
    (Tool::Blur, Key::B, "Gaussian blur (B)"),
];

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Save,
    Undo,
    Redo,
    Settings,
    Close,
}

#[derive(Clone, Copy)]
enum Drag {
    NewSelection(Pt),
    MoveSelection {
        grab: Pt,
        start: Rect,
    },
    /// `anchor` is the fixed corner; an axis stays unchanged when its flag is off.
    Resize {
        anchor: Pt,
        start: Rect,
        x: bool,
        y: bool,
    },
    Draw(Pt),
}

struct Item {
    patch: Option<Patch>,
    texture: Option<TextureHandle>,
}

/// A texture and its position in image pixels.
type Placed = (TextureHandle, u32, u32);

pub struct Editor {
    base: RgbaImage,
    /// `base` with all committed annotations blended in: exactly what is exported.
    composite: RgbaImage,
    base_texture: Option<TextureHandle>,
    items: Vec<Item>,
    redo: Vec<Item>,
    draft: Option<Annotation>,
    rendered_draft: Option<(Annotation, Option<Placed>)>,
    /// In image pixels.
    selection: Option<Rect>,
    tool: Tool,
    color: Color32,
    size: f32,
    filled: bool,
    drag: Option<Drag>,
    toolbar_size: Vec2,
    font: FontVec,
    outcome: Arc<Mutex<Option<Outcome>>>,
    /// Settings was clicked once while there is a drawing to lose.
    confirm_discard: bool,
    /// Frames drawn so far, when startup timing was requested.
    timing: Option<(Instant, u32)>,
}

fn p(pt: Pt) -> Pos2 {
    pos2(pt.0, pt.1)
}

fn upload(ctx: &egui::Context, image: &RgbaImage) -> TextureHandle {
    let size = [image.width() as usize, image.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    ctx.load_texture("patch", color, TextureOptions::LINEAR)
}

impl Editor {
    pub fn new(
        image: RgbaImage,
        select_all: bool,
        outcome: Arc<Mutex<Option<Outcome>>>,
        timing: Option<Instant>,
    ) -> Self {
        let full = Rect::from_min_size(Pos2::ZERO, vec2(image.width() as f32, image.height() as f32));
        Self {
            composite: image.clone(),
            base: image,
            base_texture: None,
            items: Vec::new(),
            redo: Vec::new(),
            draft: None,
            rendered_draft: None,
            selection: select_all.then_some(full),
            tool: Tool::Select,
            color: SWATCHES[0],
            size: 4.0,
            filled: false,
            drag: None,
            toolbar_size: Vec2::ZERO,
            font: annotate::load_font(),
            outcome,
            confirm_discard: false,
            timing: timing.map(|start| (start, 0)),
        }
    }

    fn bounds(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(self.base.width() as f32, self.base.height() as f32))
    }

    fn annotation(&self, shape: Shape, ppp: f32) -> Annotation {
        let [r, g, b, a] = self.color.to_srgba_unmultiplied();
        Annotation {
            shape,
            color: [r, g, b, a],
            width: self.size * ppp,
            filled: self.filled,
        }
    }

    fn commit_draft(&mut self, ctx: &egui::Context) {
        let Some(mut annotation) = self.draft.take() else {
            return;
        };
        self.rendered_draft = None;
        if let Shape::Text { text, caret, .. } = &mut annotation.shape {
            if text.trim().is_empty() {
                return;
            }
            *caret = false;
        }
        let patch = annotate::render(&self.composite, &annotation, &self.font);
        let texture = patch.as_ref().map(|patch| {
            annotate::blend(&mut self.composite, patch);
            upload(ctx, &patch.image)
        });
        self.items.push(Item { patch, texture });
        self.redo.clear();
    }

    fn undo(&mut self) {
        if self.draft.take().is_some() {
            return;
        }
        if let Some(item) = self.items.pop() {
            self.redo.push(item);
            self.composite = self.base.clone();
            for patch in self.items.iter().filter_map(|i| i.patch.as_ref()) {
                annotate::blend(&mut self.composite, patch);
            }
        }
    }

    fn redo(&mut self) {
        if let Some(item) = self.redo.pop() {
            if let Some(patch) = &item.patch {
                annotate::blend(&mut self.composite, patch);
            }
            self.items.push(item);
        }
    }

    fn export(&self) -> RgbaImage {
        let area = self.selection.unwrap_or(self.bounds()).intersect(self.bounds());
        let (x, y) = (area.min.x.round() as u32, area.min.y.round() as u32);
        let w = (area.max.x.round() as u32).saturating_sub(x).max(1);
        let h = (area.max.y.round() as u32).saturating_sub(y).max(1);
        imageops::crop_imm(&self.composite, x, y, w, h).to_image()
    }

    fn finish(&mut self, ctx: &egui::Context, outcome: Outcome) {
        *self.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        // The work happens after the window is gone, so closing feels instant.
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn run(&mut self, ctx: &egui::Context, action: Action) {
        let confirmed = std::mem::take(&mut self.confirm_discard);
        match action {
            Action::Settings if confirmed || (self.items.is_empty() && self.draft.is_none()) => {
                self.finish(ctx, Outcome::Settings);
            }
            Action::Settings => self.confirm_discard = true,
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::Copy | Action::Save => {
                self.commit_draft(ctx);
                let image = self.export();
                let outcome = match action {
                    Action::Copy => Outcome::Copy(image),
                    _ => Outcome::Save(image),
                };
                self.finish(ctx, outcome);
            }
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        let typing = matches!(
            self.draft,
            Some(Annotation {
                shape: Shape::Text { .. },
                ..
            })
        );
        for event in events {
            match event {
                // egui turns Ctrl+C into its own event rather than a key press.
                Event::Copy => self.run(ctx, Action::Copy),
                Event::Text(s) | Event::Paste(s) | Event::Ime(ImeEvent::Commit(s)) => {
                    if let Some(Annotation {
                        shape: Shape::Text { text, .. },
                        ..
                    }) = &mut self.draft
                    {
                        text.extend(s.chars().filter(|c| *c == '\n' || !c.is_control()));
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => self.key(ctx, key, modifiers, typing),
                _ => {}
            }
        }
    }

    fn key(&mut self, ctx: &egui::Context, key: Key, modifiers: Modifiers, typing: bool) {
        if modifiers.command {
            match key {
                Key::S => self.run(ctx, Action::Save),
                Key::Z if modifiers.shift => self.redo(),
                Key::Z => self.undo(),
                Key::Y => self.redo(),
                Key::A => self.selection = Some(self.bounds()),
                _ => {}
            }
            return;
        }
        if typing {
            match key {
                Key::Escape => self.draft = None,
                Key::Enter if !modifiers.shift => self.commit_draft(ctx),
                Key::Enter | Key::Backspace => {
                    if let Some(Annotation {
                        shape: Shape::Text { text, .. },
                        ..
                    }) = &mut self.draft
                    {
                        if key == Key::Enter {
                            text.push('\n');
                        } else {
                            text.pop();
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        match key {
            // An open colour picker consumes Escape first.
            Key::Escape if !egui::Popup::is_any_open(ctx) => self.run(ctx, Action::Close),
            Key::Enter => self.run(ctx, Action::Copy),
            _ => {
                if let Some((tool, ..)) = TOOLS.iter().find(|(_, k, _)| *k == key) {
                    self.tool = *tool;
                }
            }
        }
    }

    /// Selection handles in screen space with the drag each one starts.
    fn handles(area: Rect, sel: Rect) -> [(Pos2, Drag, CursorIcon); 8] {
        let c = area.center();
        let corner = |anchor: Pos2, x: bool, y: bool| Drag::Resize {
            anchor: (anchor.x, anchor.y),
            start: sel,
            x,
            y,
        };
        [
            (
                area.left_top(),
                corner(sel.right_bottom(), true, true),
                CursorIcon::ResizeNwSe,
            ),
            (
                area.right_top(),
                corner(sel.left_bottom(), true, true),
                CursorIcon::ResizeNeSw,
            ),
            (
                area.right_bottom(),
                corner(sel.left_top(), true, true),
                CursorIcon::ResizeNwSe,
            ),
            (
                area.left_bottom(),
                corner(sel.right_top(), true, true),
                CursorIcon::ResizeNeSw,
            ),
            (
                pos2(c.x, area.top()),
                corner(sel.left_bottom(), false, true),
                CursorIcon::ResizeVertical,
            ),
            (
                pos2(c.x, area.bottom()),
                corner(sel.left_top(), false, true),
                CursorIcon::ResizeVertical,
            ),
            (
                pos2(area.left(), c.y),
                corner(sel.right_top(), true, false),
                CursorIcon::ResizeHorizontal,
            ),
            (
                pos2(area.right(), c.y),
                corner(sel.left_top(), true, false),
                CursorIcon::ResizeHorizontal,
            ),
        ]
    }

    fn pointer(&mut self, ui: &mut Ui, origin: Pos2, scale: f32) {
        let ctx = ui.ctx().clone();
        let response = ui.allocate_rect(ui.max_rect(), Sense::click_and_drag());
        let ppp = ctx.pixels_per_point();
        let bounds = self.bounds();
        let to_image = |s: Pos2| {
            let q = ((s - origin) / scale).to_pos2();
            bounds.clamp(q)
        };
        let to_screen =
            |r: Rect| Rect::from_min_max(origin + r.min.to_vec2() * scale, origin + r.max.to_vec2() * scale);
        let (press, latest, shift, pressed) = ctx.input(|i| {
            (
                i.pointer.press_origin(),
                i.pointer.latest_pos(),
                i.modifiers.shift,
                i.pointer.primary_pressed(),
            )
        });

        let hit = |pos: Pos2| -> Option<(Drag, CursorIcon)> {
            let sel = self.selection?;
            let area = to_screen(sel);
            if let Some((_, drag, cursor)) = Self::handles(area, sel)
                .into_iter()
                .find(|(h, ..)| h.distance(pos) <= 9.0)
            {
                return Some((drag, cursor));
            }
            // Dragging inside a full-frame selection starts a new one instead.
            (self.tool == Tool::Select && sel != bounds && area.contains(pos)).then(|| {
                let grab = to_image(pos);
                (
                    Drag::MoveSelection {
                        grab: (grab.x, grab.y),
                        start: sel,
                    },
                    CursorIcon::Move,
                )
            })
        };

        if let Some(hover) = response.hover_pos() {
            let cursor = hit(hover).map(|(_, c)| c).unwrap_or(match self.tool {
                Tool::Text if self.selection.is_some() => CursorIcon::Text,
                _ => CursorIcon::Crosshair,
            });
            ctx.set_cursor_icon(cursor);
        }

        // A quick click may be pressed and released within a single frame.
        if pressed
            && (response.is_pointer_button_down_on() || response.clicked())
            && let Some(press) = press.or(response.interact_pointer_pos())
        {
            let at = to_image(press);
            let at = (at.x, at.y);
            let drawing = self.tool != Tool::Select && self.selection.is_some();
            if let Some((drag, _)) = hit(press) {
                self.commit_draft(&ctx);
                self.drag = Some(drag);
            } else if drawing {
                self.commit_draft(&ctx);
                if self.tool == Tool::Text {
                    let shape = Shape::Text {
                        pos: at,
                        text: String::new(),
                        caret: true,
                    };
                    self.draft = Some(self.annotation(shape, ppp));
                } else {
                    self.drag = Some(Drag::Draw(at));
                    if self.tool == Tool::Pen {
                        self.draft = Some(self.annotation(Shape::Pen(vec![at]), ppp));
                    }
                }
            } else {
                self.drag = Some(Drag::NewSelection(at));
            }
        }

        if let (Some(drag), Some(latest)) = (self.drag, latest) {
            let now = to_image(latest);
            match drag {
                Drag::NewSelection(a) => {
                    let rect = Rect::from_two_pos(p(a), now);
                    // A mere click must not replace the selection with a sliver.
                    if rect.width() * scale > 3.0 && rect.height() * scale > 3.0 {
                        self.selection = Some(rect);
                    }
                }
                Drag::MoveSelection { grab, start } => {
                    let delta = (now - p(grab)).clamp(bounds.min - start.min, bounds.max - start.max);
                    self.selection = Some(start.translate(delta));
                }
                Drag::Resize { anchor, start, x, y } => {
                    let other = pos2(anchor.0, anchor.1);
                    let mut rect = Rect::from_two_pos(other, now);
                    if !x {
                        (rect.min.x, rect.max.x) = (start.min.x, start.max.x);
                    }
                    if !y {
                        (rect.min.y, rect.max.y) = (start.min.y, start.max.y);
                    }
                    self.selection = Some(rect);
                }
                Drag::Draw(a) => self.update_draft(a, (now.x, now.y), shift, ppp),
            }
            if !ctx.input(|i| i.pointer.primary_down()) {
                if matches!(drag, Drag::Draw(_)) {
                    self.commit_draft(&ctx);
                }
                self.drag = None;
            }
        }
    }

    fn update_draft(&mut self, a: Pt, mut b: Pt, shift: bool, ppp: f32) {
        if self.tool == Tool::Pen {
            if let Some(Annotation {
                shape: Shape::Pen(points),
                ..
            }) = &mut self.draft
                && points.last() != Some(&b)
            {
                points.push(b);
            }
            return;
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        if shift {
            if matches!(self.tool, Tool::Line | Tool::Arrow) {
                // Snap to 45° steps.
                let step = std::f32::consts::FRAC_PI_4;
                let angle = (dy.atan2(dx) / step).round() * step;
                let len = dx.hypot(dy);
                b = (a.0 + angle.cos() * len, a.1 + angle.sin() * len);
            } else {
                let side = dx.abs().max(dy.abs());
                b = (a.0 + side.copysign(dx), a.1 + side.copysign(dy));
            }
        }
        if (b.0 - a.0).abs() < 2.0 && (b.1 - a.1).abs() < 2.0 {
            self.draft = None;
            return;
        }
        let shape = match self.tool {
            Tool::Line => Shape::Line(a, b),
            Tool::Arrow => Shape::Arrow(a, b),
            Tool::Rect => Shape::Rect(a, b),
            Tool::Ellipse => Shape::Ellipse(a, b),
            Tool::Marker => Shape::Marker(a, b),
            Tool::Pixelate => Shape::Pixelate(a, b),
            Tool::Blur => Shape::Blur(a, b),
            Tool::Select | Tool::Pen | Tool::Text => return,
        };
        let mut annotation = self.annotation(shape, ppp);
        if self.tool == Tool::Marker && self.color == SWATCHES[0] {
            // Red is the default ink, but a highlighter should be yellow.
            annotation.color = SWATCHES[1].to_array();
        }
        self.draft = Some(annotation);
    }

    fn paint(&mut self, ui: &mut Ui, origin: Pos2, scale: f32) {
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        let screen = ui.max_rect();
        let bounds = self.bounds();
        let to_screen = |min: Pos2, size: Vec2| Rect::from_min_size(origin + min.to_vec2() * scale, size * scale);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let draw = |texture: &TextureHandle, x: u32, y: u32| {
            let size = texture.resolution_vec2();
            painter.image(
                texture.id(),
                to_screen(pos2(x as f32, y as f32), size),
                uv,
                Color32::WHITE,
            );
        };

        painter.rect_filled(screen, 0.0, Color32::from_gray(18));
        let base = self.base_texture.get_or_insert_with(|| upload(&ctx, &self.base));
        draw(base, 0, 0);
        for item in &self.items {
            if let (Some(texture), Some(patch)) = (&item.texture, &item.patch) {
                draw(texture, patch.x, patch.y);
            }
        }

        // Re-rasterise the draft only when it changed.
        if self.rendered_draft.as_ref().map(|(a, _)| a) != self.draft.as_ref() {
            self.rendered_draft = self.draft.as_ref().map(|annotation| {
                let patch = annotate::render(&self.composite, annotation, &self.font);
                (
                    annotation.clone(),
                    patch.map(|patch| (upload(&ctx, &patch.image), patch.x, patch.y)),
                )
            });
        }
        if let Some((_, Some((texture, x, y)))) = &self.rendered_draft {
            draw(texture, *x, *y);
        }

        let dim = Color32::from_black_alpha(125);
        let full = to_screen(Pos2::ZERO, bounds.size());
        let Some(sel) = self.selection else {
            painter.rect_filled(full, 0.0, dim);
            if let Some(at) = ctx.input(|i| i.pointer.latest_pos()) {
                let line = Stroke::new(1.0, Color32::from_white_alpha(110));
                painter.hline(full.x_range(), at.y, line);
                painter.vline(at.x, full.y_range(), line);
            }
            painter.text(
                pos2(screen.center().x, screen.top() + 84.0),
                egui::Align2::CENTER_CENTER,
                "Drag to select  ·  Ctrl+A whole screen  ·  Esc to quit",
                egui::FontId::proportional(16.0),
                Color32::WHITE,
            );
            return;
        };

        let area = to_screen(sel.min, sel.size());
        for shade in [
            Rect::from_min_max(full.min, pos2(full.max.x, area.min.y)),
            Rect::from_min_max(pos2(full.min.x, area.max.y), full.max),
            Rect::from_min_max(pos2(full.min.x, area.min.y), pos2(area.min.x, area.max.y)),
            Rect::from_min_max(pos2(area.max.x, area.min.y), pos2(full.max.x, area.max.y)),
        ] {
            painter.rect_filled(shade, 0.0, dim);
        }
        painter.rect_stroke(area, 0.0, Stroke::new(1.5, ACCENT), StrokeKind::Outside);
        for (at, ..) in Self::handles(area, sel) {
            painter.circle(at, 4.5, Color32::WHITE, Stroke::new(1.5, ACCENT));
        }

        let label = format!("{} × {}", sel.width().round(), sel.height().round());
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(13.0), INK);
        let mut at = area.left_top() - vec2(0.0, galley.size().y + 12.0);
        if at.y < screen.top() {
            at = area.left_top() + vec2(8.0, 8.0);
        }
        painter.rect_filled(Rect::from_min_size(at, galley.size() + vec2(12.0, 6.0)), 6.0, PANEL);
        painter.galley(at + vec2(6.0, 3.0), galley, INK);
    }

    /// Above the selection when it fits, else below it, else inside its top edge.
    fn toolbar_position(&self, screen: Rect, area: Option<Rect>) -> Pos2 {
        let size = self.toolbar_size;
        let gap = 10.0;
        let Some(area) = area else {
            return pos2(screen.center().x - size.x / 2.0, screen.top() + gap);
        };
        // Leave room for the size label between the toolbar and the selection.
        let mut y = area.top() - size.y - 36.0;
        if y < screen.top() + gap {
            y = area.bottom() + gap;
            if y + size.y > screen.bottom() - gap {
                y = area.top().max(screen.top()) + gap;
            }
        }
        let max_x = (screen.right() - size.x - gap).max(screen.left() + gap);
        pos2((area.center().x - size.x / 2.0).clamp(screen.left() + gap, max_x), y)
    }

    fn toolbar(&mut self, ctx: &egui::Context, screen: Rect, area: Option<Rect>) {
        // Hidden while dragging so that it never gets in the way.
        if matches!(
            self.drag,
            Some(Drag::NewSelection(_) | Drag::MoveSelection { .. } | Drag::Resize { .. })
        ) {
            return;
        }
        let mut action = None;
        let response = egui::Area::new(Id::unique("toolbar"))
            .order(Order::Foreground)
            .fixed_pos(self.toolbar_position(screen, area))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(6)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| action = self.toolbar_contents(ui));
                    });
            });
        let size = response.response.rect.size();
        if size != self.toolbar_size {
            self.toolbar_size = size;
            ctx.request_repaint();
        }
        if let Some(action) = action {
            self.run(ctx, action);
        }
    }

    fn toolbar_contents(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        ui.spacing_mut().item_spacing.x = 2.0;
        for (tool, _, hint) in TOOLS {
            if button(ui, Icon::Tool(tool), self.tool == tool, hint) {
                self.commit_draft(ui.ctx());
                self.tool = tool;
            }
        }
        ui.separator();
        for color in SWATCHES {
            let (rect, response) = ui.allocate_exact_size(vec2(22.0, 30.0), Sense::click());
            ui.painter().circle(rect.center(), 8.0, color, Stroke::new(1.0, BORDER));
            if self.color == color {
                ui.painter().circle_stroke(rect.center(), 10.5, Stroke::new(1.5, INK));
            }
            if response.clicked() {
                self.color = color;
            }
        }
        ui.color_edit_button_srgba(&mut self.color)
            .on_hover_text("Custom colour");
        ui.add_space(4.0);
        ui.spacing_mut().slider_width = 80.0;
        ui.add(egui::Slider::new(&mut self.size, 1.0..=24.0).show_value(false))
            .on_hover_text("Stroke width, text size, blur strength");
        if matches!(self.tool, Tool::Rect | Tool::Ellipse) {
            ui.checkbox(&mut self.filled, "Fill");
        }
        ui.separator();
        if button(ui, Icon::Undo, false, "Undo (Ctrl+Z)") {
            action = Some(Action::Undo);
        }
        if button(ui, Icon::Redo, false, "Redo (Ctrl+Shift+Z)") {
            action = Some(Action::Redo);
        }
        ui.separator();
        if button(ui, Icon::Copy, false, "Copy (Ctrl+C, Enter)") {
            action = Some(Action::Copy);
        }
        if button(ui, Icon::Save, false, "Save (Ctrl+S)") {
            action = Some(Action::Save);
        }
        let tooltip = if self.confirm_discard {
            "Click again to discard the drawing and open settings"
        } else {
            "Settings"
        };
        if button(ui, Icon::Settings, self.confirm_discard, tooltip) {
            action = Some(Action::Settings);
        }
        if button(ui, Icon::Close, false, "Close (Esc)") {
            action = Some(Action::Close);
        }
        action
    }
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let screen = ui.max_rect();
        let ppp = ctx.pixels_per_point();
        let size = self.bounds().size();
        // Native pixels when the image fits, scaled down otherwise.
        let scale = (1.0 / ppp).min(screen.width() / size.x).min(screen.height() / size.y);
        let offset = (screen.size() - size * scale) / 2.0;
        let origin = screen.min + vec2((offset.x * ppp).round() / ppp, (offset.y * ppp).round() / ppp);

        self.keyboard(&ctx);
        self.pointer(ui, origin, scale);
        self.paint(ui, origin, scale);
        let area = self
            .selection
            .map(|sel| Rect::from_min_size(origin + sel.min.to_vec2() * scale, sel.size() * scale));
        self.toolbar(&ctx, screen, area);

        // The second frame runs once the first one is on screen.
        if let Some((start, frames)) = &mut self.timing {
            *frames += 1;
            if *frames == 2 {
                eprintln!("fastshot: editor visible after {} ms", start.elapsed().as_millis());
                self.timing = None;
            } else {
                ctx.request_repaint();
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Tool(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    Settings,
    Close,
}

/// Square button with a vector icon drawn on a 20×20 grid.
fn button(ui: &mut Ui, icon: Icon, active: bool, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 8.0, ACCENT);
    } else if response.hovered() {
        painter.rect_filled(rect, 8.0, BORDER);
    }
    let ink = if active { Color32::BLACK } else { INK };
    let line = Stroke::new(1.6, ink);
    let at = |x: f32, y: f32| rect.center() + vec2(x - 10.0, y - 10.0);
    let path = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(points.iter().map(|&(x, y)| at(x, y)).collect(), line));
    };
    let outline = |x0: f32, y0: f32, x1: f32, y1: f32| {
        painter.rect_stroke(
            Rect::from_min_max(at(x0, y0), at(x1, y1)),
            2.0,
            line,
            StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Tool(Tool::Select) => {
            for (x, y, dx, dy) in [
                (3.0, 3.0, 4.0, 4.0),
                (17.0, 3.0, -4.0, 4.0),
                (17.0, 17.0, -4.0, -4.0),
                (3.0, 17.0, 4.0, -4.0),
            ] {
                path(&[(x + dx, y), (x, y), (x, y + dy)]);
            }
        }
        Icon::Tool(Tool::Pen) => path(&[
            (3.0, 17.0),
            (4.0, 13.0),
            (14.0, 3.0),
            (17.0, 6.0),
            (7.0, 16.0),
            (3.0, 17.0),
        ]),
        Icon::Tool(Tool::Line) => path(&[(4.0, 16.0), (16.0, 4.0)]),
        Icon::Tool(Tool::Arrow) => {
            path(&[(4.0, 16.0), (16.0, 4.0)]);
            path(&[(8.0, 4.0), (16.0, 4.0), (16.0, 12.0)]);
        }
        Icon::Tool(Tool::Rect) => outline(3.0, 5.0, 17.0, 15.0),
        Icon::Tool(Tool::Ellipse) => {
            painter.circle_stroke(at(10.0, 10.0), 7.0, line);
        }
        Icon::Tool(Tool::Marker) => {
            path(&[(6.0, 12.0), (13.0, 3.0), (17.0, 7.0), (9.0, 14.0), (6.0, 12.0)]);
            painter.rect_filled(Rect::from_min_max(at(3.0, 16.0), at(17.0, 18.5)), 1.0, ink);
        }
        Icon::Tool(Tool::Text) => {
            path(&[(4.0, 6.0), (4.0, 4.0), (16.0, 4.0), (16.0, 6.0)]);
            path(&[(10.0, 4.0), (10.0, 16.0)]);
            path(&[(7.0, 16.0), (13.0, 16.0)]);
        }
        Icon::Tool(Tool::Pixelate) => {
            for row in 0..3 {
                for col in 0..3 {
                    if (row + col) % 2 == 0 {
                        let (x, y) = (3.0 + col as f32 * 4.7, 3.0 + row as f32 * 4.7);
                        painter.rect_filled(Rect::from_min_max(at(x, y), at(x + 4.6, y + 4.6)), 0.0, ink);
                    }
                }
            }
        }
        Icon::Tool(Tool::Blur) => {
            for (radius, alpha) in [(8.0, 0.25), (5.5, 0.5), (3.0, 1.0)] {
                painter.circle_filled(at(10.0, 10.0), radius, ink.gamma_multiply(alpha));
            }
        }
        Icon::Undo => {
            path(&[(7.0, 4.0), (3.0, 8.0), (7.0, 12.0)]);
            path(&[
                (3.0, 8.0),
                (13.0, 8.0),
                (16.0, 11.0),
                (16.0, 14.0),
                (13.0, 16.0),
                (8.0, 16.0),
            ]);
        }
        Icon::Redo => {
            path(&[(13.0, 4.0), (17.0, 8.0), (13.0, 12.0)]);
            path(&[
                (17.0, 8.0),
                (7.0, 8.0),
                (4.0, 11.0),
                (4.0, 14.0),
                (7.0, 16.0),
                (12.0, 16.0),
            ]);
        }
        Icon::Copy => {
            outline(7.0, 7.0, 17.0, 17.0);
            path(&[(13.0, 4.0), (5.0, 4.0), (4.0, 5.0), (4.0, 13.0)]);
        }
        Icon::Save => {
            path(&[(10.0, 3.0), (10.0, 13.0)]);
            path(&[(6.0, 9.0), (10.0, 13.0), (14.0, 9.0)]);
            path(&[(3.0, 14.0), (3.0, 17.0), (17.0, 17.0), (17.0, 14.0)]);
        }
        Icon::Settings => {
            painter.circle_stroke(at(10.0, 10.0), 5.0, line);
            painter.circle_stroke(at(10.0, 10.0), 1.8, line);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let dir = vec2(angle.cos(), angle.sin());
                let center = at(10.0, 10.0);
                painter.line_segment([center + dir * 5.0, center + dir * 8.0], Stroke::new(2.4, ink));
            }
        }
        Icon::Close => {
            path(&[(5.0, 5.0), (15.0, 15.0)]);
            path(&[(15.0, 5.0), (5.0, 15.0)]);
        }
    }
    response.on_hover_text(hint).clicked()
}
