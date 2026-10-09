//! What a file becomes before it goes up: small, streamable proxies, posters and thumbnails (the
//! Python node's agent/media.py, pages.py, sequences.py and blender.py), for `pointman push` and for
//! extensions' outputs (extensions/outputs.rs). ffmpeg (and on macOS sips and Quick Look) stand in
//! for Pillow, as in the dailies extension's copy. Everything is written into a scratch folder
//! ([`workdir`]); the caller uploads it and deletes the folder.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use regex::{Captures, Regex};
use serde_json::{json, Map, Value};

use crate::config;

/// How far a build has got: a stage ("proxy", "upload") and, when known, the fraction done.
pub type Progress<'a> = &'a dyn Fn(&str, Option<f64>);

const THUMB: u32 = 640;
const POSTER: u32 = 1600;
const IMAGE_MAX: u32 = 4096;
const IMAGE_PASSTHROUGH_BYTES: u64 = 15 * 1024 * 1024;
/// (28, 28, 33): what transparent parts of a thumb sit on
const DARK: &str = "0x1c1c21";
const MAC: bool = cfg!(target_os = "macos");

/// Blender's own Python, run inside it to render a preview and export a USDZ.
const BLENDER_JOB: &str = include_str!("cli/board/blender_job.py");

pub struct OutFile {
    pub role: String,
    pub path: PathBuf,
    pub name: String,
    pub mime: String,
    /// page files: the path inside the page's bundle
    pub rel: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration: Option<f64>,
}

impl OutFile {
    fn new(role: &str, path: &Path, name: &str, mime: &str) -> OutFile {
        OutFile {
            role: role.into(),
            path: path.to_path_buf(),
            name: name.into(),
            mime: mime.into(),
            rel: None,
            width: None,
            height: None,
            duration: None,
        }
    }

    fn sized(mut self, w: u32, h: u32) -> OutFile {
        (self.width, self.height) = (Some(w), Some(h));
        self
    }
}

pub struct Build {
    pub kind: &'static str,
    pub files: Vec<OutFile>,
    pub meta: Map<String, Value>,
}

/// A video's proxy: its short side and bitrates (agent.toml's `[video]`, or a rule's).
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub height: u32,
    pub bitrate: String,
    pub audio_bitrate: String,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { height: 1080, bitrate: "4M".into(), audio_bitrate: "160k".into() }
    }
}

/// config.py's EXTENSIONS: what each kind of file is, by its extension.
pub fn kind_of(path: &Path) -> Option<&'static str> {
    let ext = suffix(path);
    let kinds: [(&str, &[&str]); 6] = [
        ("video", &["mp4", "mov", "m4v", "mkv", "webm", "avi", "mts", "mxf"]),
        (
            "image",
            &["png", "jpg", "jpeg", "heic", "heif", "webp", "gif", "tif", "tiff", "psd", "bmp", "svg", "ai", "exr"],
        ),
        ("audio", &["wav", "mp3", "m4a", "aac", "flac", "aif", "aiff", "ogg", "opus"]),
        ("model", &["blend", "glb", "gltf", "usdz", "usd", "usda", "usdc", "fbx", "obj"]),
        ("page", &["html", "htm"]),
        ("document", &["pdf", "md", "txt"]),
    ];
    kinds.iter().find(|(_, exts)| exts.contains(&ext.as_str())).map(|(k, _)| *k)
}

/// The extension, lowercased, without its dot ("" for none).
fn suffix(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// media.py's mime_of: its own few, then what Python's mimetypes says for the rest.
pub fn mime_of(path: &Path) -> String {
    let m = match suffix(path).as_str() {
        "m4a" => "audio/mp4",
        "usdz" => "model/vnd.usdz+zip",
        "md" => "text/markdown",
        "wav" => "audio/wav",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        "glb" => "model/gltf-binary",
        "heic" => "image/heic",
        "webp" => "image/webp",
        "psd" => "image/vnd.adobe.photoshop",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "bmp" => "image/bmp",
        "heif" => "image/heif",
        "ai" => "application/postscript",
        "m4v" => "video/x-m4v",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "aif" | "aiff" => "audio/x-aiff",
        "ogg" => "audio/ogg",
        "opus" => "audio/opus",
        "html" | "htm" => "text/html",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "json" => "application/json",
        "css" => "text/css",
        "js" => "text/javascript",
        "vtt" => "text/vtt",
        "csv" => "text/csv",
        "gltf" => "model/gltf+json",
        "obj" => "model/obj",
        _ => "application/octet-stream",
    };
    m.to_string()
}

/// The cache's scratch folder for one build (publisher.py's `workdir`).
pub fn workdir() -> Result<PathBuf> {
    let cache = match config::env("AGENT_CACHE") {
        Some(p) => config::expand(Path::new(&p)),
        None if MAC => config::home().join("Library/Caches/message-board"),
        None => config::home().join(".cache/message-board"),
    };
    let base = cache.join("work");
    std::fs::create_dir_all(&base).with_context(|| format!("making {}", base.display()))?;
    for n in 0..100u32 {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos();
        let dir = base.join(format!("job-{:x}{:x}{n}", std::process::id(), nanos));
        if std::fs::create_dir(&dir).is_ok() {
            return Ok(dir);
        }
    }
    bail!("couldn't make a scratch folder in {}", base.display())
}

// ---------------------------------------------------------------- tools

/// Runs a tool with its output captured; a failure says the last lines it printed.
fn run(cmd: &[&str], timeout: Option<Duration>) -> Result<String> {
    let (ok, stdout, stderr) = exec(cmd, timeout)?;
    if !ok {
        let said = if stderr.trim().is_empty() { &stdout } else { &stderr };
        bail!("{} failed: {}", tool_name(cmd[0]), tail(said, 6));
    }
    Ok(stdout)
}

/// A tool's run: whether it worked, and its stdout and stderr.
fn exec(cmd: &[&str], timeout: Option<Duration>) -> Result<(bool, String, String)> {
    let mut child = Command::new(cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| not_started(cmd[0], e))?;
    let (mut out, mut err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let reading = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let reading_out = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        s
    });
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if timeout.is_some_and(|t| started.elapsed() > t) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{} took too long", tool_name(cmd[0]));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let stdout = String::from_utf8_lossy(&reading_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&reading.join().unwrap_or_default()).into_owned();
    Ok((status.success(), stdout, stderr))
}

