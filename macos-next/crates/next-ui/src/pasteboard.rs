//! Files copied in Finder (⌘C on a file, then ⌘V in a box): the pasteboard's file URLs (`public.file-url`, one per
//! item), read straight from NSPasteboard, as GPUI 0.2.2's clipboard has only text and images. Finder also puts the
//! files' names there as text, so a box that takes files asks for these first.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

thread_local! {
    /// what `put_file` has put while recording (a test's), else None: the pasteboard is written
    static PUTS: RefCell<Option<Vec<(PathBuf, bool)>>> = const { RefCell::new(None) };
}

/// From now on (on this thread) `put_file` records what it would put, and never touches the clipboard: `puts()`.
/// Started over each time.
pub fn record_puts() {
    PUTS.with(|r| *r.borrow_mut() = Some(vec![]));
}

/// What `put_file` has put since `record_puts`: each file, and whether it went as a picture too.
pub fn puts() -> Vec<(PathBuf, bool)> {
    PUTS.with(|r| r.borrow().clone().unwrap_or_default())
}

/// VEL-120: a file on the general pasteboard as Finder's ⌘C puts one (its file URL, its name as text), so ⌘V in
/// Finder, Mail or Slack pastes the file itself; `picture`: its picture too (TIFF), for apps that take a picture. False
/// when it couldn't (not macOS, or the pasteboard refused it).
pub fn put_file(path: &Path, picture: bool) -> bool {
    let recorded = PUTS.with(|r| r.borrow_mut().as_mut().map(|v| v.push((path.to_path_buf(), picture))).is_some());
    if recorded {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        mac::put_file_in(&objc2_app_kit::NSPasteboard::generalPasteboard(), path, picture)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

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
    use std::path::{Path, PathBuf};

    use objc2::AllocAnyThread;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSImage, NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypeString, NSPasteboardTypeTIFF, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString, NSURL};

    /// `put_file` on `pb`: one item, the file's URL and its name, and its picture as TIFF when `picture` and it reads as
    /// one
    pub fn put_file_in(pb: &NSPasteboard, path: &Path, picture: bool) -> bool {
        let at = NSString::from_str(&path.to_string_lossy());
        let Some(url) = NSURL::fileURLWithPath(&at).absoluteString() else { return false };
        let item = NSPasteboardItem::new();
        if !item.setString_forType(&url, unsafe { NSPasteboardTypeFileURL }) {
            return false;
        }
        if let Some(name) = path.file_name() {
            item.setString_forType(&NSString::from_str(&name.to_string_lossy()), unsafe { NSPasteboardTypeString });
        }
        if picture && let Some(tiff) = NSImage::initWithContentsOfFile(NSImage::alloc(), &at).and_then(|i| i.TIFFRepresentation()) {
            item.setData_forType(&tiff, unsafe { NSPasteboardTypeTIFF });
        }
        pb.clearContents();
        pb.writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::<dyn NSPasteboardWriting>::from_retained(item)]))
    }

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

        /// VEL-120: a file put as Finder's ⌘C puts one, on a pasteboard of its own: its URL reads back as its path, its
        /// name is the text, and a picture is a picture (TIFF) too; a file that isn't one has no picture.
        #[test]
        fn a_file_put_on_the_pasteboard_pastes_as_the_file_and_a_picture_as_a_picture() {
            let dir = std::env::temp_dir().join(format!("next-ui-put-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (shot, notes) = (dir.join("render shot.png"), dir.join("notes.txt"));
            std::fs::write(&shot, include_bytes!("../../next-board/fixtures/img/file_2610.png")).unwrap();
            std::fs::write(&notes, "hi").unwrap();
            let pb = NSPasteboard::pasteboardWithUniqueName();
            let types = |pb: &NSPasteboard| -> Vec<String> {
                let items = pb.pasteboardItems().unwrap();
                items.iter().flat_map(|i| i.types().iter().map(|t| t.to_string()).collect::<Vec<_>>()).collect()
            };
            assert!(put_file_in(&pb, &shot, true));
            let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
            assert_eq!(file_paths_in(&pb).iter().map(|p| real(p)).collect::<Vec<_>>(), [real(&shot)]);
            let t = types(&pb);
            assert!(t.contains(&"public.file-url".to_string()) && t.contains(&"public.tiff".to_string()), "{t:?}");
            assert_eq!(pb.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string()).as_deref(), Some("render shot.png"));
            assert!(put_file_in(&pb, &notes, false));
            let t = types(&pb);
            assert!(t.contains(&"public.file-url".to_string()) && !t.contains(&"public.tiff".to_string()), "one item, the file's: {t:?}");
            assert_eq!(pb.pasteboardItems().unwrap().len(), 1, "the last put only");
            unsafe {
                let _: () = objc2::msg_send![&*pb, releaseGlobally];
            }
            let _ = std::fs::remove_dir_all(dir);
        }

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
