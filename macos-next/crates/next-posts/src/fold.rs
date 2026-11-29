//! Long posts fold after about 8 lines, with "Show more" under them (the Mac app's PostShape and OpenPosts,
//! ios/MessageBoard/Support/PostBody.swift). Which posts are open is kept by post id while the app runs, not in the
//! thread's view: a view made again (the thread left and come back to, another panel) shows it open still (James,
//! thread 1018 [6780]: a click on Show more did nothing while the thread changed around it).
//!
//! Only a post's words fold: its text blocks, counted together. Its other blocks (a decision, files, a chart) show as
//! they are, as the Mac app draws a decision card outside the folded words.

use std::collections::HashSet;

use gpui::{App, Global};
use next_board::Post;
use next_board::pb::__buffa::oneof::block::Family;

/// the lines a folded post shows
pub const FOLD_LINES: usize = 8;
/// the letters a line holds, roughly (the Mac's PostShape.charsPerLine)
pub const CHARS_PER_LINE: usize = 90;

/// The lines some text takes, counting wrapped lines roughly: each line of it at least one.
pub fn lines(text: &str) -> usize {
    text.split('\n').map(|l| l.chars().count().div_ceil(CHARS_PER_LINE).max(1)).sum()
}

/// The lines a post's words take: its text blocks, one after another.
pub fn text_lines(post: &Post) -> usize {
    post.blocks
        .iter()
        .filter_map(|b| match &b.family {
            Some(Family::Text(t)) => Some(lines(&t.markdown)),
            _ => None,
        })
        .sum()
}

/// Long enough to fold: more than a couple of lines past the fold.
pub fn is_long(post: &Post) -> bool {
    text_lines(post) > FOLD_LINES + 2
}

/// The first `most` lines of `text` (wrapped lines counted as `lines` counts them), and how many it used. A line
/// that runs past the fold is cut at the letters that fit, with "…"; all of it fitting gives the text as it is.
pub fn cut(text: &str, most: usize) -> (String, usize) {
    use next_board::post_copy::{table_head, table_row};
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::new();
    let mut used = 0;
    // in a table: its lines so far (1 its header, 2 its delimiter row, 3 its first row…), and whether it began above
    // the fold
    let (mut table, mut began) = (0, false);
    for (i, line) in lines.iter().enumerate() {
        table = if table == 1 {
            2
        } else if table >= 2 && table_row(line, 1).is_some() {
            table + 1
        } else if lines.get(i + 1).is_some_and(|n| table_head(line, n).is_some()) {
            began = used < most;
            1
        } else {
            0
        };
        let n = line.chars().count().div_ceil(CHARS_PER_LINE).max(1);
        // a table at the fold shows its header and first row, and only whole rows (PostShape.shown: max(1, left - 2))
        let first = began && (1..=3).contains(&table);
        if used >= most && !first {
            return (out.trim_end().to_string(), used);
        }
        if table > 3 && used + n > most {
            return (out.trim_end().to_string(), most);
        }
        if i > 0 {
            out.push('\n');
        }
        if used + n <= most || table > 0 {
            out.push_str(line);
            used = (used + n).min(most);
        } else {
            out.extend(line.chars().take((most - used) * CHARS_PER_LINE));
            // "…" on the last letter shown: after a space it is a word of its own, alone on a line when the line is full
            out.truncate(out.trim_end().len());
            out.push('…');
            return (out, most);
        }
    }
    (out, used)
}

/// The long posts opened with Show more, by id, while the app runs: every view of a post shows it open.
#[derive(Default)]
pub struct OpenPosts(HashSet<String>);

impl Global for OpenPosts {}

impl OpenPosts {
    pub fn is_open(&self, post: &str) -> bool {
        self.0.contains(post)
    }

    pub fn toggle(&mut self, post: &str) {
        if !self.0.remove(post) {
            self.0.insert(post.to_string());
        }
    }
}

/// whether Show more has opened this post
pub fn is_open(cx: &App, post: &str) -> bool {
    cx.try_global::<OpenPosts>().is_some_and(|o| o.is_open(post))
}

/// Show more, or Show less: every view of the post is told (they observe `OpenPosts`).
pub fn toggle(cx: &mut App, post: &str) {
    cx.default_global::<OpenPosts>().toggle(post);
}

