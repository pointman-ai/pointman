import GhosttyTerminal
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// Ghostty draws the apps' terminals (channel 4841 [6993]; ghostty's spike [6957]): libghostty-spm's surface and
// views, with Ghostty's renderer, its fonts (JetBrains Mono, the Nerd symbols built in), selection, scrollback
// and keys. No process runs here: the node's bytes go in through an InMemoryTerminalSession, and what the
// terminal writes back (keys, pastes, its answers to the program's queries) goes to the session to seal and
// send. Shared with the Mac; the views are each app's (TerminalPane, TerminalSheet).

/// What every terminal shares: one Ghostty app and its config, the look on top (the theme's colours, the
/// opacity). Each terminal's surface has its own font size.
@MainActor
enum TerminalEngine {
    /// The terminal's font, in Ghostty's points: it takes them at 96 dpi on iOS and 72 on the Mac, so the
    /// phone's 10 comes out as the Mac's 13 does.
    #if os(macOS)
    static let fontSize: Float = 13
    #else
    static let fontSize: Float = 10
    #endif

    static let controller = TerminalController(configuration: base, theme: TerminalTheme())

    /// Under the look: the grid fills the view (the inset is ours), ⌥ is Meta as it was, and nothing asks
    /// before closing (the session says when it's closed).
    static var base: TerminalConfiguration {
        TerminalConfiguration { c in
            c.withFontSize(fontSize)
            c.withCursorStyle(.block)
            c.withWindowPaddingX(0)
            c.withWindowPaddingY(0)
            c.withCustom("window-padding-balance", "false")
            c.withCustom("macos-option-as-alt", "true")
            c.withCustom("confirm-close-surface", "false")
        }
    }

    /// The look on every terminal, as it changes (your settings, the theme, the colour scheme).
    static func apply(_ look: TerminalLook) {
        guard look != applied else { return }
        applied = look
        let colours = look.ghostty
        controller.setTheme(TerminalTheme(light: colours, dark: colours))
    }

    /// Whether the sky shows through the terminals. libghostty-spm marks Ghostty's layer opaque, which
    /// draws a see-through background over black instead: each view unmarks it while this is so.
    static var seeThrough: Bool { applied?.seeThrough ?? false }

    private static var applied: TerminalLook?
}

extension TerminalLook {
    /// today's dark terminal, for a theme with no [terminal] of its own (MB-380)
    static let standardBackground = "#0e1015"
    static let standardForeground = "#e6e6e6"

    /// As Ghostty's config takes it. A theme's 16 only when it gives some (Ghostty's own otherwise), and the
    /// background at the opacity, the sky showing through.
    var ghostty: TerminalConfiguration {
        TerminalConfiguration { c in
            c.withBackground(palette?.background.ghosttyHex ?? Self.standardBackground)
            c.withForeground(palette?.foreground.ghosttyHex ?? Self.standardForeground)
            c.withCursorColor(palette?.cursor.ghosttyHex ?? ThemeColor.hex(Tone.working))
            if let p = palette { c.withSelectionBackground(p.selection.ghosttyHex(over: p.background)) }
            for (i, colour) in (palette?.palette ?? []).prefix(16).enumerated() { c.withPalette(i, color: colour.ghosttyHex) }
            c.withBackgroundOpacity(opacity)
        }
    }
}

extension ThemeColor {
    /// As Ghostty's config takes a colour.
    var ghosttyHex: String {
        if case .rgba(let r, let g, let b, _) = spec { return String(format: "#%02x%02x%02x", r, g, b) }
        return Self.hex(color)
    }

    /// A see-through colour (a theme's selection, "#FF2E9740") as it comes out over another: Ghostty's
    /// config takes no alpha.
    func ghosttyHex(over below: ThemeColor) -> String {
        guard case .rgba(let r, let g, let b, let a) = spec, a < 255, case .rgba(let br, let bg, let bb, _) = below.spec else {
            return ghosttyHex
        }
        let k = Double(a) / 255
        func mix(_ x: UInt8, _ y: UInt8) -> Int { Int((Double(x) * k + Double(y) * (1 - k)).rounded()) }
        return String(format: "#%02x%02x%02x", mix(r, br), mix(g, bg), mix(b, bb))
    }

