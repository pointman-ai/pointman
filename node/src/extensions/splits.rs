//! Board files, and renders split across machines (MB-356): the Python node's extensions.py `fetch`,
//! `part_folder`, `part_result` and `_join`, for core's server/splits.py.
//!
//! - **Board files:** each board link (`pointman://asset/<id>`, `?v=` a version) in a job's marked params
//!   (board_files.rs) is fetched into the extension's own folder, once per version, checked against its sha256, and
//!   passed on as a path. For Blender's commands (UNPACKS), a .zip (a .blend and its textures) is unpacked and its
//!   .blend given; any other command gets the .zip as it is.
//! - **Parts:** one part of a split render (`params.part`) renders into a folder its parts share (one
//!   per file and settings, so asking again carries on from the frames there), posts nothing, and
//!   answers with its frames as a short video (`segment`), uploaded for the join.
//! - **The join** (`render.join`, taken wherever a splittable kind is): every part's video, fetched,
//!   joined as one, and published as the render's file under Blender.

use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{bail, Context, Result};
use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::host::Finished;
use super::outputs::{self, py_stem, Placed, Work};
use super::Files;
use crate::jobparams;
use crate::media::{self, Profile};
use crate::proto::Command;
use crate::types::pointman::v1::RenderJoinParams;

/// Core's job that joins a split render's parts (splits.py's JOIN).
pub const JOIN: &str = "render.join";
/// The kinds core may split across machines: a node running one also joins (splits.py's SPLITTABLE).
pub const SPLITTABLE: &[&str] = &["blender.render"];
/// The commands whose board file may be a .zip of a .blend and its textures, given as its .blend (MB-817): Blender's
/// render and preview. Any other command gets a .zip as it is, whatever its name.
pub const UNPACKS: &[&str] = &["blender.render", "blender.preview"];

/// A board link to a file: its asset's id and what follows `?` (`v=`, a version's id or number). The id may be
/// written as the board shows it (`file_12`) or bare (`12`).
pub fn asset_link(s: &str) -> Option<(i64, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^(?:pointman|messageboard|dailies)://asset/(?:file_)?(\d+)(?:\?(\S*))?$").expect("a valid pattern")
    });
    let c = re.captures(s)?;
    Some((c[1].parse().ok()?, c.get(2).map_or("", |m| m.as_str()).to_string()))
}

/// Each board file's fetch, by its sha256, one at a time: a split render's parts arrive together,
/// and a second part waits for the first's download and unpack, then finds them there.
static FETCHING: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();

/// The board file `asset` (core's `GET /v1/node/requests/{job}/assets/{id}`) holds, in the extension's folder
/// (`<state>/files/<sha256>/<name>`): fetched once per version and checked against its hash. With `unpack` (UNPACKS'
/// commands), a .zip gives its one .blend, unpacked beside it once.
pub async fn fetch(files: &dyn Files, asset: &Value, query: &str, state_dir: &Path, unpack: bool) -> Result<PathBuf> {
    let (sha, name, url) = original(asset, query)?;
    let lock = FETCHING.get_or_init(Mutex::default).lock().unwrap().entry(sha.clone()).or_default().clone();
    let got = {
        let _one = lock.lock().await;
        fetch_one(files, &sha, &name, &url, state_dir, unpack).await
    };
    // the last one waiting takes the lock away
    let mut all = FETCHING.get_or_init(Mutex::default).lock().unwrap();
    if Arc::strong_count(&lock) == 2 {
        all.remove(&sha);
    }
    got
}

/// [`fetch`], once it's this file's turn.
async fn fetch_one(
    files: &dyn Files,
    sha: &str,
    name: &str,
    url: &str,
    state_dir: &Path,
    unpack: bool,
) -> Result<PathBuf> {
    let folder = state_dir.join("files").join(sha);
    let dest = folder.join(name);
    if !dest.exists() {
        std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
        files.download(url, &dest, Some(sha)).await?;
    }
    if !unpack || !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        return Ok(dest);
    }
    let name = name.to_string();
    tokio::task::spawn_blocking(move || unpacked(&dest, &name)).await?
}

