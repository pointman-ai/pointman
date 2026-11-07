//! The rule for every search field in Next: Esc never throws away typed text it didn't clear itself, and it always
//! gives the keys back to the screen. A search field's first Esc clears it and the field keeps the keys; Esc on an
//! empty field gives them back.

use gpui::{AnyView, Context, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div, prelude::*};
use next_ui::a11y::{self, Screen};
use next_ui::accesskit::NodeId;

struct Host(AnyView);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// The search node's text, as the accessibility tree has it.
fn text(cx: &mut VisualTestContext, window: gpui::WindowId, id: u64) -> String {
    cx.update(|_, cx| {
        a11y::nodes(cx, window).into_iter().find(|(n, _)| n.0 == id).and_then(|(_, n)| n.value().map(str::to_string)).unwrap_or_default()
    })
}

fn focused(cx: &mut VisualTestContext) -> NodeId {
    cx.update(|window, cx| {
        window.draw(cx).clear();
        a11y::focused(cx, window)
    })
}

fn check<V: Screen + Render>(
    cx: &mut TestAppContext,
    name: &str,
    search: u64,
    make: impl FnOnce(&mut Window, &mut gpui::App) -> Entity<V>,
    // how the screen is put into its search, besides giving the input the keys (a screen that tracks it)
    enter: impl FnOnce(&Entity<V>, &mut Window, &mut gpui::App),
) {
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let (host, cx) = cx.add_window_view(|window, cx| {
        a11y::attach_untethered(window, cx, name);
        Host(make(window, cx).into())
    });
    let view = host.read_with(cx, |h, _| h.0.clone().downcast::<V>().ok().expect("the view"));
    cx.update(|_, cx| a11y::add_screen(cx, &view));
    let window = cx.update(|window, _| window.window_handle().window_id());
    let input = cx.read_entity(&view, |v, cx| v.focus_handles(cx).into_iter().find(|(n, _)| n.0 == search).expect("the search input").1);

    cx.update(|window, cx| {
        enter(&view, window, cx);
        window.focus(&input);
    });
    cx.simulate_input("rel");
    cx.run_until_parked();
    assert_eq!(focused(cx), NodeId(search), "{name}: typing is in the search");
    assert_eq!(text(cx, window, search), "rel", "{name}: what was typed");

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(cx, window, search), "", "{name}: the first Esc clears the search");
    assert_eq!(focused(cx), NodeId(search), "{name}: and the search keeps the keys");

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear());
    assert_ne!(focused(cx), NodeId(search), "{name}: Esc on an empty search gives the keys back");
}

#[gpui::test]
fn the_navigators_search(cx: &mut TestAppContext) {
    check(cx, "navigator", 160_001, |_, cx| next_trace::view(next_board::fixture(), cx), |_, _, _| {});
}

#[gpui::test]
fn a_traces_filter(cx: &mut TestAppContext) {
    check(cx, "trace", 161_001, |_, cx| next_trace::trace_view(next_board::fixture(), "thr_28818", cx), |_, _, _| {});
}

#[gpui::test]
fn the_workflows_search(cx: &mut TestAppContext) {
    check(cx, "workflows", 170_002, |_, cx| next_workflows::view(next_board::fixture(), cx), |v, window, cx| {
        v.update(cx, |v, cx| v.run("workflows.search", window, cx));
    });
}

#[gpui::test]
fn the_settings_search(cx: &mut TestAppContext) {
    check(cx, "settings", 150_001, |_, cx| next_settings::view(next_board::fixture(), cx), |v, window, cx| {
        v.update(cx, |v, cx| v.focus_search(window, cx));
    });
}
