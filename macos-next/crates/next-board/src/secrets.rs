//! dd-chips (VEL-102): secrets in posts, as the Swift app has them (ios/MessageBoard/Support/SecretChips.swift; James,
//! thread 7431 [13773]). `pointman://secret/NAME` in a post's text points at a vault item, never its value: the apps
//! draw it as a chip, its name and still dots, and a click (or V on the selected post) asks core to reveal it to this
//! device. The value shows for 30 s, with Copy (C on the selected post), then hides again.
//!
//! - **The pointer** ([`pieces`], [`parts`], [`names`], [`shorten`]): Swift's SecretPointers, with its regex
//!   `pointman://secret/([A-Za-z_][A-Za-z0-9_.\-]*)` read by hand (this crate has no regex). A sentence's full stop
//!   isn't the name's, and `code` or <angle brackets> round a pointer go with it.
//! - **The chip's state** ([`Phase`], [`Chip`], [`Reveals`]): Swift's SecretChip.Phase, kept by the board for each
//!   (post, name), so a key in the app and a click on the chip change the same one. The value lives in memory only,
//!   and is let go when the chip hides.
//!
//! Plain data and no GPUI: next-posts draws the chips from it, next-live asks core (secret_reveal.rs).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What every pointer starts with.
pub const PREFIX: &str = "pointman://secret/";

/// A value is shown this long after it came, then hidden (SecretChip.showFor).
pub const SHOW_FOR: Duration = Duration::from_secs(30);
/// An ask shows its progress only after this; the press shows at once (SecretChip.slow).
pub const SLOW: Duration = Duration::from_millis(400);
/// Copy says Copied this long (SecretChip's copy).
pub const COPIED_FOR: Duration = Duration::from_millis(1500);

/// The dots a hidden value is drawn with (SecretDots.count).
pub const DOTS: usize = 8;

pub fn link(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// What the reply box posts once a value is sealed: the only `/secrets add` core takes.
pub fn command(name: &str) -> String {
    format!("/secrets add {name} {}", link(name))
}

/// What `/secrets share NAME` posts for one stored already: its chip again.
pub fn shared(name: &str) -> String {
    format!("/secrets share {name} {}", link(name))
}

/// A chip posted before `/secrets share` took over, as `/secrets get NAME pointman://secret/NAME`: still drawn as one.
pub fn got(name: &str) -> String {
    format!("/secrets get {name} {}", link(name))
}

/// A run of a line: words, or a secret's pointer by its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Secret(String),
}

/// A post's text in parts (Swift's SecretPointers.Block): lines with no pointer as they are, together, and each line
/// with one in pieces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Line(Vec<Piece>),
}