/// The block a long post's Show more (or, open, Show less) goes under: folded, the text block its words are cut in
/// (where the fold's lines run out); open, its last text block. None when it has no words.
pub fn anchor(post: &Post, folded: bool) -> Option<usize> {
    let texts = post.blocks.iter().enumerate().filter_map(|(i, b)| match &b.family {
        Some(Family::Text(t)) => Some((i, t.markdown.as_str())),
        _ => None,
    });
    if !folded {
        return texts.last().map(|(i, _)| i);
    }
    let mut left = FOLD_LINES;
    let mut last = None;
    for (i, words) in texts {
        last = Some(i);
        let (_, used) = cut(words, left);
        left -= used;
        if left == 0 {
            break;
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(texts: &[&str]) -> Post {
        let blocks: Vec<serde_json::Value> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| serde_json::json!({"id": format!("b{i}"), "text": {"markdown": t}}))
            .collect();
        serde_json::from_value(serde_json::json!({"id": "post_1", "blocks": blocks})).unwrap()
    }

    /// VEL-204 (James, thread 1018 [80701]): Show more goes under the words it opens, not under a decision or a chart
    /// after them: folded, the text block its words are cut in; open, the last text block.
    #[test]
    fn show_more_goes_under_the_words_it_opens() {
        let lines_of = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let ask = serde_json::json!({"id": "ask", "ask": {"choice": {"options": ["A", "B"]}}});
        let with = |blocks: Vec<serde_json::Value>| -> Post { serde_json::from_value(serde_json::json!({"id": "post_1", "blocks": blocks})).unwrap() };
        let text = |id: &str, t: String| serde_json::json!({"id": id, "text": {"markdown": t}});
        // words, then a decision: under the words, folded or open
        let p = with(vec![text("a", lines_of(14)), ask.clone()]);
        assert_eq!((anchor(&p, true), anchor(&p, false)), (Some(0), Some(0)));
        // words cut in a second text block, a decision after: under that block
        let p = with(vec![text("a", lines_of(3)), text("b", lines_of(9)), ask.clone()]);
        assert_eq!((anchor(&p, true), anchor(&p, false)), (Some(1), Some(1)));
        // words, a decision, more words the fold reaches: under the words it's cut in, the last
        let p = with(vec![text("a", lines_of(3)), ask, text("c", lines_of(9))]);
        assert_eq!((anchor(&p, true), anchor(&p, false)), (Some(2), Some(2)));
        // no words: nothing to go under
        assert_eq!(anchor(&with(vec![]), true), None);
    }

    #[test]
    fn lines_count_wrapped_ones_and_blank_ones() {
        assert_eq!(lines("one"), 1);
        assert_eq!(lines("one\n\ntwo"), 3, "a blank line is a line");
        assert_eq!(lines(&"x".repeat(91)), 2, "91 letters wrap once");
        assert_eq!(lines(&"x".repeat(180)), 2);
        assert_eq!(lines(""), 1);
    }

    #[test]
    fn a_post_is_long_past_ten_lines_of_words() {
        let ten = vec!["a line"; 10].join("\n");
        let eleven = vec!["a line"; 11].join("\n");
        assert!(!is_long(&post(&[&ten])), "ten lines: shown whole");
        assert!(is_long(&post(&[&eleven])), "eleven: folded");
        assert!(is_long(&post(&["one\ntwo\nthree\nfour\nfive\nsix", "seven\neight\nnine\nten\neleven"])), "its text blocks count together");
    }

    #[test]
    fn cut_keeps_the_first_lines() {
        let text = (1..=12).map(|i| format!("Step {i}")).collect::<Vec<_>>().join("\n");
        let (shown, used) = cut(&text, FOLD_LINES);
        assert_eq!(used, 8);
        assert!(shown.ends_with("Step 8") && !shown.contains("Step 9"), "{shown}");
        assert_eq!(cut("short\ntext", 8), ("short\ntext".to_string(), 2), "all of it fits: as it is");
    }

    #[test]
    fn cut_ends_a_long_line_at_the_fold() {
        let long = "y".repeat(400);
        let (shown, used) = cut(&format!("a\n{long}"), 3);
        assert_eq!(used, 3);
        assert_eq!(shown, format!("a\n{}…", "y".repeat(2 * CHARS_PER_LINE)), "two lines' letters of it, then …");
    }

    #[test]
    fn cut_puts_the_ellipsis_on_the_last_word() {
        // 18 "word "s fill the line and end on a space: the "…" goes on the last word, not after the space
        let (shown, _) = cut(&format!("a\n{}", "word ".repeat(40)), 2);
        assert!(shown.ends_with(" word…"), "{shown:?}");
    }

    #[test]
    fn cut_drops_blank_lines_at_the_fold() {
        let (shown, _) = cut("one\n\n\n\nfive", 3);
        assert_eq!(shown, "one");
    }

    /// VEL-122: a table at the fold shows its header and first row, only whole rows, and nothing under it (the Mac's
    /// PostShape.shown); one starting below the fold isn't shown.
    #[test]
    fn a_table_at_the_fold_keeps_its_header_and_a_row() {
        let table = "| Check | Result |\n|---|---|\n| one | 1 |\n| two | 2 |\n| three | 3 |";
        let text = format!("a\nb\nc\nd\ne\nf\n{table}\nafter");
        assert_eq!(cut(&text, 8), ("a\nb\nc\nd\ne\nf\n| Check | Result |\n|---|---|\n| one | 1 |".to_string(), 8), "two lines left: a row, no less");
        assert_eq!(cut(&text, 10).0, "a\nb\nc\nd\ne\nf\n| Check | Result |\n|---|---|\n| one | 1 |\n| two | 2 |", "whole rows to the fold");
        assert_eq!(cut(&format!("{table}\nafter"), 20).0, format!("{table}\nafter"), "it fits: as it is");
        assert_eq!(cut(&format!("1\n2\n3\n4\n5\n6\n7\n8\n{table}"), 8).0, "1\n2\n3\n4\n5\n6\n7\n8", "below the fold: not shown");
    }

    #[test]
    fn open_posts_toggle() {
        let mut o = OpenPosts::default();
        assert!(!o.is_open("post_1"));
        o.toggle("post_1");
        assert!(o.is_open("post_1") && !o.is_open("post_2"));
        o.toggle("post_1");
        assert!(!o.is_open("post_1"));
    }
}
