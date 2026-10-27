import SwiftUI

// The call's stage (docs/dev/call-video.md; VOICE-35): what's shared in the call drawn large, one share at a time, with
// the faces beside it (or under it, on an iPhone held upright) and any other shares as small pictures to pick from.
// Someone else's share draws from the direction-7 frames under its `no`; your own camera as it goes up; your own screen
// or pane as a card saying what you're sharing, never a picture of itself inside itself. Shared with the Mac.

struct CallStage: View {
    enum Layout {
        /// the faces in a column beside the share: a Mac panel, the iPad
        case beside
        /// the faces in a row under it: the iPhone held upright
        case below
    }

    let feed: CallFeed
    var layout: Layout = .beside
    /// stops a share of yours from its card (Stop Sharing)
    var stop: ((String) -> Void)? = nil
    /// the agents asked in that are finishing a run (VOICE-40), after the faces; the Mac's selected face; Force Invite
    var busy: [CallLook.Busy] = []
    var selected: String? = nil
    var force: ((CallLook.Busy) -> Void)? = nil
    @Environment(AppModel.self) private var model: AppModel?

    var body: some View {
        if let share = feed.stageShare {
            switch layout {
            case .beside:
                HStack(alignment: .top, spacing: Space.m) {
                    big(share)
                    VStack(spacing: Space.m) {
                        others(share, axis: .vertical)
                        faces(axis: .vertical)
                    }
                    .frame(width: 132)
                }
            case .below:
                VStack(spacing: Space.s) {
                    big(share)
                    others(share, axis: .horizontal)
                    faces(axis: .horizontal)
                }
            }
        }
    }

    private var me: String? { feed.me }

    private func big(_ share: CallRoom.Share) -> some View {
        CallShareView(share: share, frame: feed.frames[share.no], me: me, stop: stop)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("call-stage")
    }

    /// the other shares, small: a tap puts one on the stage
    @ViewBuilder private func others(_ shown: CallRoom.Share, axis: Axis) -> some View {
        let rest = feed.room.shares.filter { $0.id != shown.id }
        if !rest.isEmpty {
            let list = ForEach(rest) { s in
                Button { feed.putOnStage(s.id) } label: {
                    CallShareView(share: s, frame: feed.frames[s.no], me: me, small: true)
                        .frame(width: axis == .vertical ? 132 : 112, height: axis == .vertical ? 74 : 63)
                }
                .buttonStyle(.plain)
                .help("Show \(CallStage.caption(s, me: me, name: name)) large")
                .accessibilityIdentifier("call-share-\(s.no)")
            }
            if axis == .vertical {
                VStack(spacing: Space.s) { list }
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: Space.s) { list }
                    ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: Space.s) { list } }
                }
            }
        }
    }

    /// everyone in the call, small: lit while they talk; then who's busy finishing a run, dimmed
    @ViewBuilder private func faces(axis: Axis) -> some View {
        let members = faceList
        let list = Group {
            ForEach(members) { m in
                CallFace(member: m, isMe: m.handle == me, size: 40, muted: m.handle == me && feed.muted,
                         hand: m.handle == me ? feed.hand : m.hand, selected: selected == m.handle)
            }
            ForEach(busy) { b in
                CallFace(member: CallRoom.Member(handle: b.handle, role: .agent), isMe: false, size: 40, muted: false, hand: false,
                         busy: b, selected: selected == b.handle, force: force.map { f in { f(b) } })
            }
        }
        // laid out while they fit, else a list that scrolls (as CallFaces), so a few faces never sit in a scroll view
        if axis == .vertical {
            ViewThatFits(in: .vertical) {
                VStack(spacing: Space.m) { list }.frame(maxWidth: .infinity)
                ScrollView(showsIndicators: false) { VStack(spacing: Space.m) { list }.frame(maxWidth: .infinity) }
            }
            .frame(maxHeight: .infinity, alignment: .top)
            .accessibilityIdentifier("call-faces")
        } else {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: Space.m) { list }.padding(.horizontal, Space.l)
                ScrollView(.horizontal, showsIndicators: false) { HStack(spacing: Space.m) { list }.padding(.horizontal, Space.l) }
            }
            .accessibilityIdentifier("call-faces")
        }
    }

    /// who's in it, this person first in case the call hasn't said yet
    private var faceList: [CallRoom.Member] {
        var list = feed.room.members
        if let me, !list.contains(where: { $0.handle == me }) { list.insert(CallRoom.Member(handle: me, role: .person), at: 0) }
        return list
    }

    private func name(_ handle: String) -> String { TodayText.member(handle, in: model)?.name ?? handle }

    /// "Your camera", "James's screen · Display 1", "loupe's video · Kitchen camera"
    static func caption(_ s: CallRoom.Share, me: String?, name: (String) -> String) -> String {
        let what = switch s.kind {
        case .camera: "camera"
        case .screen: "screen"
        case .pane: "video"
        }
        let whose = s.handle == me ? "Your \(what)" : "\(name(s.handle))'s \(what)"
        return s.title.isEmpty || s.kind == .camera && s.handle == me ? whose : "\(whose) · \(s.title)"
    }
}

