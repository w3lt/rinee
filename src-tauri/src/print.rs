//! Printing: the document is printed as its PDF export, so the pages come
//! out as they do in the PDF.

use tauri::Runtime;

/// Shows the print panel for `pdf` as a sheet on `window` (macOS).
#[cfg(target_os = "macos")]
pub fn print<R: Runtime>(window: &tauri::Window<R>, pdf: Vec<u8>, title: String) -> Result<(), String> {
    use objc2::rc::Retained;
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSPrintInfo, NSWindow};
    use objc2_foundation::{NSData, NSString};
    use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};

    // The window's pointer crosses to the main thread, where it is used.
    let ns_window = window.ns_window().map_err(|e| e.to_string())? as usize;
    window
        .run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let data = NSData::with_bytes(&pdf);
            // SAFETY: the data is a PDF made by the export; PDFKit copes
            // with any bytes by returning nil.
            let Some(doc) = (unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }) else { return };
            let info = NSPrintInfo::sharedPrintInfo();
            // SAFETY: called on the main thread, as the marker shows.
            let op = unsafe {
                doc.printOperationForPrintInfo_scalingMode_autoRotate(
                    Some(&info),
                    PDFPrintScalingMode::PageScaleNone,
                    true,
                    mtm,
                )
            };
            let Some(op) = op else { return };
            op.setJobTitle(Some(&NSString::from_str(&title)));
            // SAFETY: the pointer is the live NSWindow of `window`, which
            // Tauri keeps alive while the window exists; retaining it keeps
            // it valid during the sheet.
            let Some(win) = (unsafe { Retained::retain(ns_window as *mut NSWindow) }) else { return };
            // SAFETY: no delegate or selector, so nothing is called back.
            unsafe {
                op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
                    &win,
                    None,
                    None,
                    std::ptr::null_mut(),
                )
            };
        })
        .map_err(|e| e.to_string())
}

/// Opens `pdf` in the system's viewer, to print from there. It is written
/// in a folder of its own, so a print never replaces another's file, and
/// no other user of the computer can read it or plant a link in its place.
/// The folders of prints over a day old, which their viewers are done
/// with, are removed first.
#[cfg(not(target_os = "macos"))]
pub fn print<R: Runtime>(_window: &tauri::Window<R>, pdf: Vec<u8>, title: String) -> Result<(), String> {
    let name: String = title.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let temp = std::env::temp_dir();
    remove_old_prints(&temp, std::time::Duration::from_secs(24 * 60 * 60));
    let dir = private_dir(&temp).map_err(|e| format!("Cannot make a folder to print from: {e}"))?;
    let path = dir.join(format!("{name}.pdf"));
    crate::files::write_atomic(&path, &pdf)?;
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| e.to_string())
}

/// What the name of each print's folder starts with.
#[cfg(any(not(target_os = "macos"), test))]
const PRINT_DIR: &str = "rinee-print-";

/// A new folder in `base` that only this user can open.
#[cfg(any(not(target_os = "macos"), test))]
fn private_dir(base: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    #[cfg(unix)]
    let builder = {
        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
    };
    // Windows gives a folder in the user's own temporary folder to the
    // user alone.
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    // A name someone else took first is passed over, never reused.
    for attempt in 0..100 {
        let dir = base.join(format!("{PRINT_DIR}{}-{nanos}-{attempt}", std::process::id()));
        match builder.create(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            made => return made.map(|()| dir),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Removes the print folders in `base` made at least `age` ago. Only
/// folders themselves, never through a link; and another user's, which
/// this one can't open, stay.
#[cfg(any(not(target_os = "macos"), test))]
fn remove_old_prints(base: &std::path::Path, age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let named = entry.file_name().to_string_lossy().starts_with(PRINT_DIR);
        // An entry's metadata is its own, not that of what a link names.
        let old = entry
            .metadata()
            .is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|elapsed| elapsed >= age)));
        if named && old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_base(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("rinee-test-print-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn each_print_has_a_folder_of_its_own() {
        let base = temp_base("own");
        let (a, b) = (private_dir(&base).unwrap(), private_dir(&base).unwrap());
        assert_ne!(a, b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn old_print_folders_are_removed() {
        let base = temp_base("old");
        let print = private_dir(&base).unwrap();
        std::fs::write(print.join("Notes.pdf"), b"%PDF").unwrap();
        std::fs::create_dir(base.join("other")).unwrap();
        std::fs::write(base.join(format!("{PRINT_DIR}file")), b"").unwrap();
        remove_old_prints(&base, std::time::Duration::from_secs(60 * 60));
        assert!(print.exists(), "a recent print is kept");
        remove_old_prints(&base, std::time::Duration::ZERO);
        assert!(!print.exists());
        assert!(base.join("other").exists() && base.join(format!("{PRINT_DIR}file")).exists());
        std::fs::remove_dir_all(base).unwrap();
    }

    /// A link named like a print's folder is not followed.
    #[cfg(unix)]
    #[test]
    fn a_link_named_like_a_print_folder_is_left_alone() {
        let base = temp_base("link");
        let target = temp_base("link-target");
        std::fs::write(target.join("keep"), b"").unwrap();
        std::os::unix::fs::symlink(&target, base.join(format!("{PRINT_DIR}link"))).unwrap();
        remove_old_prints(&base, std::time::Duration::ZERO);
        assert!(target.join("keep").exists());
        std::fs::remove_dir_all(base).unwrap();
        std::fs::remove_dir_all(target).unwrap();
    }
}