/// The roles a version's original can have, as core gives them (v1/files.py's renditions_in): `file` (shared as it
/// is) first, then what an upload's type makes it. Its thumbnails, posters and waveforms are never it.
const ORIGINALS: [&str; 6] = ["file", "document", "video", "audio", "image", "usdz"];

/// What fetching `asset` would add to the extension's folder: the original's sha256 and its size in bytes, 0 when
/// that version is there already.
pub fn to_fetch(asset: &Value, query: &str, state_dir: &Path) -> Result<(String, u64)> {
    let (sha, name, _) = original(asset, query)?;
    let here = state_dir.join("files").join(&sha).join(&name).exists();
    let size = if here { 0 } else { original_file(asset, query)?["size"].as_u64().unwrap_or(0) };
    Ok((sha, size))
}

/// The original's entry among the version's files. A `v=` that names none of the file's versions is an error, never
/// the newest: a pinned link gets what it pins or fails (MB-817).
fn original_file<'a>(asset: &'a Value, query: &str) -> Result<&'a Value> {
    let want =
        query.split('&').filter_map(|kv| kv.split_once('=')).filter(|(k, _)| *k == "v").map(|(_, v)| v).next_back();
    let want = want.filter(|w| !w.is_empty());
    let versions = asset["versions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let by = |k: &str, w: &str| versions.iter().find(|x| text(&x[k]) == w);
    let version = match want {
        None => versions.first(),
        Some(w) => match by("id", w).or_else(|| by("number", w)) {
            Some(v) => Some(v),
            None => bail!("it has no version {w} (v= is one of its versions' ids or numbers)"),
        },
    };
    let files = version.and_then(|v| v["files"].as_array());
    let found = files.and_then(|files| ORIGINALS.iter().find_map(|role| files.iter().find(|f| f["role"] == *role)));
    found.context("that board file's version has no original to fetch, only its previews")
}

/// The version `query` asks for (`v=` its id, else its number; the newest without one, or with an empty one), and
/// its original: (sha256, name, link).
fn original(asset: &Value, query: &str) -> Result<(String, String, String)> {
    let f = original_file(asset, query)?;
    let sha = f["sha256"].as_str().unwrap_or_default();
    // the folder it's kept in is named by it: only a sha256 will do
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("core gave that board file no sha256");
    }
    let name = f["name"].as_str().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    let name = if matches!(name, "" | "." | "..") { "file" } else { name };
    Ok((sha.to_string(), name.to_string(), text(&f["url"])))
}

/// A .zip's one .blend (or the one named as the .zip is), unpacked once into `unpacked/` beside it.
/// Nothing in it may land outside that folder, and it may hold no links: a link's target is outside its paths' check,
/// and a .blend never needs one (zip 8's extract could write through one, MB-607). macOS's `__MACOSX/` and `._` files
/// aren't counted.
fn unpacked(zip: &Path, name: &str) -> Result<PathBuf> {
    let folder = zip.parent().context("a board file has a folder")?;
    let inside = folder.join("unpacked");
    if !inside.exists() {
        let tmp = folder.join(".unpacking");
        let _ = std::fs::remove_dir_all(&tmp);
        let file = std::fs::File::open(zip).with_context(|| format!("opening {name}"))?;
        let mut z = zip::ZipArchive::new(file).with_context(|| format!("{name} isn't a zip"))?;
        for i in 0..z.len() {
            let item = z.by_index_raw(i)?;
            let path = item.name()?;
            if item.enclosed_name().is_none() {
                bail!("{name} has a path outside itself: {path}");
            }
            if item.is_symlink() {
                bail!("{name} holds a link, {path}: unpack it and zip the files themselves");
            }
        }
        z.extract(&tmp).with_context(|| format!("unpacking {name}"))?;
        std::fs::rename(&tmp, &inside)?;
    }
    let stem = py_stem(name);
    let mut blends = Vec::new();
    blends_in(&inside, &mut blends);
    blends.sort();
    let named: Vec<&PathBuf> = blends.iter().filter(|b| py_stem(&b.to_string_lossy()) == stem).collect();
    let pick: Vec<&PathBuf> = if named.is_empty() { blends.iter().collect() } else { named };
    match pick[..] {
        [one] => Ok(one.clone()),
        _ => bail!("{name} should hold one .blend (or one named {stem}.blend); it has {}", blends.len()),
    }
}

