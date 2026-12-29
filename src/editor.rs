//! Fullscreen editor: select a region of the frozen frame and draw on it.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use ab_glyph::FontVec;
use eframe::egui::epaint::RectShape;
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Event, Id, ImeEvent, Key, LayerId, Modifiers, MouseWheelUnit, Order,
    PopupCloseBehavior, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
    ViewportCommand, ViewportId, pos2, vec2,
};
use image::{Pixel, Rgba, RgbaImage, imageops};

use crate::annotate::{self, Annotation, Patch, Pt, Shape};
use crate::outputs::Screen;
use crate::theme::{self, BORDER, INK, PANEL};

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
    /// Close the editor and take a new frame in another mode.
    Recapture(CaptureMode),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureMode {
    Region,
    Screen,
    AllScreens,
    Window,
    PickWindow,
    /// An image opened with `fastshot edit`.
    File,
}

const CAPTURE_MODES: [(CaptureMode, &str); 5] = [
    (CaptureMode::Region, "Region"),
    (CaptureMode::Screen, "Current screen"),
    (CaptureMode::AllScreens, "All screens"),
    (CaptureMode::Window, "Active window"),
    (CaptureMode::PickWindow, "Pick a window"),
];

impl CaptureMode {
    /// Whether the frame is a picture of one monitor.
    fn is_monitor(self) -> bool {
        matches!(self, Self::Region | Self::Screen)
    }
}

/// Magnifier settings; changes made in the editor are remembered.
#[derive(Clone, Copy, PartialEq)]
pub struct Loupe {
    pub enabled: bool,
    pub zoom: f32,
    pub size: f32,
}

impl Loupe {
    pub const ZOOM: std::ops::RangeInclusive<f32> = 2.0..=16.0;
    pub const SIZE: std::ops::RangeInclusive<f32> = 100.0..=400.0;

    fn clamped(self) -> Self {
        Self {
            enabled: self.enabled,
            zoom: self.zoom.clamp(*Self::ZOOM.start(), *Self::ZOOM.end()),
            size: self.size.clamp(*Self::SIZE.start(), *Self::SIZE.end()),
        }
    }
}

/// What the editor reports back when its window closes.
pub struct Session {
    pub outcome: Option<Outcome>,
    pub mode: CaptureMode,
    pub loupe: Loupe,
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

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Mode(CaptureMode),
    ToggleLoupe,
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
type Placed = (TextureHandle, Patch);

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
    /// The drag and the window it started in.
    drag: Option<(usize, Drag)>,
    /// Two or more entries when there is one window on each monitor.
    screens: Vec<Screen>,
    /// The window whose input is being handled.
    view: usize,
    /// Window under the pointer and the pointer's position in image pixels.
    cursor: Option<(usize, Pos2)>,
    toolbar_size: Vec2,
    font: FontVec,
    session: Arc<Mutex<Session>>,
    mode: CaptureMode,
    loupe: Loupe,
    loupe_texture: Option<TextureHandle>,
    /// Clicked once; it would discard the drawing, so it needs a second click.
    pending: Option<Action>,
    /// Per window: the primary button was already held in the previous frame.
    was_down: Vec<bool>,
    /// Frames drawn so far, when startup timing was requested.
    timing: Option<(Instant, u32)>,
}