fn first_char(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

/// Each pointer in `text`, left to right: (where it starts, where its name ends), byte offsets.
fn matches(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = vec![];
    let mut from = 0;
    while let Some(at) = text[from..].find(PREFIX).map(|i| from + i) {
        let name = at + PREFIX.len();
        if !b.get(name).copied().is_some_and(first_char) {
            from = at + 1;
            continue;
        }
        let mut end = name + 1;
        while b.get(end).copied().is_some_and(name_char) {
            end += 1;
        }
        out.push((at, end));
        from = end;
    }
    out
}

/// Whether `text` points at a secret.
pub fn has(text: &str) -> bool {
    text.contains(PREFIX) && !matches(text).is_empty()
}

/// A line as words and pointers.
pub fn pieces(line: &str) -> Vec<Piece> {
    let b = line.as_bytes();
    let mut out = vec![];
    let mut from = 0;
    for (lo, hi) in matches(line) {
        if lo < from {
            continue;
        }
        let (mut lo, mut hi) = (lo, hi);
        let start = lo + PREFIX.len();
        while hi > start && b[hi - 1] == b'.' {
            hi -= 1;
        }
        if hi == start {
            continue;
        }
        let name = line[start..hi].to_string();
        if lo > 0 && hi < b.len() && matches!((b[lo - 1], b[hi]), (b'`', b'`') | (b'<', b'>')) {
            lo -= 1;
            hi += 1;
        }
        if from < lo {
            out.push(Piece::Text(line[from..lo].to_string()));
        }
        out.push(Piece::Secret(name));
        from = hi;
    }
    if from < line.len() {
        out.push(Piece::Text(line[from..].to_string()));
    }
    out
}

/// The names `text` points at, in order, each once.
pub fn names(text: &str) -> Vec<String> {
    let mut seen: Vec<String> = vec![];
    for p in pieces(text) {
        if let Piece::Secret(name) = p
            && !seen.contains(&name)
        {
            seen.push(name);
        }
    }
    seen
}

/// `text` in parts. The reply box's own post (`/secrets add NAME pointman://secret/NAME`) reads "/secrets add" and the
/// chip, the name once, as `/secrets share …` and `/secrets get …` do.
pub fn parts(text: &str) -> Vec<Part> {
    let mut out = vec![];
    let mut plain: Vec<&str> = vec![];
    let flush = |plain: &mut Vec<&str>, out: &mut Vec<Part>| {
        if !plain.is_empty() {
            out.push(Part::Text(plain.join("\n")));
        }
        plain.clear();
    };
    for line in text.split('\n') {
        let ps = pieces(line);
        if !ps.iter().any(|p| matches!(p, Piece::Secret(_))) {
            plain.push(line);
            continue;
        }
        flush(&mut plain, &mut out);
        let said = line.trim_matches(|c: char| c.is_whitespace() && c != '\n');
        let verb = match ps.as_slice() {
            [_, Piece::Secret(name)] => [(command(name), "add"), (shared(name), "share"), (got(name), "get")]
                .into_iter()
                .find(|(whole, _)| whole == said)
                .map(|(_, verb)| (verb, name.clone())),
            _ => None,
        };
        out.push(Part::Line(match verb {
            Some((verb, name)) => vec![Piece::Text(format!("/secrets {verb} ")), Piece::Secret(name)],
            None => ps,
        }));
    }
    flush(&mut plain, &mut out);
    out
}

/// A line that opens or closes fenced code (``` or ~~~).
fn fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// [`parts`] for markdown drawn as Next draws it: a pointer inside fenced code is the code's, as Swift's PostSegments
/// leaves it (its code parts never reach SecretText), so those lines stay plain with their fences.
pub fn parts_outside_code(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = vec![];
    let mut plain: Vec<&str> = vec![];
    let mut code = false;
    for line in text.split('\n') {
        let was = code;
        if fence(line) {
            code = !code;
        }
        if was || code || !has(line) {
            plain.push(line);
            continue;
        }
        if !plain.is_empty() {
            out.push(Part::Text(plain.join("\n")));
            plain.clear();
        }
        out.extend(parts(line));
    }
    if !plain.is_empty() {
        out.push(Part::Text(plain.join("\n")));
    }
    out
}

/// As plain text, for one-line previews and what VoiceOver reads of a post: each pointer "🔒 NAME".
pub fn shorten(text: &str) -> String {
    if !has(text) {
        return text.to_string();
    }
    parts(text)
        .into_iter()
        .map(|part| match part {
            Part::Text(t) => t,
            Part::Line(ps) => ps
                .into_iter()
                .map(|p| match p {
                    Piece::Text(t) => t,
                    Piece::Secret(name) => format!("🔒 {name}"),
                })
                .collect(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- the chip

/// Where a chip is (SecretChip.Phase).
#[derive(Clone, PartialEq, Eq, Default)]
pub enum Phase {
    /// at rest: its name and dots
    #[default]
    Hidden,
    /// asked, since then; progress shows once it's taken longer than [`SLOW`]
    Asking(Instant),
    /// its value, since it came
    Shown { value: String, at: Instant },
    /// refused (not on its list), can't be asked from here, or what came back can't be shown: no Retry
    CantShow(String),
    /// asking again can work: Retry
    Failed(String),
    /// this device is offline, or no machine holding it is: Retry
    Offline(String),
}

/// A value never goes into a log: `Shown(…)`.
impl std::fmt::Debug for Phase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Phase::Hidden => write!(f, "Hidden"),
            Phase::Asking(_) => write!(f, "Asking"),
            Phase::Shown { .. } => write!(f, "Shown(…)"),
            Phase::CantShow(why) => write!(f, "CantShow({why:?})"),
            Phase::Failed(why) => write!(f, "Failed({why:?})"),
            Phase::Offline(why) => write!(f, "Offline({why:?})"),
        }
    }
}

impl Phase {
    /// A click (or V) asks: at rest, and after a failure that asking again can change.
    pub fn can_ask(&self) -> bool {
        matches!(self, Phase::Hidden | Phase::Failed(_) | Phase::Offline(_))
    }

    /// Why it isn't shown, in core's or the app's words.
    pub fn why(&self) -> Option<&str> {
        match self {
            Phase::CantShow(w) | Phase::Failed(w) | Phase::Offline(w) => Some(w),
            _ => None,
        }
    }

    /// Asking for longer than [`SLOW`]: the dots' light passes along them.
    pub fn slow(&self, now: Instant) -> bool {
        matches!(self, Phase::Asking(since) if now.saturating_duration_since(*since) >= SLOW)
    }

    /// Whole seconds until a shown value hides (its "Hides in N s").
    pub fn left(&self, now: Instant) -> u64 {
        match self {
            Phase::Shown { at, .. } => SHOW_FOR.as_secs().saturating_sub(now.saturating_duration_since(*at).as_secs()),
            _ => 0,
        }
    }

    /// What VoiceOver says of the chip (SecretChip's `spoken`).
    pub fn spoken(&self, name: &str) -> String {
        match self {
            Phase::Hidden => format!("secret {name}, hidden"),
            Phase::Asking(_) => format!("secret {name}, revealing"),
            Phase::CantShow(why) | Phase::Failed(why) | Phase::Offline(why) => format!("secret {name}, hidden. {why}"),
            Phase::Shown { .. } => format!("secret {name}"),
        }
    }

    /// What VoiceOver says a press does (SecretChip's accessibilityHint).
    pub fn hint(&self) -> &'static str {
        match self {
            Phase::Hidden => "Reveals it",
            p if p.can_ask() => "Tries again",
            _ => "",
        }
    }

    /// Its tooltip (SecretChip's `help`).
    pub fn help(&self, name: &str) -> String {
        match self {
            Phase::Hidden => format!("Reveal {name} (V on a selected post). Your device signs the ask; it's shown here for 30 seconds."),
            Phase::Asking(_) => "Asking a machine that holds it…".into(),
            Phase::CantShow(why) | Phase::Failed(why) | Phase::Offline(why) => why.clone(),
            Phase::Shown { .. } => String::new(),
        }
    }
}

/// A chip as it's drawn: its phase, and whether Copy says Copied.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chip {
    pub phase: Phase,
    pub copied: bool,
}