fn tool_name(cmd: &str) -> String {
    name_of(Path::new(cmd))
}

/// Why a tool didn't start: one that isn't installed says so, and ffmpeg's tools say where they
/// come from (the Python node's failed with "No such file or directory: 'ffprobe'").
fn not_started(cmd: &str, e: std::io::Error) -> anyhow::Error {
    let name = tool_name(cmd);
    match e.kind() {
        std::io::ErrorKind::NotFound if name == "ffmpeg" || name == "ffprobe" => anyhow!(
            "{name} isn't installed on this machine, and pictures, video and audio need it to publish: \
             install ffmpeg (brew install ffmpeg), which has ffprobe too"
        ),
        std::io::ErrorKind::NotFound => anyhow!("{name} isn't installed on this machine"),
        _ => anyhow!("couldn't run {name}: {e}"),
    }
}

/// The last `n` lines, joined with " | ".
fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim().lines().collect();
    lines[lines.len().saturating_sub(n)..].join(" | ")
}

fn encoders() -> &'static str {
    static ENCODERS: OnceLock<String> = OnceLock::new();
    ENCODERS.get_or_init(|| {
        Command::new("ffmpeg")
            .args(["-hide_banner", "-encoders"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    })
}

fn aac() -> &'static str {
    if encoders().contains("aac_at") {
        "aac_at"
    } else {
        "aac"
    }
}

fn probe(path: &Path) -> Result<Value> {
    let p = path.to_string_lossy();
    let out = run(&["ffprobe", "-v", "error", "-print_format", "json", "-show_format", "-show_streams", &p], None)?;
    Ok(serde_json::from_str(&out)?)
}

fn stream<'a>(info: &'a Value, kind: &str) -> Option<&'a Value> {
    info["streams"].as_array()?.iter().find(|s| s["codec_type"] == kind)
}

/// A number ffprobe gives as a string ("12.5") or a number.
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn fps(s: &Value) -> Option<f64> {
    let rate = s["avg_frame_rate"].as_str().filter(|r| !r.is_empty()).or(s["r_frame_rate"].as_str()).unwrap_or("0/0");
    let (n, d) = rate.split_once('/').unwrap_or((rate, ""));
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (d != 0.0).then(|| (n / d * 1000.0).round() / 1000.0)
}

fn rotation(s: &Value) -> i64 {
    for sd in s["side_data_list"].as_array().into_iter().flatten() {
        if let Some(r) = num(&sd["rotation"]) {
            return (r as i64).abs() % 180;
        }
    }
    num(&s["tags"]["rotate"]).map(|r| (r as i64).abs() % 180).unwrap_or(0)
}

fn bitrate_bps(value: &str) -> u64 {
    let v = value.trim().to_lowercase();
    let mult = match v.chars().last() {
        Some('k') => 1_000.0,
        Some('m') => 1_000_000.0,
        _ => 1.0,
    };
    (v.trim_end_matches(['k', 'm']).parse::<f64>().unwrap_or(0.0) * mult) as u64
}

/// ffmpeg, saying how far through the source it is.
fn ffmpeg_with_progress(args: &[&str], duration: f64, progress: Progress, stage: &str) -> Result<()> {
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-y", "-progress", "pipe:1"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| not_started("ffmpeg", e))?;
    let mut err = child.stderr.take().expect("piped");
    // a full stderr pipe stalls ffmpeg
    let reading = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let mut last = -1.0;
    for line in BufReader::new(child.stdout.take().expect("piped")).lines().map_while(Result::ok) {
        let Some(us) = line.strip_prefix("out_time_us=") else { continue };
        let Ok(us) = us.trim().parse::<f64>() else { continue };
        if duration > 0.0 {
            let frac = (us / 1e6 / duration).min(1.0);
            if frac - last >= 0.01 {
                last = frac;
                progress(stage, Some(frac));
            }
        }
    }
    let status = child.wait()?;
    let stderr = String::from_utf8_lossy(&reading.join().unwrap_or_default()).into_owned();
    if !status.success() {
        bail!("ffmpeg failed: {}", tail(&stderr, 6));
    }
    Ok(())
}

// ---------------------------------------------------------------- pictures

struct Picture {
    /// as shown, after any EXIF rotation
    width: u32,
    height: u32,
    alpha: bool,
}

/// An image's size as shown (ffmpeg turns it by its EXIF orientation, as Pillow's exif_transpose did).
fn picture(path: &Path) -> Result<Picture> {
    let p = path.to_string_lossy();
    let out = run(
        &[
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_frames",
            "-read_intervals",
            "%+#1",
            "-print_format",
            "json",
            &p,
        ],
        None,
    )?;
    let v: Value = serde_json::from_str(&out)?;
    let Some(f) = v["frames"].get(0) else { bail!("can't read {} as a picture", name_of(path)) };
    let (mut w, mut h) = (num(&f["width"]).unwrap_or(0.0) as u32, num(&f["height"]).unwrap_or(0.0) as u32);
    if rotation(f) == 90 {
        (w, h) = (h, w);
    }
    let fmt = f["pix_fmt"].as_str().unwrap_or("");
    let alpha =
        ["rgba", "bgra", "argb", "abgr", "ya", "yuva", "gbrap"].iter().any(|p| fmt.starts_with(p)) || fmt == "pal8";
    Ok(Picture { width: w, height: h, alpha })
}

/// Within box x box, never larger than it was: Pillow's thumbnail, to the pixel (its round_aspect
/// takes the floor or the ceiling, whichever keeps the aspect closer, the floor on a tie).
fn fit(w: u32, h: u32, size: u32) -> (u32, u32) {
    if w.max(h) <= size {
        return (w, h);
    }
    let (aspect, s) = (w as f64 / h as f64, size as f64);
    let round_aspect = |n: f64, key: &dyn Fn(f64) -> f64| {
        let (lo, hi) = (n.floor(), n.ceil());
        (if key(hi) < key(lo) { hi } else { lo }).max(1.0) as u32
    };
    if aspect <= 1.0 {
        (round_aspect(s * aspect, &|n| (aspect - n / s).abs()), size)
    } else {
        (size, round_aspect(s / aspect, &|n| if n == 0.0 { 0.0 } else { (aspect - s / n).abs() }))
    }
}

