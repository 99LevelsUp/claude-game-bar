//! The `sprite` visual: a picture. In 3.0.0 its source is a folder of frames, the frame chosen each
//! render by the node's script (the mugshot); without a frame from the script the default frame is
//! drawn, and without that a blank. A picture computed by a draw script is not available in this
//! version.
//!
//! Every frame is drawn on one canvas, the size of the folder's largest frame, so frames of
//! different sizes keep one scale and one place. The sprite is as wide as that canvas drawn at its
//! rows, and fixed: it neither shrinks nor grows. At more rows than its width allows, the frame is
//! drawn at the most rows that fit and centred in the rest.

use super::Leaf;
use crate::host::Host;
use crate::js::{Obj, Value};
use crate::nodes::paint::{Rgb, bg_esc, block, count, rgb_of};
use crate::nodes::schema::{Schema, param};
use crate::nodes::{AssetResolver, FitEnv, Size};
use crate::raster::asset_raster::{
    Background, Canvas, frame_canvas, image_size, raster_line, rasterize,
};
use crate::raster::glyph_render::face_size;
use crate::raster::glyphs::{STEPS, step_index};
use crate::skin::resolve::RNode;

const DEFAULT_ROWS: f64 = 4.0;

pub fn params() -> Schema {
    vec![
        (
            "frames",
            param("asset", Value::str(""), "The folder of frame images"),
        ),
        (
            "default_frame",
            param(
                "asset",
                Value::str(""),
                "The image drawn when no frame comes from the script",
            ),
        ),
        (
            "glyphs",
            param(
                "text",
                Value::str("octant"),
                "The richest glyph step the frames are drawn with; the terminal can only lower it",
            )
            .allowed(&STEPS),
        ),
    ]
}

fn lower_step(own: &str, terminal: &str) -> String {
    if step_index(terminal) < 0 {
        return own.to_string();
    }
    if step_index(own) <= step_index(terminal) {
        own.to_string()
    } else {
        terminal.to_string()
    }
}

/// The file a reference names through the asset resolver, or None.
fn file_of(
    reference: &Value,
    host: &mut dyn Host,
    assets: &mut Option<&mut dyn AssetResolver>,
) -> Option<String> {
    let r = reference.as_str().filter(|r| !r.is_empty())?;
    assets.as_deref_mut()?.resolve(host, r)
}

/// A frame name a script returns is a plain file name in the frames folder: no folder part, no
/// separator of any system, not "." or "..".
fn plain_name(host: &dyn Host, name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['\\', '/'])
        && host.paths().basename(name) == name
}

/// The canvas every frame is drawn on, in pixels; None when no frame can be found.
fn canvas_of(
    p: &Obj,
    host: &mut dyn Host,
    assets: &mut Option<&mut dyn AssetResolver>,
) -> Option<Canvas> {
    if let Some(dir) = file_of(p.at("frames"), host, assets)
        && let Some(c) = frame_canvas(host, &dir)
    {
        return Some(c);
    }
    let file = file_of(p.at("default_frame"), host, assets)?;
    image_size(host, &file)
}

/// The most rows, up to `height`, at which the canvas is drawn no wider than `width` columns.
fn rows_within(canvas: Canvas, width: f64, height: f64) -> f64 {
    let mut r = height;
    while r > 1.0 {
        if face_size(canvas.width, canvas.height, r as i64).cols as f64 <= width {
            return r;
        }
        r -= 1.0;
    }
    1.0
}

pub fn size(r: &RNode, env: &mut FitEnv) -> Size {
    let rows = match r.p.at("rows") {
        Value::Undefined | Value::Null => DEFAULT_ROWS,
        v => v.to_number(),
    };
    let canvas = canvas_of(&r.p, env.host, &mut env.assets);
    let w = match canvas {
        Some(c) => face_size(c.width, c.height, rows as i64).cols as f64,
        None => rows * 2.0,
    };
    Size::new(w, w, w, rows, rows)
}

#[allow(clippy::too_many_arguments)]
fn draw_image(
    file: Option<&str>,
    p: &Obj,
    width: f64,
    height: f64,
    step: &str,
    host: &mut dyn Host,
    surface: Rgb,
    canvas: Option<Canvas>,
) -> Option<Vec<String>> {
    let file = file?;
    let bg = p.at("background");
    let bg_spec = if bg.as_str() == Some("term-bg") {
        Background::TermBg
    } else {
        Background::Rgb(rgb_of(bg).unwrap_or(surface))
    };
    let drawn = match canvas {
        Some(c) => rows_within(c, width, height),
        None => height,
    };
    let background = match bg_spec {
        Background::Rgb(c) => c,
        Background::TermBg => [0.0, 0.0, 0.0],
    };
    let glyphs = p.at("glyphs").to_js_string();
    let rows = rasterize(
        host,
        file,
        drawn as i64,
        &lower_step(&glyphs, step),
        background,
        canvas,
    )?;
    let top = ((height - rows.len() as f64) / 2.0).floor();
    let restore = bg_esc(surface);
    Some(
        (0..count(height))
            .map(|r| {
                let at = r as f64 - top;
                let cells = if at >= 0.0 && (at as usize) < rows.len() {
                    rows[at as usize].as_slice()
                } else {
                    &[]
                };
                raster_line(cells, width as i64, bg_spec) + &restore
            })
            .collect(),
    )
}

pub fn draw(l: Leaf) -> Vec<String> {
    let p = l.params;
    let ctx = l.ctx;
    let name = match l.script.get("frame") {
        v if v.truthy() => v.to_js_string(),
        _ => String::new(),
    };
    let dir = if plain_name(ctx.host, &name) {
        file_of(p.at("frames"), ctx.host, &mut ctx.assets)
    } else {
        None
    };
    let frame = dir.as_ref().map(|_| {
        if ctx.host.paths().extname(&name).is_empty() {
            format!("{name}.png")
        } else {
            name.clone()
        }
    });
    let canvas = canvas_of(p, ctx.host, &mut ctx.assets);
    let step = ctx.step.clone();
    let frame_file = match (&dir, &frame) {
        (Some(d), Some(f)) => Some(ctx.host.paths().join(&[d, f])),
        _ => None,
    };
    let frames_ref = format!(
        "{}/{}",
        p.at("frames").to_js_string(),
        frame.clone().unwrap_or_else(|| "null".into())
    );
    let image = |file: Option<String>, reference: String, ctx: &mut crate::nodes::RenderCtx| {
        let lines = draw_image(
            file.as_deref(),
            p,
            l.width,
            l.height,
            &step,
            ctx.host,
            l.surface,
            canvas,
        );
        // A file that should have drawn and did not is reported by the reference it came from: a
        // frame the script named that the folder lacks, or a file that is no picture.
        if lines.is_none()
            && let Some(f) = &file
        {
            let cause = if ctx.host.exists(f) {
                "asset-unreadable"
            } else {
                "asset-not-found"
            };
            if let Some(assets) = ctx.assets.as_deref_mut() {
                assets.report(cause, &reference);
            }
        }
        lines
    };
    if let Some(lines) = image(frame_file, frames_ref, ctx) {
        return lines;
    }
    let default_file = file_of(p.at("default_frame"), ctx.host, &mut ctx.assets);
    if let Some(lines) = image(default_file, p.at("default_frame").to_js_string(), ctx) {
        return lines;
    }
    block(Vec::new(), l.width, l.height)
}
