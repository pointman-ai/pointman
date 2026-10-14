import SwiftUI

// The iPad's right-hand column as tiles (MB-290; the Mac's PanelsView.swift is the model): every panel
// drawn in its room from the tree, keyed by its id, so splitting or closing one leaves the others'
// threads, scroll and drafts as they were. With several, each has a strip: its number (hold and drag it
// to move the panel), what it is, split, a menu and close; a file or profile opened from one opens over
// them all, as it did over the thread. Dividers take a 44 pt touch. Opening, closing and moving glide on
// a spring. With one panel it's the column as it always was, plus a split button in its bar. (A stack
// in each panel would want a bar each, but in the split view's column every stack's buttons go up into
// the column's one bar.)

struct TilesView: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    /// a divider being dragged: its split's path and the split's share, shown in a pill
    @State private var dragging: (path: [Bool], ratio: Double)?
    /// a panel being moved by its number: which, and where the finger is
    @State private var moving: (panel: UUID, at: CGPoint)?

    static let gap = TouchTiles.gap
    static let spring = Animation.spring(duration: 0.35, bounce: 0.12)

    var body: some View {
        let multi = tiles.count > 1
        GeometryReader { geo in
            let room = Self.room(geo.size, multi: multi)
            let frames = tiles.tree.frames(in: room, gap: Self.gap)
            ZStack(alignment: .topLeading) {
                ForEach(Array(tiles.tree.leaves.enumerated()), id: \.element.id) { i, p in
                    let f = frames[p.id] ?? .zero
                    TilePanel(panel: p, number: i + 1, chrome: multi, focused: p.id == tiles.focused,
                              narrow: f.width < 360, moving: $moving, frames: frames)
                        .frame(width: max(0, f.width), height: max(0, f.height))
                        .offset(x: f.minX, y: f.minY)
                        .scaleEffect(moving?.panel == p.id ? 0.96 : 1)
                        .opacity(moving?.panel == p.id ? 0.7 : 1)
                        .transition(.scale(scale: 0.94).combined(with: .opacity))
                }
                if multi { dividers(room) }
                if let target = moveTarget(frames), let f = frames[target.panel] {
                    TileDropHighlight(zone: target.zone, frame: f)
                }
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
            .coordinateSpace(name: "tiles")
            .onChange(of: room.size, initial: true) { _, size in tiles.room = size }   // where a new tile goes
        }
        .background { TileKeys() }
        .background {
            if multi {
                // see-through panels (`app.panes.opacity`) show the theme's backdrop, its scene with Background on
                if (model.config ?? AppConfig()).panesOpacity < 1 { PaneBackdrop().ignoresSafeArea() } else { SkyBackground() }
            }
        }
        // several panels each have a strip; one is the column as it always was, its bar with a split button
        .toolbar(multi ? .hidden : .automatic, for: .navigationBar)
        .toolbar { if !multi { ToolbarItem(placement: .topBarTrailing) { TileSplitButton() } } }
        .animation(.snappy(duration: 0.2), value: moving?.panel)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tiles")
    }

    /// Where the tiles go in a column `size`: inside a gap round them when there are several. Never
    /// CGRect.null: insetBy gives that for a column smaller than the gaps (as on a first layout pass), its
    /// origin is infinite, and the tiles' offsets and clips took it, so CALayer threw "position contains
    /// NaN" and the iPad app crashed at launch (iobugs, thread 7376).
    static func room(_ size: CGSize, multi: Bool) -> CGRect {
        let inset = multi ? gap : 0
        return CGRect(x: inset, y: inset, width: max(0, size.width - 2 * inset), height: max(0, size.height - 2 * inset))
    }

    /// Whether the tiles fit side by side in the columns' right-hand side, `width` wide. At accessibility text
    /// sizes a tile narrower than 200 pt can't hold a word a line, so the iPad shows them one at a time as the
    /// iPhone does (loupe, thread 7376 [7660]); the tree stays as it is, and with room they're tiles again.
    static func fit(_ tree: PanelNode, width: CGFloat, typeSize: DynamicTypeSize) -> Bool {
        guard typeSize.isAccessibilitySize, tree.count > 1 else { return true }
        return tree.frames(in: room(CGSize(width: width, height: 800), multi: true), gap: gap).values.allSatisfy { $0.width >= 200 }
    }

    /// The panel and zone under a panel being moved, if it's over another.
    private func moveTarget(_ frames: [UUID: CGRect]) -> (panel: UUID, zone: PanelDropZone)? {
        guard let moving, let (id, f) = frames.first(where: { $0.key != moving.panel && $0.value.contains(moving.at) }) else { return nil }
        return (id, PanelDropZone.at(CGPoint(x: moving.at.x - f.minX, y: moving.at.y - f.minY), in: f.size))
    }

    /// The gap between two panels: drag it to share the room differently, double-tap to even it out.
    private func dividers(_ room: CGRect) -> some View {
        var lines: [(path: [Bool], axis: PanelAxis, line: CGRect, whole: CGRect)] = []
        tiles.tree.layout(in: room, gap: Self.gap) { _, _ in } dividers: { lines.append(($0, $1, $2, $3)) }
        return ForEach(lines, id: \.path) { d in
            TileDivider(axis: d.axis, line: d.line, whole: d.whole,
                        share: dragging?.path == d.path ? dragging?.ratio : nil) { ratio, done in
                tiles.setRatio(at: d.path, ratio, done: done)
                dragging = done ? nil : (d.path, PanelNode.clamp(ratio))
            } even: {
                withAnimation(Self.spring) { tiles.even() }
            }
        }
    }
}