    /// Any colour as "#rrggbb", in sRGB.
    static func hex(_ color: Color) -> String {
        #if os(macOS)
        let c = NSColor(color).usingColorSpace(.sRGB) ?? .black
        let (r, g, b) = (c.redComponent, c.greenComponent, c.blueComponent)
        #else
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        UIColor(color).getRed(&r, green: &g, blue: &b, alpha: &a)
        #endif
        func v(_ x: CGFloat) -> Int { Int((max(0, min(1, x)) * 255).rounded()) }
        return String(format: "#%02x%02x%02x", v(r), v(g), v(b))
    }
}

/// One terminal's bytes through Ghostty: the node's in (the session's `output`), and what the terminal
/// writes out, and its size, to the session, in order, on the main actor (Ghostty calls on its IO channel).
/// The size comes from there, once Ghostty has reflowed to it: told it sooner, a full-screen program
/// repaints for a grid that isn't there yet (libghostty-spm, TerminalSurfaceCoordinator).
@MainActor @Observable
final class TerminalBytes {
    /// one cell, in points, as the surface last measured it at `cellFont`
    private(set) var cell: CGSize = .zero
    private(set) var cellFont: Float = TerminalEngine.fontSize
    /// one cell at the terminal's own font (TerminalEngine.fontSize), as measured there: what a session's pane fits its
    /// font by (`fitCell`). Scaled from the cell at another font, the fit moved with the font it had picked, and two
    /// sizes took turns for ever with the main thread busy (termfix, channel 1018 [10195])
    private(set) var ownCell: CGSize?

    @ObservationIgnored let memory: InMemoryTerminalSession

    init(_ session: TerminalSession) {
        let to = SessionRef(session)
        memory = InMemoryTerminalSession(
            write: { data in DispatchQueue.main.async { MainActor.assumeIsolated { to.session?.send(data) } } },
            resize: { grid in
                let cols = Int(grid.columns), rows = Int(grid.rows)
                DispatchQueue.main.async { MainActor.assumeIsolated { to.session?.resized(cols: cols, rows: rows) } }
            })
        session.output = { [memory] data in memory.receive(data) }
    }

    /// The surface's cell, for a pane's layout, from its grid report (in pixels at `scale`) at a font size.
    func measured(_ grid: TerminalGridMetrics, scale: CGFloat, font: Float) {
        guard grid.cellWidthPixels > 0, grid.cellHeightPixels > 0, scale > 0 else { return }
        let measured = CGSize(width: CGFloat(grid.cellWidthPixels) / scale, height: CGFloat(grid.cellHeightPixels) / scale)
        if measured != cell { cell = measured }
        if font != cellFont { cellFont = font }
        if font == TerminalEngine.fontSize, measured != ownCell { ownCell = measured }
    }

    /// One cell at the terminal's own font, for fitting a font to a space: as measured there, or as JetBrains Mono's
    /// em says before then. Never from the font the surface has now, so a fit doesn't move with the font it picks.
    var fitCell: CGSize { ownCell ?? Self.estimate(at: TerminalEngine.fontSize) }

    /// One cell at a font size: as measured there, or scaled from what was (JetBrains Mono's 0.6 by 1.32 em
    /// before any, in Ghostty's points: 96 dpi on iOS).
    func cell(at size: Float) -> CGSize {
        guard cell.width > 0 else { return Self.estimate(at: size) }
        if size == cellFont { return cell }
        let k = CGFloat(size / cellFont)
        return CGSize(width: cell.width * k, height: cell.height * k)
    }

    /// JetBrains Mono's cell, 0.6 by 1.32 em, in Ghostty's points (96 dpi on iOS)
    nonisolated static func estimate(at size: Float) -> CGSize {
        #if os(macOS)
        let em = CGFloat(size)
        #else
        let em = CGFloat(size) * 4 / 3
        #endif
        return CGSize(width: 0.6 * em, height: 1.32 * em)
    }

    /// the session, for Ghostty's writing channel to reach on the main actor
    private final class SessionRef: @unchecked Sendable {
        weak var session: TerminalSession?
        init(_ session: TerminalSession) { self.session = session }
    }
}

extension TermKey {
    /// The key Ghostty sends for it: the arrows as the program asked (ESC O A in vim and less).
    var ghostty: TerminalKey {
        switch self {
        case .esc: .escape
        case .tab: .tab
        case .up: .arrowUp
        case .down: .arrowDown
        case .left: .arrowLeft
        case .right: .arrowRight
        }
    }
}
