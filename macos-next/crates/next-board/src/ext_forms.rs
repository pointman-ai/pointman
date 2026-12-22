//! VEL-103: what an extension needs from a person, as the Swift app's CredentialForm and ExtensionForms
//! (ios/MessageBoard/Support/ExtensionForms.swift): its manifest's `[[credentials]]`, which each node reports with how
//! many machines need it and how many hold a seal of it (`ListNodes`' `extensions[].credentials`). A form asks for a
//! label when its vault item has one (`rota.{label}`) and the value, checked against the form's pattern, then it's
//! sealed like `/secrets add` (`Board::store_secret`). A pane's credential block opens it (next-panes' inputs.rs), and
//! Machines' Fix can (VEL-105).

use crate::vault::{SecretDraft, SecretVar};
use crate::{Command, Node};

/// One form, as a node reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialForm {
    pub id: String,
    pub title: String,
    /// how to get the value (markdown)
    pub help: Option<String>,
    /// the vault item it's stored as: `rota.{label}` when it asks for a label
    pub item: String,
    /// the pattern a pasted value must match, all of it
    pub value: Option<String>,
    pub placeholder: Option<String>,
    /// how many machines need it, and how many hold a seal of it
    pub needed: i32,
    pub have: i32,
    /// the extension can sign the person in itself (MB-216): the sheet offers Sign in yourself (EXT-197)
    pub sign_in: bool,
    /// an open form (MB-926): the person names each value, shown or hidden; `fields` are only the rows it starts with
    pub open: bool,
    pub fields: Vec<StartRow>,
}

/// One of an open form's starting rows, as its node sends it (`Credential.Field`): the name it's kept as, what the form
/// calls it, whether it's shown as it's typed, and whether it may be left empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartRow {
    pub name: String,
    pub title: String,
    pub plain: bool,
    pub optional: bool,
}

impl CredentialForm {
    /// A node's form; None with no vault item to store it as.
    pub fn of(c: &crate::pb::node::Credential) -> Option<CredentialForm> {
        let item = c.secret.as_option().map(|s| s.name.clone()).filter(|n| !n.is_empty())?;
        Some(CredentialForm {
            id: c.id.clone(),
            title: c.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| c.id.clone()),
            help: c.help.clone().filter(|h| !h.is_empty()),
            item,
            value: c.value.clone().filter(|v| !v.is_empty()),
            placeholder: c.placeholder.clone().filter(|p| !p.is_empty()),
            needed: c.needed,
            have: c.have,
            sign_in: c.sign_in,
            open: c.open,
            fields: c
                .fields
                .iter()
                .map(|f| StartRow { name: f.name.clone(), title: f.title.clone().unwrap_or_default(), plain: f.plain, optional: f.optional })
                .collect(),
        })
    }

    /// Its item has a label in it: one must be typed.
    pub fn asks_label(&self) -> bool {
        self.item.contains("{label}")
    }

    /// Fewer machines hold it than need it.
    pub fn missing(&self) -> bool {
        self.have < self.needed
    }

    /// The vault name for this label: `rota.work`. A fixed item takes one for another beside it: `grok.key.work`.
    pub fn name(&self, label: &str) -> String {
        if self.asks_label() {
            self.item.replace("{label}", label)
        } else if label.is_empty() {
            self.item.clone()
        } else {
            format!("{}.{label}", self.item)
        }
    }

    /// Whether the label will do: one a form asks for must be there; a fixed item's may be left out, and is one a
    /// session hook can name.
    pub fn label_ok(&self, label: &str) -> bool {
        if self.asks_label() { valid_label(label) } else { label.is_empty() || valid_key_label(label) }
    }

    /// What a label here may be, for when it won't do.
    pub fn label_rule(&self) -> &'static str {
        if self.asks_label() { "A label is lowercase letters, digits, - and _." } else { "A label here is lowercase letters, digits and -." }
    }

    /// Whether a pasted value fits the form's pattern, all of it. No pattern, or one that won't compile, takes any value
    /// that isn't empty.
    pub fn accepts(&self, v: &str) -> bool {
        let Some(p) = self.value.as_deref() else { return !v.is_empty() };
        match regex::Regex::new(&format!("^(?:{p})$")) {
            Ok(re) => re.is_match(v),
            Err(_) => !v.is_empty(),
        }
    }

    /// What's wrong with a value typed so far, in Swift's words: None while it's empty or fits.
    pub fn value_problem(&self, v: &str) -> Option<String> {
        (!v.is_empty() && !self.accepts(v)).then(|| {
            format!("That doesn't look like a {}{}.", self.title, self.placeholder.as_ref().map(|p| format!(" ({p})")).unwrap_or_default())
        })
    }
}

