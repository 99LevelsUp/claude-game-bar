//! The asset installs renders ask for, run in the background.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::assets;
use crate::host::AssetInstall;

/// Hands the asset installs renders ask for to the store, each on a thread of its own, one per
/// package at a time.
pub struct Installer {
    store: Arc<assets::Store>,
    running: Arc<Mutex<HashSet<String>>>,
}

impl Installer {
    pub fn new(user_dir: &Path) -> Installer {
        Installer {
            store: Arc::new(assets::Store::new(user_dir, false)),
            running: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// Starts the install a render asked for, unless it is not this binary's pin of the game or
    /// the same package is being installed already.
    pub fn request(&self, install: &AssetInstall) {
        let Some(pin) = assets::pin(&install.game).filter(|p| p.key == install.key) else {
            return;
        };
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if !running.insert(pin.key.clone()) {
                return;
            }
        }
        let store = Arc::clone(&self.store);
        let running = Arc::clone(&self.running);
        let started = std::thread::Builder::new()
            .name("gamebar-assets".into())
            .spawn(move || {
                let _ = store.install(pin, assets::now_ms(), false);
                let mut running = running.lock().unwrap_or_else(|e| e.into_inner());
                running.remove(&pin.key);
            });
        if started.is_err() {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            running.remove(&pin.key);
        }
    }
}
