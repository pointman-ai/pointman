import SwiftUI

// How far along an agent's run is against what it said ("About 40 min"): the working row shows
// "14 of ~40 min" with a bar, and says when it's running long. Read from the agent's own posts in
// the thread during the run, so agents need nothing new. Shared with the Mac.

enum Estimate {
    /// "about 40 min", "~25 minutes", "around 20–30 min" (the longer end), "(~1 h)", "about an hour".
    /// A hedge (about, around, roughly, ~) is needed: "stopped after 30 minutes" isn't an estimate.
    private static let pattern = try! NSRegularExpression(
        pattern: #"(?:about|around|roughly|~|≈)\s*(an?|\d+(?:\.\d+)?)(?:\s*(?:–|-|to)\s*(\d+(?:\.\d+)?))?\s*(minutes?|mins?|min|hours?|hrs?|h)\b"#,
        options: .caseInsensitive)

    /// The estimate in a post, in minutes; the last one if there are several.
    static func minutes(in text: String) -> Double? {
        let ns = text as NSString
        guard let m = pattern.matches(in: text, range: NSRange(location: 0, length: ns.length)).last else { return nil }
        let first = ns.substring(with: m.range(at: 1)).lowercased()
        let upper = m.range(at: 2).location != NSNotFound ? Double(ns.substring(with: m.range(at: 2))) : nil
        guard let n = upper ?? (first.hasPrefix("a") ? 1 : Double(first)), n > 0 else { return nil }
        let minutes = ns.substring(with: m.range(at: 3)).lowercased().hasPrefix("h") ? n * 60 : n
        // a run's, so a week at most: "about 1e19 min" made the row's Int() trap every second (iobugs)
        return minutes <= 7 * 24 * 60 ? minutes : nil
    }

    /// When the run said it would be done: its latest post in the thread since it started that
    /// gives an estimate, plus that estimate ("another 20 min" later in the run moves it).
    static func end(of run: AgentRun, posts: [Message]) -> Double? {
        for m in posts.reversed() where m.author?.handle == run.handle && m.createdAt >= run.startedAt - 5 {
            if let minutes = minutes(in: m.body) { return m.createdAt + minutes * 60 }
        }
        return nil
    }
}

/// A run against its estimate: "14 of ~40 min", and late once it's past one and a half times it.
struct RunPace: Equatable {
    let elapsed: Double
    let total: Double

    init?(run: AgentRun, end: Double?, now: Double = Date().timeIntervalSince1970) {
        guard let end, end > run.startedAt else { return nil }
        elapsed = max(0, (run.finishedAt ?? now) - run.startedAt)
        total = end - run.startedAt
    }

    var fraction: Double { min(elapsed / total, 1) }
    var late: Bool { elapsed > total * 1.5 }
    var label: String {
        let of = "\(Int(elapsed / 60)) of ~\(max(1, Int((total / 60).rounded()))) min"
        return late ? "\(of), running long" : of
    }
}

/// The bar under a working row: the accent while on time, orange once it's running long.
struct PaceBar: View {
    let pace: RunPace

    var body: some View {
        GeometryReader { g in
            ZStack(alignment: .leading) {
                Capsule().fill(Color.secondary.opacity(0.2))
                Capsule().fill(pace.late ? Tone.warm : Tone.working).frame(width: g.size.width * pace.fraction)
            }
        }
        .frame(height: 3)
        .accessibilityHidden(true)
    }
}