/// A label as a vault name's part: lowercase letters, digits, - and _, at most 32, not starting with - or _.
pub fn valid_label(s: &str) -> bool {
    label_of(s, true)
}

/// A fixed item's label, after its ".": no _ (a session hook names a client's key by it).
pub fn valid_key_label(s: &str) -> bool {
    label_of(s, false)
}

fn label_of(s: &str, underscore: bool) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return false };
    s.chars().count() <= 32
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || (underscore && c == '_'))
}

/// A form with the extension it's for and a machine whose node asks for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionForm {
    pub ext: String,
    pub machine: String,
    pub form: CredentialForm,
}

impl ExtensionForm {
    /// `rota/account`
    pub fn id(&self) -> String {
        format!("{}/{}", self.ext, self.form.id)
    }

    /// The store for what's typed in the form: the vault name its label makes, the value, and who else may use it. Err:
    /// why the label or the value won't do, in the sheet's words.
    pub fn draft(&self, label: &str, value: &str, access: Vec<String>, thread: Option<String>) -> Result<SecretDraft, String> {
        if !self.form.label_ok(label) {
            return Err(if label.is_empty() { "It needs a label, like work.".into() } else { self.form.label_rule().into() });
        }
        if value.is_empty() {
            return Err("It needs a value.".into());
        }
        if let Some(why) = self.form.value_problem(value) {
            return Err(why);
        }
        Ok(SecretDraft { name: self.form.name(label), value: value.to_string(), thread, access, ..Default::default() })
    }
}

/// The form for a secret named by `/secrets add NAME` (VEL-205): stored as NAME itself, no label, any value that isn't
/// empty, as the Mac app's SecretSheet asks for one.
pub fn plain(name: &str) -> ExtensionForm {
    ExtensionForm {
        ext: "secrets".into(),
        machine: String::new(),
        form: CredentialForm { id: "secret".into(), title: name.into(), item: name.into(), placeholder: Some("Value".into()), ..Default::default() },
    }
}

/// The machine a node is on: its machine's name, else its own.
pub(crate) fn machine_of(n: &Node) -> String {
    n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone())
}

/// Every extension's forms, once each: a machine that still needs one first (Swift's `ExtensionForms.all`).
pub fn all(nodes: &[Node]) -> Vec<ExtensionForm> {
    let mut out: Vec<ExtensionForm> = vec![];
    for n in nodes {
        for e in &n.extensions {
            for c in &e.credentials {
                let Some(form) = CredentialForm::of(c) else { continue };
                let one = ExtensionForm { ext: e.id.clone(), machine: machine_of(n), form };
                match out.iter().position(|f| f.id() == one.id()) {
                    Some(i) if one.form.missing() && !out[i].form.missing() => out[i] = one,
                    Some(_) => {}
                    None => out.push(one),
                }
            }
        }
    }
    out
}