fn is_mode(action: Action) -> bool {
    matches!(action, Action::Mode(_))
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
    pub fn new(image: RgbaImage, screens: Vec<Screen>, session: Arc<Mutex<Session>>, timing: Option<Instant>) -> Self {
        let (mode, loupe) = {
            let s = session.lock().unwrap_or_else(|e| e.into_inner());
            (s.mode, s.loupe.clamped())
        };
        let full = Rect::from_min_size(Pos2::ZERO, vec2(image.width() as f32, image.height() as f32));
        Self {
            composite: image.clone(),
            base: image,
            base_texture: None,
            items: Vec::new(),
            redo: Vec::new(),
            draft: None,
            rendered_draft: None,
            selection: (mode != CaptureMode::Region).then_some(full),
            tool: Tool::Select,
            color: SWATCHES[0],
            size: 4.0,
            filled: false,
            drag: None,
            was_down: vec![false; screens.len().max(1)],
            screens,
            view: 0,
            cursor: None,
            toolbar_size: Vec2::ZERO,
            font: annotate::load_font(),
            session,
            mode,
            loupe,
            loupe_texture: None,
            pending: None,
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

    /// Publishes the current state for the caller of the editor.
    fn report(&self, outcome: Option<Outcome>) {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        session.mode = self.mode;
        session.loupe = self.loupe;
        if outcome.is_some() {
            session.outcome = outcome;
        }
    }

    fn finish(&mut self, ctx: &egui::Context, outcome: Outcome) {
        self.report(Some(outcome));
        // The work happens after the window is gone, so closing feels instant.
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    }

    /// True when it is safe to throw the drawing away for `action`.
    fn confirm(&mut self, action: Action, confirmed: Option<Action>) -> bool {
        let safe = confirmed == Some(action) || !self.has_drawing();
        if !safe {
            self.pending = Some(action);
        }
        safe
    }

    fn has_drawing(&self) -> bool {
        !self.items.is_empty() || self.draft.is_some()
    }

    fn spans_monitors(&self) -> bool {
        self.screens.len() > 1
    }

    /// Whether `target` can be shown with the pixels we already have.
    fn shares_frame(&self, target: CaptureMode) -> bool {
        if self.spans_monitors() {
            target.is_monitor() || target == CaptureMode::AllScreens
        } else {
            self.mode.is_monitor() && target.is_monitor()
        }
    }

    /// Whether choosing `target` now would only ask to be clicked again.
    fn needs_confirmation(&self, target: CaptureMode) -> bool {
        let new_frame = !self.shares_frame(target) && (self.mode != target || target == CaptureMode::PickWindow);
        new_frame && self.has_drawing() && self.pending != Some(Action::Mode(target))
    }

    fn switch_mode(&mut self, ctx: &egui::Context, target: CaptureMode, confirmed: Option<Action>) {
        // Modes that share the frozen frame switch without losing anything.
        if self.shares_frame(target) {
            if self.mode != target {
                self.mode = target;
                self.selection = match target {
                    CaptureMode::Screen => Some(self.screens.get(self.view).map_or(self.bounds(), |s| s.rect)),
                    CaptureMode::AllScreens => Some(self.bounds()),
                    _ => None,
                };
                self.report(None);
            }
        } else if (self.mode != target || target == CaptureMode::PickWindow)
            && self.confirm(Action::Mode(target), confirmed)
        {
            self.finish(ctx, Outcome::Recapture(target));
        }
    }

    fn run(&mut self, ctx: &egui::Context, action: Action) {
        let confirmed = self.pending.take();
        match action {
            Action::Mode(target) => self.switch_mode(ctx, target, confirmed),
            Action::ToggleLoupe => {
                self.loupe.enabled = !self.loupe.enabled;
                self.report(None);
            }
            Action::Settings => {
                if self.confirm(action, confirmed) {
                    self.finish(ctx, Outcome::Settings);
                }
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::Close => ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close),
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
                Event::MouseWheel {
                    unit, delta, modifiers, ..
                } if self.loupe.enabled => self.wheel(unit, delta, modifiers),
                _ => {}
            }
        }
    }

    /// Ctrl+wheel changes the zoom, Alt+wheel the size.
    fn wheel(&mut self, unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) {
        let raw = if delta.y != 0.0 { delta.y } else { delta.x };
        // Touchpads report points; a wheel notch is one line.
        let steps = match unit {
            MouseWheelUnit::Point => raw / 50.0,
            MouseWheelUnit::Line | MouseWheelUnit::Page => raw,
        };
        if modifiers.command {
            self.loupe.zoom *= 1.25f32.powf(steps);
        } else if modifiers.alt {
            self.loupe.size += 20.0 * steps;
        }
        self.loupe = self.loupe.clamped();
        self.report(None);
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
            Key::Z => self.run(ctx, Action::ToggleLoupe),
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

        // egui may report the widget as held only one frame after the press, so watch
        // for the change. A quick click can also start and end within one frame.
        let down = response.is_pointer_button_down_on();
        let started = (down && !self.was_down[self.view]) || (pressed && response.clicked());
        self.was_down[self.view] = down;
        // A click that closes a menu or colour picker must not draw anything.
        if started
            && !egui::Popup::is_any_open(&ctx)
            && let Some(press) = press.or(response.interact_pointer_pos())
        {
            let at = to_image(press);
            let at = (at.x, at.y);
            let drawing = self.tool != Tool::Select && self.selection.is_some();
            if let Some((drag, _)) = hit(press) {
                self.commit_draft(&ctx);
                self.drag = Some((self.view, drag));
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
                    self.drag = Some((self.view, Drag::Draw(at)));
                    if self.tool == Tool::Pen {
                        self.draft = Some(self.annotation(Shape::Pen(vec![at]), ppp));
                    }
                }
            } else {
                self.drag = Some((self.view, Drag::NewSelection(at)));
            }
        }

        // A button released outside its window arrives together with the pointer
        // leaving, so the end of a drag must not depend on having a position.
        if let Some((owner, drag)) = self.drag
            && owner == self.view
        {
            // The last position is still known when the pointer has just left.
            if let Some(latest) = latest.or_else(|| ctx.input(|i| i.pointer.interact_pos())) {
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
            }
            if !ctx.input(|i| i.pointer.primary_down()) {
                if matches!(drag, Drag::Draw(_)) {
                    self.commit_draft(&ctx);
                }
                self.drag = None;
            }
        }
        let dragging = self.drag.is_some_and(|(owner, _)| owner == self.view);
        match latest {
            Some(latest) if dragging || response.contains_pointer() => {
                self.cursor = Some((self.view, ((latest - origin) / scale).to_pos2()));
            }
            _ if self.cursor.is_some_and(|(view, _)| view == self.view) => self.cursor = None,
            _ => {}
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
                    patch.map(|patch| (upload(&ctx, &patch.image), patch)),
                )
            });
        }
        if let Some((_, Some((texture, patch)))) = &self.rendered_draft {
            draw(texture, patch.x, patch.y);
        }

        let accent = theme::accent();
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
        painter.rect_stroke(area, 0.0, Stroke::new(1.5, accent), StrokeKind::Outside);
        for (at, ..) in Self::handles(area, sel) {
            painter.circle(at, 4.5, Color32::WHITE, Stroke::new(1.5, accent));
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

    /// Pixels around the pointer, taken from exactly what would be exported.
    fn loupe_image(&self, center: (i64, i64), count: u32) -> RgbaImage {
        let half = (count / 2) as i64;
        let (left, top) = (center.0 - half, center.1 - half);
        let draft = self
            .rendered_draft
            .as_ref()
            .and_then(|(_, p)| p.as_ref())
            .map(|(_, p)| p);
        RgbaImage::from_fn(count, count, |x, y| {
            let (ix, iy) = (left + x as i64, top + y as i64);
            if ix < 0 || iy < 0 || ix >= self.composite.width() as i64 || iy >= self.composite.height() as i64 {
                return Rgba([18, 18, 18, 255]);
            }
            let mut pixel = *self.composite.get_pixel(ix as u32, iy as u32);
            if let Some(patch) = draft {
                let (px, py) = (ix - patch.x as i64, iy - patch.y as i64);
                if px >= 0 && py >= 0 && px < patch.image.width() as i64 && py < patch.image.height() as i64 {
                    pixel.blend(patch.image.get_pixel(px as u32, py as u32));
                }
            }
            pixel
        })
    }

    fn paint_loupe(&mut self, ctx: &egui::Context, screen: Rect, origin: Pos2, scale: f32) {
        let Some((_, q)) = self.cursor else {
            return;
        };
        let at = origin + q.to_vec2() * scale;
        // During a drag across monitors another window shows the pointer's spot.
        if !screen.contains(at) {
            return;
        }
        let center = (q.x.floor() as i64, q.y.floor() as i64);
        let inside = center.0 >= 0 && center.1 >= 0;
        if !inside || center.0 >= self.composite.width() as i64 || center.1 >= self.composite.height() as i64 {
            return;
        }

        let size = self.loupe.size;
        // Size of one image pixel inside the magnifier.
        let cell = scale * self.loupe.zoom;
        let count = (size / cell).ceil() as u32 | 1;
        let image = self.loupe_image(center, count);
        let [r, g, b, _] = image.get_pixel(count / 2, count / 2).0;
        let color = egui::ColorImage::from_rgba_unmultiplied([count as usize; 2], image.as_raw());
        match &mut self.loupe_texture {
            Some(texture) => texture.set(color, TextureOptions::NEAREST),
            None => self.loupe_texture = Some(ctx.load_texture("loupe", color, TextureOptions::NEAREST)),
        }
        let Some(texture) = &self.loupe_texture else {
            return;
        };

        // Below and right of the pointer, flipped when that would leave the screen.
        let gap = 24.0;
        let mut corner = at + vec2(gap, gap);
        if corner.x + size > screen.right() {
            corner.x = at.x - gap - size;
        }
        if corner.y + size + 30.0 > screen.bottom() {
            corner.y = at.y - gap - size - 30.0;
        }
        let rect = Rect::from_min_size(corner, Vec2::splat(size));
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("loupe")));
        let visible = size / (count as f32 * cell);
        let uv = Rect::from_center_size(pos2(0.5, 0.5), Vec2::splat(visible));
        painter.add(
            RectShape::filled(rect, CornerRadius::same((size / 2.0) as u8), Color32::WHITE)
                .with_texture(texture.id(), uv),
        );

        let middle = rect.center();
        let radius = size / 2.0;
        let guide = Stroke::new(1.0, theme::accent().gamma_multiply(0.7));
        let half = cell / 2.0;
        painter.line_segment([middle - vec2(radius, 0.0), middle - vec2(half, 0.0)], guide);
        painter.line_segment([middle + vec2(half, 0.0), middle + vec2(radius, 0.0)], guide);
        painter.line_segment([middle - vec2(0.0, radius), middle - vec2(0.0, half)], guide);
        painter.line_segment([middle + vec2(0.0, half), middle + vec2(0.0, radius)], guide);
        let target = Rect::from_center_size(middle, Vec2::splat(cell));
        painter.rect_stroke(target, 0.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Outside);
        painter.circle_stroke(middle, radius, Stroke::new(3.0, theme::accent()));

        let text = format!(
            "{}, {}  ·  #{r:02X}{g:02X}{b:02X}  ·  {:.1}×",
            center.0, center.1, self.loupe.zoom
        );
        let galley = painter.layout_no_wrap(text, egui::FontId::monospace(12.0), INK);
        let label = Rect::from_center_size(pos2(middle.x, rect.bottom() + 16.0), galley.size() + vec2(14.0, 8.0));
        painter.rect_filled(label, 7.0, PANEL);
        painter.galley(label.min + vec2(7.0, 4.0), galley, INK);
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
            Some((
                _,
                Drag::NewSelection(_) | Drag::MoveSelection { .. } | Drag::Resize { .. }
            ))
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
        if self.mode != CaptureMode::File {
            let response = button(
                ui,
                Icon::Mode(self.mode),
                self.pending.is_some_and(is_mode),
                "Capture mode",
            );
            // Lined up with the toolbar: same padding and radii, icons under the button.
            egui::Popup::menu(&response)
                .anchor(response.rect.expand(MENU_PADDING))
                .gap(6.0)
                .frame(menu_frame())
                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (mode, name) in CAPTURE_MODES {
                        let row = if self.pending == Some(Action::Mode(mode)) {
                            menu_row(ui, mode, "Click again to discard", Row::Confirm)
                        } else if self.mode == mode {
                            menu_row(ui, mode, name, Row::Selected)
                        } else {
                            menu_row(ui, mode, name, Row::Plain)
                        };
                        if row.clicked() {
                            // Stays open only while a second click is needed.
                            if !self.needs_confirmation(mode) {
                                ui.close();
                            }
                            action = Some(Action::Mode(mode));
                        }
                    }
                });
            ui.separator();
        }
        for (tool, _, hint) in TOOLS {
            if button(ui, Icon::Tool(tool), self.tool == tool, hint).clicked() {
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
        let hint = "Magnifier (Z)\nCtrl+wheel: zoom, Alt+wheel: size";
        if button(ui, Icon::Loupe, self.loupe.enabled, hint).clicked() {
            action = Some(Action::ToggleLoupe);
        }
        ui.separator();
        if button(ui, Icon::Undo, false, "Undo (Ctrl+Z)").clicked() {
            action = Some(Action::Undo);
        }
        if button(ui, Icon::Redo, false, "Redo (Ctrl+Shift+Z)").clicked() {
            action = Some(Action::Redo);
        }
        ui.separator();
        if button(ui, Icon::Copy, false, "Copy (Ctrl+C, Enter)").clicked() {
            action = Some(Action::Copy);
        }
        if button(ui, Icon::Save, false, "Save (Ctrl+S)").clicked() {
            action = Some(Action::Save);
        }
        let confirming = self.pending == Some(Action::Settings);
        let tooltip = if confirming {
            "Click again to discard the drawing and open settings"
        } else {
            "Settings"
        };
        if button(ui, Icon::Settings, confirming, tooltip).clicked() {
            action = Some(Action::Settings);
        }
        if button(ui, Icon::Close, false, "Close (Esc)").clicked() {
            action = Some(Action::Close);
        }
        action
    }
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.show(ui, 0);
        for view in 1..self.screens.len() {
            let builder = crate::editor_window().with_monitor(self.screens[view].monitor);
            ctx.show_viewport_immediate(ViewportId::from_hash_of(("monitor", view)), builder, |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    ui.ctx().send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                }
                self.show(ui, view);
            });
        }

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

