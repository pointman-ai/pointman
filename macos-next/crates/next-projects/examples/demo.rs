//! The project screens alone in a window with fixtures: `cargo run -p next-projects --example demo`.
//! `POINTMAN_NEXT_TODAY=2026-11-07` pins the day the Gantt counts from; `POINTMAN_NEXT_PROJECT=VEL` opens a project,
//! `POINTMAN_NEXT_TAB=timeline|schedule` its tab.
fn main() {
    next_ui::demo::run("Pointman Next: projects", |_window, cx| {
        let view = next_projects::view(next_board::fixture(), cx);
        if let Ok(key) = std::env::var("POINTMAN_NEXT_PROJECT") {
            let tab = std::env::var("POINTMAN_NEXT_TAB").unwrap_or_default();
            view.update(cx, |v, cx| {
                v.open_project(&key, cx);
                match tab.as_str() {
                    "timeline" => v.set_tab(next_projects::Tab::Timeline, cx),
                    "schedule" => v.set_tab(next_projects::Tab::Schedule, cx),
                    _ => {}
                }
            });
        }
        next_ui::a11y::add_screen(cx, &view);
        view.into()
    });
}
