//! Links in posts (VEL-47): what a link someone tapped names, read from its words. A post's text gives two kinds of
//! board link: `pm:<kind>:<id>` for what core found its words name (next-posts' `md::link_refs`), and the board's own
//! URLs written in it, `pointman://thread/40?post=1170` and the rest, as AppModel.route(for:) reads them (with
//! messageboard:// and dailies:// from older posts). Anything http(s) is a web link. Root opens what it names.

/// What a link opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// a web page: where it opens is your "Open web links in"
    Web(String),
    /// a thread, at one of its posts if the link names one
    Thread { thread: String, post: Option<String> },
    /// a post named alone: its thread is found first
    Post(String),
    /// a task, by its id (task_412) or its ref (VEL-47)
    Task(String),
    /// a channel or DM, by id
    Channel(String),
    /// a file (`pointman://asset/2610?v=70&t=12.5`, VEL-84): at a version and a moment if the link names them
    File { file: String, version: Option<String>, seek: Option<f64> },
    /// something Next has no screen for yet: its kind (member, file, run…) and id
    NotHere { kind: String, id: String },
    /// not a link Next can follow
    Unknown(String),
}

const SCHEMES: [&str; 3] = ["pointman", "messageboard", "dailies"];

/// Reads a link's words.
pub fn parse(link: &str) -> Link {
    let link = link.trim();
    if let Some(rest) = link.strip_prefix("pm:") {
        let Some((kind, id)) = rest.split_once(':') else { return Link::Unknown(link.into()) };
        return of_kind(kind, id, None);
    }
    let Some((scheme, rest)) = link.split_once("://") else { return Link::Unknown(link.into()) };
    let scheme = scheme.to_ascii_lowercase();
    if scheme == "http" || scheme == "https" {
        return Link::Web(link.into());
    }
    // the Mac's Debug build's own: pointman-dev:// goes where pointman:// would
    if !SCHEMES.contains(&scheme.strip_suffix("-dev").unwrap_or(&scheme)) {
        return Link::Unknown(link.into());
    }
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.split('#').next().unwrap_or("");
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let (Some(host), Some(one)) = (parts.next(), parts.last()) else { return Link::Unknown(link.into()) };
    let q = |name: &str| query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string());
    match host {
        // …/thread/40?post=1170: a number in a link, core's id in the app
        "thread" => match one.parse::<u64>() {
            Ok(n) => Link::Thread { thread: format!("thr_{n}"), post: q("post").and_then(|p| p.parse::<u64>().ok()).map(|p| format!("post_{p}")) },
            Err(_) if one.starts_with("thr_") => Link::Thread { thread: one.into(), post: q("post").map(|p| prefixed("post", &p)) },
            Err(_) => Link::Unknown(link.into()),
        },
        "message" => one.parse::<u64>().map_or_else(|_| Link::Unknown(link.into()), |n| Link::Post(format!("post_{n}"))),
        "channel" => Link::Channel(prefixed("ch", one)),
        // pointman://item/MB-123 (TaskRefs): a task by its ref, or its id
        "item" => Link::Task(one.into()),
        // pointman://asset/2610?v=70&t=12.5: a file at a version and a moment (AppModel.route's `.asset`)
        "asset" => file_link(one, q("v"), q("t")).unwrap_or_else(|| Link::Unknown(link.into())),
        kind => of_kind(kind, one, Some(link)),
    }
}

/// A `pm:` reference's kind and id, or a board URL's host and last part.
fn of_kind(kind: &str, id: &str, url: Option<&str>) -> Link {
    if id.is_empty() {
        return Link::Unknown(url.unwrap_or(kind).into());
    }
    match kind {
        "thread" => Link::Thread { thread: prefixed("thr", id), post: None },
        "post" => Link::Post(prefixed("post", id)),
        "task" => Link::Task(id.into()),
        "channel" => Link::Channel(prefixed("ch", id)),
        "file" | "asset" => file_link(id, None, None).unwrap_or_else(|| Link::Unknown(url.unwrap_or(kind).into())),
        _ => Link::NotHere { kind: kind.into(), id: id.into() },
    }
}

/// A file link's parts: its id (a number, `file_2610`, or an older `asset_2610`), its version (`v`: a number or
/// `ver_70`) and its moment (`t` in seconds: one that isn't a number, or is below 0, is dropped, as Swift drops it).
fn file_link(id: &str, v: Option<String>, t: Option<String>) -> Option<Link> {
    let n = id.strip_prefix("asset_").unwrap_or(id);
    let file = if n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty() {
        format!("file_{n}")
    } else if n.starts_with("file_") {
        n.to_string()
    } else {
        return None;
    };
    let version = v.and_then(|v| match v.parse::<u64>() {
        Ok(n) => Some(format!("ver_{n}")),
        Err(_) => v.starts_with("ver_").then_some(v),
    });
    let seek = t.and_then(|t| t.parse::<f64>().ok()).filter(|t| t.is_finite() && *t >= 0.);
    Some(Link::File { file, version, seek })
}

/// core's id from a number in a URL (40 -> thr_40); an id already is one
fn prefixed(prefix: &str, id: &str) -> String {
    if id.bytes().all(|b| b.is_ascii_digit()) { format!("{prefix}_{id}") } else { id.to_string() }
}

