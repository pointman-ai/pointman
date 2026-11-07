//! Files copied in Finder (⌘C on a file, then ⌘V in a box): the pasteboard's file URLs (`public.file-url`, one per
//! item), read straight from NSPasteboard, as GPUI 0.2.2's clipboard has only text and images. Finder also puts the
//! files' names there as text, so a box that takes files asks for these first.

use std::path::PathBuf;

/// The files on the general pasteboard, as paths (macOS); none elsewhere, or when it holds none.
pub fn file_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        mac::file_paths_in(&objc2_app_kit::NSPasteboard::generalPasteboard())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::PathBuf;

    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::NSURL;

    /// each item's file URL as a path: Finder's are file reference URLs (`file:///.file/id=…`), turned into the
    /// file's path as it is now
    pub fn file_paths_in(pb: &NSPasteboard) -> Vec<PathBuf> {
        let Some(items) = pb.pasteboardItems() else { return vec![] };
        let file_url = unsafe { NSPasteboardTypeFileURL };
        items
            .iter()
            .filter_map(|item| {
                let s = item.stringForType(file_url)?;
                let url = NSURL::URLWithString(&s)?.filePathURL()?;
                Some(PathBuf::from(url.path()?.to_string()))
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::rc::Retained;
        use objc2::runtime::ProtocolObject;
        use objc2_app_kit::{NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting};
        use objc2_foundation::{NSArray, NSString};

        /// On a pasteboard of its own (never the clipboard you use): a file reference URL as Finder writes it, a plain
        /// file URL, and an item with only text.
        #[test]
        fn file_urls_on_the_pasteboard_are_read_as_paths() {
            let dir = std::env::temp_dir().join(format!("next-ui-pasteboard-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (a, b) = (dir.join("shot.png"), dir.join("notes and more.txt"));
            std::fs::write(&a, [1u8; 10]).unwrap();
            std::fs::write(&b, "hi").unwrap();
            let pb = NSPasteboard::pasteboardWithUniqueName();
            pb.clearContents();
            let item = |url: Option<Retained<NSString>>, text: Option<&str>| {
                let i = NSPasteboardItem::new();
                if let Some(u) = url {
                    i.setString_forType(&u, unsafe { NSPasteboardTypeFileURL });
                }
                if let Some(t) = text {
                    i.setString_forType(&NSString::from_str(t), unsafe { NSPasteboardTypeString });
                }
                ProtocolObject::<dyn NSPasteboardWriting>::from_retained(i)
            };
            let url = |p: &std::path::Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            let reference = url(&a).fileReferenceURL().unwrap().absoluteString();
            assert!(reference.as_ref().unwrap().to_string().contains("/.file/id="), "Finder's form: {reference:?}");
            let items = [item(reference, Some("shot.png")), item(url(&b).absoluteString(), None), item(None, Some("just text"))];
            assert!(pb.writeObjects(&NSArray::from_retained_slice(&items)));
            let got = file_paths_in(&pb);
            unsafe {
                let _: () = objc2::msg_send![&*pb, releaseGlobally];
            }
            let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
            assert_eq!(got.iter().map(|p| real(p)).collect::<Vec<_>>(), [real(&a), real(&b)], "{got:?}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