impl Editor {
    /// Draws one window and handles its input.
    fn show(&mut self, ui: &mut Ui, view: usize) {
        self.view = view;
        let ctx = ui.ctx().clone();
        let screen = ui.max_rect();
        let ppp = ctx.pixels_per_point();
        let (scale, origin) = if let Some(monitor) = self.screens.get(view) {
            // This window shows exactly its monitor's part of the desktop.
            let scale = screen.width() / monitor.rect.width();
            (scale, screen.min - monitor.rect.min.to_vec2() * scale)
        } else {
            // Native pixels when the image fits, scaled down otherwise.
            let size = self.bounds().size();
            let scale = (1.0 / ppp).min(screen.width() / size.x).min(screen.height() / size.y);
            let offset = (screen.size() - size * scale) / 2.0;
            let origin = screen.min + vec2((offset.x * ppp).round() / ppp, (offset.y * ppp).round() / ppp);
            (scale, origin)
        };

        self.keyboard(&ctx);
        self.pointer(ui, origin, scale);
        self.paint(ui, origin, scale);
        let area = self
            .selection
            .map(|sel| Rect::from_min_size(origin + sel.min.to_vec2() * scale, sel.size() * scale));
        if self.has_toolbar(view) {
            self.toolbar(&ctx, screen, area);
        }
        if self.loupe.enabled && !egui::Popup::is_any_open(&ctx) {
            self.paint_loupe(&ctx, screen, origin, scale);
        }
    }

