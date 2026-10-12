import SwiftUI

// Pointman's dots (brand v1: James, thread 7991 [8899]; route B, "Formation", README §1 and §5 of the
// brand system). The mark's five dots in a V are the whole system: the loader is the mark, and Today's
// rings and progress are dots too. The dots never move or grow; only light does. Colours and timings
// are in Tokens.swift (Brand, Light). Shared with the Mac.

/// One of the mark's five dots on its 32-unit grid (logo-geometry.json): where, how big, how lit, and
/// its rank in the V (0 the lead, 1 the pair, 2 the outer pair).
struct MarkDot {
    let x: CGFloat, y: CGFloat, r: CGFloat
    let light: Double
    let rank: Int

    static let full = [MarkDot(x: 16, y: 6.6, r: 3.8, light: 1, rank: 0),
                       MarkDot(x: 10.5, y: 16.126, r: 2.85, light: 0.8, rank: 1),
                       MarkDot(x: 21.5, y: 16.126, r: 2.85, light: 0.8, rank: 1),
                       MarkDot(x: 5, y: 25.652, r: 2.3, light: 0.5, rank: 2),
                       MarkDot(x: 27, y: 25.652, r: 2.3, light: 0.5, rank: 2)]
    /// mark-small, below 24 pt: the followers grow and brighten a step, so they still read
    static let small = [MarkDot(x: 16, y: 6.6, r: 3.9, light: 1, rank: 0),
                        MarkDot(x: 10.5, y: 16.126, r: 3.1, light: 0.88, rank: 1),
                        MarkDot(x: 21.5, y: 16.126, r: 3.1, light: 0.88, rank: 1),
                        MarkDot(x: 5, y: 25.652, r: 2.75, light: 0.68, rank: 2),
                        MarkDot(x: 27, y: 25.652, r: 2.75, light: 0.68, rank: 2)]

    /// both sets' bounds on the grid, so a mark keeps its size whichever it draws
    static let bounds = CGRect(x: 2.25, y: 2.7, width: 27.5, height: 25.702)
    /// room outside the bounds for the lead's glow
    static let glowRoom: CGFloat = 7.2

    static func dots(height: CGFloat) -> [MarkDot] { height < 24 ? small : full }
}

/// The mark as the loader, in place of a spinner: the lead lights, then a wave of light runs back along
/// the V, a rank every 160 ms, each glow coming in fast and fading slowly, every 1.6 s. Every loader on
/// screen keeps the same time. With Reduce Motion it's the mark lit and still. As tall as a spinner of
/// the control size, growing with the text size as one does, unless given a height; below 24 pt it's
/// mark-small.
struct MarkLoader: View {
    var height: CGFloat? = nil
    /// its own scheme where the ground isn't the theme's (on a photo or a terminal: `.dark`)
    var scheme: ColorScheme? = nil
    var label = "Loading"
    /// a moment of the loop to hold, in seconds (renders)
    var moment: Double? = nil
    @Environment(\.controlSize) private var controlSize
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// a spinner grows with the text size, so the mark does too (up to twice)
    @ScaledMetric(relativeTo: .body) private var grow: CGFloat = 1

    var body: some View {
        let h = height ?? Self.height(controlSize) * min(grow, 2)
        let mark = MarkLight(height: h, scheme: scheme ?? colorScheme)
        Group {
            if let moment {
                mark.canvas(at: moment)
            } else if reduceMotion {
                mark.canvas(at: nil)
            } else {
                TimelineView(.animation(minimumInterval: 1 / 30)) { mark.canvas(at: $0.date.timeIntervalSinceReferenceDate) }
            }
        }
        .frame(width: h * MarkDot.bounds.width / MarkDot.bounds.height, height: h)
        .accessibilityElement()
        .accessibilityLabel(label)
        .accessibilityAddTraits(.updatesFrequently)
    }

    /// about as tall as a spinner of that control size (the Mac's are bigger)
    static func height(_ size: ControlSize) -> CGFloat {
        #if os(macOS)
        switch size {
        case .mini: 10
        case .small: 16
        case .large, .extraLarge: 32
        default: 24
        }
        #else
        switch size {
        case .mini: 10
        case .small: 14
        case .large, .extraLarge: 32
        default: 20
        }
        #endif
    }
}

/// The mark's dots and their light at a moment, or lit and still (no time).
private struct MarkLight {
    let height: CGFloat
    let scheme: ColorScheme

