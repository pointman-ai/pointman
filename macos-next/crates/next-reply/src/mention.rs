//! The @ and task-ref picker behind the reply box: who or what to suggest, which one is highlighted, and what ↑ ↓
//! Tab Return and Esc do to the text while the list shows. A port of the Mac's `MentionPicker` and `MentionCandidate`
//! (macos/MessageBoardMac/Views/MessageViews.swift, ios/MessageBoard/Models/Board.swift), plus task refs (`VEL-2…`).
//!
//! ↑/↓ highlight a name and show it in the text; Tab or Return takes it; Esc puts back what was typed.
//!
//! And "/" at the start of a reply: the board's commands (`Board::commands`, core's ListCommands), as the Mac's
//! `CommandSuggestions` lists them (ios/MessageBoard/Support/Commands.swift): those starting with what's typed, a pick
//! puts `/name ` in. After it, what its arguments can be (`Board::command_args`: its verbs, choices and flags), a pick
//! putting the word in with a space for the next.

use next_board::{ArgChoice, Board, Member};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Person,
    Agent,
    Robot,
    Task,
    /// a slash command: `insert` is its name, `name` its summary
    Command,
    /// what a slash command's argument can be: `insert` the word, `name` what it's for
    Arg,
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// what goes in the text: a handle (after its @) or a task ref
    pub insert: String,
    /// the name beside it; a task's title
    pub name: String,
    pub kind: Kind,
    /// posted in this thread
    pub here: bool,
    /// would answer now
    pub active: bool,
}

impl Suggestion {
    pub fn is_robot(&self) -> bool {
        self.kind == Kind::Robot
    }

    pub fn from_member(m: &Member, here: bool) -> Suggestion {
        let kind = match m.kind.to_i32() {
            2 => Kind::Agent,
            3 => Kind::Robot,
            _ => Kind::Person,
        };
        Suggestion { insert: m.handle.clone(), name: m.name.clone(), kind, here, active: kind == Kind::Agent && m.online }
    }

    /// what the line says: `@scene  Scene`, `VEL-29  Window and sidebar`, `/spawn  Start a new agent…`
    pub fn label(&self) -> String {
        format!("{}{}", self.kind.prefix(), self.insert)
    }
}

impl Kind {
    /// what goes before the insert in the text
    pub fn prefix(self) -> &'static str {
        match self {
            Kind::Task | Kind::Arg => "",
            Kind::Command => "/",
            _ => "@",
        }
    }
}

/// The people and agents it suggests, at most `most`, then the robots, at most three, apart, since a mention wakes
/// none of them (EXT-83).
pub fn apart(list: Vec<Suggestion>, most: usize) -> Vec<Suggestion> {
    let people = list.iter().filter(|c| !c.is_robot()).take(most).cloned();
    let robots = list.iter().filter(|c| c.is_robot()).take(3).cloned();
    people.chain(robots).collect()
}

/// What's being completed: an @name, or a task ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Mention(String),
    Task(String),
    /// the command word after a reply's first "/", lowercased
    Command(String),
    /// past the command word: the command (lowercased) and the rest of the line, its last word being typed
    Arg(String, String),
}

/// The word at the end of the text, if it's one to complete: `@s` (lowercased), or `vel-2` (a project key, a dash,
/// some digits).
pub fn query(text: &str) -> Option<Query> {
    if let Some(rest) = text.strip_prefix('/')
        && !rest.contains([' ', '\n'])
    {
        return Some(Query::Command(rest.to_lowercase()));
    }
    let word = text.rsplit(|c: char| c == ' ' || c == '\n').next()?;
    if let Some(rest) = word.strip_prefix('@') {
        return Some(Query::Mention(rest.to_lowercase()));
    }
    if let Some((cmd, args)) = text.strip_prefix('/').and_then(|r| r.split_once(' '))
        && !text.contains('\n')
    {
        return Some(Query::Arg(cmd.to_lowercase(), args.to_string()));
    }
    let (key, digits) = word.split_once('-')?;
    let key_ok = (1..=10).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphabetic());
    (key_ok && digits.chars().all(|c| c.is_ascii_digit())).then(|| Query::Task(word.to_uppercase()))
}