/// Extension `ext`'s form `form` (its only one when `form` is empty), on `machine` if a node there asks for it, else
/// wherever one does.
pub fn find<'a>(forms: &'a [ExtensionForm], ext: &str, form: &str, machine: Option<&str>) -> Option<&'a ExtensionForm> {
    let theirs: Vec<&ExtensionForm> = forms.iter().filter(|f| f.ext == ext && (form.is_empty() || f.form.id == form)).collect();
    if form.is_empty() && theirs.len() > 1 {
        return theirs.iter().find(|f| f.form.missing()).or(theirs.first()).copied();
    }
    theirs.iter().find(|f| Some(f.machine.as_str()) == machine).or(theirs.first()).copied()
}

/// One value of an open form (MB-926, Swift's OpenRow): the name it's kept as, its value, and whether it's shown as it's
/// typed (and kept `plain`, so agents may see it) or hidden. A required row the form started with keeps its name and
/// stays.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OpenRow {
    pub name: String,
    pub value: String,
    pub plain: bool,
    /// a required row it started with: its name stays, and it stays
    pub fixed: bool,
    /// one it started with that may be left empty, and then isn't stored
    pub optional: bool,
    /// what the form calls it ("Sign-in page"), when that isn't its name
    pub title: Option<String>,
}

/// Never its value.
impl std::fmt::Debug for OpenRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenRow").field("name", &self.name).field("plain", &self.plain).field("fixed", &self.fixed).finish()
    }
}

impl OpenRow {
    /// The value as it's kept: a shown one without the whitespace around it, a hidden one exactly as typed.
    pub fn kept(&self) -> &str {
        if self.plain { self.value.trim() } else { &self.value }
    }

    /// neither named nor filled in: left out
    pub fn blank(&self) -> bool {
        self.name.is_empty() && self.kept().is_empty()
    }
}

/// An open form's rows (MB-926, Swift's OpenRows): the ones it starts with and the ones the person adds, each named as
/// they like. 1–24 values in all, each name once, sealed as one record with the shown ones' names in `plain`
/// (`vars`, which the store seals as `{"kind":"env","vars":{…},"plain":[…]}`). The window keeps only their names and
/// shown-or-hidden here; the values stay in the sheet's fields and are read in (`typed`) only to check and store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRows {
    pub rows: Vec<OpenRow>,
}

impl OpenRows {
    pub const MOST: usize = 24;

    /// Its starting rows, in their order; none: one empty row to name.
    pub fn new(fields: &[StartRow]) -> OpenRows {
        let mut rows: Vec<OpenRow> = vec![];
        for f in fields {
            let name = Self::normalised(&f.name);
            if name.is_empty() || rows.iter().any(|r| r.name == name) {
                continue;
            }
            let title = (!f.title.is_empty() && f.title != f.name).then(|| f.title.clone());
            rows.push(OpenRow { name, plain: f.plain, fixed: !f.optional, optional: f.optional, title, ..Default::default() });
        }
        rows.truncate(Self::MOST);
        if rows.is_empty() {
            rows.push(OpenRow::default());
        }
        OpenRows { rows }
    }

    /// A name as it's typed: upper-cased, spaces and `-` made `_`, at most 64 characters.
    pub fn normalised(typed: &str) -> String {
        typed.to_uppercase().chars().map(|c| if c == ' ' || c == '-' { '_' } else { c }).take(64).collect()
    }

    /// What the vault's record takes as a name: `^[A-Z][A-Z0-9_]{0,63}$`.
    pub fn valid_name(name: &str) -> bool {
        let mut chars = name.chars();
        chars.next().is_some_and(|c| c.is_ascii_uppercase())
            && name.chars().count() <= 64
            && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    }

    pub fn can_add(&self) -> bool {
        self.rows.len() < Self::MOST
    }

    /// + Add a value: a new row, hidden, at the end; false when there are 24.
    pub fn add(&mut self) -> bool {
        self.can_add() && {
            self.rows.push(OpenRow::default());
            true
        }
    }

