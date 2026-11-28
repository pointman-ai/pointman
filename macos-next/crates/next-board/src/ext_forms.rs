//! VEL-103: what an extension needs from a person, as the Swift app's CredentialForm and ExtensionForms
//! (ios/MessageBoard/Support/ExtensionForms.swift): its manifest's `[[credentials]]`, which each node reports with how
//! many machines need it and how many hold a seal of it (`ListNodes`' `extensions[].credentials`). A form asks for a
//! label when its vault item has one (`rota.{label}`) and the value, checked against the form's pattern, then it's
//! sealed like `/secrets add` (`Board::store_secret`). A pane's credential block opens it (next-panes' inputs.rs), and
//! Machines' Fix can (VEL-105).

use crate::Node;
use crate::vault::SecretDraft;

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
    /// the extension can sign the person in itself (MB-216): not Next's yet
    pub sign_in: bool,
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
                sign_in: false,
            },
        },
        ExtensionForm {
            ext: "grok".into(),
            machine: "jamess-macbook-air".into(),
            form: CredentialForm { id: "key".into(), title: "xAI API key".into(), item: "grok.key".into(), needed: 1, have: 1, ..Default::default() },
        },
    ]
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
