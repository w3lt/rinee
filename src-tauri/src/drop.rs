//! What a drop the window took carries besides files: Tauri reports only
//! the files and the position.

use serde::Serialize;

#[derive(Serialize, Default)]
pub struct DropInfo {
    /// Text dragged from another app.
    text: Option<String>,
    /// Whether Option is held: copy rather than move.
    copy: bool,
}

/// The text on the drag pasteboard, and whether Option is held.
#[tauri::command]
pub fn drop_info() -> DropInfo {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{
            NSEvent, NSEventModifierFlags, NSPasteboard, NSPasteboardNameDrag, NSPasteboardTypeString,
        };
        // SAFETY: the statics are AppKit's constant names, and the pasteboard
        // calls only read it.
        let text = unsafe {
            let board = NSPasteboard::pasteboardWithName(NSPasteboardNameDrag);
            board.stringForType(NSPasteboardTypeString).map(|s| s.to_string())
        };
        let copy = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option);
        DropInfo { text, copy }
    }
    #[cfg(not(target_os = "macos"))]
    DropInfo::default()
}