/// the text with its last word swapped for `insert` (after its @ or /, for a name or a command), and a space once it's
/// finished
pub fn replacing(text: &str, insert: &str, kind: Kind, finished: bool) -> String {
    let start = text.rfind(|c: char| c == ' ' || c == '\n').map(|i| i + 1).unwrap_or(0);
    let head = &text[..start];
    format!("{head}{}{insert}{}", kind.prefix(), if finished { " " } else { "" })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picker {
    /// who can be mentioned (the board's members, with who's here marked)
    pub candidates: Vec<Suggestion>,
    /// tasks a ref can complete to
    pub tasks: Vec<Suggestion>,
    /// what "/" offers, in the board's order
    pub commands: Vec<Suggestion>,
    index: usize,
    /// while ↑/↓ are showing names in the text: the text as it was typed
    typed: Option<String>,
    previewed: Option<String>,
    /// Esc hides the list until what's after the @ changes
    dismissed: Option<Query>,
}

impl Picker {
    /// Fills the candidates from the board: members other than you, those who posted in `thread` marked as here.
    pub fn load(&mut self, board: &dyn Board, thread: &str) {
        let me = board.me().to_lowercase();
        let authors = board.post_authors(thread);
        let names: Vec<String> = authors.iter().map(|(_, n)| n.to_lowercase()).collect();
        let here = |m: &Member| {
            let h = m.handle.to_lowercase();
            authors.iter().zip(&names).any(|((id, _), n)| (!id.is_empty() && *id == m.id) || *n == h)
        };
        self.candidates = board
            .members()
            .iter()
            .filter(|m| m.handle.to_lowercase() != me)
            .map(|m| Suggestion::from_member(m, here(m)))
            .collect();
        self.tasks = board
            .projects()
            .iter()
            .flat_map(|p| board.tasks(&p.key))
            .map(|t| Suggestion {
                insert: t.r#ref.clone(),
                name: t.work.as_option().map(|w| w.title.clone()).unwrap_or_default(),
                kind: Kind::Task,
                here: false,
                active: false,
            })
            .collect();
        self.load_commands(board);
    }

    /// The board's "/" commands, read again (typing "/": a live board's come from core, and change).
    pub fn load_commands(&mut self, board: &dyn Board) {
        self.commands = board
            .commands()
            .iter()
            .map(|c| Suggestion { insert: c.name.clone(), name: c.summary.clone(), kind: Kind::Command, here: false, active: false })
            .collect();
    }

    /// Who or what to suggest for the text: in this thread, then this board, then those who'd answer now; others once
    /// what's typed matches them. Robots last, apart. A task ref's matches by their refs.
    pub fn suggestions(&self, text: &str) -> Vec<Suggestion> {
        self.suggestions_with(text, |_, _| vec![])
    }

    /// `suggestions`, with a slash command's arguments from `args` (the board's `command_args`).
    pub fn suggestions_with(&self, text: &str, args: impl Fn(&str, &str) -> Vec<ArgChoice>) -> Vec<Suggestion> {
        let q = match query(self.typed.as_deref().unwrap_or(text)) {
            Some(q) if Some(&q) != self.dismissed.as_ref() => q,
            _ => return vec![],
        };
        match q {
            Query::Arg(cmd, typed) => args(&cmd, &typed)
                .into_iter()
                .map(|c| Suggestion { insert: c.value, name: c.hint, kind: Kind::Arg, here: false, active: false })
                .collect(),
            Query::Task(word) => self.tasks.iter().filter(|t| t.insert.starts_with(&word)).take(8).cloned().collect(),
            // every command that starts so: the list scrolls past a few
            Query::Command(word) => self.commands.iter().filter(|c| c.insert.starts_with(&word)).cloned().collect(),
            Query::Mention(q) => {
                let matches = |c: &Suggestion| {
                    q.is_empty()
                        || c.insert.to_lowercase().starts_with(&q)
                        || c.name.to_lowercase().starts_with(&q)
                        || c.insert.to_lowercase().contains(&format!("-{q}"))
                };
                if q.is_empty() {
                    return apart(self.candidates.iter().filter(|c| c.here || c.active).cloned().collect(), 8);
                }
                let hits: Vec<&Suggestion> = self.candidates.iter().filter(|c| matches(c)).collect();
                let first = hits.iter().filter(|c| c.here || c.active);
                let rest = hits.iter().filter(|c| !(c.here || c.active));
                apart(first.chain(rest).map(|c| (*c).clone()).collect(), 8)
            }
        }
    }

    pub fn highlighted<'a>(&self, shown: &'a [Suggestion]) -> Option<&'a Suggestion> {
        (!shown.is_empty()).then(|| &shown[self.index.min(shown.len() - 1)])
    }

    pub fn index(&self) -> usize {
        self.index
    }

    fn kind(shown: &[Suggestion]) -> Kind {
        shown.first().map(|s| s.kind).unwrap_or(Kind::Person)
    }

    /// ↑/↓: the next or previous name, shown in the text. False when there's no list.
    pub fn step(&mut self, step: i32, text: &mut String, shown: &[Suggestion]) -> bool {
        if shown.is_empty() {
            return false;
        }
        if self.typed.is_none() {
            self.typed = Some(text.clone());
        }
        let n = shown.len() as i32;
        self.index = ((self.index.min(shown.len() - 1) as i32 + step).rem_euclid(n)) as usize;
        *text = replacing(self.typed.as_deref().unwrap_or(text), &shown[self.index].insert, Self::kind(shown), false);
        self.previewed = Some(text.clone());
        true
    }

    /// Tab or Return: take the highlighted name (and a space). False when there's no list.
    pub fn pick(&mut self, text: &mut String, shown: &[Suggestion]) -> bool {
        let Some(c) = self.highlighted(shown).cloned() else { return false };
        self.pick_one(&c, text);
        true
    }

    pub fn pick_one(&mut self, c: &Suggestion, text: &mut String) {
        *text = replacing(self.typed.as_deref().unwrap_or(text), &c.insert, c.kind, true);
        self.reset();
    }

    /// Esc: put back what was typed, or hide the list. False when there's nothing to undo.
    pub fn cancel(&mut self, text: &mut String, shown: &[Suggestion]) -> bool {
        if let Some(typed) = self.typed.take() {
            *text = typed.clone();
            self.dismissed = query(&typed);
            self.reset();
            return true;
        }
        if shown.is_empty() {
            return false;
        }
        self.dismissed = query(text);
        true
    }

    /// The text changed: typing (rather than a name shown by ↑/↓) starts the list over.
    pub fn text_changed(&mut self, text: &str) {
        if self.previewed.as_deref() == Some(text) {
            return;
        }
        self.reset();
        if query(text) != self.dismissed {
            self.dismissed = None;
        }
    }

    fn reset(&mut self) {
        self.typed = None;
        self.previewed = None;
        self.index = 0;
    }
}