#[derive(Clone)]
struct Held {
    phase: Phase,
    copied: Option<Instant>,
}

/// Every chip that isn't at rest, by (post, name): what a board keeps for the chips (the fixture's, the live one's).
/// A chip not here is hidden.
#[derive(Default)]
pub struct Reveals {
    held: Mutex<HashMap<(String, String), Held>>,
}

fn key(post: &str, name: &str) -> (String, String) {
    (post.to_string(), name.to_string())
}

impl Reveals {
    pub fn chip(&self, post: &str, name: &str) -> Chip {
        self.chip_at(post, name, Instant::now())
    }

    /// The chip at `now`: a value shown [`SHOW_FOR`] ago is let go, and the chip hidden.
    pub fn chip_at(&self, post: &str, name: &str, now: Instant) -> Chip {
        let mut held = self.held.lock().unwrap();
        let k = key(post, name);
        let Some(h) = held.get(&k) else { return Chip::default() };
        if let Phase::Shown { at, .. } = &h.phase
            && now.saturating_duration_since(*at) >= SHOW_FOR
        {
            held.remove(&k);
            return Chip::default();
        }
        Chip { phase: h.phase.clone(), copied: h.copied.is_some_and(|c| now.saturating_duration_since(c) < COPIED_FOR) }
    }

    /// Starts an ask: the time to answer it with, or None when this chip can't ask now (it's asking already, shown, or
    /// was refused).
    pub fn ask(&self, post: &str, name: &str) -> Option<Instant> {
        let now = Instant::now();
        if !self.chip_at(post, name, now).phase.can_ask() {
            return None;
        }
        self.held.lock().unwrap().insert(key(post, name), Held { phase: Phase::Asking(now), copied: None });
        Some(now)
    }

