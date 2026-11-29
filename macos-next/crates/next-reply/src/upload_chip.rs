//! A chip's file going up (VEL-84), drawn as the Mac's PendingChip draws it (MessageViews.swift:1773): while it goes, a
//! dark veil over the tile with how far ("42%") and a bar under it in place of Swift's ring (Next has no ring yet); before
//! any byte has gone, the veil with "…"; one that didn't go up, a red veil with a warning sign. Done, the tile as it is.

use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, prelude::*, px};
use next_board::{Attachment, Source, UploadState};
use next_theme::Palette;
use next_theme::tokens::{Radius, TypeStyle, pt};
use next_ui::{Rects, track};

use crate::icons;

/// what a chip's veil and words say, by its upload's state
#[derive(Clone, Debug, PartialEq)]
pub enum Veil {
    None,
    /// nothing sent yet
    Preparing,
    /// how far, in whole percent
    Going(u32),
    /// every byte up, core making the file of them
    Finishing,
    Failed,
}

pub fn veil(state: Option<&UploadState>) -> Veil {
    match state {
        Some(UploadState::Preparing) => Veil::Preparing,
        Some(s @ UploadState::Going { .. }) if s.finishing() => Veil::Finishing,
        Some(s @ UploadState::Going { .. }) => Veil::Going(s.percent()),
        Some(UploadState::Failed(_)) => Veil::Failed,
        Some(UploadState::Done { .. }) | None => Veil::None,
    }
}

/// The chip's VoiceOver label: its name and size, and how its upload's going as Swift says it ("…, 42 percent
/// uploaded").
pub fn label(name: &str, size: &str, state: Option<&UploadState>) -> String {
    match (veil(state), state) {
        (Veil::Going(n), _) => format!("{name}, {size}, {n} percent uploaded"),
        (Veil::Preparing, _) => format!("{name}, {size}, getting ready to upload"),
        (Veil::Finishing, _) => format!("{name}, {size}, finishing its upload"),
        (Veil::Failed, Some(UploadState::Failed(why))) => format!("{name}, {size}, didn't upload: {why}"),
        _ => format!("{name}, {size}"),
    }
}

/// What the box says when Return is pressed while its files go up: it sends by itself once they're up.
pub fn sending_once(going: &[&str]) -> String {
    match going {
        [one] => format!("Sending once {one} is up"),
        many => format!("Sending once {} files are up", many.len()),
    }
}