/// Every .blend under `dir`, links not followed.
fn blends_in(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() && name != "__MACOSX" {
            blends_in(&e.path(), out);
        } else if kind.is_file() && name.ends_with(".blend") && !name.starts_with("._") {
            out.push(e.path());
        }
    }
}

/// Where this machine keeps a split render's frames: one folder per file and settings, so its parts
/// share it, and asking again carries on from the frames already there. Named as the Python node
/// named it, so a render started on one node carries on with the other.
pub fn part_folder(state_dir: &Path, params: &Value) -> Result<PathBuf> {
    let keyed: Map<String, Value> = ["file", "scene", "camera", "samples"]
        .iter()
        .map(|k| (k.to_string(), params.get(*k).cloned().unwrap_or(Value::Null)))
        .collect();
    let key = format!("{:x}", Sha256::digest(py_dumps(&Value::Object(keyed)).as_bytes()));
    let folder = state_dir.join("renders").join(&key[..16]);
    std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
    Ok(folder)
}

/// A part's frames as a short video, uploaded for the join: the extension's answer with `segment`
/// (the video's sha256 and name), `file` and `machine` (extensions.py's `part_result`).
pub async fn part_result(
    files: &dyn Files,
    done: &Finished,
    params: &Value,
    part: &Value,
    node: &str,
) -> Result<Value> {
    let wanted: BTreeSet<i64> = frames_of(&text(&params["frames"])).into_iter().collect();
    let mut frames = Vec::new();
    if let Some(out) = done.outputs.iter().find(|o| o.kind == "sequence") {
        let first = out.meta["first_file"].as_str().filter(|s| !s.is_empty());
        let name = out.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(key) = first.and_then(|f| media::key_for(&format!("{name}/{f}"))) {
            frames = media::frames(out.path.parent().unwrap_or(Path::new("/")), &key)
                .into_iter()
                .filter(|f| media::frame_number(f).is_some_and(|n| wanted.contains(&(n as i64))))
                .collect();
        }
    }
    if frames.is_empty() {
        bail!("the part has no frames to show");
    }
    let work = Work::new()?;
    let index = part["index"].as_i64().unwrap_or(0);
    let segment = work.0.join(format!("part-{index:03}.mp4"));
    let to = segment.clone();
    tokio::task::spawn_blocking(move || media::encode_frames(&frames, &to, &|_, _| {}, 24, 1080, "6M")).await??;
    let sha = files.upload(&segment, "video/mp4").await?;
    let mut result = done.result.as_object().cloned().unwrap_or_default();
    result.insert("segment".into(), json!({"sha256": sha, "name": format!("part-{index:03}.mp4")}));
    let file = text(&params["file"]);
    result.insert("file".into(), json!(file.rsplit('/').next().unwrap_or_default()));
    result.insert("machine".into(), json!(node));
    Ok(Value::Object(result))
}

