//! The images of a skin: how large they are, and what of them is scaled to cells.
//!
//! No element subscribes to anything. Each time a surface is painted it says which tiles it lacks,
//! and that list replaces the one before, so what nobody shows any more is not converted. One tile
//! is converted at a time, drawn by lot: an image that changes its size with every frame does not
//! keep the others waiting. Until its tile is there, an element draws the last one it had.
//!
//! The tiles that a surface wants and those that it had have a limit each. What does not fit into the
//! first is not converted, so an element that waits is never held up by what the others drew before.
//! The number of what waits and of what failed needs no limit of its own: all that a surface can show
//! has room there, for a smaller limit would have to leave out something, maybe the same each time.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::error::{Notices, shortened};
use super::package::{Package, reason};
use super::scheduler::Surface;
use super::tree::ELEMENTS;
use crate::raster::decode::{HEADER, header};
use crate::raster::tile::{Job, Size, Tile};

/// The most failures that are known: all that can be shown at one time.
const FAILED: usize = ELEMENTS * Surface::ALL.len();
/// The most files whose size is known: more than a package that is downloaded can have.
const SIZES: usize = 4096;
/// The bytes of all tiles together above which those go that no element draws.
const KEPT: usize = 1 << 20;
/// The most bytes of the tiles that one surface wants, and of those that its elements draw in place
/// of them.
const DRAWN: usize = 4 << 20;

/// The number of the next job, unlike that of any other in the process.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A tile that an element does not draw yet.
struct Asked {
    surface: Surface,
    job: Job,
}

struct Running {
    number: u64,
    job: Job,
    /// Whether the file was written since it was started.
    is_stale: bool,
}

struct Kept {
    tile: Rc<Tile>,
    /// When it was last drawn, counted in drawings.
    used: u64,
}

#[derive(Default)]
struct State {
    /// Or why it is no image to draw.
    sizes: HashMap<String, Result<Size, String>>,
    tiles: HashMap<Job, Kept>,
    /// What the elements of each surface drew last, by their numbers.
    shown: BTreeMap<Surface, HashMap<u64, Rc<Tile>>>,
    drawings: u64,
    /// Those of a surface stand together.
    asked: Vec<Asked>,
    running: Option<Running>,
    /// What the next lot is drawn from.
    lot: u64,
    /// The files of which something cannot be drawn, at any size.
    failed: HashMap<String, Failed>,
    /// Whether sizes were let go of, so that one may be in use that is not known.
    has_let_go: bool,
    /// Whether a file was written whose size may be in use.
    is_resized: bool,
    notices: Notices,
}

struct Failed {
    why: String,
    /// The frames, or None for the whole image.
    parts: HashSet<Option<(Size, usize)>>,
}

/// Whether no element draws `tile`.
fn is_free(tile: &Rc<Tile>) -> bool {
    Rc::strong_count(tile) == 1
}

/// The images of one skin.
#[derive(Default)]
pub struct Images {
    package: Option<Rc<dyn Package>>,
    state: RefCell<State>,
}

impl fmt::Debug for Images {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Images")
    }
}

impl Images {
    pub fn new(package: Rc<dyn Package>) -> Images {
        Images {
            package: Some(package),
            state: RefCell::default(),
        }
    }

    /// The width and the height of the image at `path` in pixels; None, which is told once, when it
    /// cannot be drawn.
    pub fn size(&self, path: &str) -> Option<Size> {
        let state = &mut *self.state.borrow_mut();
        if let Some(size) = state.sizes.get(path) {
            return size.as_ref().ok().copied();
        }
        let head = self.package.as_ref()?.head(path, HEADER);
        let size = match head.map_err(reason).and_then(|head| header(&head)) {
            Ok(header) => Ok((header.width, header.height)),
            Err(why) => {
                state.notices.tell(&format!("{path}: {why}"));
                Err(shortened(&why).to_owned())
            }
        };
        let known = size.as_ref().ok().copied();
        if state.sizes.len() >= SIZES {
            state.sizes.clear();
            state.has_let_go = true;
        }
        state.sizes.insert(path.into(), size);
        known
    }

    /// The files that cannot be drawn, each with the reason.
    pub fn failures(&self) -> Vec<String> {
        let state = self.state.borrow();
        let sizes = state.sizes.iter();
        let unread = sizes.filter_map(|(path, size)| Some((path, size.as_ref().err()?)));
        let undrawn = state
            .failed
            .iter()
            .map(|(path, failed)| (path, &failed.why));
        let all: BTreeMap<_, _> = undrawn.chain(unread).collect();
        let all = all.into_iter().map(|(path, why)| format!("{path} ({why})"));
        all.collect()
    }

    /// Notes what the elements on `surface` show now, each with its number, starts what is missing
    /// and returns the tile that each of them draws.
    pub fn show(&self, surface: Surface, shows: &[Option<(u64, Job)>]) -> Vec<Option<Rc<Tile>>> {
        let state = &mut *self.state.borrow_mut();
        state.drawings += 1;
        let wanted = state.choose(surface, shows);
        self.start_next(state);
        let tiles = state.draw(surface, shows, &wanted);
        state.shrink();
        tiles
    }

    /// Forgets the surfaces that `is_there` does not know.
    pub fn keep_surfaces(&self, is_there: impl Fn(Surface) -> bool) {
        let state = &mut *self.state.borrow_mut();
        state.asked.retain(|asked| is_there(asked.surface));
        let count = state.shown.len();
        state.shown.retain(|surface, _| is_there(*surface));
        if state.shown.len() < count {
            state.shrink();
        }
    }

    /// Takes in what is finished, and returns the surfaces that lacked it.
    pub fn collect(&self) -> Vec<Surface> {
        let Some(package) = &self.package else {
            return Vec::new();
        };
        let state = &mut *self.state.borrow_mut();
        let mut surfaces = Vec::new();
        for (number, result) in package.finished() {
            // One that the scripts asked for before they were started anew is nobody's.
            let Some(running) = state.running.take_if(|r| r.number == number) else {
                continue;
            };
            if result.is_err() {
                // It cannot be drawn at any size, and one that does not even ask for it may still
                // draw what it had.
                surfaces.extend(state.shown.keys());
            } else {
                let asked = state.asked.iter().filter(|a| a.job == running.job);
                surfaces.extend(asked.map(|asked| asked.surface));
            }
            if !running.is_stale {
                state.take(running.job, result);
            }
        }
        // Those will be painted, and say then what they lack by now.
        if surfaces.is_empty() {
            self.start_next(state);
        }
        surfaces
    }

    fn start_next(&self, state: &mut State) {
        let Some(package) = &self.package else {
            return;
        };
        while state.running.is_none() {
            let Some(job) = state.next() else {
                return;
            };
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            match package.start(number, &job) {
                Some(result) => state.take(job, result),
                None => {
                    state.running = Some(Running {
                        number,
                        job,
                        is_stale: false,
                    });
                }
            }
        }
    }

    /// A script made something else of the file at `path`. Returns whether an element may have
    /// another size now.
    pub fn note_written(&self, path: &str) -> bool {
        let state = &mut *self.state.borrow_mut();
        // A system may not tell large letters from small ones.
        let lower = path.to_lowercase();
        let is_it = |other: &str| other == path || other.to_lowercase() == lower;
        let count = state.sizes.len();
        state.sizes.retain(|other, _| !is_it(other));
        let is_resized = state.sizes.len() < count || state.has_let_go;
        state.is_resized |= is_resized;
        state.failed.retain(|other, _| !is_it(other));
        if let Some(running) = &mut state.running {
            running.is_stale |= is_it(&running.job.path);
        }
        state.tiles.retain(|job, _| !is_it(&job.path));
        is_resized
    }