    /// One toolbar once something is selected; one on each monitor before that.
    fn has_toolbar(&self, view: usize) -> bool {
        let (Some(selection), true) = (self.selection, self.spans_monitors()) else {
            return true;
        };
        let home = self.screens.iter().position(|s| s.rect.contains(selection.center()));
        view == home.unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Mode(CaptureMode),
    Loupe,
    Tool(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    Settings,
    Close,
}

const MENU_PADDING: f32 = 6.0;

fn menu_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(MENU_PADDING)
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(110),
        })
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Plain,
    Selected,
    Confirm,
}

/// One entry of the capture mode menu: the mode's icon and its name.
fn menu_row(ui: &mut Ui, mode: CaptureMode, name: &str, row: Row) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(216.0, 34.0), Sense::click());
    let (fill, ink) = match row {
        Row::Confirm => (theme::accent(), theme::on_accent()),
        Row::Selected => (theme::accent().gamma_multiply(0.18), theme::accent_text()),
        Row::Plain if response.hovered() => (BORDER, INK),
        Row::Plain => (Color32::TRANSPARENT, INK),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, fill);
    // Same horizontal centre as the icon of a toolbar button.
    paint_icon(
        painter,
        pos2(rect.left() + 15.0, rect.center().y),
        Icon::Mode(mode),
        ink,
    );
    painter.text(
        pos2(rect.left() + 38.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(14.0),
        ink,
    );
    response
}

