//! A post as the thread view draws it (the spike's rows: author and time, then each block).

use std::path::PathBuf;

use next_board::pb::__buffa::oneof::block::Family as F;
use next_board::{Post, fixture_image, when};

pub enum Part {
    Text(String),
    Image(PathBuf),
    Chip(&'static str),
}

pub struct Row {
    pub author: String,
    pub when: String,
    pub parts: Vec<Part>,
}

impl Row {
    /// a post's place in the count, with nothing drawn from it (the posts view draws the posts themselves)
    pub fn blank() -> Row {
        Row { author: String::new(), when: String::new(), parts: vec![] }
    }

    pub fn of(p: &Post) -> Row {
        let mut parts = vec![];
        for b in &p.blocks {
            match &b.family {
                Some(F::Text(t)) => parts.push(Part::Text(t.markdown.clone())),
                Some(F::Files(f)) => {
                    for x in &f.files {
                        if let Some(file) = x.file.as_option() {
                            parts.push(Part::Image(fixture_image(&file.id)));
                        }
                    }
                }
                Some(F::Spawn(_)) => parts.push(Part::Chip("spawn")),
                Some(F::Chart(_)) => parts.push(Part::Chip("chart")),
                Some(F::Ask(_)) => parts.push(Part::Chip("ask")),
                Some(_) => parts.push(Part::Chip("block")),
                None => {}
            }
        }
        Row {
            author: p.author.as_option().map(|a| a.name.clone()).unwrap_or_default(),
            when: p.created_at.as_option().map(|t| when(t.seconds)).unwrap_or_default(),
            parts,
        }
    }

    /// what the accessibility tree says of it
    pub fn label(&self) -> String {
        let text = self
            .parts
            .iter()
            .map(|p| match p {
                Part::Text(t) => t.clone(),
                Part::Image(_) => "[image]".into(),
                Part::Chip(k) => format!("[{k}]"),
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!("@{} {}: {}", self.author, self.when, text)
    }
}