/// One panel: with several, a strip on top (its number, what it is, split, more and close: its bar) and
/// a ring while it has the focus; alone, just what it shows, under the column's own bar. The bar follows
/// `app.panes.bar` (James, 4841 [5719]): on top; over the panel's top while it has the focus or the
/// pointer (a touch has no hover), so what's under keeps its size; or not at all.
private struct TilePanel: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    let number: Int
    let chrome: Bool
    let focused: Bool
    /// too narrow for every button on its strip: split is in its menu
    let narrow: Bool
    @Binding var moving: (panel: UUID, at: CGPoint)?
    let frames: [UUID: CGRect]
    @State private var hovering = false

    private var bar: AppConfig.Bar { chrome ? (model.config ?? AppConfig()).panesBar : .hidden }
    /// how much of its own sky it draws (`app.panes.opacity`; alone, it has none of its own)
    private var opacity: Double { chrome ? (model.config ?? AppConfig()).panesOpacity : 1 }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        VStack(spacing: 0) {
            if bar == .always { strip }
            TileContent(panel: panel, focused: focused)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .overlay(alignment: .top) {
            if bar == .hover && (focused || hovering || moving?.panel == panel.id) { strip.transition(.opacity) }
        }
        .onHover { inside in withAnimation(.easeOut(duration: 0.12)) { hovering = inside } }
        .animation(.easeOut(duration: 0.12), value: focused)
        .environment(\.paneSky, opacity < 1 ? opacity : nil)       // what's in it leaves out its own sky
        .transformEnvironment(\.vignette) { if chrome { $0 = .off } }   // a panel floats on the vignette as it is
        .background { if chrome { PaneSky(opacity: opacity) } }
        .clipShape(shape)
        .overlay {
            if chrome {
                shape.strokeBorder(focused ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.12)),
                                   lineWidth: focused ? 2 : 1)
                    .allowsHitTesting(false)
            }
        }
        // a touch anywhere in it focuses it first, so what it opens opens from here
        .simultaneousGesture(DragGesture(minimumDistance: 0).onChanged { _ in
            if !focused { tiles.focus(panel.id) }
        })
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tile-\(number)")
    }

    private var strip: some View {
        HStack(spacing: Space.xs) {
            handle
            Image(systemName: panel.content?.kind.symbol ?? "plus.square.dashed").foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 0) {
                Text(TileTitles.title(panel.content, model: model)).font(.subheadline.weight(.semibold)).lineLimit(1)
                if let sub = TileTitles.subtitle(panel.content, model: model) {
                    Text(sub).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: Space.xs)
            // an agent's session: read-only until its keys are taken, here on its bar (James, 5179 [10123])
            if let session = TerminalTile.session(panel, in: model), TerminalKeysButton.offered(session) {
                TerminalKeysButton(session: session, compact: narrow).controlSize(.small)
            }
            Group {
                if !narrow {
                    Button { split(.h) } label: { Image(systemName: "rectangle.split.2x1").frame(width: 40, height: 44) }
                        .accessibilityLabel("Split right")
                        .accessibilityIdentifier("tile-split-\(number)")
                }
                TileMenu(panel: panel, number: number)
                Button { withAnimation(TilesView.spring) { tiles.close(panel.id) } } label: {
                    Image(systemName: "xmark").frame(width: 40, height: 44)
                }
                .accessibilityLabel("Close panel \(number)")
                .accessibilityIdentifier("tile-close-\(number)")
            }
            .foregroundStyle(.secondary)
        }
        .padding(.leading, Space.xs).padding(.trailing, Space.xs)
        .frame(height: 48)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
        .contentShape(Rectangle())
        .onTapGesture { tiles.focus(panel.id) }
    }

    /// Its number: hold it and drag onto another panel to move it there.
    private var handle: some View {
        Text("\(number)")
            .font(.caption.monospacedDigit().weight(.bold))
            .foregroundStyle(focused ? Tone.ink : .secondary)
            .frame(minWidth: 26, minHeight: 26)
            .background(RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(focused ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.08))))
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
            .gesture(LongPressGesture(minimumDuration: 0.25)
                .sequenced(before: DragGesture(minimumDistance: 0, coordinateSpace: .named("tiles")))
                .onChanged { value in
                    if case .second(true, let drag?) = value { moving = (panel.id, drag.location) }
                }
                .onEnded { value in
                    defer { moving = nil }
                    guard case .second(true, let drag?) = value,
                          let (id, f) = frames.first(where: { $0.key != panel.id && $0.value.contains(drag.location) }) else { return }
                    let zone = PanelDropZone.at(CGPoint(x: drag.location.x - f.minX, y: drag.location.y - f.minY), in: f.size)
                    withAnimation(TilesView.spring) { tiles.move(panel.id, onto: id, zone) }
                })
            .sensoryFeedback(.impact(weight: .medium), trigger: moving?.panel == panel.id)
            .accessibilityLabel("Panel \(number)")
            .accessibilityHint("Hold and drag onto another panel to move it")
            .accessibilityIdentifier("tile-handle-\(number)")
    }

    private func split(_ axis: PanelAxis) {
        tiles.focus(panel.id)
        withAnimation(TilesView.spring) { tiles.split(axis) }
    }
}