    /// Takes row `i` away, unless it's a required one it started with.
    pub fn remove(&mut self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| !r.fixed) && {
            self.rows.remove(i);
            true
        }
    }

    /// Shown or hidden, as it's typed and as it's kept.
    pub fn toggle(&mut self, i: usize) {
        if let Some(r) = self.rows.get_mut(i) {
            r.plain = !r.plain;
        }
    }

    /// The rows with what's typed in them (each row's name and value, in order): a required row's name stays, the rest
    /// normalised. Only to check and store, then dropped.
    pub fn typed(&self, typed: &[(String, String)]) -> OpenRows {
        let rows = self.rows.iter().zip(typed).map(|(r, (name, value))| OpenRow {
            name: if r.fixed { r.name.clone() } else { Self::normalised(name.trim()) },
            value: value.clone(),
            ..r.clone()
        });
        OpenRows { rows: rows.collect() }
    }

    /// What's wrong with row `i`, in its own words; None while it's fine or still empty. A named row without a value
    /// isn't said (it's being typed), only kept from being stored.
    pub fn problem(&self, i: usize) -> Option<String> {
        let row = self.rows.get(i)?;
        if row.blank() {
            return None;
        }
        if row.name.is_empty() {
            return Some("Name this value: it's kept by its name.".into());
        }
        if !Self::valid_name(&row.name) {
            return Some("A name starts with a letter, then letters, digits and _.".into());
        }
        (self.rows.iter().filter(|r| r.name == row.name).count() > 1).then(|| format!("{} is here twice: each name once.", row.name))
    }

    /// Whether it can be stored: no row with a problem, every named one filled in (an optional one it started with may
    /// be empty), and 1–24 values in all.
    pub fn ready(&self) -> bool {
        (0..self.rows.len()).all(|i| self.problem(i).is_none())
            && self.rows.iter().all(|r| r.blank() || r.optional || !r.kept().is_empty())
            && (1..=Self::MOST).contains(&self.vars().len())
    }

    /// The record's values: a blank row, and an empty one, left out.
    pub fn vars(&self) -> Vec<SecretVar> {
        let filled = self.rows.iter().filter(|r| !r.name.is_empty() && !r.kept().is_empty());
        filled.map(|r| SecretVar { name: r.name.clone(), value: r.kept().to_string(), plain: r.plain }).collect()
    }
}

impl ExtensionForm {
    /// An open form's store: its label's vault name and the rows' record. Err: why it won't do, in the sheet's words.
    pub fn open_draft(&self, label: &str, rows: &OpenRows, access: Vec<String>, thread: Option<String>) -> Result<SecretDraft, String> {
        if !self.form.label_ok(label) {
            return Err(if label.is_empty() { "It needs a label, like work.".into() } else { self.form.label_rule().into() });
        }
        if let Some(why) = (0..rows.rows.len()).find_map(|i| rows.problem(i)) {
            return Err(why);
        }
        if rows.rows.iter().any(|r| !r.name.is_empty() && !r.optional && r.kept().is_empty()) {
            return Err("Fill in each value you've named.".into());
        }
        if !rows.ready() {
            return Err("It needs a value.".into());
        }
        Ok(SecretDraft { name: self.form.name(label), vars: rows.vars(), thread, access, ..Default::default() })
    }
}

/// The form an extension's verb opens, from core's "/" menu (Swift's `formVerb`); None: the verb is posted.
pub fn form_verb(commands: &[Command], ext: &str, verb: &str) -> Option<String> {
    let cmd = commands.iter().find(|c| c.name == ext && c.extension.as_option().is_some())?;
    cmd.verbs.iter().find(|v| v.name == verb)?.form.clone().filter(|f| !f.is_empty())
}