/// One frame of `src` as a JPEG (or PNG, by dest's suffix) within size x size. JPEGs have any
/// transparency laid on the dark background; `crop_top` keeps only the top (height = width x it).
fn render(src: &Path, dest: &Path, size: u32, flatten: bool, quality: u32, crop_top: Option<f64>) -> Result<OutFile> {
    let pic = picture(src)?;
    let (w, mut h) = (pic.width, pic.height);
    let mut pre = String::new();
    if let Some(c) = crop_top {
        h = h.min((w as f64 * c) as u32);
        pre = format!("crop={w}:{h}:0:0,");
    }
    let (tw, th) = fit(w, h, size);
    let scale = format!("{pre}scale={tw}:{th}:flags=lanczos");
    let png = suffix(dest) == "png";
    let filter = if png || !(pic.alpha && flatten) {
        vec!["-vf".to_string(), format!("{scale}{}", if png { "" } else { ",format=yuvj420p" })]
    } else {
        vec![
            "-filter_complex".to_string(),
            format!(
                "color=c={DARK}:s={tw}x{th}[bg];[0:v]{scale},format=rgba[fg];[bg][fg]overlay=shortest=1,format=yuvj420p"
            ),
        ]
    };
    let q = quality.to_string();
    let (s, d) = (src.to_string_lossy(), dest.to_string_lossy());
    let mut cmd = vec!["ffmpeg", "-hide_banner", "-v", "error", "-y", "-i", &s, "-frames:v", "1"];
    cmd.extend(filter.iter().map(String::as_str));
    if !png {
        cmd.extend(["-q:v", &q]);
    }
    cmd.extend(["-update", "1", &d]);
    run(&cmd, Some(Duration::from_secs(300)))?;
    Ok(OutFile::new("thumb", dest, &name_of(dest), &mime_of(dest)).sized(tw, th))
}

fn save_thumb(src: &Path, dest: &Path, crop_top: Option<f64>) -> Result<OutFile> {
    render(src, dest, THUMB, true, 4, crop_top)
}

/// Formats ffmpeg can't read well (PSD, HEIC, EXR, AI, SVG, PDF) go through macOS's own converters.
fn rasterize(src: &Path, work: &Path) -> Result<PathBuf> {
    let ext = suffix(src);
    let s = src.to_string_lossy();
    if MAC && ["psd", "heic", "heif", "tif", "tiff", "bmp", "exr"].contains(&ext.as_str()) {
        let out = work.join(format!("{}-flat.png", stem(src)));
        run(&["sips", "-s", "format", "png", &s, "--out", &out.to_string_lossy()], Some(Duration::from_secs(300)))?;
        return Ok(out);
    }
    if ["ai", "svg", "pdf"].contains(&ext.as_str()) {
        let out = if MAC {
            let size = (IMAGE_MAX / 2).to_string();
            run(&["qlmanage", "-t", "-s", &size, "-o", &work.to_string_lossy(), &s], Some(Duration::from_secs(120)))?;
            work.join(format!("{}.png", name_of(src)))
        } else if ext == "pdf" && which("pdftoppm") {
            let (size, to) = ((IMAGE_MAX / 2).to_string(), work.join(stem(src)));
            run(
                &["pdftoppm", "-png", "-singlefile", "-scale-to", &size, &s, &to.to_string_lossy()],
                Some(Duration::from_secs(120)),
            )?;
            work.join(format!("{}.png", stem(src)))
        } else {
            bail!("can't render .{ext} files on this machine")
        };
        if !out.exists() {
            bail!("couldn't render {}", name_of(src));
        }
        return Ok(out);
    }
    Ok(src.to_path_buf())
}

fn which(tool: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
}

fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

