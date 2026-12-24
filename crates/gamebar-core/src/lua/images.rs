//! The images of a skin: how large they are, and what of them is scaled to cells.
//!
//! No element subscribes to anything. Each time a surface is painted it says which tiles it lacks,
//! and that list replaces the one before, so what nobody shows any more is not converted. One tile
//! is converted at a time, round the list: an image that changes its size with every frame does not
//! keep the others waiting. Until its tile is there, an element draws the last one it had.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::error::{Notices, shortened};
use super::package::{Package, reason};
use super::scheduler::Surface;
use crate::raster::decode::{HEADER, header};
use crate::raster::tile::{Job, Size, Tile};

/// The most tiles that wait for one surface. The other elements ask again when these are drawn.
const WAITING: usize = 256;
/// The most failures that are known. All that wait must fit, or a list of them would never end.
const FAILED: usize = WAITING * Surface::ALL.len();
/// The most files whose size is known.
const SIZES: usize = 1024;
/// The bytes of all tiles together above which those go that no element draws.
const KEPT: usize = 1 << 20;
/// The most bytes of the tiles that elements draw.
const DRAWN: usize = 4 << 20;

/// The number of the next job, unlike that of any other in the process.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// A tile that an element does not draw yet.
struct Asked {
    surface: Surface,
    job: Job,
    /// The bytes that are free once it is drawn: those of the tiles that only the elements which
    /// ask for it draw now.
    frees: usize,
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
    /// The tiles of files that were written since. They are drawn until there are new ones.
    old: Vec<Rc<Tile>>,
    drawings: u64,
    /// Those of a surface stand together.
    asked: Vec<Asked>,
    running: Option<Running>,
    /// The job that was started last and where in the list it was.
    last: Option<(usize, Job)>,
    /// The parts of files that cannot be drawn, at any size, and why.
    failed: VecDeque<(Part, String)>,
    /// Whether a file was written whose size was known.
    is_resized: bool,
    notices: Notices,
}

/// A file and which frame of it.
type Part = (String, Option<(Size, usize)>);

/// Whether only the cache has `tile`, and no element draws it.
fn is_free(tile: &Rc<Tile>) -> bool {
    Rc::strong_count(tile) == 1
}

