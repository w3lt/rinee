//! View › Appearance, remembered here too so windows take it before their
//! page has loaded (title bars included).

use std::fs;
use std::path::Path;

use tauri::Theme;

use crate::files::write_atomic;

const FILE: &str = "theme";

/// The look named `name` ("light" or "dark"); `None` follows the system.
pub fn parse(name: Option<&str>) -> Option<Theme> {
    match name {
        Some("light") => Some(Theme::Light),
        Some("dark") => Some(Theme::Dark),
        _ => None,
    }
}

/// The remembered look; `None` (the system's) when there is none.
pub fn load(dir: &Path) -> Option<Theme> {
    parse(fs::read_to_string(dir.join(FILE)).ok().as_deref().map(str::trim))
}

/// Remembers `name` (see `parse`).
pub fn save(dir: &Path, name: Option<&str>) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    write_atomic(&dir.join(FILE), name.unwrap_or("system").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_look() {
        let dir = std::env::temp_dir().join(format!("rinee-theme-{}", std::process::id()));
        assert_eq!(load(&dir), None);
        save(&dir, Some("dark")).unwrap();
        assert_eq!(load(&dir), Some(Theme::Dark));
        save(&dir, None).unwrap();
        assert_eq!(load(&dir), None);
        assert_eq!(parse(Some("light")), Some(Theme::Light));
        assert_eq!(parse(Some("sepia")), None);
        fs::remove_dir_all(dir).ok();
    }
}