    func canvas(at time: Double?) -> some View {
        let unit = height / MarkDot.bounds.height, room = MarkDot.glowRoom * unit
        let lead = Brand.lead(scheme), follower = Brand.follower(scheme)
        return Canvas { context, _ in
            for dot in MarkDot.dots(height: height) {
                let at = CGPoint(x: room + (dot.x - MarkDot.bounds.minX) * unit, y: room + (dot.y - MarkDot.bounds.minY) * unit)
                let r = dot.r * unit
                let wave = time.map { WaveLight(since: $0 - Double(dot.rank) * Light.waveStep) }
                if let glow = wave?.glow, glow > 0.01 {
                    DotPaint.glow(context, at: at, radius: r * (dot.rank == 0 ? 2.9 : 2.4), lead,
                                  stops: [0.75 * glow, 0.22 * glow])
                }
                DotPaint.dot(context, at: at, radius: r, dot.rank == 0 ? lead : follower.opacity(dot.light))
                if let flash = wave?.flash(lead: dot.rank == 0), flash > 0.01 {
                    // the followers flash in the lead's light; the lead itself flashes brighter by night
                    // (by day Ember is as bright as it gets)
                    if dot.rank > 0 {
                        DotPaint.dot(context, at: at, radius: r, lead.opacity(0.95 * flash))
                    } else if scheme == .dark {
                        DotPaint.dot(context, at: at, radius: r, Brand.flash.opacity(0.55 * flash))
                    }
                }
            }
        }
        .padding(-room)
    }
}

/// One dot's light in the loader's loop (loader-loading.svg), `t` seconds after its rank's wave
/// began: its glow is in by 12% of the loop and gone by 65%; its flash peaks at 11% (the lead's at 10%)
/// and is gone by 55%.
private struct WaveLight {
    let phase: Double

    init(since t: Double, loop: Double = Light.loading) {
        let mod = t.truncatingRemainder(dividingBy: loop)
        phase = (mod < 0 ? mod + loop : mod) / loop
    }

    var glow: Double { Self.pulse(phase, top: 0.12, gone: 0.65) }
    func flash(lead: Bool) -> Double { Self.pulse(phase, top: lead ? 0.10 : 0.11, gone: 0.55) }

    /// light coming in to its top, then fading until it's gone
    static func pulse(_ p: Double, top: Double, gone: Double) -> Double {
        if p < top { return ease(p / top) }
        if p < gone { return 1 - ease((p - top) / (gone - top)) }
        return 0
    }

    /// cubic-bezier(.4, 0, .6, 1), the brand's light-out curve, which the loader's keyframes use both
    /// ways: x(s) is solved for s by halving, then y(s) is the light
    static func ease(_ x: Double) -> Double {
        var lo = 0.0, hi = 1.0
        for _ in 0..<14 {
            let s = (lo + hi) / 2
            if 1.2 * s * (1 - s) * (1 - s) + 1.8 * s * s * (1 - s) + s * s * s < x { lo = s } else { hi = s }
        }
        let s = (lo + hi) / 2
        return 3 * s * s * (1 - s) + s * s * s
    }
}

/// A dot and a glow, as the brand system's SVGs draw them.
private enum DotPaint {
    static func dot(_ context: GraphicsContext, at: CGPoint, radius r: CGFloat, _ color: Color) {
        context.fill(Path(ellipseIn: CGRect(x: at.x - r, y: at.y - r, width: 2 * r, height: 2 * r)), with: .color(color))
    }

    /// a soft disc of light: `stops` are its light at the centre and, if two, at 45% of the way out
    static func glow(_ context: GraphicsContext, at: CGPoint, radius r: CGFloat, _ color: Color, stops: [Double]) {
        var gradient: [Gradient.Stop] = [.init(color: color.opacity(stops[0]), location: 0)]
        if stops.count > 1 { gradient.append(.init(color: color.opacity(stops[1]), location: 0.45)) }
        gradient.append(.init(color: color.opacity(0), location: 1))
        context.fill(Path(ellipseIn: CGRect(x: at.x - r, y: at.y - r, width: 2 * r, height: 2 * r)),
                     with: .radialGradient(Gradient(stops: gradient), center: at, startRadius: 0, endRadius: r))
    }
}

/// A ring of 24 dots lit in order from the top, brightening to the head, which glows; the rest are the
/// track (Today's rings; ring-*.svg). As big as it's given, square.
struct DotRing: View {
    let fill: Double
    let tone: Color
    @Environment(\.colorScheme) private var scheme

    static let count = 24

    /// how many dots are lit: one for anything above nothing, and all 24 only when it's full
    static func lit(_ fill: Double) -> Int {
        guard fill.isFinite, fill > 0 else { return 0 }
        if fill >= 1 { return count }
        return min(count - 1, max(1, Int((fill * Double(count)).rounded())))
    }

