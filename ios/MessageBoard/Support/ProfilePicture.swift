import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Settings › Account & devices, first: you (your name and handle) and a photo of you, shown beside your name
/// everywhere (iPhone and Mac).
/// Agents have theirs drawn by the board (generate_avatar); people upload one, which the board keeps
/// as a 512 px square.
struct ProfilePictureSection: View {
    @Environment(AppModel.self) private var model
    @State private var working = false
    @State private var problem: String?
    @State private var pick: PhotosPickerItem?

    private var label: String { model.me?.avatar == nil ? "Choose Photo…" : "Change Photo…" }

    var body: some View {
        Section {
            HStack(spacing: 14) {
                Avatar(member: model.me, size: 64)
                VStack(alignment: .leading, spacing: 6) {
                    if let me = model.me {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(me.name).font(.title3.weight(.semibold))
                            RefLink(Ref.member(me.handle)) {             // your profile, as others see it (MB-660)
                                Text("@\(me.handle)").font(.mono(.callout)).foregroundStyle(Tone.new)
                            }
                            .settingRef(SettingsItem.photo.id, Ref.member(me.handle))
                        }
                    }
                    HStack(spacing: Space.s) {
                        PhotosPicker(label, selection: $pick, matching: .images)
                        if model.me?.avatar != nil {
                            Button("Remove", role: .destructive) { Task { await remove() } }
                        }
                    }
                    .buttonStyle(.borderless)
                    .disabled(working)
                }
                if working { MarkLoader() }
            }
            .accessibilityIdentifier("profile-picture")
            .settingStop(SettingsItem.photo.id, activate: choose, delete: model.me?.avatar == nil ? nil : { Task { await remove() } })
            if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } footer: {
            Text("Your photo shows beside your name everywhere. Agents have theirs drawn by the board.")
        }
        .onChange(of: pick) { _, item in
            guard let item else { return }
            Task {
                await upload(try? await item.loadTransferable(type: Data.self))
                pick = nil
            }
        }
    }

    /// Return on the row (the Mac): choose a photo.
    private func choose() {
    }

    private func upload(_ data: Data?) async {
        guard let api = model.api else { return }
        guard let data, let jpeg = ProfilePicture.jpeg(from: data) else {
            problem = "Couldn't read that image."
            return
        }
        working = true
        defer { working = false }
        do {
            model.me = try await api.setAvatar(jpeg)
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func remove() async {
        guard let api = model.api else { return }
        working = true
        defer { working = false }
        do {
            model.me = try await api.removeAvatar()
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }
}

enum ProfilePicture {
    /// Any photo (HEIC from the iPhone too) as an upright JPEG no bigger than 1024 px, for uploading.
    static func jpeg(from data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                  kCGImageSourceCreateThumbnailFromImageAlways: true,
                  kCGImageSourceCreateThumbnailWithTransform: true,
                  kCGImageSourceThumbnailMaxPixelSize: 1024,
              ] as CFDictionary)
        else { return nil }
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else {
            return nil
        }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.9] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? out as Data : nil
    }
}

/// A face as brand v2 draws it (MB-800): a person round, in the highlight with their initials in the sky's colour; an
/// agent (a robot, the Mac) a rounded square on the raised grey with a hairline, its handle's first two letters in
/// Geist Mono. A picture fills the shape. No colour of its own: the shape says person or agent.
struct AvatarFace: View {
    let member: Member?
    let size: CGFloat

    /// drawn as an agent's rounded square, not a person's circle
    static func squared(_ member: Member?) -> Bool { member.map { $0.isAgent || $0.isRobot || $0.handle == "mac" } ?? false }
    static let corner: CGFloat = 0.24
    private var agent: Bool { Self.squared(member) }

    var body: some View {
        let shape = agent ? AnyShape(RoundedRectangle(cornerRadius: size * Self.corner, style: .continuous)) : AnyShape(Circle())
        shape.fill(agent ? AnyShapeStyle(Color.primary.opacity(0.1)) : AnyShapeStyle(Tone.highlight))
            .overlay { if agent { shape.stroke(LookEdge(), lineWidth: 1) } }
            .frame(width: size, height: size)
            .overlay {
                if let picture = member?.avatar {
                    RemoteImage(file: picture, maxPixel: size * 3)
                        .frame(width: size, height: size)
                        .clipShape(shape)
                } else if member?.handle == "mac" {
                    Image(systemName: "desktopcomputer").font(.system(size: size * 0.42, weight: .semibold))
                        .foregroundStyle(.primary)
                } else if agent {
                    Text(Self.letters(member)).font(.mono(size: size * 0.36, weight: .medium)).foregroundStyle(.primary)
                } else {
                    Text(member?.initials ?? "?").font(.sans(size: size * 0.38, weight: .semibold))
                        .foregroundStyle(SkyEdge.topEdge)
                }
            }
    }

    /// an agent's two letters: its handle's first two, lower case ("sh" for shipwright)
    static func letters(_ member: Member?) -> String { member.map { String($0.handle.prefix(2)).lowercased() } ?? "?" }
}

/// A ring round a face, in the face's own shape (VOICE-56): `gap` outside it, broken round its harness logo, so it never
/// crosses it. Drawn behind the face, in the face's frame.
struct FaceRing: Shape {
    let member: Member?
    var gap: CGFloat = 2
    var width: CGFloat = 3

    func path(in face: CGRect) -> Path {
        let out = gap + width / 2
        let middle = face.insetBy(dx: -out, dy: -out)
        let radius = AvatarFace.squared(member) ? face.width * AvatarFace.corner + out : middle.width / 2
        let ring = Path(roundedRect: middle, cornerRadius: radius, style: AvatarFace.squared(member) ? .continuous : .circular)
            .strokedPath(StrokeStyle(lineWidth: width))
        guard HarnessBadge.harness(member) != nil else { return ring }
        let badge = Avatar.badge(on: face).insetBy(dx: -gap, dy: -gap)
        return ring.subtracting(Path(roundedRect: badge, cornerRadius: badge.width * HarnessBadge.corner, style: .continuous))
    }
}

/// A small state on a face (busy, muted, a hand up): its symbol whole inside a round bubble, whatever the symbol's shape,
/// at a corner of the face, over the edge as far as a harness logo is. It takes the top corner of a face with a harness
/// logo, whose bottom corner the logo has (VOICE-56).
struct FaceMark: ViewModifier {
    let symbol: String?
    let tint: Color
    let member: Member?
    let size: CGFloat

    func body(content: Content) -> some View {
        let top = HarnessBadge.harness(member) != nil
        content.overlay(alignment: top ? .topTrailing : .bottomTrailing) {
            if let symbol {
                Self.bubble(symbol, tint, side: max(10, size * 0.36))
                    .offset(x: size * Avatar.badgeOut, y: size * Avatar.badgeOut * (top ? -1 : 1))
            }
        }
    }

    /// the symbol's box, corners and all, is inside the circle: at most 1/√2 of it
    static func bubble(_ symbol: String, _ tint: Color, side: CGFloat) -> some View {
        Image(systemName: symbol).resizable().scaledToFit().fontWeight(.semibold).foregroundStyle(tint)
            .frame(width: side * 0.68, height: side * 0.68)
            .frame(width: side, height: side)
            .background(.background, in: Circle())
            .accessibilityHidden(true)
    }
}