/// A panel's menu: split it, show something else in it, even out, close; a thread's link.
private struct TileMenu: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles
    let panel: Panel
    let number: Int

    var body: some View {
        Menu {
            if case .thread? = panel.content?.kind, let t = panel.content?.thread {
                Button {
                    UIPasteboard.general.string = PostActions.thread(t)
                    model.notice = "Copied the thread's link"
                } label: { Label("Copy Link", systemImage: "link") }
                Divider()
            }
            Button { split(.h) } label: { Label("Split Right", systemImage: "rectangle.split.2x1") }
            Button { split(.v) } label: { Label("Split Down", systemImage: "rectangle.split.1x2") }
            Menu("Show Here") {
                ForEach(TileChooser.kinds) { kind in
                    Button { tiles.set(panel.id, content: PanelContent(kind: kind)) } label: { Label(kind.title, systemImage: kind.symbol) }
                }
            }
            Button { withAnimation(TilesView.spring) { tiles.even() } } label: { Label("Even Out", systemImage: "equal.square") }
            if tiles.canReopen {
                Button { withAnimation(TilesView.spring) { tiles.reopen() } } label: { Label("Reopen Closed Panel", systemImage: "arrow.uturn.backward") }
            }
        } label: {
            Image(systemName: "ellipsis").frame(width: 40, height: 44)
        }
        .accessibilityLabel("More for panel \(number)")
        .accessibilityIdentifier("tile-menu-\(number)")
    }

    private func split(_ axis: PanelAxis) {
        tiles.focus(panel.id)
        withAnimation(TilesView.spring) { tiles.split(axis) }
    }
}