/// Square toolbar button with a vector icon.
fn button(ui: &mut Ui, icon: Icon, active: bool, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 8.0, theme::accent());
    } else if response.hovered() {
        painter.rect_filled(rect, 8.0, BORDER);
    }
    let ink = if active { theme::on_accent() } else { INK };
    paint_icon(painter, rect.center(), icon, ink);
    response.on_hover_text(hint)
}

/// Draws an icon on a 20×20 grid around `center`.
fn paint_icon(painter: &egui::Painter, center: Pos2, icon: Icon, ink: Color32) {
    let line = Stroke::new(1.6, ink);
    let at = |x: f32, y: f32| center + vec2(x - 10.0, y - 10.0);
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
        Icon::Loupe => {
            painter.circle_stroke(at(8.5, 8.5), 5.5, line);
            painter.line_segment([at(12.5, 12.5), at(17.0, 17.0)], Stroke::new(2.4, ink));
        }
        // A monitor, two monitors, a window and a pointer.
        Icon::Mode(CaptureMode::Region | CaptureMode::File) => {
            for (a, b) in [((3.0, 6.0), (3.0, 3.0)), ((3.0, 3.0), (6.0, 3.0))] {
                path(&[a, b]);
            }
            path(&[(3.0, 10.0), (3.0, 14.0), (6.0, 14.0)]);
            path(&[(10.0, 3.0), (14.0, 3.0), (14.0, 6.0)]);
            path(&[(13.0, 9.0), (13.0, 17.0)]);
            path(&[(9.0, 13.0), (17.0, 13.0)]);
        }
        Icon::Mode(CaptureMode::Screen) => {
            outline(2.0, 4.0, 18.0, 14.0);
            path(&[(7.0, 17.0), (13.0, 17.0)]);
        }
        Icon::Mode(CaptureMode::AllScreens) => {
            outline(2.0, 3.0, 13.0, 11.0);
            outline(8.0, 9.0, 18.0, 17.0);
        }
        Icon::Mode(CaptureMode::Window) => {
            outline(3.0, 4.0, 17.0, 16.0);
            path(&[(3.0, 8.0), (17.0, 8.0)]);
        }
        Icon::Mode(CaptureMode::PickWindow) => {
            path(&[(12.0, 7.0), (12.0, 4.0), (3.0, 4.0), (3.0, 14.0), (7.0, 14.0)]);
            path(&[(9.0, 8.0), (17.0, 12.0), (13.0, 13.0), (12.0, 17.0), (9.0, 8.0)]);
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
}