    /// What came back for the ask made at `asked`: its value, or the phase saying why not. Dropped when the chip was
    /// hidden meanwhile (or asked again).
    pub fn answer(&self, post: &str, name: &str, asked: Instant, got: Result<String, Phase>) {
        let mut held = self.held.lock().unwrap();
        let k = key(post, name);
        if !held.get(&k).is_some_and(|h| h.phase == Phase::Asking(asked)) {
            return;
        }
        let phase = match got {
            Ok(value) => Phase::Shown { value, at: Instant::now() },
            Err(Phase::Hidden | Phase::Asking(_) | Phase::Shown { .. }) => Phase::Failed("Nothing came back.".into()),
            Err(why) => why,
        };
        held.insert(k, Held { phase, copied: None });
    }

    /// Hidden again, its value let go: one chip, or each of the post's (`name` None).
    pub fn hide(&self, post: &str, name: Option<&str>) {
        self.held.lock().unwrap().retain(|(p, n), _| !(p == post && name.is_none_or(|name| name == n)));
    }

    /// The value shown on this chip, marked Copied; None when it isn't shown.
    pub fn copy(&self, post: &str, name: &str) -> Option<String> {
        let now = Instant::now();
        let Phase::Shown { value, .. } = self.chip_at(post, name, now).phase else { return None };
        if let Some(h) = self.held.lock().unwrap().get_mut(&key(post, name)) {
            h.copied = Some(now);
        }
        Some(value)
    }

    /// Some chip is asking or showing a value: a view showing it draws again as it changes by itself (the dots' light
    /// once it's slow, its countdown, hiding at 30 s).
    pub fn busy(&self) -> bool {
        self.held.lock().unwrap().values().any(|h| matches!(h.phase, Phase::Asking(_) | Phase::Shown { .. }))
    }
}