pub fn build_image(src: &Path, work: &Path, progress: Progress) -> Result<Build> {
    progress("image", None);
    let raster = rasterize(src, work)?;
    let pic = picture(&raster)?;
    let (w, h) = (pic.width, pic.height);
    let mut files = Vec::new();
    let passthrough = raster == src
        && ["png", "jpg", "jpeg", "webp", "gif"].contains(&suffix(src).as_str())
        && file_size(src) <= IMAGE_PASSTHROUGH_BYTES
        && w.max(h) <= IMAGE_MAX;
    if passthrough {
        files.push(OutFile::new("image", src, &name_of(src), &mime_of(src)).sized(w, h));
    } else {
        // a fixed name, so a source called thumb.* can't collide with the thumbnail
        let dest = work.join(if pic.alpha { "display.png" } else { "display.jpg" });
        let big = render(&raster, &dest, IMAGE_MAX, false, 2, None)?;
        let ext = if pic.alpha { "png" } else { "jpg" };
        files.push(
            OutFile::new("image", &dest, &format!("{}.{ext}", stem(src)), &mime_of(&dest))
                .sized(big.width.unwrap_or(0), big.height.unwrap_or(0)),
        );
    }
    files.push(save_thumb(&raster, &work.join("thumb.jpg"), None)?);
    let meta = json!({"width": w, "height": h, "format": suffix(src), "bytes": file_size(src)});
    Ok(Build { kind: "image", files, meta: obj(meta) })
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

// ---------------------------------------------------------------- video

fn frame_at(src: &Path, t: f64, dest: &Path, width: u32) -> Result<OutFile> {
    let (s, d, at) = (src.to_string_lossy(), dest.to_string_lossy(), format!("{t:.3}"));
    let vf = format!("scale='min({width},iw)':-2");
    run(
        &[
            "ffmpeg",
            "-hide_banner",
            "-y",
            "-ss",
            &at,
            "-i",
            &s,
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-q:v",
            "3",
            "-update",
            "1",
            &d,
        ],
        Some(Duration::from_secs(120)),
    )?;
    let pic = picture(dest)?;
    Ok(OutFile::new("poster", dest, &name_of(dest), "image/jpeg").sized(pic.width, pic.height))
}

pub fn build_video(src: &Path, work: &Path, progress: Progress, p: &Profile, name: Option<&str>) -> Result<Build> {
    let info = probe(src)?;
    let Some(v) = stream(&info, "video") else { bail!("no video stream") };
    let a = stream(&info, "audio");
    let duration = num(&info["format"]["duration"]).or_else(|| num(&v["duration"])).unwrap_or(0.0);
    let (mut w, mut h) = (num(&v["width"]).unwrap_or(0.0) as u32, num(&v["height"]).unwrap_or(0.0) as u32);
    if rotation(v) == 90 {
        (w, h) = (h, w);
    }
    let rate = fps(v);
    let total_bps = num(&info["format"]["bit_rate"]).unwrap_or(0.0) as u64;
    let codec = v["codec_name"].as_str();
    let mut meta = obj(json!({
        "duration": duration, "width": w, "height": h, "fps": rate, "codec": codec, "bitrate": total_bps,
        "bytes": file_size(src), "audio": a.is_some(), "container": suffix(src),
    }));

    // poster from a tenth of the way in, capped, so it's past any black intro
    let t = if duration > 1.0 { (duration * 0.1).min(30.0) } else { 0.0 };
    let poster = frame_at(src, t, &work.join("poster.jpg"), POSTER)?;
    let thumb = save_thumb(&poster.path, &work.join("thumb.jpg"), None)?;

    let out = work.join(format!("{}.mp4", stem(Path::new(name.unwrap_or(&name_of(src))))));
    let (s, o) = (src.to_string_lossy().into_owned(), out.to_string_lossy().into_owned());
    let target = bitrate_bps(&p.bitrate) as f64;
    let short_side = w.min(h);
    let light = matches!(codec, Some("h264" | "hevc"))
        && matches!(v["pix_fmt"].as_str(), Some("yuv420p" | "yuvj420p"))
        && total_bps > 0
        && total_bps as f64 <= target * 1.25
        && short_side <= 2160
        && a.is_none_or(|a| matches!(a["codec_name"].as_str(), Some("aac" | "mp3")));
    if light {
        // already phone-friendly: just move the index to the front so it streams
        let mut args = vec!["-i", &s, "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"];
        if codec == Some("hevc") {
            args.extend(["-tag:v", "hvc1"]);
        }
        args.extend(["-movflags", "+faststart", &o]);
        ffmpeg_with_progress(&args, duration, progress, "remux")?;
        meta.insert("proxy".into(), "remux".into());
    } else {
        let scale = if short_side > p.height {
            if w >= h {
                format!("scale=-2:{}", p.height)
            } else {
                format!("scale={}:-2", p.height)
            }
        } else {
            "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string()
        };
        let mut vf = format!("{scale},format=yuv420p");
        if rate.is_some_and(|r| r > 60.0) {
            vf += ",fps=60";
        }
        let mut args = vec!["-i", &s, "-map", "0:v:0", "-map", "0:a:0?", "-vf", &vf];
        if encoders().contains("hevc_videotoolbox") {
            args.extend(["-c:v", "hevc_videotoolbox", "-b:v", &p.bitrate, "-tag:v", "hvc1", "-allow_sw", "1"]);
        } else {
            args.extend(["-c:v", "libx264", "-preset", "veryfast", "-b:v", &p.bitrate]);
        }
        args.extend(["-c:a", aac(), "-b:a", &p.audio_bitrate, "-ac", "2", "-movflags", "+faststart", &o]);
        ffmpeg_with_progress(&args, duration, progress, "proxy")?;
        meta.insert("proxy".into(), format!("hevc {}p {}", p.height, p.bitrate).into());
    }
    let pinfo = probe(&out)?;
    let pv = stream(&pinfo, "video").context("the proxy has no video stream")?;
    let mut proxy = OutFile::new("video", &out, &name_of(&out), "video/mp4")
        .sized(num(&pv["width"]).unwrap_or(0.0) as u32, num(&pv["height"]).unwrap_or(0.0) as u32);
    proxy.duration = Some(num(&pinfo["format"]["duration"]).filter(|d| *d != 0.0).unwrap_or(duration));
    Ok(Build { kind: "video", files: vec![proxy, poster, thumb], meta })
}

// ---------------------------------------------------------------- frame sequences

/// sequences.py's FRAME: one frame of a numbered sequence (`Set-0001.png`): its prefix, number and
/// extension.
fn frame_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)^(?P<prefix>.*?)(?P<num>\d{3,})\.(?P<ext>png|jpe?g|exr|tiff?|webp)$").expect("a valid pattern")
    })
}

/// The sequence key for one frame's path: `scene/seq/Set-0001.png` is `scene/seq/Set-####.png`.
pub fn key_for(rel: &str) -> Option<String> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let c = frame_name().captures(name)?;
    let folder = &rel[..rel.len() - name.len()];
    Some(format!("{folder}{}{}.{}", &c["prefix"], "#".repeat(c["num"].len()), &c["ext"]))
}

/// The frames on disk for a sequence key under `root`, in order of their numbers.
pub fn frames(root: &Path, key: &str) -> Vec<PathBuf> {
    let (folder, pattern) = key.rsplit_once('/').unwrap_or(("", key));
    let prefix = pattern.split('#').next().unwrap_or("");
    let digits = pattern.matches('#').count();
    let ext = pattern.rsplit('.').next().unwrap_or("");
    let Ok(rx) = Regex::new(&format!(r"(?i)^{}(\d{{{digits}}})\.{}$", regex::escape(prefix), regex::escape(ext)))
    else {
        return Vec::new();
    };
    let dir = if folder.is_empty() { root.to_path_buf() } else { root.join(folder) };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut found: Vec<(u64, PathBuf)> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let n = rx.captures(&name_of(&p))?[1].parse().ok()?;
            Some((n, p))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, p)| p).collect()
}

/// A frame's number, from its name (`Set-0012.png` is 12).
pub fn frame_number(path: &Path) -> Option<u64> {
    frame_name().captures(&name_of(path))?["num"].parse().ok()
}

/// sequences.py's `_vcodec`: VideoToolbox's HEVC where there is one, else x264.
fn sequence_codec(bitrate: &str) -> Vec<String> {
    let args: &[&str] = if encoders().contains("hevc_videotoolbox") {
        &["-c:v", "hevc_videotoolbox", "-b:v", bitrate, "-tag:v", "hvc1", "-allow_sw", "1"]
    } else {
        &["-c:v", "libx264", "-crf", "20"]
    };
    args.iter().map(|a| a.to_string()).collect()
}

/// Path.with_suffix as Python's pathlib does it: a name ending in a dot has no suffix to replace.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let name = name_of(path);
    let base = match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[..i],
        _ => &name[..],
    };
    path.with_file_name(format!("{base}{suffix}"))
}

