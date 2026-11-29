//! The list's questions and dry runs, as Swift's (ios/MessageBoard/Workflows/WorkflowsList.swift): Space switches the
//! workflow the keys are on (off asks once, "Switch off canary?"; on shows first what each step would do, cut at 200
//! characters, "Switch on · runs as you"), T tries it (what each step would do with the last event its trigger saw,
//! nothing done), d d deletes it once asked ("Delete canary?"). Return says yes, Esc cancels; while one is up the other
//! keys do nothing. Each change goes to the board (`Board::switch_workflow`, `delete_workflow`), shown at once.

use next_board::workflow_writes::{DryRun, Refused, step_line, title_of};
use next_board::{Board, pb::Workflow};

/// A refused dry run's words, as Swift's switch sheet shows them: core's line, then each problem where it is.
fn refused_words(r: &Refused) -> Vec<String> {
    let problems = r.problems.iter().map(|p| match p.at.as_deref() {
        Some(at) if !at.is_empty() => format!("{at}  {}", p.message),
        _ => p.message.clone(),
    });
    std::iter::once(r.line()).chain(problems).collect()
}

/// A question or a dry run over the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// "Switch off …?": Return switches it off
    Off { name: String, title: String },
    /// "Switch on …?" with each step it would do: Return switches it on once the dry run's in and says nothing's wrong
    On { name: String, title: String, ticket: u64 },
    /// "Delete …?": Return deletes it
    Delete { name: String, title: String },
    /// a dry run of the saved file: Return or Esc closes it
    Test { name: String, title: String, ticket: u64 },
}

/// What the question shows: its title, the words under it, each step's line, its yes (None: nothing to say yes to
/// yet, or no yes at all), and whether it waits for core.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub title: String,
    pub words: Vec<String>,
    pub steps: Vec<String>,
    pub yes: Option<&'static str>,
    pub no: &'static str,
    pub waiting: bool,
}

impl Ask {
    pub fn name(&self) -> &str {
        match self {
            Ask::Off { name, .. } | Ask::On { name, .. } | Ask::Delete { name, .. } | Ask::Test { name, .. } => name,
        }
    }

    pub fn ticket(&self) -> Option<u64> {
        match self {
            Ask::On { ticket, .. } | Ask::Test { ticket, .. } => Some(*ticket),
            _ => None,
        }
    }

    /// Space on a row: off asks; on tries the file as it would be saved first (`test_workflow(name, Some(true))`).
    pub fn switch(board: &mut dyn Board, w: &Workflow) -> Result<Ask, String> {
        let (name, title) = (w.name.clone(), title_of(w));
        if w.on {
            return Ok(Ask::Off { name, title });
        }
        let ticket = board.test_workflow(&name, Some(true))?;
        Ok(Ask::On { name, title, ticket })
    }

    /// T on a row: a dry run of the saved file.
    pub fn test(board: &mut dyn Board, w: &Workflow) -> Result<Ask, String> {
        let ticket = board.test_workflow(&w.name, None)?;
        Ok(Ask::Test { name: w.name.clone(), title: title_of(w), ticket })
    }

    pub fn delete(w: &Workflow) -> Ask {
        Ask::Delete { name: w.name.clone(), title: title_of(w) }
    }

    /// What it shows now, the dry run's answer as the board has it.
    pub fn shown(&self, board: &dyn Board) -> Shown {
        let answer = self.ticket().map(|t| board.tested(t));
        let steps = |d: &DryRun| -> Vec<String> {
            d.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, step_line(&s.would))).collect()
        };
        match self {
            Ask::Off { title, .. } => Shown {
                title: format!("Switch off {}?", one_line(title)),
                words: vec!["It stops running, and its runs waiting on an answer end.".into()],
                yes: Some("Switch off"),
                no: "Cancel",
                ..Default::default()
            },
            Ask::Delete { title, .. } => Shown {
                title: format!("Delete {}?", one_line(title)),
                words: vec!["Its revisions, what its trigger saw and its runs go with it. Its webhook's address stops working.".into()],
                yes: Some("Delete"),
                no: "Cancel",
                ..Default::default()
            },
            Ask::On { title, .. } => {
                let title = format!("Switch on {}?", one_line(title));
                match answer.flatten() {
                    None => Shown { title, words: vec!["Trying what each step would do…".into()], no: "Cancel", waiting: true, ..Default::default() },
                    Some(Err(why)) => Shown { title, words: refused_words(&why), no: "Cancel", ..Default::default() },
                    Some(Ok(d)) => Shown {
                        title,
                        words: vec!["What each step would do with the last event its trigger saw. Its runs act as you.".into()],
                        steps: steps(&d),
                        yes: Some("Switch on · runs as you"),
                        no: "Cancel",
                        waiting: false,
                    },
                }
            }
            Ask::Test { title, .. } => {
                let title = format!("Test {}", one_line(title));
                match answer.flatten() {
                    None => Shown { title, words: vec!["Trying what each step would do…".into()], no: "Close", waiting: true, ..Default::default() },
                    Some(Err(why)) => Shown { title, words: refused_words(&why), no: "Close", ..Default::default() },
                    Some(Ok(d)) => {
                        let with = if d.event.is_empty() { "a sample event".to_string() } else { format!("this event: {}", step_line(&d.event)) };
                        let mut words = vec![format!("A dry run with {with}. Nothing was done.")];
                        if d.steps.is_empty() {
                            words.push("It has no steps to try.".into());
                        }
                        Shown { title, words, steps: steps(&d), no: "Close", ..Default::default() }
                    }
                }
            }
        }
    }

    /// Return: does what it asked. The line to show (None: nothing to say), and whether the question's done.
    pub fn yes(&self, board: &mut dyn Board) -> (Option<String>, bool) {
        if self.shown(board).yes.is_none() {
            return (None, matches!(self, Ask::Test { .. }));
        }
        let r = match self {
            Ask::Off { name, .. } => board.switch_workflow(name, false),
            Ask::On { name, .. } => board.switch_workflow(name, true),
            Ask::Delete { name, .. } => board.delete_workflow(name),
            Ask::Test { .. } => Ok(()),
        };
        (r.err(), true)
    }
}

/// Whitespace collapsed and `@`s broken, as Swift's `Workflows.name` does a title.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").replace('@', "@\u{2060}")
}

#[cfg(test)]
mod tests {
    use next_board::workflow_writes::{Problem, Refused};

    #[test]
    fn a_refused_dry_run_says_cores_line_then_each_problem_where_it_is() {
        let p = |at: &str, message: &str| Problem { at: Some(at.into()), message: message.into(), ..Default::default() };
        let r = Refused::problems(vec![p("t", "Unknown kind trigger.cron."), p("", "No trigger node.")]);
        assert_eq!(super::refused_words(&r), ["t: Unknown kind trigger.cron.; No trigger node.", "t  Unknown kind trigger.cron.", "No trigger node."]);
        assert_eq!(super::refused_words(&Refused::from("core is down".to_string())), ["core is down"]);
    }
}