/// The bytes of those of `tiles` that nobody draws but the elements they were taken from, one entry
/// for each element.
fn freed(tiles: &[Rc<Tile>]) -> usize {
    let mut counts: HashMap<*const Tile, (usize, &Rc<Tile>)> = HashMap::new();
    for tile in tiles {
        counts.entry(Rc::as_ptr(tile)).or_insert((0, tile)).0 += 1;
    }
    // The cache has each once, and an element and its entry here once each.
    let free = counts.into_values();
    let free = free.filter(|(count, tile)| Rc::strong_count(tile) == 1 + 2 * count);
    free.map(|(_, tile)| tile.bytes()).sum()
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
        }
        state.sizes.insert(path.into(), size);
        known
    }

    /// The files that cannot be drawn, each with the reason.
    pub fn failures(&self) -> Vec<String> {
        let state = self.state.borrow();
        let sizes = state.sizes.iter();
        let unread = sizes.filter_map(|(path, size)| Some((path, size.as_ref().err()?)));
        let undrawn = state.failed.iter().map(|((path, _), why)| (path, why));
        let all: BTreeMap<_, _> = undrawn.chain(unread).collect();
        let all = all.into_iter().map(|(path, why)| format!("{path} ({why})"));
        all.collect()
    }

    /// Notes what the elements on `surface` draw now, each with the tile it drew last, and starts
    /// what is missing.
    pub fn ask<'a>(
        &self,
        surface: Surface,
        jobs: impl Iterator<Item = (&'a Job, Option<Rc<Tile>>)>,
    ) {
        let state = &mut *self.state.borrow_mut();
        state.asked.retain(|asked| asked.surface != surface);
        let mut missing = 0;
        // Each with the tiles that the elements asking for it draw now.
        let mut own: Vec<(&Job, Vec<Rc<Tile>>)> = Vec::new();
        for (job, drawn) in jobs {
            match state.tiles.get(job) {
                // It draws the right one already.
                Some(kept) if drawn.as_ref().is_some_and(|d| Rc::ptr_eq(d, &kept.tile)) => continue,
                Some(_) => {}
                None if missing == WAITING || state.has_failed(job) => continue,
                None => missing += 1,
            }
            match own.iter_mut().find(|(asked, _)| *asked == job) {
                Some((_, tiles)) => tiles.extend(drawn),
                None => own.push((job, Vec::from_iter(drawn))),
            }
        }
        let own = own.into_iter().map(|(job, tiles)| Asked {
            surface,
            job: job.clone(),
            frees: freed(&tiles),
        });
        state.asked.extend(own);
        state.asked.sort_by_key(|asked| asked.surface);
        self.start_next(state);
    }

    /// Forgets what is asked for on surfaces that `is_there` does not know.
    pub fn keep_surfaces(&self, is_there: impl Fn(Surface) -> bool) {
        let asked = &mut self.state.borrow_mut().asked;
        asked.retain(|asked| is_there(asked.surface));
    }

    /// The tile of `job`; None while there is none.
    pub fn tile(&self, job: &Job) -> Option<Rc<Tile>> {
        let state = &mut *self.state.borrow_mut();
        state.drawings += 1;
        let kept = state.tiles.get_mut(job)?;
        kept.used = state.drawings;
        Some(kept.tile.clone())
    }

    /// Whether `job` was tried and cannot be done.
    pub fn has_failed(&self, job: &Job) -> bool {
        self.state.borrow().has_failed(job)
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
            let asked = state.asked.iter().filter(|a| a.job == running.job);
            surfaces.extend(asked.map(|asked| asked.surface));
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
            let Some((at, job)) = state.next() else {
                return;
            };
            state.last = Some((at, job.clone()));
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
        let is_resized = state.sizes.len() < count;
        state.is_resized |= is_resized;
        state.failed.retain(|((other, _), _)| !is_it(other));
        if let Some(running) = &mut state.running {
            running.is_stale |= is_it(&running.job.path);
        }
        let gone = state.tiles.extract_if(|job, _| is_it(&job.path));
        state.old.extend(gone.map(|(_, kept)| kept.tile));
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
        let is_it = |(path, sheet): &Part| *path == job.path && *sheet == job.sheet;
        self.failed.iter().any(|(part, _)| is_it(part))
    }

    /// Every tile there is, of files as they are and as they were.
    fn all(&self) -> impl Iterator<Item = &Rc<Tile>> {
        let kept = self.tiles.values().map(|kept| &kept.tile);
        kept.chain(&self.old)
    }

    /// The first tile that is missing after the place of the last one, round the list.
    fn next(&mut self) -> Option<(usize, Job)> {
        let count = self.asked.len();
        if count == 0 {
            return None;
        }
        let from = self.last.as_ref().map_or(0, |(at, job)| {
            let is_at = self.asked.iter().position(|asked| asked.job == *job);
            is_at.unwrap_or(*at) + 1
        });
        let drawn = self.drawn();
        let mut is_too_much = false;
        for at in (0..count).map(|i| (from + i) % count) {
            let Asked { job, frees, .. } = &self.asked[at];
            if self.tiles.contains_key(job) || self.has_failed(job) {
                continue;
            }
            if (drawn + Tile::bytes_of(job.cells)).saturating_sub(*frees) <= DRAWN {
                return Some((at, job.clone()));
            }
            is_too_much = true;
        }
        if is_too_much {
            self.notices.tell(&format!(
                "its images take more than {} MiB, so not all of them are drawn",
                DRAWN >> 20
            ));
        }
        None
    }

    /// The bytes of the tiles that are drawn, once those that came since the last painting are.
    fn drawn(&self) -> usize {
        let drawn = self.all().filter(|tile| !is_free(tile));
        let mut bytes: usize = drawn.map(|tile| tile.bytes()).sum();
        let mut frees = 0;
        let mut counted = HashSet::new();
        for asked in &self.asked {
            if let Some(kept) = self.tiles.get(&asked.job).filter(|k| is_free(&k.tile)) {
                // Another surface may wait for it too.
                if counted.insert(&asked.job) {
                    bytes += kept.tile.bytes();
                }
                frees += asked.frees;
            }
        }
        bytes.saturating_sub(frees)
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
                if self.failed.len() == FAILED {
                    self.failed.pop_front();
                }
                let part = (job.path, job.sheet);
                self.failed.push_back((part, shortened(&why).to_owned()));
            }
        }
    }

    /// Lets go of what nobody draws, the longest unused first, when it is too much.
    fn shrink(&mut self) {
        self.old.retain(|tile| !is_free(tile));
        let mut bytes: usize = self.all().map(|tile| tile.bytes()).sum();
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
    use super::super::{Change, ENTRY, Script, Vars};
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
        started: RefCell<Vec<(u64, Job)>>,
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
            all.iter().map(|(_, j)| (j.path.clone(), j.cells)).collect()
        }

        /// Does the one job that runs.
        fn finish(&self) {
            let (number, job) = self.started.borrow_mut().pop().expect("a job runs");
            assert!(self.started.borrow().is_empty(), "one at a time");
            let tile = convert(&self.files.borrow()[&job.path], &job);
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
            self.started.borrow_mut().push((number, job.clone()));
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

    impl Wall {
        fn new(count: usize) -> Wall {
            let names: Vec<String> = (0..9).map(|n| n.to_string()).collect();
            let names: Vec<_> = names.iter().map(|n| (n.as_str(), (64, 128))).collect();
            let slow = Slow::with(&names);
            Wall {
                images: Images::new(slow.clone()),
                slow,
                drawn: vec![None; count],
            }
        }

        fn paint(&mut self, jobs: &[Job]) {
            let asking = jobs.iter().zip(self.drawn.iter().cloned());
            self.images.ask(Surface::Under, asking);
            for (drawn, job) in self.drawn.iter_mut().zip(jobs) {
                if let Some(tile) = self.images.tile(job) {
                    *drawn = Some(tile);
                }
            }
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
        let mut wall = Wall::new(3);
        let mut order = Vec::new();
        for n in 1..=8 {
            wall.paint(&[job("0", (n, 1)), job("1", (n, 2)), job("2", (1, 1))]);
            order.push(wall.running().unwrap().0);
            assert_eq!(wall.finish(), [Surface::Under]);
        }
        assert_eq!(order[..4], ["0", "1", "2", "0"]);
        let settled = wall.drawn[2].as_ref().unwrap();
        assert_eq!(settled.size(), (1, 1));
        for name in ["0", "1"] {
            assert!(
                order.iter().filter(|n| *n == name).count() >= 3,
                "{order:?}"
            );
        }
    }

    #[test]
    fn elements_share_a_tile_and_what_nobody_shows_is_not_converted() {
        let mut wall = Wall::new(3);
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
        let ask = |surface| wall.images.ask(surface, [(&lacks, None)].into_iter());
        ask(Surface::Pane);
        wall.slow.finish();
        ask(Surface::Above);
        wall.images
            .keep_surfaces(|surface| surface == Surface::Above);
        assert_eq!(wall.images.collect(), [Surface::Above]);
    }

    #[test]
    fn an_answer_to_another_question_is_dropped() {
        let mut wall = Wall::new(1);
        wall.paint(&[job("0", (1, 1))]);
        let tile = convert(&wall.slow.files.borrow()["1"], &job("1", (3, 3)));
        wall.slow.finished.borrow_mut().push((u64::MAX, tile));
        assert!(wall.images.collect().is_empty());
        assert_eq!(wall.running(), Some(("0".into(), (1, 1))));
        // The scripts are started anew: its number is not known there.
        let again = Images::new(wall.slow.clone());
        wall.slow.finish();
        let lacks = job("0", (1, 1));
        again.ask(Surface::Under, [(&lacks, None)].into_iter());
        assert!(again.collect().is_empty());
        assert!(again.tile(&lacks).is_none());
        assert_eq!(wall.slow.started().len(), 1);
        wall.slow.finish();
        assert_eq!(again.collect(), [Surface::Under]);
        assert!(again.tile(&lacks).is_some());
    }

    fn kept(images: &Images) -> usize {
        let state = images.state.borrow();
        let tiles = state.tiles.values().map(|kept| kept.tile.bytes());
        tiles.sum::<usize>() + state.old.iter().map(|tile| tile.bytes()).sum::<usize>()
    }

    #[test]
    fn tiles_that_nobody_draws_go_the_longest_unused_first() {
        let mut wall = Wall::new(1);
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
        let is_there = |path| wall.images.tile(&one(path)[0]).is_some();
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

    #[test]
    fn what_is_drawn_has_a_limit_and_gets_out_of_it_again() {
        let mut wall = Wall::new(6);
        let large = (64, 64);
        let mut jobs: Vec<Job> = (0..6).map(|n| job(&n.to_string(), large)).collect();
        for _ in 0..4 {
            wall.paint(&jobs);
            wall.finish();
        }
        assert!(wall.images.take_notices().is_empty());
        wall.paint(&jobs);
        assert!(wall.images.take_notices()[0].contains("more than 4 MiB"));
        assert_eq!(wall.running(), None);
        assert_eq!(kept(&wall.images), DRAWN);
        // One takes the place of the tile its element draws.
        jobs[1] = job("6", large);
        wall.paint(&jobs);
        assert_eq!(wall.running().unwrap().0, "6");
        wall.finish();
        wall.paint(&jobs);
        assert!(kept(&wall.images) <= DRAWN + KEPT);
        assert_eq!(wall.running(), None);
        // Two smaller ones leave room for the next.
        jobs[2] = job("7", (1, 1));
        jobs[3] = job("7", (1, 1));
        wall.paint(&jobs);
        wall.finish();
        wall.paint(&jobs);
        assert_eq!(wall.running().unwrap().0, "4");
        assert!(wall.images.take_notices().is_empty(), "it is told once");
    }

    #[test]
    fn a_tile_that_another_element_draws_makes_no_room() {
        let mut wall = Wall::new(5);
        let large = (64, 64);
        let mut jobs = ["0", "1", "2", "3", "0"].map(|path| job(path, large));
        for _ in 0..4 {
            wall.paint(&jobs);
            wall.finish();
        }
        wall.paint(&jobs);
        jobs[4] = job("5", large);
        wall.paint(&jobs);
        assert_eq!(wall.running(), None);
        // Both leave it.
        jobs[0] = job("5", large);
        wall.paint(&jobs);
        assert_eq!(wall.running().unwrap().0, "5");
    }

    #[test]
    fn a_tile_that_two_surfaces_wait_for_counts_once() {
        let wall = Wall::new(1);
        let asked = job("0", (8, 8));
        for surface in Surface::ALL {
            wall.images.ask(surface, [(&asked, None)].into_iter());
        }
        assert_eq!(wall.finish().len(), Surface::ALL.len());
        let drawn = wall.images.state.borrow().drawn();
        assert_eq!(drawn, Tile::bytes_of((8, 8)));
    }

    #[test]
    fn a_tile_that_came_counts_instead_of_the_one_it_replaces() {
        let mut wall = Wall::new(1);
        for path in ["0", "1"] {
            wall.paint(&[job(path, (8, 8))]);
            wall.finish();
            let drawn = wall.images.state.borrow().drawn();
            assert_eq!(drawn, Tile::bytes_of((8, 8)), "{path}");
            wall.paint(&[job(path, (8, 8))]);
        }
    }

    #[test]
    fn the_tile_of_a_written_file_counts_as_long_as_it_is_drawn() {
        let mut wall = Wall::new(1);
        let jobs = [job("0", (8, 8))];
        let drawn = |wall: &Wall| wall.images.state.borrow().drawn();
        wall.paint(&jobs);
        wall.finish();
        wall.paint(&jobs);
        let bytes = Tile::bytes_of((8, 8));
        assert_eq!(drawn(&wall), bytes);
        wall.images.note_written("0");
        assert_eq!((drawn(&wall), kept(&wall.images)), (bytes, bytes));
        // It goes when something comes after the new one is drawn.
        wall.paint(&jobs);
        wall.finish();
        wall.paint(&jobs);
        wall.paint(&[job("1", (1, 1))]);
        wall.finish();
        assert!(wall.images.state.borrow().old.is_empty());
    }

    #[test]
    fn a_failure_is_told_once_and_not_tried_again() {
        let mut wall = Wall::new(2);
        let broken = wall.slow.files.borrow()["0"][..60].to_vec();
        wall.slow.files.borrow_mut().insert("0".into(), broken);
        for n in 1..4 {
            let jobs = [job("0", (n, 1)), job("1", (n, 1))];
            wall.paint(&jobs);
            wall.finish();
            assert!(n == 1 || wall.running().is_none());
            wall.paint(&jobs);
            assert!(wall.images.has_failed(&jobs[0]) && !wall.images.has_failed(&jobs[1]));
            if n == 1 {
                wall.finish();
            }
        }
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
            images.ask(surface, jobs.iter().map(|job| (job, None)));
        }
        assert_eq!(images.take_notices().len(), MESSAGES);
        // The first ones are forgotten when there are too many, and so are the sizes.
        for jobs in jobs.chunks(WAITING) {
            images.ask(Surface::Under, jobs.iter().map(|job| (job, None)));
            assert!(images.has_failed(jobs.last().unwrap()));
        }
        assert_eq!(images.state.borrow().failed.len(), FAILED);
        for job in &jobs {
            assert!(images.size(&job.path).is_none());
            assert!(images.state.borrow().sizes.len() <= SIZES);
        }
    }

    #[test]
    fn a_written_file_is_measured_and_drawn_again() {
        let mut wall = Wall::new(2);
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
        assert!(wall.images.tile(&jobs[1]).is_none());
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
            let script = Script::load(slow.clone(), Vars::default());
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
        let source = "surfaces.under = function() return list{ focus = 'last', scroll_step = 1, image{ src = 'a.png' } } end";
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
        let whole = draw(8);
        assert_eq!(HashSet::<&String>::from_iter(&whole).len(), 8, "{whole:?}");
        let cut = draw(3);
        assert!(
            cut.iter().any(|line| !line.is_empty()) && cut.iter().all(|l| whole.contains(l)),
            "{cut:?}"
        );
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
            ("frames = { x = 'a.png' }", None, None),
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
            let started = started.as_ref().map(|(_, j)| (j.path.as_str(), j.sheet));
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
