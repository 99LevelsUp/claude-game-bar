//! The thread that scales the images of skins to cells.
//!
//! There is one for the process, started with its first job. It opens each file under the same rules
//! as the scripts do, whatever the file was when the job was given.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};

use gamebar_core::lua::{Done, reason};
use gamebar_core::raster::tile::{Job, MAX_FILE, Tile, convert};

use crate::host::fs_error;
use crate::skin_package::read_inside;

/// Called from any thread when there is something to collect.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

struct Request {
    number: u64,
    root: PathBuf,
    job: Job,
    to: Sender<Done>,
    wake: Wake,
}

/// Where the thread gets its jobs; None when it could not be started.
static WORKER: OnceLock<Option<Sender<Request>>> = OnceLock::new();

/// Draws the file that `job` names in the package at `root`.
pub fn draw(root: &Path, job: &Job) -> Result<Tile, String> {
    let file = read_inside(root, &job.path, MAX_FILE).map_err(fs_error);
    convert(&file.map_err(reason)?, job)
}

fn work(requests: &Receiver<Request>) {
    while let Ok(request) = requests.recv() {
        let drawn = catch_unwind(AssertUnwindSafe(|| draw(&request.root, &request.job)));
        let failed = |_: Box<dyn Any + Send>| Err("it could not be drawn".to_owned());
        let done = (request.number, drawn.unwrap_or_else(failed));
        // A skin that is gone wants nothing any more.
        if request.to.send(done).is_ok() {
            (request.wake)();
        }
    }
}

fn start_worker() -> Option<Sender<Request>> {
    let (to, requests) = channel();
    let worker = std::thread::Builder::new().name("gamebar-images".into());
    let started = worker.spawn(move || work(&requests));
    started.ok().map(|_| to)
}

/// What one package has asked of the thread.
pub struct Loader {
    to: Sender<Done>,
    done: Receiver<Done>,
    wake: Wake,
}

impl Loader {
    pub fn new(wake: Wake) -> Loader {
        let (to, done) = channel();
        Loader { to, done, wake }
    }

    /// Has `job` of the package at `root` done. It fails at once when there is no thread for it: a
    /// frame does not wait for an image.
    pub fn start(&self, number: u64, root: &Path, job: &Job) -> Option<Result<Tile, String>> {
        let request = Request {
            number,
            root: root.into(),
            job: job.clone(),
            to: self.to.clone(),
            wake: Arc::clone(&self.wake),
        };
        let worker = WORKER.get_or_init(start_worker).as_ref();
        let is_sent = worker.is_some_and(|worker| worker.send(request).is_ok());
        (!is_sent).then(|| Err("the thread that draws images could not be started".into()))
    }

    pub fn finished(&self) -> Vec<Done> {
        self.done.try_iter().collect()
    }
}
