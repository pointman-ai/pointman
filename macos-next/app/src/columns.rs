//! The sidebar and the middle column as views of their own (VEL-56 round 5). Root drew them again on every frame it
//! was dirty (a hover, a key in the reply box, a channel switch): that was the 6.8 ms floor. Each is a cached view now,
//! drawn again only when its `sig` (what it shows, hashed by Root each frame) changes or its own list scrolls.

use gpui::{AnyElement, Context, Entity, IntoElement, Render, WeakEntity, Window, div};

use crate::root::Root;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Side,
    Middle,
}

pub struct Column {
    root: WeakEntity<Root>,
    which: Which,
    sig: u64,
}

impl Column {
    pub fn new(root: WeakEntity<Root>, which: Which) -> Column {
        Column { root, which, sig: 0 }
    }

    /// Tells the column what Root would show it now. Returns whether that changed: then the column is drawn fresh this
    /// frame (a cached view is only marked dirty for the next frame by a notify), and cached again once it holds still.
    pub fn show(this: &Entity<Column>, sig: u64, cx: &mut gpui::App) -> bool {
        this.update(cx, |c, _| std::mem::replace(&mut c.sig, sig) != sig)
    }
}

impl Render for Column {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count(match self.which {
            Which::Side => "Column: sidebar rebuilt",
            Which::Middle => "Column: middle rebuilt",
        });
        let which = self.which;
        match self.root.upgrade() {
            Some(root) => root.update(cx, |r, cx| -> AnyElement {
                match which {
                    Which::Side => r.sidebar_element(cx),
                    Which::Middle => r.middle_element(cx),
                }
            }),
            None => div().into_any_element(),
        }
    }
}
