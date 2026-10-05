import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// Settings → Profile picture (iPhone and Mac): a photo of you, shown beside your name everywhere.
/// Agents have theirs drawn by the board (generate_avatar); people upload one, which the board keeps
/// as a 512 px square.
struct ProfilePictureSection: View {
    @Environment(AppModel.self) private var model
    @State private var working = false
    @State private var problem: String?
    #if os(iOS)
    @State private var pick: PhotosPickerItem?
    #else
    @State private var importing = false
    #endif

    private var label: String { model.me?.avatar == nil ? "Choose Photo…" : "Change Photo…" }

    var body: some View {
        Section {
            HStack(spacing: 14) {
                Avatar(member: model.me, size: 64)
                VStack(alignment: .leading, spacing: 8) {
                    #if os(iOS)
                    PhotosPicker(label, selection: $pick, matching: .images)
                    #else
                    Button(label) { importing = true }
                    #endif
                    if model.me?.avatar != nil {
                        Button("Remove", role: .destructive) { Task { await remove() } }
                    }
                }
                .disabled(working)
                if working { ProgressView() }
            }
            .accessibilityIdentifier("profile-picture")
            if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } header: {
            Text("Profile picture")
        }
        #if os(iOS)
        .onChange(of: pick) { _, item in
            guard let item else { return }
            Task {
                await upload(try? await item.loadTransferable(type: Data.self))
                pick = nil
            }
        }
        #else
        .fileImporter(isPresented: $importing, allowedContentTypes: [.image]) { result in
            guard case .success(let url) = result else { return }
            let scoped = url.startAccessingSecurityScopedResource()
            let data = try? Data(contentsOf: url)
            if scoped { url.stopAccessingSecurityScopedResource() }
            Task { await upload(data) }
        }
        #endif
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
            problem = error.localizedDescription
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
            problem = error.localizedDescription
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
