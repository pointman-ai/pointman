//! A command's main outputs, built and published like any file the node publishes (the Python node's
//! extensions.py `publish` and `_place`): a video gets its proxy, poster and thumb, an image its
//! display copy and thumb, a frame sequence becomes one video, a page goes up with what it uses and
//! the extension's still, a model with its poster. Audio and documents, which the Python node's
//! `publish` skipped, get media.py's builds, and any other kind goes as the file it is. Each is posted
//! where the job was asked, and a re-made one lands on the same asset as a new version. The builds
//! are media.rs's.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::host::{Finished, Output};
use super::Files;
use crate::media::{self, Build, Profile};
use crate::proto::Command;

/// An output built, and where it goes on the board.
pub struct Placed {
    pub build: Build,
    /// the asset's path, the same each time the same thing is made
    pub path: String,
    pub project: Value,
    pub title: String,
}

/// Each main output of a finished command built, uploaded and published; the first one published
/// is the job's result (None when none could be). Every output must be in one of
/// `roots` (the extension's own folders and the dailies), or nothing of it is built. `dailies` is agent.toml's `root`:
/// an output under it is placed as the dailies would place it.
pub async fn publish(
    files: &dyn Files,
    cmd: &Command,
    done: &Finished,
    roots: Vec<PathBuf>,
    dailies: Option<PathBuf>,
    node: &str,
) -> Result<Option<Value>> {
    let mut first = None;
    for out in done.outputs.iter().filter(|o| o.is_main()) {
        if !within(&out.path, &roots) {
            bail!("{} isn't in a folder the extension may publish from", out.path.display());
        }
        let work = Work::new()?;
        let (o, all, kind, d, w) =
            (out.clone(), done.outputs.clone(), cmd.kind.clone(), dailies.clone(), work.0.clone());
        // ffmpeg and the rest block: off the runtime's threads
        let placed = tokio::task::spawn_blocking(move || build(&o, &all, &kind, d.as_deref(), &w)).await??;
        let Some(placed) = placed else { continue };
        let caption = super::summary(&cmd.kind, &done.result);
        let body = body(placed, &caption, cmd.created_by.as_deref(), cmd.id, node);
        let mut allowed = roots.clone();
        allowed.push(work.0.clone());
        let published = files.publish(body, &allowed).await?;
        first.get_or_insert(published);
    }
    Ok(first)
}

/// What `out` becomes, and where it goes: None for a sequence that names no frame. `kind` is the
/// job's (`opendesign.make`), whose extension names the project when the output isn't in the dailies.
pub fn build(
    out: &Output,
    outputs: &[Output],
    kind: &str,
    dailies: Option<&Path>,
    work: &Path,
) -> Result<Option<Placed>> {
    let quiet = |_: &str, _: Option<f64>| {};
    let meta = out.meta.as_object().cloned().unwrap_or_default();
    let said = |k: &str| meta.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let poster = outputs.iter().find(|o| o.role == super::host::Role::ROLE_POSTER && o.kind == "image").map(|o| o.path.as_path());
    let name = name_of(&out.path);
    let (mut build, at, title) = match out.kind.as_str() {
        "sequence" => {
            let Some(first) = said("first_file") else { return Ok(None) };
            let Some(key) = media::key_for(&format!("{name}/{first}")) else { return Ok(None) };
            let parent = out.path.parent().unwrap_or(Path::new("/"));
            let build = if media::frames(parent, &key).len() >= 2 {
                media::build_sequence(parent, &key, work, &quiet)?
            } else {
                media::build_image(&out.path.join(&first), work, &quiet)?
            };
            let at = out.path.join(key.rsplit('/').next().unwrap_or(&key));
            (build, at, py_stem(&said("file").unwrap_or(name)))
        }
        "image" => (media::build_image(&out.path, work, &quiet)?, out.path.clone(), name),
        "video" => (media::build_video(&out.path, work, &quiet, &Profile::default(), None)?, out.path.clone(), name),
        "page" => {
            // a design (opendesign.make): the page with what it uses from its own folder, and the
            // extension's still as its preview, else the node's own thumb
            let folder = out.path.parent().unwrap_or(Path::new("/"));
            let build = media::build_page(&out.path, folder, work, &quiet, poster)?;
            let own = build.meta.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            let title = said("title").or(own).or_else(|| said("file")).unwrap_or_else(|| py_stem(&name));
            (build, out.path.clone(), title)
        }
        "model" => (media::model_with_poster(&out.path, poster, work)?, out.path.clone(), name),
        // kinds the Python node skipped: audio and documents as the docs' output kinds have them, and
        // anything else (the SDK template's text) as the file it is, as share_file's as_is sends one
        "audio" => (media::build_audio(&out.path, work, &quiet)?, out.path.clone(), name),
        "document" => (media::build_document(&out.path, work, &quiet)?, out.path.clone(), name),
        _ => (media::as_is(&out.path), out.path.clone(), name),
    };
    for (k, v) in &meta {
        if !build.meta.contains_key(k) {
            build.meta.insert(k.clone(), v.clone());
        }
    }
    let (path, project) = place(&at, kind, &out.meta, dailies);
    Ok(Some(Placed { build, path, project, title }))
}