/// How lit dot `i` is at `time` (seconds): a soft hump of light every `every` seconds, `step` behind the dot before
/// it (SecretDots.light).
pub fn light(i: usize, time: f64, every: f64, step: f64, width: f64) -> f64 {
    let raw = (time - i as f64 * step) % every / every;
    let phase = if raw < 0. { raw + 1. } else { raw };
    if phase >= width {
        return 0.;
    }
    0.5 - 0.5 * (2. * std::f64::consts::PI * phase / width).cos()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Piece::{Secret as S, Text as T};

    fn t(s: &str) -> Piece {
        T(s.into())
    }
    fn s(s: &str) -> Piece {
        S(s.into())
    }

    /// SecretsTests.swift's testPointersInText, case for case.
    #[test]
    fn pointers_in_text() {
        assert!(has("use pointman://secret/OPENAI_KEY"));
        assert!(!has("pointman://secret/ alone"));
        assert!(!has("pointman://secret/9 starts with a digit"));
        assert!(!has("pointman://channel/12"));
        assert_eq!(pieces("Stored as pointman://secret/GRAFANA_KEY; use it."), [t("Stored as "), s("GRAFANA_KEY"), t("; use it.")]);
        assert_eq!(pieces("It's pointman://secret/rota.work."), [t("It's "), s("rota.work"), t(".")], "the sentence's full stop isn't the name's");
        assert_eq!(pieces("in `pointman://secret/K` and <pointman://secret/J>"), [t("in "), s("K"), t(" and "), s("J")], "code and brackets go with it");
        assert_eq!(pieces("`pointman://secret/K and`"), [t("`"), s("K"), t(" and`")], "a backtick that isn't its own stays");
        assert_eq!(pieces("pointman://secret/A,pointman://secret/B"), [s("A"), t(","), s("B")]);
        assert_eq!(pieces("pointman://secret/a-b_c.d9..."), [s("a-b_c.d9"), t("...")]);
        assert_eq!(pieces("é pointman://secret/K ü"), [t("é "), s("K"), t(" ü")], "letters past ASCII round it");
        assert_eq!(names("pointman://secret/A then pointman://secret/B and pointman://secret/A"), ["A", "B"]);
        assert_eq!(
            parts("Hi **there**\n\nkey: pointman://secret/K\nbye"),
            [Part::Text("Hi **there**\n".into()), Part::Line(vec![t("key: "), s("K")]), Part::Text("bye".into())]
        );
        assert_eq!(parts(&command("OPENAI_KEY")), [Part::Line(vec![t("/secrets add "), s("OPENAI_KEY")])], "the box's own post names it once");
        assert_eq!(parts("/secrets add A pointman://secret/B"), [Part::Line(vec![t("/secrets add A "), s("B")])]);
        assert_eq!(shorten(&command("OPENAI_KEY")), "/secrets add 🔒 OPENAI_KEY", "previews");
        assert_eq!(shorten("Hi\nuse `pointman://secret/K`."), "Hi\nuse 🔒 K.");
        assert_eq!(shorten("nothing secret"), "nothing secret");
    }

    /// testSharePostsTheChip and testGetIsTheTypedGetAndOldChipsStillDraw: what `/secrets share` posts, and a chip
    /// posted before it, each read with its verb and the chip, named once.
    #[test]
    fn share_and_old_get_posts_draw_the_chip() {
        assert_eq!(shared("OPENAI_KEY"), "/secrets share OPENAI_KEY pointman://secret/OPENAI_KEY");
        assert_eq!(parts(&shared("OPENAI_KEY")), [Part::Line(vec![t("/secrets share "), s("OPENAI_KEY")])]);
        assert_eq!(parts("/secrets share A pointman://secret/B"), [Part::Line(vec![t("/secrets share A "), s("B")])]);
        assert_eq!(shorten(&shared("OPENAI_KEY")), "/secrets share 🔒 OPENAI_KEY");
        assert_eq!(got("OPENAI_KEY"), "/secrets get OPENAI_KEY pointman://secret/OPENAI_KEY");
        assert_eq!(parts(&got("OPENAI_KEY")), [Part::Line(vec![t("/secrets get "), s("OPENAI_KEY")])]);
        assert_eq!(parts(&format!("  {}", command("K"))), [Part::Line(vec![t("/secrets add "), s("K")])], "spaces before it");
        // Swift's blocks folds only a line of two pieces: a space after the chip is a third, so it stays as written
        assert_eq!(parts(&format!("{} ", command("K"))), [Part::Line(vec![t("/secrets add K "), s("K"), t(" ")])], "a space after it");
        assert_eq!(shorten(&got("OPENAI_KEY")), "/secrets get 🔒 OPENAI_KEY");
    }

    /// Fenced code keeps its pointers as code; outside it they're chips, as `parts` has them.
    #[test]
    fn a_pointer_in_fenced_code_stays_code() {
        let text = "Use it:\n```sh\nexport K=pointman://secret/K\n```\nor pointman://secret/J here";
        assert_eq!(
            parts_outside_code(text),
            [Part::Text("Use it:\n```sh\nexport K=pointman://secret/K\n```".into()), Part::Line(vec![t("or "), s("J"), t(" here")])]
        );
        assert_eq!(parts_outside_code("~~~\npointman://secret/K\n~~~"), [Part::Text("~~~\npointman://secret/K\n~~~".into())]);
        assert_eq!(parts_outside_code("a\npointman://secret/K"), parts("a\npointman://secret/K"), "no code: as parts");
        assert_eq!(parts_outside_code(&command("K")), parts(&command("K")));
    }

    #[test]
    fn a_chip_asks_shows_its_value_for_30_seconds_and_hides() {
        let r = Reveals::default();
        assert_eq!(r.chip("post_1", "K"), Chip::default(), "hidden till asked");
        assert!(!r.busy());
        let asked = r.ask("post_1", "K").expect("a hidden chip asks");
        assert!(r.ask("post_1", "K").is_none(), "asking already: once");
        assert_eq!(r.chip("post_1", "K").phase, Phase::Asking(asked));
        assert!(!r.chip("post_1", "K").phase.slow(asked), "no progress at once");
        assert!(r.chip("post_1", "K").phase.slow(asked + SLOW), "progress once it's slow");
        assert_eq!(r.chip("post_2", "K"), Chip::default(), "another post's chip of the same secret is its own");
        assert!(r.copy("post_1", "K").is_none(), "nothing to copy while asking");
        assert!(r.busy());
        r.answer("post_1", "K", asked, Ok("sk-live-1".into()));
        let Phase::Shown { value, at } = r.chip("post_1", "K").phase else { panic!("shown") };
        assert_eq!(value, "sk-live-1");
        assert_eq!(format!("{:?}", r.chip("post_1", "K").phase), "Shown(…)", "a value never goes into a log");
        assert_eq!(r.chip("post_1", "K").phase.left(at), 30);
        assert_eq!(r.chip("post_1", "K").phase.left(at + Duration::from_millis(12_400)), 18);
        assert!(r.ask("post_1", "K").is_none(), "shown: V hides it, it doesn't ask again");
        assert_eq!(r.copy("post_1", "K").as_deref(), Some("sk-live-1"));
        assert!(r.chip("post_1", "K").copied, "Copy says Copied");
        assert!(!r.chip_at("post_1", "K", Instant::now() + COPIED_FOR).copied, "for a moment");
        assert!(matches!(r.chip_at("post_1", "K", at + SHOW_FOR - Duration::from_millis(1)).phase, Phase::Shown { .. }));
        assert_eq!(r.chip_at("post_1", "K", at + SHOW_FOR), Chip::default(), "hidden after 30 s");
        assert_eq!(r.chip("post_1", "K"), Chip::default(), "and its value let go");
        assert!(!r.busy());
    }

    #[test]
    fn an_answer_for_a_chip_hidden_meanwhile_is_dropped() {
        let r = Reveals::default();
        let asked = r.ask("post_1", "K").unwrap();
        r.hide("post_1", None);
        r.answer("post_1", "K", asked, Ok("v".into()));
        assert_eq!(r.chip("post_1", "K"), Chip::default(), "left the thread meanwhile: dropped");
        let first = r.ask("post_1", "K").unwrap();
        r.hide("post_1", Some("K"));
        let again = r.ask("post_1", "K").unwrap();
        r.answer("post_1", "K", first, Ok("old".into()));
        assert_eq!(r.chip("post_1", "K").phase, Phase::Asking(again), "an earlier ask's answer isn't this one's");
        r.answer("post_1", "K", again, Err(Phase::Offline("No machine holding it is online.".into())));
        let offline = r.chip("post_1", "K").phase;
        assert_eq!(offline.why(), Some("No machine holding it is online."));
        assert!(offline.can_ask(), "offline: Retry");
        assert_eq!(offline.hint(), "Tries again");
        let retry = r.ask("post_1", "K").unwrap();
        r.answer("post_1", "K", retry, Err(Phase::CantShow("you're not on its list".into())));
        assert!(!r.chip("post_1", "K").phase.can_ask(), "a refusal: no Retry");
        assert!(r.ask("post_1", "K").is_none());
        // hiding one post's chips leaves another's
        let a = r.ask("post_2", "A").unwrap();
        let b = r.ask("post_3", "A").unwrap();
        r.answer("post_2", "A", a, Ok("1".into()));
        r.answer("post_3", "A", b, Ok("2".into()));
        r.hide("post_2", None);
        assert_eq!(r.chip("post_2", "A"), Chip::default());
        assert_eq!(r.copy("post_3", "A").as_deref(), Some("2"));
    }

    #[test]
    fn what_voiceover_says_of_it() {
        assert_eq!(Phase::Hidden.spoken("K"), "secret K, hidden");
        assert_eq!(Phase::Asking(Instant::now()).spoken("K"), "secret K, revealing");
        assert_eq!(Phase::Failed("the node didn't answer".into()).spoken("K"), "secret K, hidden. the node didn't answer");
        assert_eq!(Phase::Shown { value: "v".into(), at: Instant::now() }.spoken("K"), "secret K", "never its value");
        assert_eq!(Phase::Hidden.hint(), "Reveals it");
        assert_eq!(Phase::CantShow("no".into()).hint(), "");
        assert!(Phase::Hidden.help("K").starts_with("Reveal K (V on a selected post)."));
    }

    /// testTheDotsLight: still with no time, lit in turn along the dots, and dark between passes.
    #[test]
    fn the_dots_light() {
        assert_eq!(light(0, 0., 2.8, 0.14, 0.6), 0.);
        assert!((light(0, 0.84, 2.8, 0.14, 0.6) - 1.).abs() < 0.001);
        assert!((light(1, 0.98, 2.8, 0.14, 0.6) - 1.).abs() < 0.001, "a step behind");
        assert_eq!(light(0, 2.0, 2.8, 0.14, 0.6), 0., "dark between passes");
        assert_eq!((SHOW_FOR, SLOW, DOTS), (Duration::from_secs(30), Duration::from_millis(400), 8));
    }
}