/// MB-1190: a form's verb with more than its label after it (`/rota add work sk-ant-…`): what's left is likely the key,
/// which never goes out as a message. The line to say instead, the label as typed and nothing after it
/// ("/rota add work"); None for any other line, and for a label then a machine that has the form.
pub fn verb_with_more(text: &str, forms: &[ExtensionForm], commands: &[Command]) -> Option<String> {
    let rest = text.trim().strip_prefix('/')?;
    let (ext, rest) = rest.split_once(char::is_whitespace).map(|(e, r)| (e, r.trim_start()))?;
    let (verb, rest) = rest.split_once(char::is_whitespace).map(|(v, w)| (v, w.trim()))?;
    form_verb(commands, ext, verb)?;
    // the label: one word, or a run in quotes
    let label = match rest.strip_prefix('"').and_then(|r| r.find('"')) {
        Some(end) => &rest[..end + 2],
        None => rest.split_whitespace().next()?,
    };
    let after = rest[label.len()..].trim();
    // a machine that has the form after the label is core's to take, not a key
    let machine = forms.iter().any(|f| f.ext == ext && f.machine == after);
    (!after.is_empty() && !machine).then(|| format!("/{ext} {verb} {label}"))
}

/// `/browser add spacesheep` (EXT-197, Swift's `parse` and `label`): the form a verb opens, as core's "/" menu says, and
/// the word after it as its label, lowercased into a vault name's part (`"Atlas [Grokbot]"` in quotes is
/// atlas-grokbot). None: it isn't a form's verb, or no machine has that form, and it's posted.
pub fn verb_form(text: &str, forms: &[ExtensionForm], commands: &[Command]) -> Option<(ExtensionForm, Option<String>)> {
    let rest = text.trim().strip_prefix('/')?;
    let (ext, rest) = rest.split_once(char::is_whitespace).map(|(e, r)| (e, r.trim_start()))?;
    let (verb, word) = rest.split_once(char::is_whitespace).map(|(v, w)| (v, w.trim())).unwrap_or((rest, ""));
    let name_ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !name_ok(ext) || !name_ok(verb) || ext == "secrets" || ext == "secret" {
        return None;
    }
    // MB-1190: a machine that has the form may follow the label (`/rota add work studio`, as core takes it)
    let (word, machine) = match word.rsplit_once(char::is_whitespace) {
        Some((l, m)) if !l.trim().is_empty() && forms.iter().any(|f| f.ext == ext && f.machine == m) => (l.trim(), Some(m)),
        _ => (word, None),
    };
    // one word after it, or one in quotes: anything more is posted
    let quoted = word.len() > 2 && word.starts_with('"') && word.ends_with('"') && !word[1..word.len() - 1].contains('"');
    if !word.is_empty() && !quoted && !word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let id = form_verb(commands, ext, verb)?;
    let form = forms.iter().find(|f| f.ext == ext && f.form.id == id && machine.is_none_or(|m| f.machine == m))?.clone();
    let mut slug = String::new();
    for c in word.to_lowercase().chars().filter(|c| !"[]()\"".contains(*c)) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    Some((form, (!slug.is_empty()).then_some(slug)))
}

/// The fixture board's forms: rota's Claude account on mac-m4 (a label; a key's pattern), and grok's key on the Air
/// (fixed, no pattern).
pub fn fixture() -> Vec<ExtensionForm> {
    vec![
        ExtensionForm {
            ext: "rota".into(),
            machine: "mac-m4".into(),
            form: CredentialForm {
                id: "account".into(),
                title: "Claude account".into(),
                help: Some("Run `claude setup-token` in a terminal and paste the token it prints.".into()),
                item: "rota.{label}".into(),
                value: Some("sk-ant-[A-Za-z0-9_-]+".into()),
                placeholder: Some("sk-ant-…".into()),
                needed: 2,
                have: 1,
                ..Default::default()
            },
        },
        ExtensionForm {
            ext: "grok".into(),
            machine: "jamess-macbook-air".into(),
            form: CredentialForm { id: "key".into(), title: "xAI API key".into(), item: "grok.key".into(), needed: 1, have: 1, ..Default::default() },
        },
        browser(),
    ]
}