    var body: some View {
        let lit = Self.lit(fill), track = Brand.follower(scheme).opacity(Brand.unlit)
        Canvas { context, size in
            let side = min(size.width, size.height), centre = CGPoint(x: size.width / 2, y: size.height / 2)
            let r = side * 3.1 / 96, around = side / 2 - 3 * r       // the head's glow inside the square
            for i in 0..<Self.count {
                let angle = -Double.pi / 2 + Double(i) * 2 * .pi / Double(Self.count)
                let at = CGPoint(x: centre.x + around * cos(angle), y: centre.y + around * sin(angle))
                if i == lit - 1 {
                    DotPaint.glow(context, at: at, radius: 3 * r, tone, stops: [0.55])
                    DotPaint.dot(context, at: at, radius: r, tone)
                } else {
                    DotPaint.dot(context, at: at, radius: r, i < lit ? tone.opacity(0.55 + 0.45 * Double(i) / Double(lit)) : track)
                }
            }
        }
        .accessibilityHidden(true)
    }
}

/// Progress as a row of dots, in place of a bar (progress-*.svg): what's done in the follower's light,
/// brightening to the frontier, which is the lead dot with its glow; the rest are the track. Complete,
/// the last dot settles green. With no value, light passes along still dots (with Reduce Motion, they
/// stay still). As many dots as fit its width.
struct DotProgress: View {
    /// how much is done, 0 to 1; nil while that isn't known
    let value: Double?
    /// what's done and the frontier in this tone, where the bar means something (a run going long, a
    /// meter's level); else the brand's follower and lead
    var tone: Color? = nil
    /// a dot's diameter, and so the row's height
    var dot: CGFloat = 6
    /// a level, not work moving forward (a pane's meter: rota's usage): only its share lights, all in its tone, with
    /// no frontier and no green "done" at the end. A meter at 0% lit its first dot, and at 100% turned its last one
    /// green (James, thread 1018 [9112])
    var meter = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            if value == nil && !reduceMotion {
                TimelineView(.animation(minimumInterval: 1 / 30)) { canvas(at: $0.date.timeIntervalSinceReferenceDate) }
            } else {
                canvas(at: nil)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: dot)
        .accessibilityElement()
        .accessibilityLabel("Progress")
        .accessibilityValue(value.map { "\(Int((min(max($0, 0), 1) * 100).rounded())) percent" } ?? "In progress")
    }

    /// dots a dot and two thirds apart, centre to centre (6 every 10, as drawn): as many as fit
    static func count(width: CGFloat, dot: CGFloat) -> Int {
        guard width.isFinite, dot > 0 else { return 2 }
        return max(2, Int((width - dot) / (dot * 5 / 3)) + 1)
    }

    private func canvas(at time: Double?) -> some View {
        let room = dot * 0.8                                  // the frontier's glow, 2.6 radii
        let track = Brand.follower(scheme).opacity(Brand.unlit), settled = Tone.done
        return Canvas { context, size in
            let r = dot / 2, step = dot * 5 / 3
            let width = size.width - 2 * room, n = Self.count(width: width, dot: dot)
            let start = room + r + (width - (CGFloat(n - 1) * step + dot)) / 2, y = size.height / 2
            let lead = tone ?? Brand.lead(scheme), follower = tone ?? Brand.follower(scheme)
            func at(_ i: Int) -> CGPoint { CGPoint(x: start + CGFloat(i) * step, y: y) }

            guard let value else {
                for i in 0..<n {
                    DotPaint.dot(context, at: at(i), radius: r, Brand.follower(scheme).opacity(0.3))
                    if let time {
                        let light = WaveLight(since: time - Double(i) * Light.passStep, loop: Light.passing)
                        let flash = WaveLight.pulse(light.phase, top: 0.08, gone: 0.4)
                        if flash > 0.01 { DotPaint.dot(context, at: at(i), radius: r, lead.opacity(flash)) }
                    }
                }
                return
            }
            let part = min(max(value.isFinite ? value : 0, 0), 1)
            if meter {
                let lit = Int((part * Double(n)).rounded())
                for i in 0..<n {
                    DotPaint.dot(context, at: at(i), radius: r,
                                 i < lit ? follower.opacity(0.55 + 0.45 * Double(i + 1) / Double(lit)) : track)
                }
                return
            }
            let done = part >= 1 ? n : min(n - 1, Int(part * Double(n)))
            for i in 0..<n {
                if i < done {
                    DotPaint.dot(context, at: at(i), radius: r, follower.opacity(0.5 + 0.5 * Double(i + 1) / Double(done)))
                } else if i == done {
                    DotPaint.glow(context, at: at(i), radius: 2.6 * r, lead, stops: [0.6])
                    DotPaint.dot(context, at: at(i), radius: r, lead)
                } else {
                    DotPaint.dot(context, at: at(i), radius: r, track)
                }
            }
            if done == n { DotPaint.dot(context, at: at(n - 1), radius: r, settled) }
        }
        .padding(-room)
    }
}
