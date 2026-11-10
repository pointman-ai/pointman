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
    let mut out = String::new();
    let mut used = 0;
    for (i, line) in text.split('\n').enumerate() {
        if used >= most {
            return (out.trim_end().to_string(), used);
        }
        if i > 0 {
            out.push('\n');
        }
        let n = line.chars().count().div_ceil(CHARS_PER_LINE).max(1);
        if used + n <= most {
            out.push_str(line);
            used += n;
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
