//! The thread's icons by their SF Symbol names, as the Swift app names them, each a stand-in glyph until
//! `next_theme::icon` draws the symbol itself. Every icon in a post goes through here, so the switch is one place.

/// A stand-in for the SF Symbol `symbol`: text in the post's own face, never an emoji.
pub fn glyph(symbol: &str) -> &'static str {
    match symbol {
        "pin.fill" => "•",
        "arrowshape.turn.up.left" => "↩",
        "chevron.right" => "›",
        "chevron.down" => "⌄",
        "checkmark.circle.fill" => "✓",
        "exclamationmark.triangle.fill" => "!",
        "moon.zzz.fill" => "☾",
        "hourglass" => "⧗",
        "person.badge.clock" => "◷",
        "bubble.left.and.bubble.right" => "❞",
        "bell" | "bell.fill" => "◔",
        "rectangle.portrait.and.arrow.right" => "↗",
        "xmark" => "✕",
        "doc.on.doc" => "⧉",
        "ellipsis" => "⋯",
        _ => "·",
    }
}