    /// Whether a file was written since this was last asked whose image an element may show.
    pub fn take_resized(&self) -> bool {
        std::mem::take(&mut self.state.borrow_mut().is_resized)
    }

    pub fn is_resized(&self) -> bool {
        self.state.borrow().is_resized
    }

    /// Says once what is wrong with an image.
    pub fn tell(&self, notice: &str) {
        self.state.borrow_mut().notices.tell(notice);
    }

    /// What the user should know, each once.
    pub fn take_notices(&self) -> Vec<String> {
        self.state.borrow_mut().notices.take()
    }
}

impl State {
    fn has_failed(&self, job: &Job) -> bool {
        let failed = self.failed.get(&job.path);
        failed.is_some_and(|failed| failed.parts.contains(&job.sheet))
    }

    /// Asks for what is missing of `shows`, and returns those there is room for.
    fn choose<'a>(
        &mut self,
        surface: Surface,
        shows: &'a [Option<(u64, Job)>],
    ) -> HashSet<&'a Job> {
        self.asked.retain(|asked| asked.surface != surface);
        let (mut wanted, mut left_out) = (HashSet::new(), HashSet::new());
        let mut room = DRAWN;
        for (_, job) in shows.iter().flatten() {
            if wanted.contains(job) || left_out.contains(job) || self.has_failed(job) {
                continue;
            }
            let Some(rest) = room.checked_sub(Tile::bytes_of(job.cells)) else {
                left_out.insert(job);
                continue;
            };
            room = rest;
            wanted.insert(job);
            // One that is there and free must not go before it is drawn.
            if self.tiles.get(job).is_none_or(|kept| is_free(&kept.tile)) {
                let job = job.clone();
                self.asked.push(Asked { surface, job });
            }
        }
        self.asked.sort_by_key(|asked| asked.surface);
        if !left_out.is_empty() {
            self.notices.tell(&format!(
                "its images take more than {} MiB, so not all of them are drawn",
                DRAWN >> 20
            ));
        }
        wanted
    }

    /// The tile that each of `shows` draws: its own when that is `wanted` and there, else the one
    /// that the element drew last.
    fn draw(
        &mut self,
        surface: Surface,
        shows: &[Option<(u64, Job)>],
        wanted: &HashSet<&Job>,
    ) -> Vec<Option<Rc<Tile>>> {
        let mut last = self.shown.remove(&surface).unwrap_or_default();
        let mut own = |job: &Job| {
            let kept = self.tiles.get_mut(job).filter(|_| wanted.contains(job))?;
            kept.used = self.drawings;
            Some(kept.tile.clone())
        };
        let tiles = shows.iter().map(|show| own(&show.as_ref()?.1));
        let mut tiles: Vec<_> = tiles.collect();
        let mut drawn: HashSet<_> = tiles.iter().flatten().map(Rc::as_ptr).collect();
        let mut room = DRAWN;
        let mut shown = HashMap::new();
        for (tile, show) in tiles.iter_mut().zip(shows) {
            let Some((number, job)) = show else {
                continue;
            };
            if tile.is_none() && !self.has_failed(job) {
                *tile = last.remove(number).filter(|tile| {
                    let is_new = !drawn.contains(&Rc::as_ptr(tile));
                    let Some(rest) = room.checked_sub(if is_new { tile.bytes() } else { 0 }) else {
                        return false;
                    };
                    room = rest;
                    drawn.insert(Rc::as_ptr(tile));
                    true
                });
            }
            shown.extend(tile.clone().map(|tile| (*number, tile)));
        }
        self.shown.insert(surface, shown);
        tiles
    }

    /// One of the tiles that are missing, by lot. The list may be another one each time, so with any
    /// order there would be a skin in which some image never has its turn.
    fn next(&mut self) -> Option<Job> {
        let missing = self.asked.iter().map(|asked| &asked.job);
        let missing = missing.filter(|j| !self.tiles.contains_key(j) && !self.has_failed(j));
        let missing: Vec<_> = missing.collect();
        let at = (self.lot >> 33) as usize % missing.len().max(1);
        let job = (*missing.get(at)?).clone();
        // The numbers of a usual linear congruential generator.
        self.lot = self.lot.wrapping_mul(6_364_136_223_846_793_005);
        self.lot = self.lot.wrapping_add(1_442_695_040_888_963_407);
        Some(job)
    }

    /// The bytes of all tiles, each counted once.
    fn bytes(&self) -> usize {
        let shown = self.shown.values().flat_map(HashMap::values);
        let kept = self.tiles.values().map(|kept| &kept.tile);
        let mut counted = HashSet::new();
        let all = kept.chain(shown);
        let all = all.filter(|tile| counted.insert(Rc::as_ptr(tile)));
        all.map(|tile| tile.bytes()).sum()
    }

    fn take(&mut self, job: Job, result: Result<Tile, String>) {
        match result {
            Ok(tile) => {
                let kept = Kept {
                    tile: Rc::new(tile),
                    used: self.drawings,
                };
                self.tiles.insert(job, kept);
                self.shrink();
            }
            Err(why) => {
                self.notices.tell(&format!("{}: {why}", job.path));
                let count: usize = self.failed.values().map(|f| f.parts.len()).sum();
                if count >= FAILED {
                    // What is still shown fails once more, and all of it has room then.
                    self.failed.clear();
                }
                let failed = self.failed.entry(job.path).or_insert_with(|| Failed {
                    why: shortened(&why).to_owned(),
                    parts: HashSet::new(),
                });
                failed.parts.insert(job.sheet);
            }
        }
    }

    /// Lets go of what nobody draws, the longest unused first, when it is too much.
    fn shrink(&mut self) {
        let mut bytes = self.bytes();
        if bytes <= KEPT {
            return;
        }
        let asked: HashSet<&Job> = self.asked.iter().map(|asked| &asked.job).collect();
        let free = self.tiles.iter();
        let free = free.filter(|(job, kept)| is_free(&kept.tile) && !asked.contains(job));
        let mut free: Vec<_> = free.map(|(job, kept)| (kept.used, job.clone())).collect();
        free.sort_by_key(|(used, _)| *used);
        for (_, job) in free {
            if bytes <= KEPT {
                break;
            }
            bytes -= self.tiles.remove(&job).map_or(0, |kept| kept.tile.bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::error::MESSAGES;
    use super::super::package::Done;
    use super::super::scheduler::Frame;
    use super::super::{Change, ENTRY, Script, StepClock, Vars};
    use super::*;
    use crate::cells::Cells;
    use crate::glyph_sets::GlyphSets;
    use crate::host::FsError;
    use crate::raster::decode::tests::picture;
    use crate::raster::tile::convert;
    use crate::text::{JoinedEmoji, strip_ansi};

    /// A package whose jobs are done when the test says so.
    #[derive(Default)]
    struct Slow {
        files: RefCell<HashMap<String, Vec<u8>>>,
        /// With what the file holds then.
        started: RefCell<Vec<(u64, Job, Vec<u8>)>>,
        finished: RefCell<Vec<Done>>,
        heads: RefCell<Vec<String>>,
    }

    impl Slow {
        fn with(names: &[(&str, Size)]) -> Rc<Slow> {
            let slow = Slow::default();
            for (name, (width, height)) in names {
                slow.put(name, *width, *height);
            }
            Rc::new(slow)
        }

        fn put(&self, name: &str, width: usize, height: usize) {
            let file = picture(width, height, |_, _| [200, 0, 0, 255]);
            self.files.borrow_mut().insert(name.into(), file);
        }

        /// The jobs that run: the file and the cells.
        fn started(&self) -> Vec<(String, Size)> {
            let all = self.started.borrow();
            let of = |job: &Job| (job.path.clone(), job.cells);
            all.iter().map(|(_, job, _)| of(job)).collect()
        }

        /// Does the one job that runs.
        fn finish(&self) {
            let (number, job, bytes) = self.started.borrow_mut().pop().expect("a job runs");
            assert!(self.started.borrow().is_empty(), "one at a time");
            let tile = convert(&bytes, &job);
            self.finished.borrow_mut().push((number, tile));
        }
    }

    impl Package for Slow {
        fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, FsError> {
            let files = self.files.borrow();
            files.get(path).cloned().ok_or(FsError::NotFound)
        }

        fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FsError> {
            self.files.borrow_mut().insert(path.into(), bytes.into());
            Ok(())
        }

        fn head(&self, path: &str, most: usize) -> Result<Vec<u8>, FsError> {
            self.heads.borrow_mut().push(path.into());
            let bytes = self.read(path, most)?;
            Ok(bytes[..most.min(bytes.len())].into())
        }

        fn start(&self, number: u64, job: &Job) -> Option<Result<Tile, String>> {
            let bytes = self.files.borrow()[&job.path].clone();
            self.started.borrow_mut().push((number, job.clone(), bytes));
            None
        }

        fn finished(&self) -> Vec<Done> {
            self.finished.take()
        }
    }

    fn job(path: &str, cells: Size) -> Job {
        Job {
            path: path.into(),
            sheet: None,
            canvas: (64, 128),
            cells,
        }
    }

    /// A surface with elements that ask for images.
    struct Wall {
        slow: Rc<Slow>,
        images: Images,
        drawn: Vec<Option<Rc<Tile>>>,
    }

    /// What elements with the numbers from 0 show.
    fn shows(jobs: &[Job]) -> Vec<Option<(u64, Job)>> {
        (0..).zip(jobs.iter().cloned()).map(Some).collect()
    }

    fn has_failed(images: &Images, job: &Job) -> bool {
        images.state.borrow().has_failed(job)
    }

    /// Whether there is a tile for `job`.
    fn has(images: &Images, job: &Job) -> bool {
        images.state.borrow().tiles.contains_key(job)
    }

    impl Wall {
        fn new() -> Wall {
            let names: Vec<String> = (0..9).map(|n| n.to_string()).collect();
            let names: Vec<_> = names.iter().map(|n| (n.as_str(), (64, 128))).collect();
            let slow = Slow::with(&names);
            Wall {
                images: Images::new(slow.clone()),
                slow,
                drawn: Vec::new(),
            }
        }

        fn paint(&mut self, jobs: &[Job]) {
            self.drawn.clear();
            self.drawn = self.images.show(Surface::Under, &shows(jobs));
        }

        /// Paints until nothing is converted any more.
        fn settle(&mut self, jobs: &[Job]) {
            self.paint(jobs);
            while self.running().is_some() {
                self.finish();
                self.paint(jobs);
            }
        }

        /// The files whose images are drawn, "-" for none.
        fn files(&self, jobs: &[Job]) -> String {
            let state = self.images.state.borrow();
            let name = |tile: &Option<Rc<Tile>>| {
                let is_it = |job: &&Job| {
                    let kept = state.tiles.get(job).map(|kept| &kept.tile);
                    kept.zip(tile.as_ref())
                        .is_some_and(|(a, b)| Rc::ptr_eq(a, b))
                };
                jobs.iter()
                    .find(is_it)
                    .map_or("-", |job| &job.path)
                    .to_owned()
            };
            self.drawn.iter().map(name).collect()
        }

        fn running(&self) -> Option<(String, Size)> {
            let running = self.slow.started();
            assert!(running.len() <= 1, "one at a time");
            running.into_iter().next()
        }

        fn finish(&self) -> Vec<Surface> {
            self.slow.finish();
            self.images.collect()
        }
    }

    #[test]
    fn one_that_never_settles_keeps_nobody_waiting() {
        // Two that are different each time, of which the second may be ahead of the first by one.
        let apart = |n| [job("0", (n, 1)), job("1", (n, 2)), job("2", (1, 1))];
        let ahead = |n| [job("0", (n, 1)), job("0", (n + 1, 1)), job("2", (1, 1))];
        for jobs in [apart, ahead] {
            for is_last in [false, true] {
                let mut wall = Wall::new();
                let mut order = Vec::new();
                for n in 1..=40 {
                    let mut now = jobs(n);
                    if is_last {
                        now.rotate_right(1);
                    }
                    // They go on before what was done is taken in.
                    if wall.running().is_some() {
                        wall.slow.finish();
                    }
                    wall.paint(&now);
                    wall.images.collect();
                    wall.paint(&now);
                    order.extend(wall.running().map(|(name, _)| name));
                }
                let count = |name: &str| order.iter().filter(|n| *n == name).count();
                assert_eq!(count("2"), 1, "{order:?}");
                assert!(!order[20..].contains(&"2".to_owned()), "{order:?}");
                assert!(count("0") >= 10, "{order:?}");
                let still = if is_last { 0 } else { 2 };
                assert_eq!(wall.drawn[still].as_ref().unwrap().size(), (1, 1));
            }
        }
    }

    #[test]
    fn elements_share_a_tile_and_what_nobody_shows_is_not_converted() {
        let mut wall = Wall::new();
        wall.paint(&[job("0", (2, 2)), job("1", (2, 2)), job("0", (2, 2))]);
        assert_eq!(wall.running(), Some(("0".into(), (2, 2))));
        // By now they show something else.
        wall.paint(&[job("2", (2, 2)), job("2", (2, 2)), job("2", (2, 2))]);
        assert!(wall.finish().is_empty(), "nobody waits for it");
        assert_eq!(wall.running(), Some(("2".into(), (2, 2))));
        wall.finish();
        wall.paint(&[job("2", (2, 2)), job("2", (2, 2)), job("0", (2, 2))]);
        assert_eq!(wall.running(), None);
        let [Some(a), Some(b), Some(late)] = &wall.drawn[..] else {
            panic!("all are drawn");
        };
        assert!(Rc::ptr_eq(a, b) && !Rc::ptr_eq(a, late));
        // Another surface that is gone waits for nothing.
        let lacks = job("3", (1, 1));
        let ask = |surface| {
            wall.images
                .show(surface, &shows(std::slice::from_ref(&lacks)))
        };
        ask(Surface::Pane);
        wall.slow.finish();
        ask(Surface::Above);
        wall.images
            .keep_surfaces(|surface| surface == Surface::Above);
        assert_eq!(wall.images.collect(), [Surface::Above]);
    }

    #[test]
    fn an_answer_to_another_question_is_dropped() {
        let mut wall = Wall::new();
        wall.paint(&[job("0", (1, 1))]);
        let tile = convert(&wall.slow.files.borrow()["1"], &job("1", (3, 3)));
        wall.slow.finished.borrow_mut().push((u64::MAX, tile));
        assert!(wall.images.collect().is_empty());
        assert_eq!(wall.running(), Some(("0".into(), (1, 1))));
        // The scripts are started anew: its number is not known there.
        let again = Images::new(wall.slow.clone());
        wall.slow.finish();
        let lacks = job("0", (1, 1));
        again.show(Surface::Under, &shows(std::slice::from_ref(&lacks)));
        assert!(again.collect().is_empty());
        assert!(!has(&again, &lacks));
        assert_eq!(wall.slow.started().len(), 1);
        wall.slow.finish();
        assert_eq!(again.collect(), [Surface::Under]);
        assert!(has(&again, &lacks));
    }

    fn kept(images: &Images) -> usize {
        images.state.borrow().bytes()
    }

    #[test]
    fn tiles_that_nobody_draws_go_the_longest_unused_first() {
        let mut wall = Wall::new();
        // A quarter of what is kept each.
        let one = |path: &str| [job(path, (32, 32))];
        for path in ["0", "1", "2", "3"] {
            wall.paint(&one(path));
            wall.finish();
            wall.paint(&one(path));
        }
        assert_eq!(kept(&wall.images), KEPT);
        // The first one was used again since.
        wall.paint(&one("0"));
        wall.paint(&one("2"));
        wall.paint(&one("4"));
        wall.finish();
        assert_eq!(kept(&wall.images), KEPT);
        let is_there = |path| has(&wall.images, &one(path)[0]);
        assert_eq!(
            ["0", "1", "2", "3", "4"].map(is_there),
            [true, false, true, true, true]
        );
        // One as large as all that is kept stays until it was drawn, and the drawn one too.
        wall.paint(&[job("5", (64, 64))]);
        wall.finish();
        assert_eq!(kept(&wall.images), KEPT + KEPT / 4);
        wall.paint(&[job("5", (64, 64))]);
        assert_eq!(wall.drawn[0].as_ref().unwrap().size(), (64, 64));
    }

    const LARGE: Size = (64, 64);

    fn large(paths: &str) -> Vec<Job> {
        paths.chars().map(|c| job(&c.to_string(), LARGE)).collect()
    }

    #[test]
    fn what_a_surface_wants_has_a_limit() {
        let mut wall = Wall::new();
        wall.settle(&large("0123"));
        assert!(wall.images.take_notices().is_empty());
        wall.settle(&large("012345"));
        assert_eq!(wall.files(&large("012345")), "0123--");
        assert!(wall.images.take_notices()[0].contains("more than 4 MiB"));
        assert_eq!(kept(&wall.images), DRAWN);
        // One that is there already, for another surface has it, takes the same room.
        while wall.images.show(Surface::Pane, &shows(&large("4")))[0].is_none() {
            wall.finish();
        }
        wall.paint(&large("01234"));
        assert_eq!(wall.files(&large("01234")), "0123-");
        wall.images
            .keep_surfaces(|surface| surface == Surface::Under);
        // Two elements with one tile take it once, and small ones leave room for the next.
        let mut jobs = large("001234");
        wall.settle(&jobs);
        assert_eq!(wall.files(&jobs), "00123-");
        (jobs[2], jobs[3]) = (job("7", (1, 1)), job("7", (1, 1)));
        wall.settle(&jobs);
        assert_eq!(wall.files(&jobs), "007734");
        assert!(wall.images.take_notices().is_empty(), "it is told once");
    }

    #[test]
    fn what_was_drawn_before_never_holds_up_what_is_wanted() {
        // Each of these pairs is as much as a surface may want.
        for (before, after) in [("0123", "4567"), ("01233", "01255"), ("0123", "0124")] {
            let mut wall = Wall::new();
            wall.settle(&large(before));
            wall.paint(&large(after));
            assert_eq!(wall.files(&large(before)), before, "until there is more");
            wall.settle(&large(after));
            assert_eq!(wall.files(&large(after)), after);
            assert!(wall.images.take_notices().is_empty());
        }
        // One that is left out keeps what it had.
        let mut wall = Wall::new();
        let small = [job("7", (1, 1)), job("8", (1, 1))];
        wall.settle(&[&large("012")[..], &small].concat());
        wall.settle(&large("01234"));
        let all = [&large("01234")[..], &small].concat();
        assert_eq!(wall.files(&all), "01238");
    }

    #[test]
    fn what_was_drawn_before_has_a_limit_too() {
        let mut wall = Wall::new();
        wall.settle(&large("0123"));
        // The first four wait for another one each, while the next four get theirs.
        let small = |n: usize| job("8", (n, 1));
        let waiting = [1, 2, 3, 4].map(small);
        let jobs = [&waiting[..], &large("4567")[..3]].concat();
        wall.paint(&jobs);
        let state = || wall.images.state.borrow();
        assert_eq!(state().shown[&Surface::Under].len(), 4);
        assert_eq!(kept(&wall.images), DRAWN);
        // All eight draw something large now, and want something small.
        let tiles = wall.images.state.borrow().shown[&Surface::Under].clone();
        let more = (4..8).map(|n| {
            (
                n,
                Rc::new(convert(&wall.slow.files.borrow()["4"], &large("4")[0]).unwrap()),
            )
        });
        wall.images
            .state
            .borrow_mut()
            .shown
            .insert(Surface::Under, tiles.into_iter().chain(more).collect());
        let small = Vec::from_iter((1..=8).map(small));
        wall.paint(&small);
        let drawn = wall.drawn.iter().map(Option::is_some);
        assert_eq!(Vec::from_iter(drawn), [[true; 4], [false; 4]].concat());
    }

    #[test]
    fn elements_that_are_not_shown_hold_nothing() {
        let mut wall = Wall::new();
        for n in 0..9 {
            let show = Some((n, large(&n.to_string()).remove(0)));
            for _ in 0..2 {
                wall.images
                    .show(Surface::Under, std::slice::from_ref(&show));
                if wall.running().is_some() {
                    wall.finish();
                }
            }
            assert!(kept(&wall.images) <= 2 * KEPT);
        }
        // They go at once, for there may be nothing else to convert.
        wall.settle(&large("0123"));
        assert_eq!(kept(&wall.images), DRAWN);
        wall.paint(&[]);
        assert_eq!(kept(&wall.images), KEPT);
        wall.settle(&large("0123"));
        wall.drawn.clear();
        wall.images.keep_surfaces(|_| false);
        assert!(wall.images.state.borrow().shown.is_empty());
        assert_eq!(kept(&wall.images), KEPT);
    }

    #[test]
    fn all_that_is_shown_waits_and_nothing_else() {
        let mut wall = Wall::new();
        let jobs = |all: std::ops::Range<usize>| {
            let of = |n| Job {
                sheet: Some(((20, 20), n)),
                ..job("0", (1, 1))
            };
            Vec::from_iter(all.map(of))
        };
        let waiting = |wall: &Wall| wall.images.state.borrow().asked.len();
        wall.paint(&jobs(0..400));
        assert!(wall.images.take_notices().is_empty());
        assert_eq!(waiting(&wall), 400);
        // The list is another one with each painting, and what runs goes on.
        wall.paint(&jobs(100..400));
        assert_eq!(waiting(&wall), 300);
        assert_eq!(wall.slow.started.borrow()[0].1, jobs(0..1)[0]);
        wall.paint(&jobs(100..102));
        assert_eq!(waiting(&wall), 2);
        for surface in Surface::ALL {
            wall.images.show(surface, &shows(&jobs(0..400)));
        }
        assert_eq!(waiting(&wall), 400 * Surface::ALL.len());
    }

    #[test]
    fn a_surface_full_of_broken_images_comes_to_an_end() {
        struct Mostly(Vec<u8>, RefCell<usize>);
        impl Package for Mostly {
            fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, FsError> {
                *self.1.borrow_mut() += 1;
                (path == "good")
                    .then(|| self.0.clone())
                    .ok_or(FsError::NotFound)
            }
        }
        let good = picture(64, 128, |_, _| [200, 0, 0, 255]);
        let package = Rc::new(Mostly(good, RefCell::default()));
        let images = Images::new(package.clone());
        // Of these there were as many as are known.
        let old = Failed {
            why: "broken".into(),
            parts: (0..FAILED - 100).map(|n| Some(((1, 1), n))).collect(),
        };
        images.state.borrow_mut().failed.insert("old".into(), old);
        let broken = |n: usize| job(&(n % 7).to_string(), (1, 1));
        let frame = |n: usize| Job {
            sheet: Some(((40, 50), n)),
            ..broken(n)
        };
        let mut jobs: Vec<Job> = (0..ELEMENTS - 1).map(frame).collect();
        jobs.push(job("good", (1, 1)));
        images.show(Surface::Under, &shows(&jobs));
        let drawn = images.show(Surface::Under, &shows(&jobs));
        assert!(drawn.last().unwrap().is_some());
        assert!(has_failed(&images, &jobs[0]) && !images.state.borrow().failed.contains_key("old"));
        let reads = *package.1.borrow();
        assert!(reads <= ELEMENTS + 100, "{reads}");
        images.show(Surface::Under, &shows(&jobs));
        assert_eq!(*package.1.borrow(), reads, "nothing is tried again");
        assert_eq!(images.failures().len(), 7);
        // One that is there stays when what is converted for the same painting is too much.
        let large = |width| job("good", (width, 64));
        images.show(Surface::Under, &shows(&[large(32)]));
        images.show(Surface::Under, &[]);
        let drawn = images.show(Surface::Under, &shows(&[large(64), large(32)]));
        assert!(drawn.iter().all(Option::is_some));
        assert_eq!(*package.1.borrow(), reads + 2);
    }

    #[test]
    fn the_tile_of_a_written_file_is_drawn_until_there_is_another() {
        let mut wall = Wall::new();
        let jobs = [job("0", (8, 8))];
        wall.settle(&jobs);
        let bytes = Tile::bytes_of((8, 8));
        wall.images.note_written("0");
        assert_eq!(kept(&wall.images), bytes);
        wall.paint(&jobs);
        assert!(wall.drawn[0].is_some());
        wall.finish();
        assert_eq!(kept(&wall.images), 2 * bytes);
        wall.paint(&jobs);
        assert_eq!(kept(&wall.images), bytes);
        assert_eq!(wall.files(&jobs), "0");
    }

    /// Surfaces that show anything, in any order of what can happen.
    struct Any {
        slow: Rc<Slow>,
        images: Images,
        shows: BTreeMap<Surface, Vec<Option<(u64, Job)>>>,
        drawn: BTreeMap<Surface, Vec<Option<Rc<Tile>>>>,
        made: HashMap<(Size, bool), Result<Tile, String>>,
        seed: u64,
    }

    impl Any {
        fn below(&mut self, most: usize) -> usize {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            (self.seed >> 8) as usize % most
        }

        fn paint(&mut self, surface: Surface) {
            self.drawn.remove(&surface);
            let drawn = self.images.show(surface, &self.shows[&surface]);
            self.drawn.insert(surface, drawn);
        }

        /// Does the job that runs, and makes each tile only once, for that takes long.
        fn finish(&mut self) {
            let (number, job, bytes) = self.slow.started.borrow_mut().pop().unwrap();
            let known = (job.cells, bytes.len() == 60);
            let tile = self
                .made
                .entry(known)
                .or_insert_with(|| convert(&bytes, &job));
            self.slow.finished.borrow_mut().push((number, tile.clone()));
            for surface in self.images.collect() {
                self.paint(surface);
            }
        }

        fn step(&mut self) {
            let surface = Surface::ALL[self.below(3)];
            match self.below(10) {
                0..4 => {
                    let count = self.below(16);
                    let shows = (0..count).map(|n| {
                        let cells = [(1, 1), (9, 5), (32, 32), (64, 63), LARGE][self.below(5)];
                        let path = self.below(9).to_string();
                        // Elements may go, and others take their place.
                        let number = (2 * n + self.below(2)) as u64;
                        (self.below(9) > 0).then(|| (number, job(&path, cells)))
                    });
                    let shows = shows.collect();
                    self.shows.insert(surface, shows);
                    self.paint(surface);
                }
                4 => {
                    self.shows.remove(&surface);
                    self.drawn.remove(&surface);
                    let there = &self.shows;
                    self.images.keep_surfaces(|s| there.contains_key(&s));
                }
                5 => {
                    let path = self.below(9).to_string();
                    self.slow.put(&path, 64, 128);
                    if self.below(2) == 0 {
                        let mut files = self.slow.files.borrow_mut();
                        files.get_mut(&path).unwrap().truncate(60);
                    }
                    self.images.note_written(&path);
                    for surface in Vec::from_iter(self.shows.keys().copied()) {
                        self.paint(surface);
                    }
                }
                _ if self.slow.started().is_empty() => {}
                _ => self.finish(),
            }
        }

        fn is_broken(&self, path: &str) -> bool {
            self.slow.files.borrow()[path].len() == 60
        }

        /// The limits, which hold at any time.
        fn check_room(&self) {
            let state = self.images.state.borrow();
            let mut held = HashSet::new();
            for (surface, tiles) in &state.shown {
                let own: HashMap<_, _> = tiles.values().map(|t| (Rc::as_ptr(t), t)).collect();
                let bytes: usize = own.values().map(|tile| tile.bytes()).sum();
                assert!(bytes <= 2 * DRAWN, "{bytes}");
                assert!(self.shows.contains_key(surface));
                held.extend(own.into_keys());
            }
            let asked: HashSet<_> = state.asked.iter().map(|asked| &asked.job).collect();
            let free = state.tiles.iter().filter(|(job, kept)| {
                !held.contains(&Rc::as_ptr(&kept.tile)) && !asked.contains(job)
            });
            let free: usize = free.map(|(_, kept)| kept.tile.bytes()).sum();
            assert!(free <= KEPT, "{free}");
        }

        /// What each surface draws when there is nothing more to do.
        fn check_drawn(&self) {
            let mut waited = HashSet::new();
            for (surface, shows) in &self.shows {
                let (mut room, mut wanted) = (DRAWN, HashSet::new());
                for (show, tile) in shows.iter().zip(&self.drawn[surface]) {
                    let Some((_, job)) = show else {
                        assert!(tile.is_none());
                        continue;
                    };
                    let bytes = Tile::bytes_of(job.cells);
                    if has_failed(&self.images, job) {
                        assert!(tile.is_none(), "{job:?} cannot be drawn");
                        continue;
                    }
                    // One that no surface has room for is not tried, so nobody knows.
                    assert!(!self.is_broken(&job.path) || bytes > room, "{job:?}");
                    if !wanted.contains(job) && bytes <= room {
                        room -= bytes;
                        wanted.insert(job);
                    }
                    if wanted.contains(job) {
                        let state = self.images.state.borrow();
                        let own = &state.tiles[job].tile;
                        assert!(tile.as_ref().is_some_and(|tile| Rc::ptr_eq(tile, own)));
                    }
                }
                waited.extend(wanted);
            }
            let state = self.images.state.borrow();
            assert!(state.asked.iter().all(|asked| waited.contains(&asked.job)));
        }
    }

    #[test]
    fn whatever_happens_each_surface_comes_to_draw_what_it_shows() {
        let mut made = HashMap::new();
        for seed in 1..=100 {
            let Wall { slow, images, .. } = Wall::new();
            let (shows, drawn) = Default::default();
            let mut any = Any {
                slow,
                images,
                shows,
                drawn,
                made,
                seed,
            };
            for _ in 0..12 {
                for _ in 0..any.below(12) {
                    any.step();
                    any.check_room();
                }
                // Nothing is painted but what is told to be.
                for left in (0..100).rev() {
                    if any.slow.started().is_empty() {
                        break;
                    }
                    assert!(left > 0, "it does not come to an end");
                    any.finish();
                    any.check_room();
                }
                any.check_drawn();
            }
            made = any.made;
        }
    }

    #[test]
    fn a_failure_is_told_once_and_not_tried_again() {
        let mut wall = Wall::new();
        let broken = wall.slow.files.borrow()["0"][..60].to_vec();
        wall.slow.files.borrow_mut().insert("0".into(), broken);
        for n in 1..4 {
            let jobs = [job("0", (n, 1)), job("1", (n, 1))];
            wall.paint(&jobs);
            wall.finish();
            assert!(n == 1 || wall.running().is_none());
            wall.paint(&jobs);
            assert!(has_failed(&wall.images, &jobs[0]) && !has_failed(&wall.images, &jobs[1]));
            if n == 1 {
                wall.finish();
            }
        }
        // Every surface learns of it, whatever size it wants.
        let again = Images::new(wall.slow.clone());
        for (surface, width) in [(Surface::Under, 1), (Surface::Pane, 2)] {
            again.show(surface, &shows(&[job("0", (width, 1))]));
        }
        wall.slow.finish();
        assert_eq!(again.collect(), [Surface::Under, Surface::Pane]);
        // Also one that has no room for it, and draws there what it had.
        let mut full = Wall::new();
        let broken = wall.slow.files.borrow()["0"].clone();
        full.slow.files.borrow_mut().insert("0".into(), broken);
        let small = [job("1", (1, 1)), job("1", (1, 1))];
        full.settle(&[&large("567")[..], &small].concat());
        full.settle(&large("56780"));
        assert_eq!(full.drawn[4].as_ref().unwrap().size(), (1, 1));
        full.images.show(Surface::Pane, &shows(&[job("0", (1, 1))]));
        assert!(full.finish().contains(&Surface::Under));
        full.paint(&large("56780"));
        assert!(full.drawn[4].is_none());
        let notices = wall.images.take_notices();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].starts_with("0: "));
        // Not even when the package answers at once and all of them fail.
        struct Broken;
        impl Package for Broken {
            fn read(&self, _: &str, _: usize) -> Result<Vec<u8>, FsError> {
                Err(FsError::NotFound)
            }
        }
        let images = Images::new(Rc::new(Broken));
        let jobs: Vec<Job> = (0..2000).map(|n| job(&n.to_string(), (1, 1))).collect();
        for surface in Surface::ALL {
            images.show(surface, &shows(&jobs));
        }
        assert_eq!(images.take_notices().len(), MESSAGES);
        assert!(jobs.iter().all(|job| has_failed(&images, job)));
        assert!(!images.note_written("other"));
        for n in 0..=SIZES {
            assert!(images.size(&n.to_string()).is_none());
            assert!(images.state.borrow().sizes.len() <= SIZES);
        }
        // Now a file may be shown whose size is not known any more.
        assert!(images.note_written("0") && images.take_resized());
    }

    #[test]
    fn a_written_file_is_measured_and_drawn_again() {
        let mut wall = Wall::new();
        let jobs = [job("0", (1, 1)), job("1", (1, 1))];
        assert_eq!(wall.images.size("0"), Some((64, 128)));
        wall.paint(&jobs);
        wall.finish();
        wall.paint(&jobs);
        assert_eq!(wall.running().unwrap().0, "1");
        assert!(!wall.images.note_written("1"), "nobody asked for its size");
        assert!(!wall.images.take_resized());
        wall.slow.put("0", 5, 10);
        assert!(wall.images.note_written("0"));
        assert!(wall.images.take_resized() && !wall.images.take_resized());
        assert_eq!(wall.images.size("0"), Some((5, 10)));
        // What was on its way is of the old file, and what is drawn stays until there is more.
        assert_eq!(wall.finish(), [Surface::Under]);
        assert!(!has(&wall.images, &jobs[1]));
        let old = wall.drawn[0].clone().unwrap();
        wall.paint(&jobs);
        assert!(Rc::ptr_eq(&old, wall.drawn[0].as_ref().unwrap()));
        assert_eq!(wall.running().unwrap().0, "0");
        wall.finish();
        wall.paint(&jobs);
        assert!(!Rc::ptr_eq(&old, wall.drawn[0].as_ref().unwrap()));
        assert_eq!(wall.running().unwrap().0, "1");
        // A failure is over too, and so is one of a name that differs only in its letters' size.
        assert!(wall.images.size("New.png").is_none());
        wall.slow.put("New.png", 3, 4);
        wall.images.note_written("new.PNG");
        assert_eq!(wall.images.size("New.png"), Some((3, 4)));
    }

    /// A skin of the package `slow`.
    struct Skin {
        slow: Rc<Slow>,
        script: Script,
        now: f64,
    }

    impl Skin {
        fn new(slow: Rc<Slow>, source: &str) -> Skin {
            let entry = (ENTRY.to_owned(), source.as_bytes().to_vec());
            slow.files.borrow_mut().extend([entry]);
            let script = Script::load(
                slow.clone(),
                Vars::default(),
                Rc::new(StepClock::standing()),
            );
            Skin {
                script: script.unwrap_or_else(|e| panic!("{e}")),
                slow,
                now: 0.0,
            }
        }

        fn frame(&mut self, width: usize, height: usize) -> Change {
            self.frame_on(&[(Surface::Under, width, height)]);
            self.script.take_change(Surface::Under)
        }

        fn frame_on(&mut self, surfaces: &[(Surface, usize, usize)]) {
            self.now += 1.0;
            self.script.frame(&Frame {
                now: self.now,
                values: Some(Rc::default()),
                surfaces,
                glyphs: GlyphSets::default(),
                joined: JoinedEmoji::default(),
            });
        }

        /// Calls the global function `name` of the script between two frames.
        fn call<T: mlua::FromLuaMulti>(&self, name: &str) -> T {
            let call = |lua: &mlua::Lua| lua.globals().get::<mlua::Function>(name)?.call(());
            let done = self.script.enter(super::super::Entry::Click, call);
            done.unwrap_or_else(|e| panic!("{e:?}"))
        }

        fn lines(&self, width: usize, height: usize) -> Vec<String> {
            let mut cells = Cells::new(width, height);
            self.script.draw(Surface::Under, &mut cells);
            let trimmed = |line: String| {
                let line = line.trim_end();
                line.strip_suffix("\x1b[49m")
                    .map_or(line.to_owned(), |line| format!("{line}\x1b[0m"))
            };
            cells.lines().into_iter().map(trimmed).collect()
        }

        /// Where the elements are.
        fn places(&self) -> String {
            self.script.places(Surface::Under).unwrap_or_default()
        }

        fn error(&self) -> String {
            let error = self.script.error(Surface::Under);
            error.map(|e| e.message).unwrap_or_default()
        }
    }

    const RED: &str = "\x1b[48;2;200;0;0m";

    #[test]
    fn an_image_appears_when_it_is_ready() {
        let slow = Slow::with(&[("a.png", (4, 4))]);
        let source = "surfaces.under = function() return row{ text{ value = 'x' }, image{ src = 'a.png' } } end";
        let mut skin = Skin::new(slow, source);
        skin.frame(9, 2);
        // It has its place from the start, for which only the head of the file was read.
        assert_eq!(
            skin.places(),
            "row 0,0 9x2\nrow[1] text 0,0 1x2\nrow[2] image 1,0 4x2\n"
        );
        assert_eq!(skin.lines(9, 2), ["x", ""]);
        assert_eq!(skin.slow.heads.borrow().len(), 1);
        assert_eq!(skin.frame(9, 2), Change::None, "nothing is ready");
        assert_eq!(skin.lines(9, 2), ["x", ""]);
        skin.slow.finish();
        assert_eq!(skin.frame(9, 2), Change::Look);
        let red = format!("{RED}    \x1b[0m");
        assert_eq!(skin.lines(9, 2), [format!("x{red}"), format!(" {red}")]);
        assert!(skin.slow.started().is_empty());
    }

    #[test]
    fn a_held_sprite_draws_its_last_frame_until_the_next_is_ready() {
        let slow = Slow::with(&[("a.png", (2, 4)), ("b.png", (4, 2))]);
        let source = "local s = sprite{ frames = { a = 'a.png', b = 'b.png' }, frame = 'a' }
            function step(f) s.frame = f end
            surfaces.under = function() return s end";
        let mut skin = Skin::new(slow, source);
        let set = |skin: &Skin, frame: &str| {
            let step = |lua: &mlua::Lua| {
                let step: mlua::Function = lua.globals().get("step")?;
                step.call::<()>(frame)
            };
            skin.script.enter(super::super::Entry::Click, step).unwrap();
        };
        let blank = String::new();
        let part = |from: usize, count: usize| {
            format!("{}{RED}{}\x1b[0m", " ".repeat(from), " ".repeat(count))
        };
        skin.frame(4, 2);
        // The canvas has room for both: 4 x 4.
        assert_eq!(skin.places(), "sprite 0,0 4x2\n");
        skin.lines(4, 2);
        skin.slow.finish();
        skin.frame(4, 2);
        assert_eq!(skin.lines(4, 2), [part(1, 2), part(1, 2)]);
        set(&skin, "b");
        assert_eq!(skin.frame(4, 2), Change::Look);
        assert_eq!(skin.lines(4, 2), [part(1, 2), part(1, 2)]);
        skin.slow.finish();
        skin.frame(4, 2);
        assert_eq!(skin.lines(4, 2), [blank.clone(), part(0, 4)]);
        // One it has had comes at once, and one that is not there leaves it empty.
        set(&skin, "a");
        skin.frame(4, 2);
        assert_eq!(skin.lines(4, 2), [part(1, 2), part(1, 2)]);
        set(&skin, "c");
        skin.frame(4, 2);
        assert_eq!(skin.lines(4, 2), [blank.clone(), blank]);
        assert_eq!(
            skin.script.take_notices(),
            ["sprite: there is no frame \"c\""]
        );
        assert_eq!(skin.slow.heads.borrow().len(), 2);
    }

    #[test]
    fn a_script_that_writes_an_image_shows_the_new_one_in_its_size() {
        let slow = Slow::with(&[("a.png", (4, 4)), ("b.png", (6, 2))]);
        let source = "surfaces.under = function() return row{ image{ src = 'a.png' } } end
            animate(function() wait(2.5) write('a.png', read('b.png')) end)";
        let mut skin = Skin::new(slow, source);
        skin.frame(9, 3);
        assert_eq!(skin.places(), "row 0,0 9x3\nrow[1] image 0,0 4x3\n");
        skin.lines(9, 3);
        skin.slow.finish();
        skin.frame(9, 3);
        skin.lines(9, 3);
        while skin.frame(9, 3) != Change::Size {
            assert!(skin.now < 9.0, "it is laid out again");
        }
        assert_eq!(skin.places(), "row 0,0 9x3\nrow[1] image 0,0 6x3\n");
        // The old one is drawn in the middle of its new place.
        let lines = skin.lines(9, 3);
        assert_eq!(lines[0], format!(" {RED}    \x1b[0m"));
        skin.slow.finish();
        skin.frame(9, 3);
        assert_eq!(skin.lines(9, 3)[1], format!("{RED}      \x1b[0m"));
    }

    #[test]
    fn a_file_written_between_two_frames_is_seen_at_once() {
        let slow = Slow::with(&[("a.png", (4, 4)), ("b.png", (6, 2))]);
        let source = "local pic = image{ src = 'a.png' }
            surfaces.under = function() return row{ pic } end
            function width() return pic.measured.ch_width end
            function put() write('a.png', read('b.png')) return width() end";
        let mut skin = Skin::new(slow, source);
        skin.frame(9, 3);
        skin.lines(9, 3);
        skin.slow.finish();
        skin.frame(9, 3);
        skin.lines(9, 3);
        assert_eq!(skin.call::<usize>("width"), 4);
        assert_eq!(skin.script.next_wake(), None);
        assert_eq!(skin.call::<usize>("put"), 6);
        assert_eq!(skin.script.next_wake(), Some(f64::NEG_INFINITY));
        assert_eq!(skin.frame(9, 3), Change::Size);
        assert_eq!(skin.script.next_wake(), None);
    }

    #[test]
    fn a_file_that_is_broken_and_mended_goes_and_comes_back() {
        let slow = Slow::with(&[("a.png", (4, 4))]);
        let source = "surfaces.under = function() return image{ src = 'a.png' } end
            local whole = read('a.png')
            function damage() write('a.png', string.sub(whole, 1, 60)) end
            function mend() write('a.png', whole) end";
        let mut skin = Skin::new(slow, source);
        let show = |skin: &mut Skin| {
            skin.frame(4, 1);
            skin.lines(4, 1);
            skin.slow.finish();
            skin.frame(4, 1);
            strip_ansi(&skin.lines(4, 1)[0]).len()
        };
        // Coloured blanks, or nothing.
        let drawn = show(&mut skin);
        assert!(drawn > 0);
        skin.call::<()>("damage");
        assert_eq!(show(&mut skin), 0);
        skin.call::<()>("mend");
        assert_eq!(show(&mut skin), drawn);
    }

    #[test]
    fn a_surface_that_is_gone_holds_nobody_up() {
        let slow = Slow::with(&[("a.png", (4, 4)), ("b.png", (4, 4))]);
        let source = "surfaces.under = function() return image{ src = 'a.png' } end
            surfaces.above = function() return image{ src = 'b.png' } end";
        let mut skin = Skin::new(slow, source);
        let (under, above) = ((Surface::Under, 4, 2), (Surface::Above, 4, 2));
        skin.frame_on(&[under, above]);
        skin.script.draw(Surface::Above, &mut Cells::new(4, 2));
        skin.lines(4, 2);
        assert_eq!(skin.slow.started()[0].0, "b.png");
        skin.slow.finish();
        skin.frame_on(&[under]);
        assert_eq!(skin.slow.started()[0].0, "a.png");
    }

    #[test]
    fn scripts_that_are_started_anew_see_the_images_of_their_package() {
        let source = "surfaces.under = function() return row{ image{ src = 'a.png' } } end";
        let mut skin = Skin::new(Slow::with(&[("a.png", (4, 4))]), source);
        skin.frame(9, 3);
        assert_eq!(skin.places(), "row 0,0 9x3\nrow[1] image 0,0 4x3\n");
        let other = Slow::with(&[("a.png", (6, 6))]);
        let entry = (ENTRY.to_owned(), source.as_bytes().to_vec());
        other.files.borrow_mut().extend([entry]);
        let again = skin.script.start_again(other);
        skin.script = again.unwrap_or_else(|e| panic!("{e}"));
        skin.frame(9, 3);
        assert_eq!(skin.places(), "row 0,0 9x3\nrow[1] image 0,0 6x3\n");
    }

    #[test]
    fn a_frame_without_its_file_is_empty_and_told_once() {
        let slow = Slow::with(&[("a.png", (4, 4))]);
        let source = "surfaces.under = function()
            return sprite{ frames = { 'a.png', 'none.png' }, frame = 2 } end";
        let mut skin = Skin::new(slow, source);
        skin.frame(4, 2);
        assert_eq!(skin.lines(4, 2), ["", ""]);
        assert!(skin.slow.started().is_empty());
        let notices = skin.script.take_notices();
        assert_eq!(notices, ["none.png: no such file in the skin"]);
    }

    #[test]
    fn an_image_has_the_room_that_its_proportions_ask_for() {
        let sizes = |tree: &str, width: usize, height: usize| {
            let slow = Slow::with(&[("a.png", (24, 29)), ("sheet.png", (96, 58))]);
            let source = format!("surfaces.under = function() return column{{ {tree} }} end");
            let mut skin = Skin::new(slow, &source);
            skin.frame(width, height);
            assert_eq!(skin.error(), "", "{tree}");
            let places = skin.places();
            let last = places.lines().last().unwrap().rsplit(' ').next();
            last.unwrap().to_owned()
        };
        let image = "image{ src = 'a.png', align = 'start'";
        for (rest, room, want) in [
            // A cell for each pixel, and the height that belongs to it.
            ("}", (80, 40), "24x15"),
            ("}", (10, 40), "10x7"),
            ("}", (80, 5), "24x5"),
            (", ch_height = 5 }", (80, 40), "9x5"),
            (", max_ch_height = 5 }", (80, 40), "9x5"),
            (", max_ch_height = 5 }", (80, 3), "9x3"),
            (", ch_width = 9 }", (80, 40), "9x6"),
            (", max_ch_width = 9 }", (80, 40), "9x6"),
        ] {
            assert_eq!(
                sizes(&format!("{image}{rest}"), room.0, room.1),
                want,
                "{rest}"
            );
        }
        let sprite = "sprite{ src = 'sheet.png', columns = 4, rows = 2, frame = 3, align = 'start', ch_height = 5 }";
        assert_eq!(sizes(sprite, 80, 40), "9x5");
        assert_eq!(
            sizes("image{ src = 'none.png', align = 'start' }", 80, 40),
            "80x40"
        );
    }

    #[test]
    fn a_window_shows_a_cut_of_the_whole_image() {
        let slow = Slow::with(&[]);
        let file = picture(4, 16, |_, y| [(y / 2 * 20) as u8, 0, 0, 255]);
        slow.files.borrow_mut().insert("a.png".into(), file);
        let source = "surfaces.under = function() return list{ focus = 'last', scroll_step = 1, text{ value = 'x' }, image{ src = 'a.png' } } end";
        let mut skin = Skin::new(slow, source);
        let mut draw = |height: usize| {
            skin.frame(4, height);
            skin.lines(4, height);
            if !skin.slow.started().is_empty() {
                skin.slow.finish();
            }
            skin.frame(4, height);
            skin.lines(4, height)
        };
        let whole = draw(9);
        assert_eq!(HashSet::<&String>::from_iter(&whole).len(), 9, "{whole:?}");
        let cut = draw(3);
        assert_eq!(cut, whole[1..4]);
        assert!(skin.slow.started().is_empty(), "it is the same tile");
    }

    #[test]
    fn a_sprite_follows_what_chooses_its_frame() {
        let slow = Slow::with(&[("a.png", (1, 2)), ("sheet.png", (3, 2))]);
        for (sprite, told, chosen) in [
            (
                "frames = { 'a.png', 'sheet.png' }, frame = 2",
                None,
                Some(("sheet.png", None)),
            ),
            (
                "frames = { 'a.png', 'sheet.png' }, frame = 2.9",
                None,
                Some(("sheet.png", None)),
            ),
            (
                "frames = { 'a.png', 'sheet.png' }, frame = 3",
                Some("3"),
                None,
            ),
            (
                "frames = { 'a.png', 'sheet.png' }, frame = 0",
                Some("0"),
                None,
            ),
            ("frames = { 'a.png' }, frame = '1'", Some("\"1\""), None),
            ("frames = { x = 'a.png' }, frame = 1", Some("1"), None),
            (
                "frames = { x = 'a.png' }, frame = metrics.git.branch",
                None,
                None,
            ),
            (
                "src = 'sheet.png', columns = 3, frame = 3",
                None,
                Some(("sheet.png", Some(((3, 1), 2)))),
            ),
            ("src = 'sheet.png', columns = 3, frame = 4", Some("4"), None),
        ] {
            let source = format!("surfaces.under = function() return sprite{{ {sprite} }} end");
            let mut skin = Skin::new(slow.clone(), &source);
            skin.frame(3, 1);
            assert_eq!(skin.error(), "", "{sprite}");
            skin.lines(3, 1);
            let told = told.map(|name| format!("sprite: there is no frame {name}"));
            assert_eq!(skin.script.take_notices(), Vec::from_iter(told), "{sprite}");
            let started = slow.started.take().pop();
            let started = started.as_ref().map(|(_, j, _)| (j.path.as_str(), j.sheet));
            assert_eq!(started, chosen, "{sprite}");
        }
    }

    #[test]
    fn what_makes_no_picture_is_refused() {
        let many = "'a.png',".repeat(257);
        for (tree, why) in [
            ("image{}", "image: it needs a src"),
            (
                "image{ src = '../a.png' }",
                "image: src: \"../a.png\" is not a path inside the skin",
            ),
            ("image{ src = 1 }", "image: src: 1 is not a path"),
            (
                "sprite{ frame = 1 }",
                "sprite: it needs frames, or a src with columns and rows",
            ),
            (
                "sprite{ src = 'a.png', frame = 1 }",
                "sprite: its src needs columns or rows",
            ),
            (
                "sprite{ src = 'a.png', frames = { 'a.png' } }",
                "sprite: it has a src or frames, not both",
            ),
            (
                "sprite{ frames = { 'a.png' }, rows = 1 }",
                "sprite: only a src has columns and rows",
            ),
            ("sprite{ frames = {} }", "sprite: frames: there are none"),
            ("sprite{ frames = { 'a.png' } }", "sprite: it needs a frame"),
            (
                "sprite{ frames = { 'a.png', x = 'a.png' } }",
                "sprite: frames: some have a name and some a number",
            ),
            (
                "sprite{ frames = { x = '/a' } }",
                "sprite: frames: x: \"/a\" is not a path inside the skin",
            ),
            (
                &format!("sprite{{ frames = {{ {many} }} }}"),
                "sprite: frames: there are more than 256",
            ),
            (
                "sprite{ src = 'a.png', columns = 17, rows = 16 }",
                "sprite: there are more than 256 frames",
            ),
            (
                "sprite{ src = 'a.png', columns = 1.5 }",
                "sprite: columns: 1.5 is not a whole number from 1 to 256",
            ),
        ] {
            let source = format!("surfaces.under = function() return {tree} end");
            let mut skin = Skin::new(Slow::with(&[("a.png", (1, 1))]), &source);
            skin.frame(3, 1);
            assert_eq!(skin.error(), format!("under: {why}"));
        }
        // A file that is no image leaves the place empty and is told once.
        let slow = Slow::with(&[]);
        slow.files
            .borrow_mut()
            .insert("a.png".into(), b"no image".into());
        let source = "surfaces.under = function() return row{ image{ src = 'a.png' }, image{ src = 'b.png' }, text{ value = 'x' } } end";
        let mut skin = Skin::new(slow, source);
        skin.frame(3, 1);
        assert_eq!(strip_ansi(&skin.lines(3, 1)[0]), "x");
        let notices = skin.script.take_notices();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert_eq!(notices[1], "b.png: no such file in the skin");
        let report = skin.script.report().join("\n");
        let told = "b.png (no such file in the skin)";
        assert!(
            report.contains("  images that cannot be drawn: a.png ("),
            "{report}"
        );
        assert!(report.contains(told), "{report}");
        skin.frame(3, 1);
        assert!(skin.script.take_notices().is_empty());
        assert_eq!(skin.slow.heads.borrow().len(), 2);
    }
}