/// The veil over a 52 pt tile, or None when there's nothing to draw.
/// One file on its way, as the Mac's PendingChip draws it (MessageViews.swift:1773): a 52 pt tile with its picture (a
/// picture on disk, else `preview`, a pasted one's), or its kind's symbol on the surface with its edge, r8; how its
/// upload's going over it; the remove button over its top-right corner, which calls `remove`. Its rects go to `rects`
/// at `nodes`: the chip's, then its ×'s. The reply box's and New Thread's (dd-files, VEL-102).
#[allow(clippy::too_many_arguments)]
pub fn chip(
    id: (&'static str, usize),
    file: &Attachment,
    preview: Option<gpui::ImageSource>,
    up: Option<&UploadState>,
    p: &Palette,
    rects: &Rects,
    nodes: (u64, u64),
    remove: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let picture: Option<gpui::ImageSource> = match &file.source {
        Source::Path(path) if file.mime.starts_with("image/") => Some(path.clone().into()),
        _ => preview,
    };
    let tile = div().size(pt(52.)).rounded(pt(Radius::CONTROL)).overflow_hidden();
    let tile = match picture {
        // the picture clipped to the chip's own radius, as the veil over it is (loupe, VEL-84)
        Some(src) => tile.child(gpui::img(src).size_full().object_fit(gpui::ObjectFit::Cover).rounded(pt(Radius::CONTROL))),
        // the surface with its edge: a faint fill alone was #111 on black in the dark theme
        None => tile
            .flex()
            .items_center()
            .justify_center()
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .child(icons::symbol(crate::kind_symbol(&file.mime), TypeStyle::Body.size(), p.dim)),
    };
    div()
        .id(id)
        .relative()
        .flex_none()
        .pt(pt(9.))
        .pr(pt(9.))
        .child(track(rects, nodes.0))
        .child(div().relative().child(tile).children(overlay(up)))
        .child(
            div()
                .id("chip-remove")
                .absolute()
                .top_0()
                .right_0()
                .size(pt(18.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(gpui::Rgba { r: 0., g: 0., b: 0., a: 0.6 })
                // a ring, so the circle shows on a dark chip too
                .border_1()
                .border_color(gpui::Rgba { r: 1., g: 1., b: 1., a: 0.85 })
                .text_color(gpui::white())
                .cursor_pointer()
                .child(track(rects, nodes.1))
                .child(icons::weighted("xmark", 8., FontWeight::BOLD, gpui::white().into()))
                .on_click(remove),
        )
}

pub fn overlay(state: Option<&UploadState>) -> Option<AnyElement> {
    let v = veil(state);
    if v == Veil::None {
        return None;
    }
    let white = gpui::white();
    let base = div().absolute().top_0().left_0().size(pt(52.)).rounded(pt(Radius::CONTROL)).flex().flex_col().items_center().justify_center();
    let caption = TypeStyle::Caption2.size();
    Some(match v {
        Veil::Failed => base
            .bg(gpui::Rgba { r: 1., g: 0.23, b: 0.19, a: 0.5 })
            .child(icons::symbol("exclamationmark.triangle.fill", TypeStyle::Body.size(), white.into()))
            .into_any_element(),
        Veil::Preparing => base
            .bg(gpui::Rgba { r: 0., g: 0., b: 0., a: 0.4 })
            .child(div().text_size(pt(caption)).font_weight(FontWeight::BOLD).text_color(white).child("…"))
            .into_any_element(),
        Veil::Finishing => base
            .bg(gpui::Rgba { r: 0., g: 0., b: 0., a: 0.4 })
            .child(div().text_size(pt(caption)).font_weight(FontWeight::BOLD).text_color(white).child("Finishing"))
            .into_any_element(),
        Veil::Going(n) => base
            .bg(gpui::Rgba { r: 0., g: 0., b: 0., a: 0.4 })
            .gap(pt(3.))
            .child(div().text_size(pt(caption)).font_weight(FontWeight::BOLD).text_color(white).child(format!("{n}%")))
            .child(
                div()
                    .w(pt(32.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(gpui::Rgba { r: 1., g: 1., b: 1., a: 0.3 })
                    .child(div().h_full().rounded_full().bg(white).w(pt(32. * n as f32 / 100.))),
            )
            .into_any_element(),
        Veil::None => return None,
    })
}

/// how often the chips are drawn again while files go up
const TICK: std::time::Duration = std::time::Duration::from_millis(200);

impl crate::ReplyBox {
    /// This place's files' uploads, in their order; none unless every one has its own (a board that takes files at
    /// send starts none).
    pub(crate) fn tickets(&self) -> Vec<u64> {
        let files = self.files();
        let tickets: Vec<u64> = files.iter().map_while(|p| p.ticket).collect();
        if tickets.len() == files.len() { tickets } else { vec![] }
    }

    /// Why the reply can't go yet, and whether waiting will do it (still going up) rather than not (one didn't go up).
    pub(crate) fn upload_wait(&self, tickets: &[u64]) -> Option<(String, bool)> {
        if tickets.is_empty() {
            return None;
        }
        let board = self.board.borrow();
        let states: Vec<(String, Option<UploadState>)> =
            self.files().iter().zip(tickets).map(|(p, t)| (p.file.name.clone(), board.upload_state(*t))).collect();
        drop(board);
        let why = next_board::uploads::waiting(&states)?;
        if states.iter().any(|(_, s)| matches!(s, Some(UploadState::Failed(_)))) {
            return Some((why, false));
        }
        let going: Vec<&str> = states.iter().filter(|(_, s)| s.as_ref().is_some_and(UploadState::going)).map(|(n, _)| n.as_str()).collect();
        Some((sending_once(&going), true))
    }

    /// Draws the chips again while any file is going up, and sends a reply that waited for them once they're up.
    pub(crate) fn watch_uploads(&mut self, cx: &mut gpui::Context<Self>) {
        if self.watching {
            return;
        }
        self.watching = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let going = this.update(cx, |v, cx| v.uploads_moved(cx));
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// One tick: true while any file here is still going up.
    pub(crate) fn uploads_moved(&mut self, cx: &mut gpui::Context<Self>) -> bool {
        let board = self.board.borrow();
        let going = self.files.values().flatten().filter_map(|p| p.ticket).any(|t| board.upload_state(t).is_some_and(|s| s.going()));
        drop(board);
        if let Some(place) = self.send_when_up.clone() {
            if place != self.target.place() {
                // you went elsewhere: the reply stays where it was, to send from there
                self.send_when_up = None;
            } else {
                match self.upload_wait(&self.tickets()) {
                    None => self.send(cx),
                    Some((why, false)) => {
                        self.send_when_up = None;
                        self.error = Some(why);
                    }
                    Some(_) => {}
                }
            }
        }
        if !going {
            self.watching = false;
        }
        cx.notify();
        going
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_says_how_its_file_is_going_up() {
        let going = UploadState::Going { sent: 42, of: 100 };
        assert_eq!(veil(Some(&going)), Veil::Going(42));
        assert_eq!(veil(Some(&UploadState::Preparing)), Veil::Preparing);
        let up = UploadState::Going { sent: 100, of: 100 };
        assert_eq!(veil(Some(&up)), Veil::Finishing, "every byte up: core's making the file");
        assert_eq!(label("clip.mov", "2 GB", Some(&up)), "clip.mov, 2 GB, finishing its upload");
        assert_eq!(veil(Some(&UploadState::Failed("x".into()))), Veil::Failed);
        assert_eq!(veil(Some(&UploadState::Done { file: "f".into(), version: "v".into() })), Veil::None);
        assert_eq!(veil(None), Veil::None, "a board that uploads at send: the tile as it is");
        assert_eq!(label("shot.png", "2 KB", Some(&going)), "shot.png, 2 KB, 42 percent uploaded");
        assert_eq!(label("shot.png", "2 KB", Some(&UploadState::Failed("core: 413 too big".into()))), "shot.png, 2 KB, didn't upload: core: 413 too big");
        assert_eq!(label("shot.png", "2 KB", None), "shot.png, 2 KB");
        assert_eq!(sending_once(&["shot.png"]), "Sending once shot.png is up");
        assert_eq!(sending_once(&["a", "b"]), "Sending once 2 files are up");
    }
}