/// The list is as tall as its rows up to a cap, then scrolls: above the keyboard every command was taller than the room,
/// so the list ran up under the bars and pushed the reply box below it (iobugs, thread 7376). In rems.
pub fn list_height(rows: usize, row: f32, most: f32) -> f32 {
    (rows as f32 * row).min(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(handle: &str, wakes: bool, here: bool) -> Suggestion {
        Suggestion { insert: handle.into(), name: handle[..1].to_uppercase() + &handle[1..], kind: Kind::Agent, here, active: wakes }
    }

    /// ComposerTests.testTheCommandListIsAsTallAsItsRowsUpToACap: two rows of 50: 100; twenty: the cap, 260.
    #[test]
    fn the_list_is_as_tall_as_its_rows_up_to_a_cap() {
        let (row, cap) = (50. / 16., 260. / 16.);
        assert_eq!(list_height(2, row, cap) * 16., 100.);
        assert_eq!(list_height(20, row, cap) * 16., 260.);
    }

    /// MacAppTests.testMentionPickerKeys
    #[test]
    fn the_pickers_keys() {
        let mut p = Picker {
            candidates: vec![agent("scene", true, true), agent("editor", true, false), agent("sculptor", true, false)],
            ..Default::default()
        };
        let mut text = "hey @s".to_string();
        let mut shown = p.suggestions(&text);
        assert_eq!(shown.iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["scene", "sculptor"]);
        assert_eq!(p.highlighted(&shown).unwrap().insert, "scene");
        // ↓ highlights the next one and shows it in the text; the list stays as typed
        assert!(p.step(1, &mut text, &shown));
        assert_eq!(text, "hey @sculptor");
        p.text_changed(&text); // our own preview doesn't reset it
        shown = p.suggestions(&text);
        assert_eq!(shown.iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["scene", "sculptor"]);
        assert!(p.step(1, &mut text, &shown)); // wraps around
        assert_eq!(text, "hey @scene");
        // Tab or Return takes it, with a space; then there's no list and Return sends
        assert!(p.pick(&mut text, &shown));
        assert_eq!(text, "hey @scene ");
        assert!(p.suggestions(&text).is_empty());
        assert!(!p.pick(&mut text, &[]));
        // Esc puts back what was typed and hides the list until the typing changes
        text = "ask @e".into();
        p.text_changed(&text);
        shown = p.suggestions(&text);
        assert!(p.step(-1, &mut text, &shown));
        assert_eq!(text, "ask @editor");
        assert!(p.cancel(&mut text, &shown));
        assert_eq!(text, "ask @e");
        assert!(p.suggestions(&text).is_empty());
        text = "ask @ed".into();
        p.text_changed(&text);
        assert_eq!(p.suggestions(&text).iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["editor"]);
    }

    /// LinkChipsMacTests.testThePickerListsRobotsLast: robots after the people and agents it matches, even those who
    /// wouldn't answer now
    #[test]
    fn the_picker_lists_robots_last() {
        let robot = Suggestion { insert: "spacesheep".into(), name: "Spacesheep".into(), kind: Kind::Robot, here: false, active: false };
        let sam = Suggestion { insert: "sam".into(), name: "Sam".into(), kind: Kind::Person, here: false, active: false };
        let p = Picker { candidates: vec![robot, sam, agent("shipwright", true, false)], ..Default::default() };
        let shown = p.suggestions("hi @s");
        assert_eq!(shown.iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["shipwright", "sam", "spacesheep"]);
        assert_eq!(shown.iter().map(|s| s.is_robot()).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn an_empty_at_lists_who_is_here_or_would_answer() {
        let p = Picker { candidates: vec![agent("scene", false, true), agent("idle", false, false), agent("live", true, false)], ..Default::default() };
        assert_eq!(p.suggestions("@").iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["scene", "live"]);
        assert!(p.suggestions("no at here").is_empty());
        // a handle's later part matches too
        let p = Picker { candidates: vec![agent("vel29-reply", false, false)], ..Default::default() };
        assert_eq!(p.suggestions("@reply").len(), 1);
    }

    #[test]
    fn task_refs_complete_by_their_prefix() {
        let task = |r: &str, t: &str| Suggestion { insert: r.into(), name: t.into(), kind: Kind::Task, here: false, active: false };
        let mut p = Picker { tasks: vec![task("VEL-29", "Rewrite"), task("VEL-30", "Next"), task("MB-29", "Other")], ..Default::default() };
        assert_eq!(query("see vel-2"), Some(Query::Task("VEL-2".into())));
        assert_eq!(query("a-b c"), None);
        assert_eq!(query("well-known"), None, "a word with a dash that isn't a ref");
        let mut text = "see vel-".to_string();
        let shown = p.suggestions(&text);
        assert_eq!(shown.iter().map(|s| s.insert.as_str()).collect::<Vec<_>>(), ["VEL-29", "VEL-30"]);
        assert!(p.step(1, &mut text, &shown));
        assert_eq!(text, "see VEL-30");
        assert!(p.pick(&mut text, &shown));
        assert_eq!(text, "see VEL-30 ");
        assert_eq!(replacing("a\nb @s", "scene", Kind::Agent, true), "a\nb @scene ", "the last word, on the last line");
    }

    #[test]
    fn candidates_come_from_the_board() {
        let board = next_board::FixtureBoard::new();
        let mut p = Picker::default();
        p.load(&board, "ch_28818");
        assert!(p.candidates.iter().all(|c| c.insert != "james"), "not you");
        assert!(p.candidates.iter().any(|c| c.insert == "velocity" && c.here));
        assert!(p.tasks.iter().any(|t| t.insert == "VEL-29"));
        assert_eq!(p.suggestions("@spa").last().map(|s| s.kind), Some(Kind::Robot));
    }

    /// CommandInputTests: once a command is typed, what its arguments can be; a pick puts the word in and a space
    #[test]
    fn a_commands_arguments_come_after_it() {
        let board = next_board::FixtureBoard::new();
        let mut p = Picker::default();
        p.load(&board, "ch_28818");
        let args = |c: &str, t: &str| board.command_args(c, t);
        let inserts = |s: &[Suggestion]| s.iter().map(|s| s.insert.clone()).collect::<Vec<_>>();
        let mut text = "/token ".to_string();
        let shown = p.suggestions_with(&text, args);
        assert_eq!(inserts(&shown), ["list", "create", "revoke"]);
        assert_eq!((shown[0].label(), shown[0].kind), ("list".to_string(), Kind::Arg));
        assert!(p.step(1, &mut text, &shown));
        assert_eq!(text, "/token create", "↓ shows it in the text");
        assert!(p.pick(&mut text, &shown));
        assert_eq!(text, "/token create ", "Return takes it, a space for the next");
        assert!(p.suggestions_with(&text, args).is_empty(), "a name: nothing to pick from");
        let mut text = "/token create ci re".to_string();
        p.text_changed(&text);
        let shown = p.suggestions_with(&text, args);
        assert_eq!(inserts(&shown), ["reader"]);
        assert!(p.pick(&mut text, &shown));
        assert_eq!(text, "/token create ci reader ");
        assert!(p.suggestions_with("/token list", args).is_empty(), "typed in full: Return runs it");
        assert!(p.suggestions("/token ").is_empty(), "without the board's arguments, none");
    }

    /// CommandInputTests: "/" at the start lists the commands, what's typed after it narrows them, a space ends it
    #[test]
    fn slash_lists_the_boards_commands() {
        let board = next_board::FixtureBoard::new();
        let mut p = Picker::default();
        p.load(&board, "ch_28818");
        assert_eq!(query("/"), Some(Query::Command("".into())));
        assert_eq!(query("/SP"), Some(Query::Command("sp".into())));
        assert_eq!(query("/spawn "), Some(Query::Arg("spawn".into(), "".into())), "past the command word: its arguments");
        assert_eq!(query("/Token create c"), Some(Query::Arg("token".into(), "create c".into())));
        assert_eq!(query("/spawn x @ve"), Some(Query::Mention("ve".into())), "an @name in it is still a name");
        assert_eq!(query("a /sp"), None, "only at the start of a reply");
        assert_eq!(query("/a\nb"), None);
        let all = p.suggestions("/");
        assert_eq!(all.len(), board.commands().len(), "every command, the list scrolls");
        assert_eq!(all[0].label(), "/spawn");
        let mut text = "/s".to_string();
        let shown = p.suggestions(&text);
        assert!(shown.iter().all(|s| s.insert.starts_with('s')) && shown.len() >= 3, "{shown:?}");
        assert!(p.step(1, &mut text, &shown));
        assert_eq!(text, format!("/{}", shown[1].insert), "↓ shows the next in the text");
        assert!(p.pick(&mut text, &shown));
        assert_eq!(text, format!("/{} ", shown[1].insert), "Return takes it, and a space for its arguments");
        assert!(p.suggestions(&text).is_empty());
        // Esc: the list goes, what was typed stays
        let mut text = "/de".to_string();
        let shown = p.suggestions(&text);
        assert_eq!(shown[0].insert, "despawn");
        assert!(p.cancel(&mut text, &shown));
        assert_eq!(text, "/de");
        assert!(p.suggestions(&text).is_empty(), "hidden until what's typed changes");
        p.text_changed("/des");
        assert_eq!(p.suggestions("/des")[0].insert, "despawn");
    }
}