/// A split render's parts, from every machine that rendered them, as one video (extensions.py's
/// `_join`): published as the render's file under Blender and posted where it was asked for. `say`
/// puts a line on the job as it goes. The caption and core's answer to the publish, as RenderJoinResult.
pub async fn join<F, Fut>(
    files: &dyn Files,
    cmd: &Command,
    p: &RenderJoinParams,
    node: &str,
    say: F,
) -> Result<(String, Value)>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = ()>,
{
    let parts = p.parts.as_slice();
    if parts.is_empty() || parts.iter().any(|x| x.url.as_deref().is_none_or(str::is_empty)) {
        bail!("a part has no preview to join");
    }
    say(format!("fetching {} parts", parts.len())).await;
    let work = Work::new()?;
    let mut got = Vec::new();
    for (i, x) in parts.iter().enumerate() {
        let dest = work.0.join(format!("part-{:03}.mp4", i + 1));
        files.download(x.url.as_deref().unwrap_or_default(), &dest, None).await?;
        got.push(dest);
    }
    say(format!("joining {} parts", parts.len())).await;
    let name = p.name.as_deref().filter(|s| !s.is_empty()).unwrap_or("render");
    let stem = py_stem(name);
    let (w, s) = (work.0.clone(), stem.clone());
    let mut build = tokio::task::spawn_blocking(move || {
        let joined = media::join_videos(&got, &w.join(format!("{s}.mp4")), &|_, _| {}, 24, "6M")?;
        let out = w.join("out");
        std::fs::create_dir_all(&out)?;
        media::build_video(&joined, &out, &|_, _| {}, &Profile::default(), None)
    })
    .await??;
    let mut frames: Vec<i64> = Vec::new();
    let mut on: Vec<(String, usize)> = Vec::new();
    for x in parts {
        let these = frames_of(x.frames.as_deref().unwrap_or_default());
        let machine = Some(x.machine.name.as_str()).filter(|m| !m.is_empty()).unwrap_or("?");
        match on.iter_mut().find(|(m, _)| m == machine) {
            Some((_, n)) => *n += these.len(),
            None => on.push((machine.to_string(), these.len())),
        }
        frames.extend(these);
    }
    let (Some(first), Some(last)) = (frames.iter().min(), frames.iter().max()) else {
        bail!("the parts name no frames to join");
    };
    let mut most = on.clone();
    most.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let caption = format!(
        "Rendered {} frames on {} machine{}: {}",
        frames.len(),
        on.len(),
        if on.len() != 1 { "s" } else { "" },
        most.iter().map(|(m, n)| format!("{m} {n}")).collect::<Vec<_>>().join(", ")
    );
    let machines: Map<String, Value> = on.iter().map(|(m, n)| (m.clone(), json!(n))).collect();
    let frames_on: Vec<Value> = parts
        .iter()
        // (a file's own words: each machine by its name, as before)
        .map(|x| json!({"machine": x.machine.name, "frames": x.frames, "folder": x.folder.as_option()}))
        .collect();
    let said = json!({
        "sequence": true, "frames": frames.len(), "first_frame": first, "last_frame": last,
        "split": {"parts": parts.len(), "machines": machines}, "frames_on": frames_on,
    });
    for (k, v) in said.as_object().cloned().unwrap_or_default() {
        build.meta.insert(k, v);
    }
    let placed = Placed {
        build,
        path: format!("blender/{stem}/{stem}.mp4"),
        project: json!({"slug": "blender", "name": "Blender"}),
        title: stem,
    };
    let body = outputs::body(placed, &caption, cmd.created_by.as_deref(), cmd.id, node);
    let published = files.publish(body, std::slice::from_ref(&work.0)).await?;
    // core's answer, as RenderJoinResult (read as a job's result is: what isn't its type left out)
    let result = match jobparams::result_pb(JOIN, &published) {
        Ok(Some(r)) => jobparams::result_value(&r),
        _ => published,
    };
    Ok((caption, result))
}