/// Frames, in order, as one video (at most `height` on the short side).
pub fn encode_frames(
    files: &[PathBuf],
    out: &Path,
    progress: Progress,
    fps: u32,
    height: u32,
    bitrate: &str,
) -> Result<PathBuf> {
    let Some(last) = files.last() else { bail!("no frames to encode") };
    let listing = with_suffix(out, ".txt");
    let quoted = |p: &Path| format!("'{}'", posix(p).replace('\'', "'\\''"));
    let mut text: String =
        files.iter().map(|p| format!("file {}\nduration {:.6}\n", quoted(p), 1.0 / fps as f64)).collect();
    text += &format!("file {}\n", quoted(last));
    std::fs::write(&listing, text)?;
    let scale = format!("scale='if(gt(iw,ih),-2,min({height},iw))':'if(gt(iw,ih),min({height},ih),-2)',format=yuv420p");
    let (l, o, r) = (listing.to_string_lossy(), out.to_string_lossy(), fps.to_string());
    let mut args = vec!["-f", "concat", "-safe", "0"];
    // EXR frames are linear light (Blender's passes): shown through the sRGB curve, like any viewer does
    if suffix(&files[0]) == "exr" {
        args.extend(["-apply_trc", "iec61966_2_1"]);
    }
    args.extend(["-i", &l, "-vf", &scale, "-r", &r]);
    let codec = sequence_codec(bitrate);
    args.extend(codec.iter().map(String::as_str));
    args.extend(["-movflags", "+faststart", &o]);
    ffmpeg_with_progress(&args, files.len() as f64 / fps as f64, progress, "sequence")?;
    Ok(out.to_path_buf())
}

/// Videos one after another, as one (sequences.py's `join_videos`): the parts of a render made on
/// different machines. Each machine's encoder may differ, so they're decoded and encoded again, at the
/// first one's size.
pub fn join_videos(files: &[PathBuf], out: &Path, progress: Progress, fps: u32, bitrate: &str) -> Result<PathBuf> {
    let Some(first) = files.first() else { bail!("no videos to join") };
    let info = probe(first)?;
    let v = stream(&info, "video").with_context(|| format!("{} has no video", name_of(first)))?;
    let (w, h) = (num(&v["width"]).unwrap_or(0.0) as u32, num(&v["height"]).unwrap_or(0.0) as u32);
    let mut duration = 0.0;
    for f in files {
        duration += num(&probe(f)?["format"]["duration"]).unwrap_or(0.0);
    }
    let mut args: Vec<String> = Vec::new();
    for f in files {
        args.extend(["-i".to_string(), f.to_string_lossy().into_owned()]);
    }
    let chains: String =
        (0..files.len()).map(|i| format!("[{i}:v]scale={w}:{h},setsar=1,fps={fps},format=yuv420p[v{i}];")).collect();
    let inputs: String = (0..files.len()).map(|i| format!("[v{i}]")).collect();
    let graph = format!("{chains}{inputs}concat=n={}:v=1:a=0[out]", files.len());
    args.extend(["-filter_complex".into(), graph, "-map".into(), "[out]".into()]);
    args.extend(sequence_codec(bitrate));
    args.extend(["-movflags".into(), "+faststart".into(), out.to_string_lossy().into_owned()]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    ffmpeg_with_progress(&args, duration, progress, "join")?;
    Ok(out.to_path_buf())
}

/// A numbered frame sequence as one video (sequences.py's `build_sequence`, at its defaults: 24
/// fps, 1080 on the short side, 6 Mb/s), with a poster and thumb from its middle frame.
pub fn build_sequence(root: &Path, key: &str, work: &Path, progress: Progress) -> Result<Build> {
    let (fps, height, bitrate) = (24u32, 1080, "6M");
    let files = frames(root, key);
    if files.len() < 2 {
        bail!("sequence has fewer than two frames");
    }
    let last = key.rsplit('/').next().unwrap_or(key).replace('#', "");
    let last = last.trim_end_matches(['-', '_', '.']);
    let last = if last.is_empty() { "sequence" } else { last };
    let out = work.join(last.rsplit_once('.').map_or(last, |(a, _)| a));
    let out = encode_frames(&files, &with_suffix(&out, ".mp4"), progress, fps, height, bitrate)?;
    let duration = files.len() as f64 / fps as f64;
    let mid = rasterize(&files[files.len() / 2], work)?;
    let pic = picture(&mid)?;
    let poster = render(&mid, &work.join("poster.jpg"), POSTER, true, 2, None)?;
    let mut poster_file = OutFile::new("poster", &poster.path, "poster.jpg", "image/jpeg");
    (poster_file.width, poster_file.height) = (poster.width, poster.height);
    let thumb = save_thumb(&mid, &work.join("thumb.jpg"), None)?;
    let info = probe(&out)?;
    let v = stream(&info, "video").context("the sequence's video has no video stream")?;
    let mut proxy = OutFile::new("video", &out, &name_of(&out), "video/mp4")
        .sized(num(&v["width"]).unwrap_or(0.0) as u32, num(&v["height"]).unwrap_or(0.0) as u32);
    proxy.duration = Some(duration);
    let number =
        |p: &Path| -> u64 { frame_name().captures(&name_of(p)).and_then(|c| c["num"].parse().ok()).unwrap_or(0) };
    let meta = obj(json!({
        "duration": duration, "frames": files.len(), "first_frame": number(&files[0]),
        "last_frame": number(&files[files.len() - 1]), "fps": fps, "width": pic.width, "height": pic.height,
        "sequence": true, "bytes": files.iter().map(|p| file_size(p)).sum::<u64>(),
    }));
    Ok(Build { kind: "video", files: vec![proxy, poster_file, thumb], meta })
}

// ---------------------------------------------------------------- audio

fn waveform(src: &Path, dest: &Path) -> Result<OutFile> {
    let (width, height) = (1600, 240);
    let (s, d) = (src.to_string_lossy(), dest.to_string_lossy());
    let filter = format!("aformat=channel_layouts=mono,showwavespic=s={width}x{height}:colors=#9f8bff:scale=sqrt");
    run(
        &["ffmpeg", "-hide_banner", "-y", "-i", &s, "-filter_complex", &filter, "-frames:v", "1", "-update", "1", &d],
        Some(Duration::from_secs(600)),
    )?;
    Ok(OutFile::new("waveform", dest, &name_of(dest), "image/png").sized(width, height))
}

pub fn build_audio(src: &Path, work: &Path, progress: Progress) -> Result<Build> {
    let info = probe(src)?;
    let Some(a) = stream(&info, "audio") else { bail!("no audio stream") };
    let duration = num(&info["format"]["duration"]).unwrap_or(0.0);
    let meta = obj(json!({
        "duration": duration, "codec": a["codec_name"], "sample_rate": num(&a["sample_rate"]).unwrap_or(0.0) as u64,
        "channels": a["channels"], "bytes": file_size(src), "container": suffix(src),
    }));
    progress("waveform", None);
    let wave = waveform(src, &work.join("waveform.png"))?;
    let thumb = OutFile::new("thumb", &wave.path, "waveform.png", "image/png").sized(1600, 240);
    let mut files = vec![wave, thumb];
    let mut audio = if matches!(a["codec_name"].as_str(), Some("aac" | "mp3")) && file_size(src) < 60 * 1024 * 1024 {
        OutFile::new("audio", src, &name_of(src), &mime_of(src))
    } else {
        let out = work.join(format!("{}.m4a", stem(src)));
        let (s, o) = (src.to_string_lossy(), out.to_string_lossy());
        ffmpeg_with_progress(
            &["-i", &s, "-map", "0:a:0", "-c:a", aac(), "-b:a", "192k", "-movflags", "+faststart", &o],
            duration,
            progress,
            "audio",
        )?;
        OutFile::new("audio", &out, &name_of(&out), "audio/mp4")
    };
    audio.duration = Some(duration);
    files.insert(0, audio);
    Ok(Build { kind: "audio", files, meta })
}

// ---------------------------------------------------------------- documents

pub fn build_document(src: &Path, work: &Path, progress: Progress) -> Result<Build> {
    progress("document", None);
    let mut files = vec![OutFile::new("document", src, &name_of(src), &mime_of(src))];
    let meta = obj(json!({"bytes": file_size(src), "format": suffix(src)}));
    if suffix(src) == "pdf" {
        if let Ok(thumb) = rasterize(src, work).and_then(|r| save_thumb(&r, &work.join("thumb.jpg"), None)) {
            files.push(thumb);
        }
    }
    Ok(Build { kind: "document", files, meta })
}

/// Any file exactly as it is: the original bytes (media.py's `build_file`, for what's no video or PDF).
pub fn as_is(src: &Path) -> Build {
    let files = vec![OutFile::new("file", src, &name_of(src), &mime_of(src))];
    Build { kind: "other", files, meta: obj(json!({"bytes": file_size(src), "format": suffix(src)})) }
}

// ---------------------------------------------------------------- pages

const EXT: &str = r"wav|mp3|m4a|aac|flac|ogg|opus|mp4|mov|m4v|webm|png|jpe?g|gif|webp|svg|json|css|js|txt|vtt|csv|pdf";
const HEAVY_AUDIO: u64 = 20 * 1024 * 1024;
const HEAVY_VIDEO: u64 = 50 * 1024 * 1024;

/// pages.py's QUOTED, one alternative per quote (Rust's regex has no backreferences): a reference in
/// quotes may hold spaces and brackets ("2-current (broadcast).wav"). The reference is group 1, 2 or 3.
fn quoted() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let one = |q: &str| format!(r#"{q}([^"'`<>\n]*?\.(?:{EXT}))(?:[?#][^"'`<>\n]*)?{q}"#);
        Regex::new(&format!("(?i){}|{}|{}", one("\""), one("'"), one("`"))).expect("a valid pattern")
    })
}