/// With one panel: the column's bar gets a way to split it.
struct TileSplitButton: View {
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        Menu {
            Button { withAnimation(TilesView.spring) { tiles.split(.h) } } label: { Label("Split Right", systemImage: "rectangle.split.2x1") }
            Button { withAnimation(TilesView.spring) { tiles.split(.v) } } label: { Label("Split Down", systemImage: "rectangle.split.1x2") }
            if tiles.canReopen {
                Button { withAnimation(TilesView.spring) { tiles.reopen() } } label: { Label("Reopen Closed Panel", systemImage: "arrow.uturn.backward") }
            }
        } label: {
            Image(systemName: "rectangle.split.2x1")
        } primaryAction: {
            withAnimation(TilesView.spring) { tiles.split(.h) }
        }
        .accessibilityLabel("Split")
        .accessibilityIdentifier("tile-split")
    }
}

/// A divider: drag it, double-tap to even out. 44 pt to touch, a hairline to see.
private struct TileDivider: View {
    let axis: PanelAxis
    let line: CGRect
    let whole: CGRect
    let share: Double?
    let changed: (Double, Bool) -> Void
    let even: () -> Void

    var body: some View {
        let touch: CGFloat = 44
        let hit = axis == .h ? line.insetBy(dx: -(touch - line.width) / 2, dy: 0) : line.insetBy(dx: 0, dy: -(touch - line.height) / 2)
        ZStack {
            Capsule()
                .fill(share != nil ? AnyShapeStyle(Tone.working) : AnyShapeStyle(Color.primary.opacity(0.25)))
                .frame(width: axis == .h ? 4 : 36, height: axis == .h ? 36 : 4)
                .scaleEffect(share != nil ? 1.3 : 1)
                .animation(.spring(duration: 0.25, bounce: 0.3), value: share != nil)
        }
        .frame(width: hit.width, height: hit.height)
        .contentShape(Rectangle())
        .offset(x: hit.minX, y: hit.minY)
        .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .named("tiles"))
            .onChanged { changed(ratio($0.location), false) }
            .onEnded { changed(ratio($0.location), true) })
        .simultaneousGesture(TapGesture(count: 2).onEnded { even() })
        .overlay(alignment: .topLeading) {
            if let share {
                let a = Int((share * 100).rounded())
                Label("\(a) : \(100 - a)", systemImage: axis == .h ? "arrow.left.and.right" : "arrow.up.and.down")
                    .font(.caption.monospacedDigit().weight(.semibold))
                    .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
                    .background(.regularMaterial, in: Capsule())
                    .fixedSize()
                    .offset(x: hit.minX + (axis == .h ? -30 : hit.width / 2 - 40), y: hit.minY + (axis == .h ? hit.height / 2 - 12 : -14))
                    .allowsHitTesting(false)
            }
        }
        .sensoryFeedback(.selection, trigger: share == nil)
        .accessibilityElement()
        .accessibilityLabel(axis == .h ? "Divider between side-by-side panels" : "Divider between stacked panels")
        .accessibilityHint("Drag to resize, double-tap to even out")
        .accessibilityIdentifier("tile-divider")
    }

    private func ratio(_ p: CGPoint) -> Double {
        axis == .h ? Double((p.x - whole.minX) / max(1, whole.width)) : Double((p.y - whole.minY) / max(1, whole.height))
    }
}

/// Where a moved panel lands: the half that lights up for an edge, the whole panel for a swap.
private struct TileDropHighlight: View {
    let zone: PanelDropZone
    let frame: CGRect

    var body: some View {
        let r = rect
        let shape = RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
        shape.fill(Tone.working.opacity(Fill.chip))
            .overlay(shape.strokeBorder(Tone.working, style: StrokeStyle(lineWidth: 2, dash: [6, 4])))
            .overlay {
                Label(label, systemImage: zone == .middle ? "arrow.left.arrow.right" : "rectangle.split.2x1")
                    .font(.callout.weight(.semibold))
                    .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                    .background(.regularMaterial, in: Capsule())
            }
            .frame(width: r.width, height: r.height)
            .offset(x: r.minX, y: r.minY)
            .allowsHitTesting(false)
            .animation(.snappy(duration: 0.15), value: zone)
    }

