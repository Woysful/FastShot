//! Annotation model and CPU rasteriser.
//!
//! Every annotation turns into a `Patch`: a small RGBA image positioned over the
//! screenshot. The editor shows patches as textures and blends the very same
//! pixels into the exported image, so the preview matches the result exactly.

use std::process::Command;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
use image::{Rgba, RgbaImage, imageops};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

pub type Pt = (f32, f32);

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Pen(Vec<Pt>),
    Line(Pt, Pt),
    Arrow(Pt, Pt),
    Rect(Pt, Pt),
    Ellipse(Pt, Pt),
    /// Highlighter: multiplies the underlying pixels, so text stays readable.
    Marker(Pt, Pt),
    Pixelate(Pt, Pt),
    Blur(Pt, Pt),
    Text {
        pos: Pt,
        text: String,
        caret: bool,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Annotation {
    pub shape: Shape,
    pub color: [u8; 4],
    /// Stroke width in image pixels; also drives blur strength and text size.
    pub width: f32,
    pub filled: bool,
}

#[derive(Clone)]
pub struct Patch {
    pub x: u32,
    pub y: u32,
    pub image: RgbaImage,
}

pub fn load_font() -> FontVec {
    system_font().unwrap_or_else(|| {
        FontVec::try_from_vec(epaint_default_fonts::UBUNTU_LIGHT.to_vec()).expect("bundled font is valid")
    })
}

fn system_font() -> Option<FontVec> {
    let out = Command::new("fc-match")
        .args(["-f", "%{index}\n%{file}", "sans-serif:bold"])
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (index, path) = text.split_once('\n')?;
    FontVec::try_from_vec_and_index(std::fs::read(path).ok()?, index.parse().ok()?).ok()
}

/// Integer region `[x, y, w, h]` covering the box, clipped to the image.
fn region(base: &RgbaImage, min: Pt, max: Pt) -> Option<[u32; 4]> {
    let x0 = min.0.floor().max(0.0) as u32;
    let y0 = min.1.floor().max(0.0) as u32;
    let x1 = (max.0.ceil().max(0.0) as u32).min(base.width());
    let y1 = (max.1.ceil().max(0.0) as u32).min(base.height());
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

fn corners(a: Pt, b: Pt) -> (Pt, Pt) {
    ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
}

fn text_size(width: f32) -> f32 {
    14.0 + width * 4.0
}

/// Renders one annotation on top of `base` (needed by blur and marker).
pub fn render(base: &RgbaImage, ann: &Annotation, font: &FontVec) -> Option<Patch> {
    match &ann.shape {
        Shape::Pixelate(a, b) | Shape::Blur(a, b) | Shape::Marker(a, b) => {
            let (min, max) = corners(*a, *b);
            let [x, y, w, h] = region(base, min, max)?;
            let mut crop = imageops::crop_imm(base, x, y, w, h).to_image();
            let image = match ann.shape {
                Shape::Pixelate(..) => pixelate(crop, (ann.width * 3.0).max(8.0) as u32),
                Shape::Blur(..) => imageops::fast_blur(&crop, (ann.width * 2.0).max(6.0)),
                _ => {
                    for p in crop.pixels_mut() {
                        for c in 0..3 {
                            p[c] = (p[c] as u32 * ann.color[c] as u32 / 255) as u8;
                        }
                    }
                    crop
                }
            };
            Some(Patch { x, y, image })
        }
        Shape::Text { pos, text, caret } => render_text(base, ann, font, *pos, text, *caret),
        _ => render_vector(base, ann),
    }
}

fn pixelate(mut img: RgbaImage, block: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    for by in (0..h).step_by(block as usize) {
        for bx in (0..w).step_by(block as usize) {
            let (bw, bh) = (block.min(w - bx), block.min(h - by));
            let mut sum = [0u64; 4];
            for y in by..by + bh {
                for x in bx..bx + bw {
                    let p = img.get_pixel(x, y);
                    for c in 0..4 {
                        sum[c] += p[c] as u64;
                    }
                }
            }
            let n = (bw * bh) as u64;
            let avg = Rgba(sum.map(|s| (s / n) as u8));
            for y in by..by + bh {
                for x in bx..bx + bw {
                    img.put_pixel(x, y, avg);
                }
            }
        }
    }
    img
}

fn polyline(points: &[Pt]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let first = points.first()?;
    pb.move_to(first.0, first.1);
    if points.len() == 1 {
        // A click without movement still leaves a dot (round caps).
        pb.line_to(first.0 + 0.01, first.1);
    }
    for p in &points[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.finish()
}

/// Tapered arrow: thin tail, wide head.
fn arrow(a: Pt, b: Pt, width: f32) -> Option<Path> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len < 2.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (width * 5.0).max(16.0).min(len * 0.6);
    let at = |along: f32, side: f32| (a.0 + ux * along - uy * side, a.1 + uy * along + ux * side);
    let points = [
        at(0.0, width * 0.25),
        at(len - head * 0.85, width * 0.75),
        at(len - head, head * 0.55),
        at(len, 0.0),
        at(len - head, -head * 0.55),
        at(len - head * 0.85, -width * 0.75),
        at(0.0, -width * 0.25),
    ];
    let mut pb = PathBuilder::new();
    pb.move_to(points[0].0, points[0].1);
    for p in &points[1..] {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish()
}

fn render_vector(base: &RgbaImage, ann: &Annotation) -> Option<Patch> {
    let mut fill = false;
    let path = match &ann.shape {
        Shape::Pen(points) => polyline(points)?,
        Shape::Line(a, b) => polyline(&[*a, *b])?,
        Shape::Arrow(a, b) => {
            fill = true;
            arrow(*a, *b, ann.width)?
        }
        Shape::Rect(a, b) | Shape::Ellipse(a, b) => {
            let (min, max) = corners(*a, *b);
            let rect = Rect::from_ltrb(min.0, min.1, max.0.max(min.0 + 1.0), max.1.max(min.1 + 1.0))?;
            fill = ann.filled;
            if matches!(ann.shape, Shape::Rect(..)) {
                PathBuilder::from_rect(rect)
            } else {
                PathBuilder::from_oval(rect)?
            }
        }
        _ => return None,
    };

    let b = path.bounds();
    let pad = ann.width + 2.0;
    let [x, y, w, h] = region(
        base,
        (b.left() - pad, b.top() - pad),
        (b.right() + pad, b.bottom() + pad),
    )?;
    let mut pixmap = Pixmap::new(w, h)?;
    let mut paint = Paint::default();
    let [r, g, bl, a] = ann.color;
    paint.set_color_rgba8(r, g, bl, a);
    paint.anti_alias = true;
    let shift = Transform::from_translate(-(x as f32), -(y as f32));
    if fill {
        pixmap.fill_path(&path, &paint, FillRule::Winding, shift, None);
    } else {
        let stroke = Stroke {
            width: ann.width,
            line_cap: LineCap::Round,
            line_join: if matches!(ann.shape, Shape::Rect(..)) {
                LineJoin::Miter
            } else {
                LineJoin::Round
            },
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, shift, None);
    }

    let mut image = RgbaImage::new(w, h);
    for (dst, src) in image.pixels_mut().zip(pixmap.pixels()) {
        let c = src.demultiply();
        *dst = Rgba([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(Patch { x, y, image })
}

fn render_text(base: &RgbaImage, ann: &Annotation, font: &FontVec, pos: Pt, text: &str, caret: bool) -> Option<Patch> {
    let px = text_size(ann.width);
    let scaled = font.as_scaled(PxScale::from(px));
    let line_height = scaled.height() + scaled.line_gap();
    let caret_width = (px / 14.0).max(2.0);

    let mut glyphs = Vec::new();
    let mut max_width = 0.0f32;
    let mut end = (0.0, 0.0);
    for (row, line) in text.split('\n').enumerate() {
        let baseline = scaled.ascent() + row as f32 * line_height;
        let mut pen = 0.0;
        let mut previous = None;
        for ch in line.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                pen += scaled.kern(prev, id);
            }
            glyphs.push(id.with_scale_and_position(px, point(pen, baseline)));
            pen += scaled.h_advance(id);
            previous = Some(id);
        }
        max_width = max_width.max(pen);
        end = (pen, row as f32 * line_height);
    }

    let lines = text.split('\n').count() as f32;
    let [x, y, w, h] = region(
        base,
        (pos.0 - 2.0, pos.1 - 2.0),
        (
            pos.0 + max_width + caret_width + px * 0.3,
            pos.1 + lines * line_height + 2.0,
        ),
    )?;
    let mut image = RgbaImage::new(w, h);
    let [r, g, b, a] = ann.color;
    let (ox, oy) = (pos.0 - x as f32, pos.1 - y as f32);
    let mut put = |px_x: i32, px_y: i32, coverage: f32| {
        if px_x >= 0 && px_y >= 0 && (px_x as u32) < w && (px_y as u32) < h {
            let alpha = (coverage.clamp(0.0, 1.0) * a as f32) as u8;
            let dst = image.get_pixel_mut(px_x as u32, px_y as u32);
            if alpha > dst[3] {
                *dst = Rgba([r, g, b, alpha]);
            }
        }
    };
    for glyph in glyphs {
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, c| {
                put(
                    (bounds.min.x + ox) as i32 + gx as i32,
                    (bounds.min.y + oy) as i32 + gy as i32,
                    c,
                )
            });
        }
    }
    if caret {
        for cx in 0..caret_width as i32 {
            for cy in 0..scaled.height() as i32 {
                put((ox + end.0) as i32 + 1 + cx, (oy + end.1) as i32 + cy, 1.0);
            }
        }
    }
    Some(Patch { x, y, image })
}

/// Alpha-blends a patch into the image.
pub fn blend(target: &mut RgbaImage, patch: &Patch) {
    imageops::overlay(target, &patch.image, patch.x as i64, patch.y as i64);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas() -> RgbaImage {
        RgbaImage::from_fn(200, 100, |x, _| Rgba([if x % 2 == 0 { 0 } else { 255 }, 128, 200, 255]))
    }

    fn ann(shape: Shape) -> Annotation {
        Annotation {
            shape,
            color: [255, 0, 0, 255],
            width: 4.0,
            filled: false,
        }
    }

    #[test]
    fn every_shape_stays_inside_the_image() {
        let base = canvas();
        let font = load_font();
        let (a, b) = ((-50.0, -20.0), (400.0, 300.0));
        for shape in [
            Shape::Pen(vec![a, b]),
            Shape::Line(a, b),
            Shape::Arrow(a, b),
            Shape::Rect(a, b),
            Shape::Ellipse(a, b),
            Shape::Marker(a, b),
            Shape::Pixelate(a, b),
            Shape::Blur(a, b),
            Shape::Text {
                pos: (150.0, 80.0),
                text: "Привіт\nы є ї".into(),
                caret: true,
            },
        ] {
            let patch = render(&base, &ann(shape.clone()), &font).unwrap_or_else(|| panic!("{shape:?}"));
            assert!(patch.x + patch.image.width() <= 200 && patch.y + patch.image.height() <= 100);
        }
    }

    #[test]
    fn pixelate_removes_detail() {
        let mut img = canvas();
        let patch = render(&img, &ann(Shape::Pixelate((0.0, 0.0), (48.0, 48.0))), &load_font()).unwrap();
        blend(&mut img, &patch);
        assert_eq!(img.get_pixel(0, 0), img.get_pixel(1, 0));
    }
}
