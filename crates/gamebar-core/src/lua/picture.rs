//! What `image` and `sprite` draw: a file of the skin's package, or one frame of several.
//!
//! The frames of a sprite share a canvas as wide and as high as the largest of them, so that it
//! keeps its size and its place whichever it shows.

use super::element::{Context, Kind, Prop, Source, number};
use super::images::Images;
use super::package::problem;
use crate::layout::Claim;
use crate::metrics::value::MetricValue;
use crate::raster::tile::{Job, Size, fit, frame_size};

use mlua::Value;

/// The most frames of one sprite.
const FRAMES: usize = 256;

/// The files of a sprite's frames.
#[derive(Clone, Debug)]
enum Frames {
    Listed(Vec<String>),
    Named(Vec<(String, String)>),
}

/// The properties of an `image` or a `sprite`.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    src: Option<String>,
    columns: Option<usize>,
    rows: Option<usize>,
    frames: Option<Frames>,
    frame: Option<Source>,
}

/// Which frame it is, from 0.
enum Frame {
    At(usize),
    /// There is none by this name.
    Unknown(String),
}

fn path(prop: &Prop) -> Result<String, String> {
    let path = prop.text("a path")?;
    match problem(&path) {
        Some(why) => Err(why),
        None => Ok(path),
    }
}

/// How many columns or rows of frames there are.
fn count(prop: &Prop) -> Result<usize, String> {
    let what = format!("a whole number from 1 to {FRAMES}");
    let n = prop.number_in(&what, 1.0..=FRAMES as f64)?;
    match n.fract() == 0.0 {
        true => Ok(n as usize),
        false => Err(prop.is_not(&what)),
    }
}

fn frames(prop: &Prop) -> Result<Frames, String> {
    let what = "a list of paths, or a table of names with a path each";
    let entries = prop.entries(what)?;
    if entries.is_empty() {
        return Err("there are none".into());
    }
    if entries.len() > FRAMES {
        return Err(format!("there are more than {FRAMES}"));
    }
    if entries.iter().all(|(key, _)| number(key).is_some()) {
        let paths = prop.list(what)?.into_iter().map(path);
        return Ok(Frames::Listed(paths.collect::<Result<_, _>>()?));
    }
    let mut named = Vec::with_capacity(entries.len());
    for (key, prop) in entries {
        let Value::String(name) = key else {
            return Err("some have a name and some a number".into());
        };
        let name = name.to_string_lossy();
        named.push((
            name.clone(),
            path(prop).map_err(|e| format!("{name}: {e}"))?,
        ));
    }
    Ok(Frames::Named(named))
}

impl Picture {
    pub fn set(&mut self, name: &str, prop: &Prop) -> Result<(), String> {
        match name {
            "src" => self.src = Some(path(prop)?),
            "columns" => self.columns = Some(count(prop)?),
            "rows" => self.rows = Some(count(prop)?),
            "frames" => self.frames = Some(frames(prop)?),
            "frame" => self.frame = Some(prop.source()?),
            _ => unreachable!("an image has no property {name}"),
        }
        Ok(())
    }

