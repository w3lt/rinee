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

/// Opens `pdf` in the system's viewer, to print from there.
#[cfg(not(target_os = "macos"))]
pub fn print<R: Runtime>(_window: &tauri::Window<R>, pdf: Vec<u8>, title: String) -> Result<(), String> {
    let name: String = title.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let path = std::env::temp_dir().join(format!("{name}.pdf"));
    crate::files::write_atomic(&path, &pdf)?;
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| e.to_string())
}
