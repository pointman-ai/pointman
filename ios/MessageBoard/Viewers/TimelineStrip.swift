import SwiftUI

/// The Resolve timeline as it was when the preview was rendered: tracks, clips,
/// markers, your notes and the playhead. Tap or drag to seek the preview.
struct TimelineStrip: View {
    let meta: TimelineMeta
    var notes: [Note] = []
    @Bindable var player: PlayerModel

    private var tracks: [TimelineMeta.Track] {
        let used = meta.tracks.filter { !$0.clips.isEmpty }
        return used.filter { $0.type == "video" }.sorted { $0.index > $1.index } + used.filter { $0.type == "audio" }
    }

    var body: some View {
        let rows = tracks
        let height = 22 + rows.reduce(0) { $0 + ($1.type == "video" ? 20 : 12) } + CGFloat(rows.count) * 3
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Label(meta.name, systemImage: "timeline.selection").font(.caption.weight(.semibold))
                Spacer()
                Text("\(meta.markers.count) markers · \(Fmt.timecode(meta.duration))")
                    .font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
            }
            GeometryReader { geo in
                Canvas { ctx, size in draw(ctx, size: size, rows: rows) }
                    .contentShape(Rectangle())
                    .gesture(DragGesture(minimumDistance: 0).onChanged { g in
                        let frac = max(0, min(1, g.location.x / geo.size.width))
                        player.seek(frac * meta.duration)
                    })
            }
            .frame(height: height)
        }
        .padding(10)
        .background(Color(white: 0.1), in: RoundedRectangle(cornerRadius: 12))
        .environment(\.colorScheme, .dark)
    }

    private func draw(_ ctx: GraphicsContext, size: CGSize, rows: [TimelineMeta.Track]) {
        let total = max(Double(meta.durationFrames), 1)
        let x = { (frame: Double) in CGFloat(frame / total) * size.width }
        // ruler with markers
        ctx.fill(Path(CGRect(x: 0, y: 0, width: size.width, height: 18)), with: .color(.white.opacity(0.06)))
        for m in meta.markers {
            let px = x(Double(m.frame))
            var tri = Path()
            tri.move(to: CGPoint(x: px - 5, y: 2)); tri.addLine(to: CGPoint(x: px + 5, y: 2)); tri.addLine(to: CGPoint(x: px, y: 11))
            ctx.fill(tri, with: .color(markerColor(m.color)))
        }
        for n in notes {
            guard let t = n.timecode else { continue }
            let px = CGFloat(t / meta.duration) * size.width
            ctx.fill(Path(ellipseIn: CGRect(x: px - 3, y: 12, width: 6, height: 6)), with: .color(n.resolved ? Tone.done : .yellow))
        }
        // tracks
        var y: CGFloat = 22
        for track in rows {
            let h: CGFloat = track.type == "video" ? 20 : 12
            let base: Color = track.type == "video" ? Color(red: 0.36, green: 0.45, blue: 0.95) : Color(red: 0.25, green: 0.7, blue: 0.5)
            for (i, clip) in track.clips.enumerated() {
                let rect = CGRect(x: x(clip.start), y: y, width: max(1, x(clip.end) - x(clip.start) - 0.5), height: h)
                ctx.fill(Path(roundedRect: rect, cornerRadius: 2), with: .color(base.opacity(i.isMultiple(of: 2) ? 0.9 : 0.7)))
                if track.type == "video", rect.width > 40 {
                    ctx.draw(Text(clip.name).font(.system(size: 8)).foregroundStyle(.white.opacity(0.85)),
                             in: rect.insetBy(dx: 3, dy: 3))
                }
            }
            y += h + 3
        }
        // playhead
        if meta.duration > 0 {
            let px = CGFloat(player.time / meta.duration) * size.width
            ctx.fill(Path(CGRect(x: px - 1, y: 0, width: 2, height: size.height)), with: .color(.red))
        }
    }

    private func markerColor(_ name: String?) -> Color {
        switch (name ?? "").lowercased() {
        case "blue": return .blue
        case "cyan", "sky": return .cyan
        case "green", "mint": return .green
        case "yellow", "lemon": return .yellow
        case "red", "rose": return .red
        case "pink", "fuchsia": return .pink
        case "purple", "lavender": return .purple
        case "sand", "cream": return Color(red: 0.9, green: 0.8, blue: 0.6)
        case "cocoa": return .brown
        default: return .white
        }
    }
}