/// `/v1/node/publish`'s payload, as publisher.py's `upload_and_publish` sends it, with each file's
/// local path as `file` (Files::publish swaps in its sha256 once it's up).
pub fn body(p: Placed, caption: &str, by: Option<&str>, request: i64, node: &str) -> Value {
    let files: Vec<Value> = p
        .build
        .files
        .iter()
        .map(|f| {
            let size = std::fs::metadata(&f.path).map(|m| m.len()).unwrap_or(0);
            json!({
                "file": f.path, "role": f.role, "name": f.name, "path": f.rel, "mime": f.mime, "size": size,
                "width": f.width, "height": f.height, "duration": f.duration,
            })
        })
        .collect();
    json!({
        "project": p.project,
        "asset": {"path": p.path, "title": p.title, "kind": p.build.kind},
        "caption": caption,
        "source": {"host": node, "request": request},
        "meta": p.build.meta,
        "files": files,
        "by": by,
        "post": {"request_id": request},
    })
}

/// Its path and project on the board: as in the dailies when it's under their folder, else under
/// the extension's own project, by the file it came from (`_place`).
pub fn place(path: &Path, kind: &str, meta: &Value, dailies: Option<&Path>) -> (String, Value) {
    if let Some(rel) = dailies.and_then(|d| resolved(path).strip_prefix(resolved(d)).ok().map(posix)) {
        let parts: Vec<&str> = rel.split('/').collect();
        let slug = if parts.len() > 1 { parts[0] } else { "misc" };
        return (rel.clone(), json!({"slug": slug, "name": slug}));
    }
    let ext = kind.split('.').next().unwrap_or(kind);
    let said = |k: &str| meta.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let parent = path.parent().map(name_of).unwrap_or_default();
    let source = py_stem(said("file").unwrap_or(&parent));
    // publish_as: one name for every version, whatever the file's called this time
    let file = said("publish_as").map(str::to_string).unwrap_or_else(|| name_of(path));
    (format!("{ext}/{source}/{file}"), json!({"slug": ext, "name": py_title(ext)}))
}

/// A path with its links followed, as far as it exists (Python's `Path.resolve()`).
fn resolved(p: &Path) -> PathBuf {
    if let Ok(real) = p.canonicalize() {
        return real;
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => resolved(parent).join(name),
        _ => p.to_path_buf(),
    }
}

/// Whether `path` is inside one of `roots`, links followed.
fn within(path: &Path, roots: &[PathBuf]) -> bool {
    let real = resolved(path);
    roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn posix(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// `Path(s).stem`, as Python 3.12 has it: the last part's name without its last suffix.
pub(super) fn py_stem(s: &str) -> String {
    let name = s.trim_end_matches('/').rsplit('/').next().unwrap_or(s);
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

/// `str.title()`: each run of letters capitalised ("opendesign" is "Opendesign").
fn py_title(s: &str) -> String {
    let mut after_letter = false;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_alphabetic() {
            if after_letter {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            after_letter = true;
        } else {
            out.push(c);
            after_letter = false;
        }
    }
    out
}

/// A build's scratch folder, removed when the publish is over, however it went.
pub(super) struct Work(pub(super) PathBuf);

impl Work {
    pub(super) fn new() -> Result<Work> {
        Ok(Work(media::workdir()?))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_outside_the_dailies_go_under_the_extensions_project() {
        let meta = json!({"file": "hello-card", "project": "hello-card", "publish_as": "index.html"});
        let (path, project) = place(Path::new("/x/od/projects/hello-card/hello.html"), "opendesign.make", &meta, None);
        assert_eq!(path, "opendesign/hello-card/index.html");
        assert_eq!(project, json!({"slug": "opendesign", "name": "Opendesign"}));
        // without a file or publish_as: the folder it's in, and its own name
        let (path, _) = place(Path::new("/x/renders/shot.mp4"), "blender.render", &json!({}), None);
        assert_eq!(path, "blender/renders/shot.mp4");
        let (path, _) =
            place(Path::new("/x/out/a.png"), "blender.preview", &json!({"file": "/w/scene.v2.blend"}), None);
        assert_eq!(path, "blender/scene.v2/a.png");
    }

    #[test]
    fn outputs_in_the_dailies_are_placed_as_the_dailies_place_them() {
        let dir = std::env::temp_dir().join(format!("mbn-outputs-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ep1/renders")).unwrap();
        let (path, project) = place(&dir.join("ep1/renders/Set-####.png"), "blender.render", &json!({}), Some(&dir));
        assert_eq!(path, "ep1/renders/Set-####.png");
        assert_eq!(project, json!({"slug": "ep1", "name": "ep1"}));
        let (path, project) = place(&dir.join("loose.mp4"), "blender.render", &json!({}), Some(&dir));
        assert_eq!((path.as_str(), project["slug"].as_str()), ("loose.mp4", Some("misc")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pythons_stem_and_title() {
        assert_eq!(py_stem("a/b.blend"), "b");
        assert_eq!(py_stem("render.v2."), "render.v2.");
        assert_eq!(py_stem(".hidden"), ".hidden");
        assert_eq!(py_stem("hello-card"), "hello-card");
        assert_eq!(py_title("opendesign"), "Opendesign");
        assert_eq!(py_title("my_ext3d"), "My_Ext3D");
    }
}
