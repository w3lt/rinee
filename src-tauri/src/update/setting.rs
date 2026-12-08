//! Include dev versions, remembered in the app's data folder: the checks
//! at launch need it before any window has loaded.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::files::write_atomic;

const FILE: &str = "updates.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Setting {
    include_dev: bool,
}

/// Whether dev versions are offered too; off unless turned on.
pub fn include_dev(dir: &Path) -> bool {
    let read = || serde_json::from_slice::<Setting>(&fs::read(dir.join(FILE)).ok()?).ok();
    read().unwrap_or_default().include_dev
}

pub fn save(dir: &Path, include_dev: bool) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let json = serde_json::to_vec(&Setting { include_dev }).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(FILE), &json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_whether_to_include_dev_versions() {
        let dir = std::env::temp_dir().join(format!("rinee-updates-{}", std::process::id()));
        assert!(!include_dev(&dir));
        save(&dir, true).unwrap();
        assert!(include_dev(&dir));
        save(&dir, false).unwrap();
        assert!(!include_dev(&dir));
        fs::write(dir.join(FILE), "not json").unwrap();
        assert!(!include_dev(&dir));
        fs::remove_dir_all(dir).ok();
    }
}