/// browser's test login on mac-m4 (EXT-197): an open form that signs in, needed nowhere.
pub fn browser() -> ExtensionForm {
    ExtensionForm {
        ext: "browser".into(),
        machine: "mac-m4".into(),
        form: CredentialForm {
            id: "login".into(),
            title: "Test login".into(),
            help: Some("Name each value (URL, EMAIL, PASSWORD), or sign in yourself in the browser pane.".into()),
            item: "browser.{label}".into(),
            open: true,
            sign_in: true,
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rota() -> ExtensionForm {
        fixture().remove(0)
    }

    fn grok() -> ExtensionForm {
        fixture().remove(1)
    }

    #[test]
    fn a_forms_name_comes_from_its_item_and_a_label() {
        assert_eq!(rota().form.name("work"), "rota.work");
        assert_eq!(grok().form.name(""), "grok.key");
        assert_eq!(grok().form.name("work"), "grok.key.work", "a fixed item's label goes beside it");
        assert!(rota().form.asks_label() && !grok().form.asks_label());
    }

    #[test]
    fn labels_are_lowercase_names_as_swifts() {
        let (r, g) = (rota().form, grok().form);
        assert!(r.label_ok("work") && r.label_ok("my_work-2"));
        assert!(!r.label_ok("") && !r.label_ok("Work") && !r.label_ok("-work") && !r.label_ok("a.b"), "one it asks for must be there");
        assert!(!r.label_ok(&"a".repeat(33)), "at most 32");
        assert!(g.label_ok("") && g.label_ok("work-2"), "a fixed item's may be left out");
        assert!(!g.label_ok("my_work"), "no _ in a key's label");
        assert_eq!(r.label_rule(), "A label is lowercase letters, digits, - and _.");
        assert_eq!(g.label_rule(), "A label here is lowercase letters, digits and -.");
    }

    #[test]
    fn a_value_must_fit_the_forms_pattern() {
        let r = rota().form;
        assert!(r.accepts("sk-ant-abc_123"));
        assert!(!r.accepts("hello"), "not a token");
        assert!(!r.accepts("xx sk-ant-abc"), "all of it, not a part");
        assert_eq!(r.value_problem("hello").as_deref(), Some("That doesn't look like a Claude account (sk-ant-…)."));
        assert_eq!(r.value_problem(""), None, "nothing typed yet");
        assert!(grok().form.accepts("anything") && !grok().form.accepts(""), "no pattern: anything but nothing");
        let bad = CredentialForm { value: Some("(".into()), ..rota().form };
        assert!(bad.accepts("x"), "a pattern that won't compile doesn't stop it");
    }

    #[test]
    fn a_draft_is_the_vault_name_and_value_or_why_not() {
        let d = rota().draft("work", "sk-ant-abc", vec!["boardsmith".into()], Some("ch_1".into())).expect("it'll do");
        assert_eq!((d.name.as_str(), d.value.as_str(), d.access.clone(), d.thread.clone()), ("rota.work", "sk-ant-abc", vec!["boardsmith".to_string()], Some("ch_1".into())));
        assert_eq!(rota().draft("", "sk-ant-abc", vec![], None).err().as_deref(), Some("It needs a label, like work."));
        assert_eq!(rota().draft("Work", "sk-ant-abc", vec![], None).err().as_deref(), Some("A label is lowercase letters, digits, - and _."));
        assert_eq!(rota().draft("work", "", vec![], None).err().as_deref(), Some("It needs a value."));
        assert_eq!(rota().draft("work", "nope", vec![], None).err().as_deref(), Some("That doesn't look like a Claude account (sk-ant-…)."));
        assert_eq!(grok().draft("", "xai-1", vec![], None).map(|d| d.name).as_deref(), Ok("grok.key"));
    }

    fn menu() -> Vec<Command> {
        let browser = serde_json::json!({"name": "browser", "usage": "/browser <verb>", "summary": "", "extension": {"id": "browser"},
            "verbs": [{"name": "add", "summary": "Add a test login", "form": "login"}, {"name": "run", "summary": "Run agent-browser"}]});
        let secrets = serde_json::json!({"name": "secrets", "usage": "", "summary": "", "verbs": [{"name": "add", "summary": "", "form": "x"}]});
        vec![serde_json::from_value(browser).unwrap(), serde_json::from_value(secrets).unwrap()]
    }

    /// EXT-197: `/browser add spacesheep` opens browser's test login, labelled spacesheep, as Swift's `formVerb`.
    #[test]
    fn a_verb_with_a_form_opens_it_with_the_word_after_it_as_its_label() {
        let (forms, cmds) = (fixture(), menu());
        let got = |t: &str| verb_form(t, &forms, &cmds).map(|(f, l)| (f.id(), l));
        assert_eq!(got("/browser add spacesheep"), Some(("browser/login".into(), Some("spacesheep".into()))));
        assert_eq!(got("  /browser add  "), Some(("browser/login".into(), None)), "no label: the sheet asks for one");
        assert_eq!(got("/browser add Stage_Sheep"), Some(("browser/login".into(), Some("stage_sheep".into()))), "lowercased");
        assert_eq!(got(r#"/browser add "Atlas [Grokbot]""#), Some(("browser/login".into(), Some("atlas-grokbot".into()))));
        assert_eq!(got("/browser run open"), None, "a verb without a form is posted");
        assert_eq!(got("/browser add a b"), None, "more than one word is posted");
        assert_eq!(got("/secrets add x"), None, "not an extension's: /secrets add has its own form");
        assert_eq!(verb_form("/browser add x", &forms[..2], &cmds), None, "no machine has the form");
        assert_eq!(form_verb(&cmds, "browser", "add").as_deref(), Some("login"));
    }

    /// MB-1190: a form's verb with more than its label after it is the line to refuse, said back without the rest.
    #[test]
    fn a_verb_with_more_than_its_label_is_said_back_without_it() {
        let (forms, cmds) = (fixture(), menu());
        let more = |t: &str| verb_with_more(t, &forms, &cmds);
        assert_eq!(more("/browser add work sk-ant-abc123").as_deref(), Some("/browser add work"));
        assert_eq!(more(r#"/browser add "Atlas Grokbot" sk-ant-abc"#).as_deref(), Some(r#"/browser add "Atlas Grokbot""#));
        assert_eq!(more("/browser add work"), None, "its label alone opens the form");
        let machine = forms.iter().find(|f| f.ext == "browser").map(|f| f.machine.clone()).unwrap();
        assert_eq!(more(&format!("/browser add work {machine}")), None, "a machine with the form after the label is core's");
        assert_eq!(more("/browser add"), None);
        assert_eq!(more("/browser run open now"), None, "a verb without a form");
        assert_eq!(more("/secrets add X y"), None, "/secrets add has its own form");
    }

    /// MB-1190: a machine that has the form may follow the label, and picks that machine's form.
    #[test]
    fn a_machine_after_the_label_picks_its_form() {
        let (forms, cmds) = (fixture(), menu());
        let browser: Vec<&ExtensionForm> = forms.iter().filter(|f| f.ext == "browser").collect();
        let last = browser.last().unwrap();
        let got = verb_form(&format!("/browser add work {}", last.machine), &forms, &cmds).map(|(f, l)| (f.machine, l));
        assert_eq!(got, Some((last.machine.clone(), Some("work".into()))));
        assert_eq!(verb_form("/browser add work nowhere", &forms, &cmds), None, "not a machine with the form: posted, as before");
    }

    fn typed(rows: &OpenRows, t: &[(&str, &str)]) -> OpenRows {
        rows.typed(&t.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect::<Vec<_>>())
    }

    /// MB-926: an open form's rows, as Swift's OpenRows: names normalised, each once, a required one stays.
    #[test]
    fn open_rows_are_named_by_the_person_each_once() {
        let mut rows = OpenRows::new(&[]);
        assert_eq!(rows.rows.len(), 1, "none to start with: one to name");
        assert!(rows.add() && rows.add());
        let t = typed(&rows, &[("url", " https://spacesheep.dev\n"), ("my-email", "a@b.c"), ("password", " p w ")]);
        assert_eq!(t.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["URL", "MY_EMAIL", "PASSWORD"]);
        assert!(t.ready());
        assert_eq!(typed(&rows, &[("url", "x"), ("url", "y"), ("", "")]).problem(1).as_deref(), Some("URL is here twice: each name once."));
        assert_eq!(typed(&rows, &[("", "x"), ("", ""), ("", "")]).problem(0).as_deref(), Some("Name this value: it's kept by its name."));
        assert_eq!(typed(&rows, &[("1x", "x"), ("", ""), ("", "")]).problem(0).as_deref(), Some("A name starts with a letter, then letters, digits and _."));
        assert!(!typed(&rows, &[("URL", ""), ("", ""), ("", "")]).ready(), "a named row needs its value");
        assert!(!typed(&rows, &[("", ""), ("", ""), ("", "")]).ready(), "at least one value");
        let started = OpenRows::new(&[StartRow { name: "url".into(), title: "Sign-in page".into(), plain: true, optional: false }]);
        assert_eq!((started.rows[0].name.as_str(), started.rows[0].fixed, started.rows[0].title.as_deref()), ("URL", true, Some("Sign-in page")));
        assert_eq!(typed(&started, &[("other", "https://x")]).rows[0].name, "URL", "a required row's name stays");
        assert!(!started.clone().remove(0), "and it stays");
        let mut full = OpenRows::new(&[]);
        while full.add() {}
        assert_eq!(full.rows.len(), 24);
    }

    /// The seal: one record of the filled values, shown ones kept trimmed and named in `plain` (vault_write::record).
    #[test]
    fn an_open_forms_draft_is_its_labels_record() {
        let mut rows = OpenRows::new(&[]);
        rows.add();
        rows.add();
        rows.toggle(0);
        let t = typed(&rows, &[("URL", " https://spacesheep.dev "), ("PASSWORD", " p w "), ("", "")]);
        let d = browser().open_draft("spacesheep", &t, vec![], Some("ch_1".into())).expect("it'll do");
        assert_eq!(d.name, "browser.spacesheep");
        let vars: Vec<_> = d.vars.iter().map(|v| (v.name.as_str(), v.value.as_str(), v.plain)).collect();
        assert_eq!(vars, [("URL", "https://spacesheep.dev", true), ("PASSWORD", " p w ", false)]);
        assert!(d.value.is_empty());
        assert_eq!(browser().open_draft("", &t, vec![], None).err().as_deref(), Some("It needs a label, like work."));
        assert_eq!(browser().open_draft("x", &typed(&rows, &[("URL", ""), ("", ""), ("", "")]), vec![], None).err().as_deref(), Some("Fill in each value you've named."));
        assert!(!format!("{t:?}").contains("p w"), "never its values");
    }

    #[test]
    fn find_takes_the_machines_own_form_else_any() {
        let mut forms = fixture();
        forms.push(ExtensionForm { machine: "nixos".into(), ..rota() });
        assert_eq!(find(&forms, "rota", "account", Some("nixos")).map(|f| f.machine.as_str()), Some("nixos"));
        assert_eq!(find(&forms, "rota", "account", Some("elsewhere")).map(|f| f.machine.as_str()), Some("mac-m4"));
        assert_eq!(find(&forms, "rota", "", None).map(|f| f.form.id.as_str()), Some("account"), "its only form");
        assert_eq!(find(&forms, "linear", "", None), None);
    }
}