    private var rect: CGRect {
        switch zone {
        case .middle: frame
        case .edge(.left): CGRect(x: frame.minX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.right): CGRect(x: frame.midX, y: frame.minY, width: frame.width / 2, height: frame.height)
        case .edge(.up): CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height / 2)
        case .edge(.down): CGRect(x: frame.minX, y: frame.midY, width: frame.width, height: frame.height / 2)
        }
    }

    private var label: String {
        switch zone {
        case .middle: "Swap"
        case .edge(.left): "Move left"
        case .edge(.right): "Move right"
        case .edge(.up): "Move up"
        case .edge(.down): "Move down"
        }
    }
}

/// The Panels menu: the actions keys.toml has for the iPad, each with your first one-press key for it
/// (Keys.swift), as on the Mac; their other one-press keys are TileKeys'. Sequences (⌃W then v) are the
/// Mac's: the iPad has no monitor to wait for their next press. In the iPad's menu bar, and only while the
/// tiles show.
struct PanelCommands: Commands {
    let model: AppModel
    let tiles: TouchTiles

    var body: some Commands {
        CommandMenu("Panels") {
            item("New Panel", "panels.new")
            item("Split Right", "panels.split_right")
            item("Split Down", "panels.split_down")
            item("Close Panel", "panels.close").disabled(!model.columns || tiles.isSingle)
            item("Reopen Closed Panel", "panels.reopen")
            item("Even Out", "panels.even")
            Divider()
            arrows("Focus", "panels.focus_")
            Divider()
            arrows("Swap", "panels.swap_")
            Divider()
            arrows("Resize", "panels.resize_")
        }
    }

    @ViewBuilder
    private func arrows(_ what: String, _ prefix: String) -> some View {
        item("\(what) Left", prefix + "left")
        item("\(what) Right", prefix + "right")
        item("\(what) Up", prefix + "up")
        item("\(what) Down", prefix + "down")
    }

    private func item(_ title: String, _ id: String) -> some View {
        Button(title) { TileKeys.run(id, model: model, tiles: tiles) }.keys(id)
    }
}

/// The iPad's one-press panel keys after each action's menu key (a menu item takes one): any you add.
/// Buttons with nothing to see, behind the tiles.
struct TileKeys: View {
    @Environment(AppModel.self) private var model
    @Environment(TouchTiles.self) private var tiles

    var body: some View {
        ZStack {
            ForEach(Array(Self.extra(Keys.shared).enumerated()), id: \.offset) { _, extra in
                Button("") { Self.run(extra.id, model: model, tiles: tiles) }
                    .keyboardShortcut(extra.key.shortcut)
            }
        }
        .frame(width: 0, height: 0)
        .opacity(0)
        .accessibilityHidden(true)
    }

    /// Every one-press key of the iPad's panel actions but the one its menu item has.
    static func extra(_ keys: Keys) -> [(id: String, key: KeyStroke)] {
        keys.actions(on: "ipad").flatMap { a in
            keys.keys(a.id).compactMap(\.single).filter { $0 != keys.menuKey(a.id) }.map { (a.id, $0) }
        }
    }

    static func run(_ id: String, model: AppModel, tiles: TouchTiles) {
        guard model.columns else { return }
        withAnimation(TilesView.spring) {
            switch id {
            case "panels.new": tiles.open(nil)
            case "panels.split_right": tiles.split(.h)
            case "panels.split_down": tiles.split(.v)
            case "panels.close": tiles.close()
            case "panels.reopen": tiles.reopen()
            case "panels.even": tiles.even()
            default:
                guard let d = PanelDirection(action: id) else { return }
                if id.hasPrefix("panels.focus_") { _ = tiles.moveFocus(d) }
                else if id.hasPrefix("panels.swap_") { _ = tiles.swap(d) }
                else if id.hasPrefix("panels.resize_") { tiles.resize(d) }
            }
        }
    }
}