/// CSS url(), which may be bare.
fn css_url() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(r#"(?i)url\(\s*([^)"'\s]+?\.(?:{EXT}))(?:[?#][^)\s]*)?\s*\)"#)).expect("a valid pattern")
    })
}

fn quoted_ref<'h>(c: &Captures<'h>) -> regex::Match<'h> {
    c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)).expect("one alternative matched")
}

/// The local files a page mentions, in the order they appear, each once.
pub fn references(html: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = quoted()
        .captures_iter(html)
        .map(|c| (c.get(0).unwrap().start(), quoted_ref(&c).as_str().to_string()))
        .collect();
    found.extend(css_url().captures_iter(html).map(|c| (c.get(0).unwrap().start(), c[1].to_string())));
    found.sort();
    let mut refs: Vec<String> = Vec::new();
    for (_, r) in found {
        let r = r.trim().to_string();
        let external = ["http:", "https:", "data:", "//", "blob:", "mailto:"].iter().any(|p| r.starts_with(p));
        // e.g. "x" + ".wav"
        let fragment = r.starts_with('.') && !(r.starts_with("./") || r.starts_with("../"));
        if r.is_empty() || external || fragment {
            continue;
        }
        if !refs.contains(&r) {
            refs.push(r);
        }
    }
    refs
}

/// Replaces exactly the matched references (not every substring that looks alike: rewriting
/// `mix.wav` mustn't touch `old-mix.wav`).
fn rewrite(html: &str, mapping: &[(String, String)]) -> String {
    let new_for = |r: &str| mapping.iter().find(|(k, _)| k == r.trim()).map(|(_, v)| v.clone());
    let once = quoted().replace_all(html, |c: &Captures| {
        let whole = c.get(0).unwrap();
        let m = quoted_ref(c);
        match new_for(m.as_str()) {
            Some(new) => format!(
                "{}{new}{}",
                &whole.as_str()[..m.start() - whole.start()],
                &whole.as_str()[m.end() - whole.start()..]
            ),
            None => whole.as_str().to_string(),
        }
    });
    css_url()
        .replace_all(&once, |c: &Captures| {
            let whole = c.get(0).unwrap();
            let m = c.get(1).unwrap();
            match new_for(m.as_str()) {
                Some(new) => format!(
                    "{}{new}{}",
                    &whole.as_str()[..m.start() - whole.start()],
                    &whole.as_str()[m.end() - whole.start()..]
                ),
                None => whole.as_str().to_string(),
            }
        })
        .into_owned()
}