    /// Whether its properties go together.
    pub fn check(&self, kind: Kind) -> Result<(), String> {
        let has_sheet = self.columns.is_some() || self.rows.is_some();
        match kind {
            Kind::Image if self.src.is_none() => Err("it needs a src".into()),
            Kind::Sprite => match (&self.src, &self.frames) {
                (Some(_), Some(_)) => Err("it has a src or frames, not both".into()),
                (None, None) => Err("it needs frames, or a src with columns and rows".into()),
                (None, Some(_)) if has_sheet => Err("only a src has columns and rows".into()),
                (Some(_), None) if !has_sheet => Err("its src needs columns or rows".into()),
                _ if self.sheet().is_some_and(|(x, y)| x * y > FRAMES) => {
                    Err(format!("there are more than {FRAMES} frames"))
                }
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }

    pub fn source(&self) -> Option<&Source> {
        self.frame.as_ref()
    }

    /// The columns and rows of frames in its file.
    fn sheet(&self) -> Option<Size> {
        let has_sheet = self.columns.is_some() || self.rows.is_some();
        has_sheet.then(|| (self.columns.unwrap_or(1), self.rows.unwrap_or(1)))
    }

    /// The pixels that all of its frames fit in; None when none of them can be drawn.
    fn canvas(&self, images: &Images) -> Option<Size> {
        let canvas = if let Some(src) = &self.src {
            let size = images.size(src)?;
            self.sheet().map_or(size, |sheet| frame_size(size, sheet))
        } else {
            let paths: Vec<&String> = match self.frames.as_ref()? {
                Frames::Listed(paths) => paths.iter().collect(),
                Frames::Named(named) => named.iter().map(|(_, path)| path).collect(),
            };
            let sizes = paths.into_iter().filter_map(|path| images.size(path));
            sizes.reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))?
        };
        (canvas.0 > 0 && canvas.1 > 0).then_some(canvas)
    }

    /// The room it needs along `axis`: its height when it is `width` cells wide, its width when it
    /// may be `most` rows high.
    pub fn claim(&self, axis: usize, width: usize, most: usize, images: &Images) -> Claim {
        let Some(canvas) = self.canvas(images) else {
            return Claim::default();
        };
        let nat = match axis {
            0 => fit(canvas, (usize::MAX, most)).0,
            _ => fit(canvas, (width, most)).1,
        };
        Claim {
            min: 1,
            nat,
            max: nat,
            grow: 0.0,
        }
    }

    /// The frame it shows; None while the metric that chooses it is absent.
    fn shown(&self, context: &Context) -> Option<Frame> {
        let source = self.frame.as_ref()?;
        let name = match source {
            Source::Text(text) => Some(text.to_string()),
            Source::Number(_) => None,
            _ => match source.live(context)?.as_ref() {
                MetricValue::Text { text, .. } | MetricValue::Enum(text) => Some(text.clone()),
                _ => None,
            },
        };
        if let Some(name) = name {
            let at = match &self.frames {
                Some(Frames::Named(named)) => named.iter().position(|(n, _)| *n == name),
                _ => None,
            };
            return Some(at.map_or(Frame::Unknown(format!("{name:?}")), Frame::At));
        }
        let n = source.number(context)?.floor();
        let count = match &self.frames {
            Some(Frames::Listed(paths)) => paths.len(),
            Some(Frames::Named(_)) => 0,
            None => self.sheet().map_or(0, |(columns, rows)| columns * rows),
        };
        Some(match (1.0..=count as f64).contains(&n) {
            true => Frame::At(n as usize - 1),
            false => Frame::Unknown(n.to_string()),
        })
    }

    /// The tile it draws in `room`; None when there is nothing to draw. Fails when there is no such
    /// frame.
    pub fn job(&self, kind: Kind, room: Size, context: &Context) -> Result<Option<Job>, String> {
        let at = match kind {
            Kind::Image => 0,
            _ => match self.shown(context) {
                Some(Frame::At(at)) => at,
                Some(Frame::Unknown(name)) => return Err(format!("there is no frame {name}")),
                None => return Ok(None),
            },
        };
        let path = match &self.frames {
            Some(Frames::Listed(paths)) => paths.get(at),
            Some(Frames::Named(named)) => named.get(at).map(|(_, path)| path),
            None => self.src.as_ref(),
        };
        let images = &context.images;
        // One that cannot be drawn was told of when its size was read.
        let path = path.filter(|path| images.size(path).is_some());
        Ok(path.zip(self.canvas(images)).map(|(path, canvas)| Job {
            path: path.clone(),
            sheet: self.sheet().map(|sheet| (sheet, at)),
            canvas,
            cells: fit(canvas, room),
        }))
    }
}
