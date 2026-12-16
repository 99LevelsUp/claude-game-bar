//! The bridge's own render, while no daemon serves it: read-only, so it never races the writes of
//! the daemon it is waiting for.
//!
//! It draws through the same host as the daemon, but every write, removal, rename and folder the
//! render asks for is dropped (the state files, the journal, the shared rate-limit readings, the
//! asset usage records), its scripts are off, so the face is idle and no conversation library
//! speaks, and an asset install it asks for is not started. Its warnings are kept in memory for
//! the life of the bridge.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use gamebar_core::host::{DirEntry, FileStat, FsError, Host};
use gamebar_core::js::{Obj, Value, json_parse};
use gamebar_core::path::Paths;
use gamebar_core::render::{RenderOptions, Scripts, WarningStore, render_session};

use crate::daemon::StreamFrame;
use crate::daemon::render::{frame_text, placements};
use crate::daemon::stream::sized_env;
use crate::host::LiveHost;

/// A host that reads as `inner` does and writes nothing.
struct ReadOnly<'h, 's>(&'h mut LiveHost<'s>);

impl Host for ReadOnly<'_, '_> {
    fn paths(&self) -> &Paths {
        self.0.paths()
    }

    fn utc_offset(&self) -> i64 {
        self.0.utc_offset()
    }

    fn env(&self, key: &str) -> Option<String> {
        self.0.env(key)
    }

    fn default_runtime_dir(&mut self) -> String {
        self.0.default_runtime_dir()
    }

    fn home_dir(&self) -> String {
        self.0.home_dir()
    }

    fn replayed(&mut self, name: &str) -> Option<Result<Value, String>> {
        self.0.replayed(name)
    }

    fn live(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.0.live(name, args)
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, FsError> {
        self.0.read(path)
    }

    fn write(&mut self, _path: &str, _bytes: &[u8]) -> Result<(), FsError> {
        Ok(())
    }

    fn remove(&mut self, _path: &str) -> Result<(), FsError> {
        Ok(())
    }

    fn rename(&mut self, _from: &str, _to: &str) -> Result<(), FsError> {
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<FileStat, FsError> {
        self.0.stat(path)
    }

    fn read_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, FsError> {
        self.0.read_dir(path)
    }

    fn mkdir_all(&mut self, _path: &str) -> Result<(), FsError> {
        Ok(())
    }
}

/// The read-only renderer of one bridge.
pub struct Local {
    package_root: String,
    base: Arc<HashMap<String, String>>,
    warnings: Obj,
}

impl Local {
    /// A renderer for the package at `package_root`, with `base` as the environment every
    /// render's forwarded variables go over.
    pub fn new(package_root: String, base: HashMap<String, String>) -> Local {
        Local {
            package_root,
            base: Arc::new(base),
            warnings: Obj::new(),
        }
    }

    /// The session of `payload` drawn at `columns` and `rows` at `now_s` (seconds since the
    /// epoch), with the forwarded variables `env`. At `rows` 0 the frame is empty and nothing is
    /// drawn.
    pub fn draw(
        &mut self,
        payload: &str,
        env: &HashMap<String, String>,
        columns: u32,
        rows: u32,
        now_s: f64,
    ) -> Result<StreamFrame, String> {
        if rows == 0 {
            return Ok(StreamFrame {
                frame: String::new(),
                columns,
                rows,
                placements: None,
            });
        }
        let data = match json_parse(payload) {
            Ok(v @ Value::Obj(_)) => v,
            _ => return Err("the payload is not a JSON object".to_owned()),
        };
        let (root, base) = (&self.package_root, Arc::clone(&self.base));
        let warnings = &mut self.warnings;
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            let mut live = LiveHost::new(root, base, sized_env(env, columns, rows));
            let mut host = ReadOnly(&mut live);
            let lines = render_session(
                &mut host,
                RenderOptions {
                    data,
                    now: now_s,
                    blank: false,
                    session: None,
                    warning_store: WarningStore::Memory(warnings),
                    scripts: Scripts::Off,
                },
            )?;
            Ok::<_, String>((frame_text(&lines), placements(&mut host)))
        }));
        match drawn {
            Ok(Ok((frame, placements))) => Ok(StreamFrame {
                frame,
                columns,
                rows,
                placements,
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the render failed".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_only_host_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("f");
        let dir = tmp.path().join("d");
        std::fs::write(&file, "kept").unwrap();
        let mut live = LiveHost::new("/", Arc::new(HashMap::new()), HashMap::new());
        let mut host = ReadOnly(&mut live);
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert!(host.write(&s(&file), b"changed").is_ok());
        assert!(host.remove(&s(&file)).is_ok());
        assert!(host.rename(&s(&file), &s(&dir)).is_ok());
        assert!(host.mkdir_all(&s(&dir)).is_ok());
        assert_eq!(host.read(&s(&file)).unwrap(), b"kept");
        assert!(!dir.exists());
    }

    #[test]
    fn no_row_draws_an_empty_frame() {
        let mut local = Local::new("/".into(), HashMap::new());
        let f = local
            .draw(r#"{"session_id":"s"}"#, &HashMap::new(), 80, 0, 0.0)
            .unwrap();
        assert_eq!((f.frame.as_str(), f.columns, f.rows), ("", 80, 0));
        assert!(local.draw("[1]", &HashMap::new(), 80, 3, 0.0).is_err());
    }
}