/// `..` and `.` taken out, without touching the disk (the target may not exist).
fn resolve(p: &Path) -> PathBuf {
    let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn posix(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// The page with the local files it mentions, and a thumb: from `still` (a picture of the page
/// someone already took, as an extension does with its scripts run) or Quick Look's (macOS).
pub fn build_page(src: &Path, root: &Path, work: &Path, progress: Progress, still: Option<&Path>) -> Result<Build> {
    progress("page", None);
    let html = String::from_utf8_lossy(&std::fs::read(src)?).into_owned();
    let root = resolve(root);
    let folder = resolve(src.parent().unwrap_or(Path::new(".")));
    let mut files: Vec<OutFile> = Vec::new();
    let mut rewrites: Vec<(String, String)> = Vec::new();
    let mut bundled: Vec<String> = Vec::new();
    let mut total = 0;
    for r in references(&html) {
        let bare = r.split('?').next().unwrap_or("").to_string();
        let target = resolve(&folder.join(&bare));
        if !target.is_file() || !target.starts_with(&root) {
            continue;
        }
        let mut bundle = match target.strip_prefix(&folder) {
            Ok(inside) => posix(inside),
            Err(_) => format!("_up/{}", posix(target.strip_prefix(&root).unwrap_or(&target))),
        };
        let size = file_size(&target);
        let kind = kind_of(&target);
        let mut path = target.clone();
        let without_ext = |b: &str| b.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or_else(|| b.to_string());
        if kind == Some("audio")
            && size > HEAVY_AUDIO
            && ["wav", "aif", "aiff", "flac"].contains(&suffix(&target).as_str())
        {
            bundle = format!("{}.m4a", without_ext(&bundle));
            // mirrors the bundle path, so same-named files don't collide
            path = work.join("bundle").join(&bundle);
            std::fs::create_dir_all(path.parent().unwrap_or(work))?;
            let (t, o) = (target.to_string_lossy(), path.to_string_lossy());
            run(&["ffmpeg", "-hide_banner", "-y", "-i", &t, "-c:a", aac(), "-b:a", "192k", &o], None)?;
        } else if kind == Some("video") && size > HEAVY_VIDEO {
            bundle = format!("{}.mp4", without_ext(&bundle));
            let out_dir = work.join("bundle-video").join(&bundle);
            std::fs::create_dir_all(&out_dir)?;
            let p = Profile { height: 720, bitrate: "2500k".into(), ..Profile::default() };
            let proxy = build_video(&target, &out_dir, progress, &p, None)?;
            path = proxy.files[0].path.clone();
        }
        if bundled.contains(&bundle) {
            continue;
        }
        bundled.push(bundle.clone());
        if bundle != bare {
            rewrites.push((r.clone(), bundle.clone()));
        }
        let mut f = OutFile::new("page_file", &path, &name_of(&path), &mime_of(&path));
        f.rel = Some(bundle);
        total += file_size(&path);
        files.push(f);
    }
    let html = rewrite(&html, &rewrites);
    let page = work.join(name_of(src));
    std::fs::write(&page, &html)?;
    let mut first = OutFile::new("page", &page, &name_of(src), "text/html");
    first.rel = Some(name_of(src));
    files.insert(0, first);
    if let Some(still) = still {
        files.extend(from_still(still, work)?);
    } else if let Some(thumb) = snapshot(&page, work) {
        files.push(thumb);
    }
    let title = Regex::new(r"(?is)<title>(.*?)</title>").expect("a valid pattern");
    let title = title.captures(&html).map(|c| c[1].trim().to_string());
    let meta = obj(json!({"title": title, "files": files.len() - 1, "bytes": total}));
    Ok(Build { kind: "page", files, meta })
}

/// A still of the whole page as its preview, and its top as the thumb.
fn from_still(still: &Path, work: &Path) -> Result<Vec<OutFile>> {
    let preview = render(still, &work.join("preview.jpg"), u32::MAX, true, 2, None)?;
    let mut p = OutFile::new("preview", &preview.path, "preview.jpg", "image/jpeg");
    (p.width, p.height) = (preview.width, preview.height);
    Ok(vec![p, save_thumb(still, &work.join("thumb.jpg"), Some(0.625))?])
}

/// Quick Look renders HTML with WebKit; good enough for a thumbnail. None off macOS.
fn snapshot(page: &Path, work: &Path) -> Option<OutFile> {
    if !MAC {
        return None;
    }
    let (p, w) = (page.to_string_lossy(), work.to_string_lossy());
    let _ = run(&["qlmanage", "-t", "-s", "1200", "-o", &w, &p], Some(Duration::from_secs(60)));
    let png = work.join(format!("{}.png", name_of(page)));
    if !png.exists() {
        return None;
    }
    // Quick Look renders a square; the top of a page is what identifies it
    save_thumb(&png, &work.join("thumb.jpg"), Some(0.625)).ok()
}

// ---------------------------------------------------------------- 3D

/// A model an extension made (a USDZ) with its poster as the preview and thumb, as the node's own
/// 3D previews have.
pub fn model_with_poster(src: &Path, poster: Option<&Path>, work: &Path) -> Result<Build> {
    let mut files = vec![OutFile::new("usdz", src, &name_of(src), &mime_of(src))];
    if let Some(poster) = poster {
        let big = render(poster, &work.join("preview.jpg"), u32::MAX, true, 2, None)?;
        let mut p = OutFile::new("preview", &big.path, "preview.jpg", "image/jpeg");
        (p.width, p.height) = (big.width, big.height);
        files.push(p);
        files.push(save_thumb(poster, &work.join("thumb.jpg"), None)?);
    }
    Ok(Build { kind: "model", files, meta: Map::new() })
}

/// Headless Blender renders a preview and exports a USDZ (blender.py, with its blender_job.py).
pub fn build_model(src: &Path, work: &Path, progress: Progress, blender: &str) -> Result<Build> {
    if !Path::new(blender).exists() {
        bail!("Blender not found at {blender}");
    }
    progress("blender", None);
    let out = work.join("blender");
    let job = work.join("blender_job.py");
    std::fs::write(&job, BLENDER_JOB)?;
    let ext = suffix(src);
    let (s, o, j) = (src.to_string_lossy(), out.to_string_lossy(), job.to_string_lossy());
    let mut cmd = vec![blender, "-b", "--factory-startup"];
    if ext == "blend" {
        cmd.extend([&*s, "--python", &j, "--", "--out", &o]);
    } else {
        cmd.extend(["--python", &j, "--", "--out", &o, "--import", &s]);
        if ext == "usdz" {
            // the original is already what the phone wants
            cmd.push("--no-usdz");
        }
    }
    let (ok, stdout, stderr) = exec(&cmd, Some(Duration::from_secs(900)))?;
    let info_path = out.join("info.json");
    if !ok || !info_path.exists() {
        bail!("Blender failed: {}", tail(if stderr.trim().is_empty() { &stdout } else { &stderr }, 8));
    }
    let mut info: Map<String, Value> = serde_json::from_str(&std::fs::read_to_string(&info_path)?)?;
    let mut files = Vec::new();
    let preview = out.join("preview.png");
    if preview.exists() {
        let jpg = work.join("preview.jpg");
        let big = render(&preview, &jpg, u32::MAX, true, 2, None)?;
        let mut p = OutFile::new("preview", &jpg, "preview.jpg", "image/jpeg");
        (p.width, p.height) = (big.width, big.height);
        files.push(p);
        files.push(save_thumb(&preview, &work.join("thumb.jpg"), None)?);
    }
    let usdz = out.join("model.usdz");
    if ext == "usdz" {
        files.insert(0, OutFile::new("usdz", src, &name_of(src), &mime_of(src)));
    } else if usdz.exists() {
        files.insert(0, OutFile::new("usdz", &usdz, &format!("{}.usdz", stem(src)), &mime_of(&usdz)));
    }
    if files.is_empty() {
        bail!("Blender produced nothing to publish");
    }
    info.insert("bytes".into(), file_size(src).into());
    info.insert("format".into(), ext.into());
    Ok(Build { kind: "model", files, meta: info })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_mimes_by_extension() {
        assert_eq!(kind_of(Path::new("a/b.MOV")), Some("video"));
        assert_eq!(kind_of(Path::new("notes.md")), Some("document"));
        assert_eq!(kind_of(Path::new("x.zip")), None);
        assert_eq!(mime_of(Path::new("a.m4a")), "audio/mp4");
        assert_eq!(mime_of(Path::new("a.JPG")), "image/jpeg");
        assert_eq!(mime_of(Path::new("a.blend")), "application/octet-stream");
    }

    #[test]
    fn pillows_thumbnail_sizes() {
        assert_eq!(fit(4000, 3000, 640), (640, 480));
        assert_eq!(fit(1080, 1920, 640), (360, 640));
        assert_eq!(fit(300, 200, 640), (300, 200));
        assert_eq!(fit(10000, 1, 640), (640, 1));
        // where rounding the side alone is a pixel off Pillow's (checked against Pillow 12.3)
        assert_eq!(fit(1293, 9, 640), (640, 5));
        assert_eq!(fit(1273, 1091, 640), (640, 549));
        assert_eq!(fit(911, 1280, 640), (455, 640));
    }

    #[test]
    fn bitrates_and_rates() {
        assert_eq!(bitrate_bps("4M"), 4_000_000);
        assert_eq!(bitrate_bps("2500k"), 2_500_000);
        assert_eq!(fps(&json!({"avg_frame_rate": "30000/1001"})), Some(29.97));
        assert_eq!(fps(&json!({"avg_frame_rate": "0/0"})), None);
        assert_eq!(rotation(&json!({"side_data_list": [{"rotation": -90}]})), 90);
        assert_eq!(rotation(&json!({"tags": {"rotate": "180"}})), 0);
    }

    #[test]
    fn a_pages_references_as_pages_py_finds_them() {
        let html = r#"<audio src="mix.wav"></audio><img src='shots/a (1).png?v=2'>
            <div style="background: url(bg.jpg)"></div><a href="https://x.example/y.png">x</a>
            <script>const f = "x" + ".wav"; load(`../up/clip.mp4`); load("mix.wav")</script>
            <span title="a" + 'b.png'></span>"#;
        assert_eq!(references(html), vec!["mix.wav", "shots/a (1).png", "bg.jpg", "../up/clip.mp4", "b.png"]);
    }

    #[test]
    fn only_the_matched_references_are_rewritten() {
        let html =
            r#"<audio src="mix.wav"></audio><audio src="old-mix.wav"></audio><i style="background:url(mix.wav)">"#;
        let out = rewrite(html, &[("mix.wav".into(), "_up/a/mix.m4a".into())]);
        assert_eq!(
            out,
            r#"<audio src="_up/a/mix.m4a"></audio><audio src="old-mix.wav"></audio><i style="background:url(_up/a/mix.m4a)">"#
        );
    }

    #[test]
    fn sequence_keys_and_frames_as_sequences_py_has_them() {
        assert_eq!(key_for("scene/seq/Set-0001.png").as_deref(), Some("scene/seq/Set-####.png"));
        assert_eq!(key_for("beauty.000120.EXR").as_deref(), Some("beauty.######.EXR"));
        assert_eq!(key_for("shot-12.png"), None); // two digits aren't a frame number
        let dir = std::env::temp_dir().join(format!("mbn-frames-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("seq")).unwrap();
        for n in ["0010", "0002", "0001", "12345"] {
            std::fs::write(dir.join(format!("seq/Set-{n}.png")), b"").unwrap();
        }
        std::fs::write(dir.join("seq/Other-0003.png"), b"").unwrap();
        let got: Vec<String> = frames(&dir, "seq/Set-####.png").iter().map(|p| name_of(p)).collect();
        assert_eq!(got, ["Set-0001.png", "Set-0002.png", "Set-0010.png"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suffixes_go_as_pythons_pathlib_has_them() {
        assert_eq!(with_suffix(Path::new("/w/Set-"), ".mp4"), Path::new("/w/Set-.mp4"));
        assert_eq!(with_suffix(Path::new("/w/render.v2"), ".mp4"), Path::new("/w/render.mp4"));
        assert_eq!(with_suffix(Path::new("/w/render.v2."), ".mp4"), Path::new("/w/render.v2..mp4"));
        assert_eq!(with_suffix(Path::new("/w/a.mp4"), ".txt"), Path::new("/w/a.txt"));
    }

    #[test]
    fn the_blender_job_is_built_in() {
        assert!(BLENDER_JOB.contains("--out"));
    }
}
