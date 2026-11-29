//! A control's help tag, as SwiftUI's `.help` and AppKit's toolTip: its words in a small box by the pointer, while it
//! rests there. One look for every help tag in the app.

use gpui::{AnyView, App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div};
use next_theme::palette;
use next_theme::tokens::{Radius, Space, TypeStyle, Typed, pt};

/// A help tag's box
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx).clone();
        div()
            .relative()
            // a file's Mac view under it (a help tag of a file panel's bar drops over its video) comes off while it
            // shows (VEL-147)
            .child(crate::cover())
            .px(pt(Space::XS + 2.))
            .py(pt(2.))
            .rounded(pt(Radius::CHIP))
            .bg(p.surface)
            .border_1()
            .border_color(p.edge)
            .shadow_sm()
            .typed(TypeStyle::Caption, &p)
            .text_color(p.text)
            .child(self.0.clone())
    }
}

/// A help tag saying `text`, for an element's `.tooltip(…)`: `div().id("back").tooltip(next_ui::tip("Back"))`
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    /// A help tag is a view saying its words
    #[gpui::test]
    fn a_help_tag_says_its_words(cx: &mut TestAppContext) {
        let window = cx.add_empty_window();
        let said = window.update(|window, cx| {
            let view = tip("Panel 2: Planning")(window, cx);
            view.downcast::<Tip>().expect("a help tag").read(cx).0.clone()
        });
        assert_eq!(said, "Panel 2: Planning");
    }
}