/// One share: its newest picture, fitted, with whose it is under it; your own screen or pane as a card saying it's
/// shared; waiting for a first picture, a quiet spinner.
struct CallShareView: View {
    let share: CallRoom.Share
    let frame: CallShareFrame?
    let me: String?
    var small = false
    var stop: ((String) -> Void)? = nil
    @Environment(AppModel.self) private var model: AppModel?

    private var mine: Bool { share.handle == me }

    /// your camera itself while it's shared from here (VOICE-36): its live preview rather than the pictures that go up
    private var camera: CallCamera? {
        guard share.kind == .camera else { return nil }
        return model?.calls.shareSources[share.id] as? CallCamera
    }

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            RoundedRectangle(cornerRadius: small ? 8 : 12).fill(Color.black.opacity(0.88))
            if mine, share.kind != .camera {
                yours
            } else if mine, let camera {                            // your camera live, as a mirror while it faces you
                CallCameraPreview(camera: camera, flips: !small)
            } else if let frame {
                Image(decorative: frame.image, scale: 1)
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .scaleEffect(x: mine && share.kind == .camera ? -1 : 1)  // your own camera as a mirror, as every call app
                    .accessibilityLabel(caption)
            } else {
                VStack(spacing: Space.s) {
                    ProgressView().controlSize(small ? .mini : .small).tint(.white)
                    if !small { Text("Waiting for the picture…").font(.caption).foregroundStyle(.white.opacity(0.7)) }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            Text(caption)
                .font(small ? .caption2.weight(.medium) : .caption.weight(.semibold))
                .lineLimit(1)
                .foregroundStyle(.white)
                .padding(.horizontal, small ? 5 : Space.s).padding(.vertical, small ? 2 : 4)
                .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: small ? 4 : 6))
                .padding(small ? 4 : Space.s)
        }
        .clipShape(RoundedRectangle(cornerRadius: small ? 8 : 12))
        .accessibilityElement(children: .contain)
    }

    private var caption: String {
        CallStage.caption(share, me: me) { TodayText.member($0, in: model)?.name ?? $0 }
    }

    /// what you share, said rather than shown: a picture of your own screen would hold the call inside itself
    private var yours: some View {
        VStack(spacing: small ? 4 : Space.m) {
            Image(systemName: share.kind == .screen ? "rectangle.inset.filled.on.rectangle" : "play.rectangle")
                .font(.system(size: small ? 18 : 34, weight: .light))
                .foregroundStyle(.white.opacity(0.85))
            if !small {
                Text("Everyone in the call sees \(share.title.isEmpty ? "it" : share.title)")
                    .font(.callout.weight(.medium)).foregroundStyle(.white).multilineTextAlignment(.center)
                if let stop {
                    Button { stop(share.id) } label: {
                        Text("Stop Sharing").font(.callout.weight(.semibold)).foregroundStyle(.white)
                            .padding(.horizontal, Space.m).frame(minHeight: 30)
                            .background(Color.red, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("call-stage-stop")
                }
            }
        }
        .padding(Space.l)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
