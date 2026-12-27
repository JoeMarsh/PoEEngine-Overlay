//! Phase 2: Automatic local PoB2 XML folder watcher.
//! Monitors `Documents\Path of Building (PoE2)\Builds`, `OneDrive\Documents\Path of Building (PoE2)\Builds`,
//! and any user-configured PoB2 folder. Whenever a tracked `.xml` build is saved in PoB2, it
//! automatically re-imports the build so your overlay stays synced without manual re-pasting.

use std::collections::HashMap;
use std::time::Duration;

use crate::pob_import::scan_local_pob2_builds;

/// Spawn a low-overhead polling watcher (every 2.5s) notifying `on_modified(path)` whenever
/// any `.xml` file inside the PoB2 Builds folder is newly saved or modified.
pub fn spawn_pob_folder_watcher<G, F>(
    get_custom_dir: G,
    mut on_modified: F,
) -> std::thread::JoinHandle<()>
where
    G: Fn() -> Option<String> + Send + 'static,
    F: FnMut(String) + Send + 'static,
{
    std::thread::spawn(move || {
        let mut mtimes: HashMap<String, u64> = HashMap::new();
        let mut initialized = false;

        loop {
            let custom = get_custom_dir();
            let files = scan_local_pob2_builds(custom.as_deref());
            for f in files {
                match mtimes.get(&f.path).copied() {
                    None => {
                        mtimes.insert(f.path.clone(), f.modified_unix);
                        if initialized {
                            on_modified(f.path);
                        }
                    }
                    Some(prev) if f.modified_unix > prev => {
                        mtimes.insert(f.path.clone(), f.modified_unix);
                        on_modified(f.path);
                    }
                    _ => {}
                }
            }
            initialized = true;
            std::thread::sleep(Duration::from_millis(2500));
        }
    })
}