/// "1-20,25" is 1 to 20 and 25, in order, once each (core's splits.frames_of checked it already).
pub fn frames_of(spec: &str) -> Vec<i64> {
    let mut out = BTreeSet::new();
    for part in spec.split(',').map(str::trim) {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.trim().parse::<i64>(), b.trim().parse::<i64>()) {
                out.extend(a..=b);
            }
        } else if let Ok(n) = part.parse() {
            out.insert(n);
        }
    }
    out.into_iter().collect()
}

/// A value as Python's `str()` has it, for what's a string or a number: "" for null.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `json.dumps(v, sort_keys=True)` as Python writes it: `", "` and `": "` between, keys in order,
/// and anything past ASCII as `\uXXXX`.
fn py_dumps(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(py_dumps).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            let items: Vec<String> = keys.iter().map(|k| format!("{}: {}", py_string(k), py_dumps(&o[*k]))).collect();
            format!("{{{}}}", items.join(", "))
        }
        Value::String(s) => py_string(s),
        other => other.to_string(),
    }
}

fn py_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// core's join as the fixture has it, read through RenderJoinParams; and core's answer to its publish as
    /// RenderJoinResult.
    #[test]
    fn the_fixtures_join() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs/render.join.json");
        let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let p: RenderJoinParams = jobparams::params(&crate::jobs::fixture_params("render.join")).unwrap();
        assert_eq!((p.render.id.as_str(), p.name.as_deref(), p.parts.len()), ("job_8800", Some("scene.blend"), 2));
        let frames: Vec<i64> =
            p.parts.iter().flat_map(|x| frames_of(x.frames.as_deref().unwrap_or_default())).collect();
        assert_eq!(frames.len(), 40);
        let on = |x: &crate::types::pointman::v1::render_join_params::Part| json!({"machine": x.machine.name, "frames": x.frames, "folder": x.folder.as_option()});
        assert_eq!(on(&p.parts[0]), json!({"machine": "studio", "frames": "1-20", "folder": "/tmp/render-1"}));
        assert_eq!(on(&p.parts[1]), json!({"machine": "nixos", "frames": "21-40", "folder": null}));
        assert!(p.parts.iter().all(|x| x.url.as_deref().is_some_and(|u| u.starts_with("/media/"))));
        let r = jobparams::result_pb(JOIN, &job["result"]).unwrap().unwrap();
        assert_eq!(jobparams::result_value(&r), job["result"]);
    }

    #[test]
    fn board_links() {
        assert_eq!(asset_link("pointman://asset/12"), Some((12, String::new())));
        assert_eq!(asset_link("messageboard://asset/7?v=3"), Some((7, "v=3".into())));
        assert_eq!(asset_link("dailies://asset/7?v=3&t=2"), Some((7, "v=3&t=2".into())));
        assert_eq!(asset_link("/Users/me/scene.blend"), None);
        assert_eq!(asset_link("pointman://asset/12 x"), None);
        assert_eq!(asset_link("pointman://asset/file_7457?v=2"), Some((7457, "v=2".into())));
        assert_eq!(asset_link("pointman://asset/file_"), None);
    }

    #[test]
    fn the_version_asked_for_or_the_newest() {
        let f = |sha: &str| json!([{"role": "thumb", "sha256": "0".repeat(64)}, {"role": "file", "sha256": sha, "name": "a/scene.blend", "url": "/media/x"}]);
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let asset =
            json!({"versions": [{"id": 90, "number": 2, "files": f(&b)}, {"id": 80, "number": 1, "files": f(&a)}]});
        assert_eq!(original(&asset, "").unwrap(), (b.clone(), "scene.blend".into(), "/media/x".into()));
        assert_eq!(original(&asset, "v=80").unwrap().0, a); // by id
        assert_eq!(original(&asset, "v=1").unwrap().0, a); // by number
        assert_eq!(original(&asset, "v=").unwrap().0, b); // an empty v= pins nothing: the newest
        assert_eq!(original(&asset, "e=1&s=sig").unwrap().0, b); // nor does another word
        // a v= that names no version is an error, never the newest, for the size check too
        let none = "it has no version 5 (v= is one of its versions' ids or numbers)";
        assert_eq!(original(&asset, "v=5").unwrap_err().to_string(), none);
        let dir = std::env::temp_dir().join(format!("mbn-noversion-{}", std::process::id()));
        assert_eq!(to_fetch(&asset, "v=5", &dir).unwrap_err().to_string(), none);
        let previews = json!([{"role": "thumb", "sha256": a}, {"role": "poster", "sha256": a}]);
        let none = json!({"versions": [{"id": 1, "files": previews}]});
        assert!(original(&none, "").unwrap_err().to_string().contains("no original"));
        let bad = json!({"versions": [{"files": [{"role": "file", "sha256": "../../x", "name": "x"}]}]});
        assert!(original(&bad, "").is_err());
    }

    /// MB-817: an upload's original has the role its type gives it (a PDF's is `document`, a video's `video`), and a
    /// file shared as it is (`file`) comes before a preview of it.
    #[test]
    fn the_original_whatever_its_role() {
        let (pdf, mp4, blend) = ("c".repeat(64), "d".repeat(64), "e".repeat(64));
        let one = |files: Value| json!({"versions": [{"id": 1, "number": 1, "files": files}]});
        let invoice = one(json!([{"role": "thumb", "sha256": "0".repeat(64), "name": "t.webp"},
                                 {"role": "document", "sha256": pdf, "name": "invoice.pdf", "url": "/media/p",
                                  "size": 812}]));
        assert_eq!(original(&invoice, "").unwrap(), (pdf.clone(), "invoice.pdf".into(), "/media/p".into()));
        let video = one(
            json!([{"role": "poster", "sha256": "0".repeat(64)}, {"role": "video", "sha256": mp4, "name": "cut.mp4"}]),
        );
        assert_eq!(original(&video, "").unwrap().0, mp4);
        let shared = one(json!([{"role": "video", "sha256": mp4, "name": "preview.mp4"},
                                {"role": "file", "sha256": blend, "name": "scene.blend"}]));
        assert_eq!(original(&shared, "").unwrap().0, blend);
        // its size, until it's in the extension's folder
        let dir = std::env::temp_dir().join(format!("mbn-tofetch-{}", std::process::id()));
        assert_eq!(to_fetch(&invoice, "", &dir).unwrap(), (pdf.clone(), 812));
        std::fs::create_dir_all(dir.join("files").join(&pdf)).unwrap();
        std::fs::write(dir.join("files").join(&pdf).join("invoice.pdf"), b"%PDF").unwrap();
        assert_eq!(to_fetch(&invoice, "", &dir).unwrap(), (pdf, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn part_folders_are_the_python_nodes() {
        // hashlib.sha256(json.dumps({k: params.get(k) for k in ("file", "scene", "camera", "samples")},
        // sort_keys=True).encode()).hexdigest()[:16], from the Python node for these params
        let dir = std::env::temp_dir().join(format!("mbn-parts-{}", std::process::id()));
        let params = json!({"file": "/s/files/ab/scène.blend", "samples": 64, "frames": "1-10"});
        let got = part_folder(&dir, &params).unwrap();
        assert_eq!(
            py_dumps(&json!({"camera": null, "file": "/s/files/ab/scène.blend", "samples": 64, "scene": null})),
            r#"{"camera": null, "file": "/s/files/ab/sc\u00e8ne.blend", "samples": 64, "scene": null}"#
        );
        assert_eq!(got, dir.join("renders").join(PYTHON_KEY));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Python node's key for part_folders_are_the_python_nodes's params.
    const PYTHON_KEY: &str = "c58fd95de15eb750";

    #[test]
    fn frame_specs() {
        assert_eq!(frames_of("1-3,7, 5"), [1, 2, 3, 5, 7]);
        assert_eq!(frames_of("2-2,2"), [2]);
        assert!(frames_of("").is_empty());
    }
}
