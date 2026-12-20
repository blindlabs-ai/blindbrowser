//! Stateful Canvas2dContext and inline SVG compiler facade lowering to Stage 1 PaintCmds.

pub use crate::svg_parse::{parse_viewbox, ViewBox};
pub use crate::svg_raster::{compile_svg_element, compile_svg_element_with_color};

use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::css_props::parse_color;
use crate::svg_parse::{mk_rect, to_u32};
use crate::svg_raster::{raster_fill_poly, raster_stroke_poly};

#[derive(Clone, Debug)]
pub struct Canvas2dContext {
    pub width: u32,
    pub height: u32,
    origin_x: u32,
    origin_y: u32,
    pub fill_style: ColorRgba,
    pub stroke_style: ColorRgba,
    pub line_width: u32,
    pub font_size: u32,
    path: Vec<(f32, f32)>,
    subpath_start: Option<(f32, f32)>,
    cmds: Vec<PaintCmd>,
}

impl Canvas2dContext {
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_origin(0, 0, width, height)
    }

    pub fn with_origin(origin_x: u32, origin_y: u32, width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            origin_x,
            origin_y,
            fill_style: ColorRgba::BLACK,
            stroke_style: ColorRgba::BLACK,
            line_width: 1,
            font_size: 14,
            path: Vec::new(),
            subpath_start: None,
            cmds: Vec::new(),
        }
    }

    pub fn set_fill_style(&mut self, c: ColorRgba) { self.fill_style = c; }
    pub fn set_stroke_style(&mut self, c: ColorRgba) { self.stroke_style = c; }
    pub fn set_line_width(&mut self, w: u32) { self.line_width = w.max(1); }
    pub fn set_font_size(&mut self, s: u32) { self.font_size = s.max(8); }

    pub fn set_fill_style_css(&mut self, css: &str) -> bool {
        parse_color(css).is_some_and(|c| {
            self.fill_style = c;
            true
        })
    }

    pub fn set_stroke_style_css(&mut self, css: &str) -> bool {
        parse_color(css).is_some_and(|c| {
            self.stroke_style = c;
            true
        })
    }

    pub fn commands(&self) -> &[PaintCmd] { &self.cmds }
    pub fn into_commands(self) -> Vec<PaintCmd> { self.cmds }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.push_rect_op(x, y, w, h, false, self.fill_style);
    }

    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.push_rect_op(x, y, w, h, true, self.stroke_style);
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.push_rect_op(x, y, w, h, false, ColorRgba::WHITE);
    }

    pub fn begin_path(&mut self) {
        self.path.clear();
        self.subpath_start = None;
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.push_point_op(x, y, true);
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.push_point_op(x, y, false);
    }

    pub fn close_path(&mut self) {
        if let Some(s) = self.subpath_start {
            self.path.push(s);
        }
    }

    pub fn arc(&mut self, cx: f32, cy: f32, radius: f32, start_angle: f32, end_angle: f32) {
        let mut pts = [(0.0f32, 0.0f32); 25];
        arc_points_25(
            self.origin_x as f32,
            self.origin_y as f32,
            cx,
            cy,
            radius.max(0.0),
            start_angle,
            end_angle - start_angle,
            &mut pts,
        );
        if self.subpath_start.is_none() {
            self.subpath_start = Some(pts[0]);
        }
        self.path.extend_from_slice(&pts);
    }

    pub fn fill(&mut self) {
        self.push_path_op(false);
    }

    pub fn stroke(&mut self) {
        self.push_path_op(true);
    }

    pub fn fill_text(&mut self, text: &str, x: f32, y: f32) {
        if text.is_empty() {
            return;
        }
        self.cmds.push(PaintCmd::TextRun {
            x: to_u32(x + self.origin_x as f32),
            y: to_u32(y + self.origin_y as f32),
            text: text.to_string(),
            color: self.fill_style,
            font_size: self.font_size,
            bold: false,
        });
    }

    fn push_rect_op(&mut self, x: f32, y: f32, w: f32, h: f32, is_stroke: bool, color: ColorRgba) {
        let rect = mk_rect(x + self.origin_x as f32, y + self.origin_y as f32, w, h);
        let cmd = if is_stroke {
            PaintCmd::StrokeRect { rect, color, radius: 0 }
        } else {
            PaintCmd::FillRect { rect, color, radius: 0 }
        };
        self.cmds.push(cmd);
    }

    fn push_point_op(&mut self, x: f32, y: f32, reset_subpath: bool) {
        let pt = (x + self.origin_x as f32, y + self.origin_y as f32);
        if reset_subpath || self.subpath_start.is_none() {
            self.subpath_start = Some(pt);
        }
        self.path.push(pt);
    }

    fn push_path_op(&mut self, is_stroke: bool) {
        let clip = RectU32 { x: self.origin_x, y: self.origin_y, w: self.width, h: self.height };
        if is_stroke {
            raster_stroke_poly(
                &mut self.cmds, &self.path, false, self.line_width, self.stroke_style, clip,
            );
        } else {
            raster_fill_poly(&mut self.cmds, &self.path, self.fill_style, clip);
        }
    }
}

fn arc_points_25(
    ox: f32,
    oy: f32,
    cx: f32,
    cy: f32,
    r: f32,
    start_angle: f32,
    span: f32,
    pts: &mut [(f32, f32); 25],
) {
    let d_ang = span * (1.0f32 / 24.0);
    let (dc, ds) = (d_ang.cos(), d_ang.sin());
    let (mut vx, mut vy) = (r * start_angle.cos(), r * start_angle.sin());
    for slot in pts.iter_mut() {
        *slot = (ox + cx + vx, oy + cy + vy);
        let nx = vx * dc - vy * ds;
        let ny = vx * ds + vy * dc;
        vx = nx;
        vy = ny;
    }
}