/// A link's name for the status line: "thread 28818", "post 42264", "VEL-47".
pub fn words(link: &str) -> String {
    let n = |id: &str| id.rsplit('_').next().unwrap_or(id).to_string();
    match parse(link) {
        Link::Thread { thread, .. } => format!("thread {}", n(&thread)),
        Link::Post(p) => format!("post {}", n(&p)),
        Link::Task(t) => t,
        Link::Channel(_) => "that channel".into(),
        Link::File { .. } => "that file".into(),
        _ => "that".into(),
    }
}

/// What the status line says for a link to something Next has no screen for.
pub fn not_here(kind: &str) -> String {
    let what = match kind {
        "member" => "Profiles",
        "file" => "A file's page from a link",
        "project" | "epic" => "Projects from a link",
        "machine" => "Machines",
        // dd-tasks (VEL-104): a workflow's and a run's links open them now (thread_writes.rs)
        "run" => "Runs from a link",
        "terminal" => "Terminals from a link",
        "settings" => "Settings from a link",
        _ => return format!("Pointman Next can't open a {kind} link yet"),
    };
    format!("{what}: not in Pointman Next yet")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(t: &str, p: Option<&str>) -> Link {
        Link::Thread { thread: t.into(), post: p.map(Into::into) }
    }

    #[test]
    fn a_posts_references_read_as_what_they_name() {
        assert_eq!(parse("pm:thread:thr_28818"), thread("thr_28818", None));
        assert_eq!(parse("pm:post:post_42264"), Link::Post("post_42264".into()));
        assert_eq!(parse("pm:task:task_1898"), Link::Task("task_1898".into()));
        assert_eq!(parse("pm:channel:ch_3"), Link::Channel("ch_3".into()));
        assert_eq!(parse("pm:file:file_2610"), Link::File { file: "file_2610".into(), version: None, seek: None });
        assert_eq!(parse("pm:member:velocity"), Link::NotHere { kind: "member".into(), id: "velocity".into() });
        assert_eq!(parse("pm:task:"), Link::Unknown("task".into()));
    }

    #[test]
    fn the_boards_own_urls_read_as_the_mac_reads_them() {
        assert_eq!(parse("pointman://thread/28818"), thread("thr_28818", None));
        assert_eq!(parse("pointman://thread/28818?post=42264"), thread("thr_28818", Some("post_42264")));
        assert_eq!(parse("pointman://thread/28818?post=42078&side=1"), thread("thr_28818", Some("post_42078")));
        assert_eq!(parse("messageboard://thread/40"), thread("thr_40", None), "an older post's");
        assert_eq!(parse("pointman-dev://thread/40"), thread("thr_40", None), "the Debug build's");
        assert_eq!(parse("POINTMAN://thread/40"), thread("thr_40", None));
        assert_eq!(parse("pointman://message/1170"), Link::Post("post_1170".into()));
        assert_eq!(parse("pointman://item/VEL-47"), Link::Task("VEL-47".into()));
        assert_eq!(parse("pointman://channel/3"), Link::Channel("ch_3".into()));
        assert_eq!(parse("pointman://member/shipwright"), Link::NotHere { kind: "member".into(), id: "shipwright".into() });
        assert_eq!(parse("pointman://terminal/term_42"), Link::NotHere { kind: "terminal".into(), id: "term_42".into() });
        assert_eq!(parse("pointman://thread/abc"), Link::Unknown("pointman://thread/abc".into()));
        // a file, at a version and a moment (VEL-84)
        let file = |f: &str, v: Option<&str>, t: Option<f64>| Link::File { file: f.into(), version: v.map(Into::into), seek: t };
        assert_eq!(parse("pointman://asset/2610?v=70&t=12.5"), file("file_2610", Some("ver_70"), Some(12.5)));
        assert_eq!(parse("pointman://asset/2610"), file("file_2610", None, None));
        assert_eq!(parse("pointman://asset/2610?t=3"), file("file_2610", None, Some(3.)));
        assert_eq!(parse("pointman://asset/file_2610?v=ver_70"), file("file_2610", Some("ver_70"), None));
        assert_eq!(parse("pointman://asset/2610?v=70&t=nan"), file("file_2610", Some("ver_70"), None), "t=nan: no moment");
        assert_eq!(parse("pointman://asset/2610?t=inf"), file("file_2610", None, None));
        assert_eq!(parse("pointman://asset/2610?t=-4&v=x"), file("file_2610", None, None));
        assert_eq!(parse("messageboard://asset/12"), file("file_12", None, None), "an older post's");
        assert_eq!(parse("pointman://asset/abc"), Link::Unknown("pointman://asset/abc".into()));
        assert_eq!(parse("pointman://"), Link::Unknown("pointman://".into()));
    }

    #[test]
    fn web_links_are_web_and_other_schemes_arent_followed() {
        assert_eq!(parse("https://github.com/pointman-ai/pointman/commit/b4f3a42a"), Link::Web("https://github.com/pointman-ai/pointman/commit/b4f3a42a".into()));
        assert_eq!(parse("http://localhost:8080/x"), Link::Web("http://localhost:8080/x".into()));
        assert_eq!(parse("file:///etc/passwd"), Link::Unknown("file:///etc/passwd".into()));
        assert_eq!(parse("javascript:alert(1)"), Link::Unknown("javascript:alert(1)".into()));
        assert_eq!(parse("mailto:a@b.c"), Link::Unknown("mailto:a@b.c".into()));
    }
}
