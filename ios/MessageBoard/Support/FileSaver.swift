import Photos
import SwiftUI
import UIKit

// Saving a file to the phone (MB-915; James, channel 4159 [51831]: "it is crazy that i cant download this on ios").
// A card's Save button, a file page's and the full-screen picture's download the version's original (its `file`
// rendition) into a folder of its own, with progress and Cancel, then hand it to Photos (add-only access, asked
// once), to Files (the system's export picker, as a copy) or to the share sheet, as the file itself and never
// its link. The folder goes once it's handed over. One save at a time: starting another stops the one under way.
// A failed save keeps what it was saving and where to, for Retry. A download stops if the app goes to the background
// mid-save (no background session): Retry starts it again.

/// What a version saves: its original, where it downloads from, and whether Photos takes it.
struct Saveable: Hashable {
    /// what Photos keeps it as
    enum Media: Hashable { case video, image }

    let file: FileRef
    let url: URL
    /// nil: any other file, which goes to Files or the share sheet
    let photos: Media?

    init(file: FileRef, url: URL) {
        self.file = file
        self.url = url
        switch AsIs.of(mime: file.mime, name: file.name) {   // only what this device plays or draws
        case .video: photos = .video
        case .image: photos = .image
        case .audio, .file: photos = nil
        }
    }

    /// The version's original: its `file` rendition (a file shared as it is, or the one a preview was made from),
    /// else the one file it was published as. nil for what has none (a page) or with no board to fetch from.
    static func of(_ version: Version?, api: API?) -> Saveable? {
        guard let v = version, let api, let file = original(v) else { return nil }
        return Saveable(file: file, url: api.media(file))
    }

    static func original(_ v: Version) -> FileRef? {
        ["file", "video", "image", "audio", "document", "usdz"].lazy.compactMap { v.file($0) }.first
    }

    var destinations: [FileSaver.Destination] { photos == nil ? [.files, .share] : [.photos, .files, .share] }
}

@MainActor
@Observable
final class FileSaver {
    static let shared = FileSaver()

    enum Destination: String, Hashable {
        case photos, files, share

        var label: String {
            switch self {
            case .photos: "Save to Photos"
            case .files: "Save to Files"
            case .share: "Share File…"
            }
        }
        var symbol: String {
            switch self {
            case .photos: "photo.on.rectangle"
            case .files: "folder"
            case .share: "square.and.arrow.up"
            }
        }
        /// what the result says
        var done: String {
            switch self {
            case .photos: "Saved to Photos"
            case .files: "Saved to Files"
            case .share: "Shared"
            }
        }
    }

    enum Phase: Equatable {
        /// bytes so far, and in all when known
        case downloading(received: Int64, total: Int64?)
        /// with Photos, the export picker or the share sheet
        case handing
        case saved(String)
        case failed(String)
    }

    struct Job: Equatable {
        let id: UUID
        /// what it saves, kept for Retry
        let item: Saveable
        let destination: Destination
        var phase: Phase

        var name: String { item.file.name }
    }

    /// the save under way, or how the last one ended until that's been seen
    private(set) var job: Job?

    @ObservationIgnored private let downloads: any SaveDownloads
    @ObservationIgnored private let exports: any SaveExports
    @ObservationIgnored private let folder: URL
    @ObservationIgnored private var task: Task<Void, Never>?

    init(downloads: any SaveDownloads = URLSessionDownloads(), exports: any SaveExports = SystemExports(),
         folder: URL = FileManager.default.temporaryDirectory.appendingPathComponent("save", isDirectory: true)) {
        self.downloads = downloads
        self.exports = exports
        self.folder = folder
    }

    /// Download `item` and hand it to `destination`; a save under way stops first.
    func save(_ item: Saveable, to destination: Destination) {
        cancel()
        let id = UUID()
        job = Job(id: id, item: item, destination: destination,
                  phase: .downloading(received: 0, total: item.file.size.map { Int64($0) }))
        task = Task { await run(id, item, destination) }
    }

    /// Stops the save under way (its folder goes with it), or puts away how the last one ended.
    func cancel() {
        task?.cancel()
        task = nil
        job = nil
    }

    /// A failed save, once more: the same file to the same place, downloaded afresh.
    func retry() {
        guard let job, case .failed = job.phase else { return }
        save(job.item, to: job.destination)
    }

    /// The result's been seen: it goes, unless another save has started since.
    func seen(_ id: UUID) {
        guard job?.id == id else { return }
        switch job?.phase {
        case .saved, .failed: job = nil
        default: break
        }
    }

    /// waits for the save under way (tests)
    func finished() async { await task?.value }

    private func run(_ id: UUID, _ item: Saveable, _ destination: Destination) async {
        let name = item.file.name
        let dir = folder.appendingPathComponent(id.uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let local = dir.appendingPathComponent(Self.fileName(name))
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try await downloads.download(item.url, to: local) { [weak self] received, total in
                Task { @MainActor in self?.downloaded(id, received, total) }
            }
        } catch {
            if !Task.isCancelled { end(id, .failed(LoadFailure.line("Couldn't download \(name)", error))) }
            return
        }
        guard !Task.isCancelled, job?.id == id else { return }
        job?.phase = .handing
        do {
            let handed = try await exports.export(local, to: destination, as: item.photos)
            if handed { end(id, .saved(destination.done)) } else if job?.id == id { job = nil }   // backed out: nothing to say
        } catch {
            end(id, .failed(LoadFailure.line(Self.failed(destination, name), error)))
        }
    }

    private func downloaded(_ id: UUID, _ received: Int64, _ total: Int64?) {
        guard job?.id == id, case .downloading(let had, let known) = job?.phase else { return }
        job?.phase = .downloading(received: max(had, received), total: total ?? known)   // updates can come out of order
    }

    private func end(_ id: UUID, _ phase: Phase) {
        guard job?.id == id else { return }
        job?.phase = phase
        switch phase {
        case .saved(let words), .failed(let words): AccessibilityNotification.Announcement(words).post()
        default: break
        }
    }

    private static func failed(_ destination: Destination, _ name: String) -> String {
        switch destination {
        case .photos: "Photos didn't take \(name)"
        case .files: "Couldn't save \(name) to Files"
        case .share: "Couldn't share \(name)"
        }
    }

    /// The name it's saved by: its own, without anything that would make it a path.
    nonisolated static func fileName(_ name: String) -> String {
        let last = (name as NSString).lastPathComponent.replacingOccurrences(of: ":", with: "-")
        return last.isEmpty || last == "." || last == ".." ? "file" : last
    }
}

// MARK: - downloading

/// Fetches a file's bytes to a file here, saying how far it's got.
protocol SaveDownloads: Sendable {
    /// `url`'s bytes into `file`, telling `progress` (bytes so far, bytes in all when known) as they come.
    /// Throws when the download fails, or when its task is cancelled.
    func download(_ url: URL, to file: URL, progress: @escaping @Sendable (Int64, Int64?) -> Void) async throws
}

enum SaveFailure: LocalizedError, Equatable {
    case http(Int)
    case photosNotAllowed
    case nowhereToShow

    var errorDescription: String? {
        switch self {
        case .http(let code): "The download answered HTTP \(code)."
        case .photosNotAllowed: "Pointman may not add to Photos. Allow it in Settings › Pointman › Photos."
        case .nowhereToShow: "There's no window to show it in."
        }
    }
}

/// A download on the app's session (its signed link needs no token), its progress from the task's own.
struct URLSessionDownloads: SaveDownloads {
    var session: @Sendable () -> URLSession = { API.session }

    func download(_ url: URL, to file: URL, progress: @escaping @Sendable (Int64, Int64?) -> Void) async throws {
        let running = Running()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
                let task = session().downloadTask(with: url) { tmp, response, error in
                    running.end()
                    if let error { return done.resume(throwing: error) }
                    let code = (response as? HTTPURLResponse)?.statusCode ?? 0
                    guard code == 200, let tmp else { return done.resume(throwing: SaveFailure.http(code)) }
                    do {                                  // moved before the handler returns, or the system deletes it
                        try? FileManager.default.removeItem(at: file)
                        try FileManager.default.moveItem(at: tmp, to: file)
                        done.resume()
                    } catch { done.resume(throwing: error) }
                }
                let watch = task.progress.observe(\.completedUnitCount) { [weak task] _, _ in
                    guard let task else { return }
                    let total = task.countOfBytesExpectedToReceive
                    progress(task.countOfBytesReceived, total > 0 ? total : nil)
                }
                running.start(task, watch)
            }
        } onCancel: {
            running.cancel()
        }
    }

    /// The task, kept for Cancel (which can come before it's made) and its progress watch until it ends.
    private final class Running: @unchecked Sendable {
        private let lock = NSLock()
        private var task: URLSessionTask?
        private var watch: NSKeyValueObservation?
        private var cancelled = false

        func start(_ task: URLSessionTask, _ watch: NSKeyValueObservation) {
            let stop: Bool = lock.withLock {
                self.task = task
                self.watch = watch
                return cancelled
            }
            task.resume()
            if stop { task.cancel() }                     // cancelled before it was made: it ends at once, as cancelled
        }

        func cancel() {
            lock.withLock { cancelled = true; return task }?.cancel()
        }

        func end() {
            lock.withLock { watch?.invalidate(); watch = nil }
        }
    }
}

// MARK: - handing it over

/// Hands a downloaded file to where it's saved.
@MainActor
protocol SaveExports {
    /// false when the person backed out (closed the export picker or the share sheet)
    func export(_ file: URL, to destination: FileSaver.Destination, as media: Saveable.Media?) async throws -> Bool
}

/// Photos, the system's export picker and the share sheet.
@MainActor
struct SystemExports: SaveExports {
    nonisolated init() {}                                 // FileSaver's default, made off the main actor

    func export(_ file: URL, to destination: FileSaver.Destination, as media: Saveable.Media?) async throws -> Bool {
        switch destination {
        case .photos:
            try await Self.addToPhotos(file, as: media ?? .image)
            return true
        case .files:
            let picker = UIDocumentPickerViewController(forExporting: [file], asCopy: true)
            return try await Self.present(picker) { ended in
                let end = PickerEnd(ended)
                picker.delegate = end
                return end
            }
        case .share:
            let sheet = UIActivityViewController(activityItems: [file], applicationActivities: nil)
            return try await Self.present(sheet) { ended in
                sheet.completionWithItemsHandler = { _, completed, _, error in
                    if let error { ended(.failure(error)) } else { ended(.success(completed)) }
                }
                return nil
            }
        }
    }

    /// Asks for add-only access the first time (the system remembers the answer), then adds it.
    private static func addToPhotos(_ file: URL, as media: Saveable.Media) async throws {
        let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        guard status == .authorized || status == .limited else { throw SaveFailure.photosNotAllowed }
        try await PHPhotoLibrary.shared().performChanges {
            PHAssetCreationRequest.forAsset().addResource(with: media == .video ? .video : .photo, fileURL: file, options: nil)
        }
    }

    /// what must live while a controller is shown (the export picker's delegate)
    private static var showing: AnyObject?

    /// Shows `controller` over whatever's on top and waits for it to say how it ended. `wire` hooks the ending up
    /// and gives back anything that must live as long as it's shown (a delegate).
    private static func present(_ controller: UIViewController,
                                wire: (@escaping (Result<Bool, Error>) -> Void) -> AnyObject?) async throws -> Bool {
        guard let top = topController() else { throw SaveFailure.nowhereToShow }
        defer { showing = nil }
        return try await withCheckedThrowingContinuation { done in
            let once = Once(done)
            showing = wire { once.end($0) }
            if let pop = controller.popoverPresentationController {    // the iPad shows it as a popover
                pop.sourceView = top.view
                pop.sourceRect = CGRect(x: top.view.bounds.midX, y: top.view.bounds.midY, width: 0, height: 0)
                pop.permittedArrowDirections = []
            }
            top.present(controller, animated: true)
        }
    }

    /// A continuation resumed once, however many times a controller says it ended.
    private final class Once: @unchecked Sendable {
        private let lock = NSLock()
        private var done: CheckedContinuation<Bool, Error>?
        init(_ done: CheckedContinuation<Bool, Error>) { self.done = done }
        func end(_ result: Result<Bool, Error>) {
            lock.withLock { () -> CheckedContinuation<Bool, Error>? in defer { done = nil }; return done }?.resume(with: result)
        }
    }

    private static func topController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        var top = scene?.keyWindow?.rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }

    private final class PickerEnd: NSObject, UIDocumentPickerDelegate {
        let ended: (Result<Bool, Error>) -> Void
        init(_ ended: @escaping (Result<Bool, Error>) -> Void) { self.ended = ended }
        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) { ended(.success(true)) }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { ended(.success(false)) }
    }
}

// MARK: - views

/// A file's Save actions, as menu items or accessibility actions: Save to Photos for a video or image this device
/// plays or draws, Save to Files, and Share File… with the file itself.
struct SaveItems: View {
    let item: Saveable

    var body: some View {
        ForEach(item.destinations, id: \.self) { destination in
            Button { FileSaver.shared.save(item, to: destination) } label: {
                Label(destination.label, systemImage: destination.symbol)
            }
            .accessibilityIdentifier("save-\(destination.rawValue)")
        }
    }
}

/// The Save button: a menu of the file's Save actions.
struct SaveMenu: View {
    let item: Saveable
    /// on a picture (the full-screen view): white, on a dark circle
    var onPicture = false

    var body: some View {
        Menu { SaveItems(item: item) } label: {
            Image(systemName: "square.and.arrow.down")
                .font(onPicture ? .title3 : .subheadline.weight(.semibold))
                .foregroundStyle(onPicture ? Color.white : Tone.new)
                .padding(onPicture ? 8 : 0)
                .background { if onPicture { Circle().fill(Color.white.opacity(0.15)) } }
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Save \(item.file.name)")
        .accessibilityIdentifier("save-menu")
    }
}

/// The save under way, with its progress and Cancel, and then how it ended (Retry and Close when it failed), at the
/// bottom of the screen it was started from (the root, and the full-screen picture, which covers the root). At the
/// accessibility text sizes its words and its buttons stack, so nothing is cut.
struct SaveProgress: View {
    let saver: FileSaver
    @Environment(\.dynamicTypeSize) private var textSize

    init(saver: FileSaver? = nil) { self.saver = saver ?? .shared }

    private var stacked: Bool { textSize.isAccessibilitySize }

    var body: some View {
        if let job = saver.job, job.phase != .handing || job.destination == .photos {
            let layout = stacked ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.s))
                                 : AnyLayout(HStackLayout(spacing: Space.m))
            layout {
                words(job).frame(maxWidth: .infinity, alignment: .leading)
                buttons(job)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .frame(maxWidth: stacked ? nil : 420)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .padding(.horizontal, 16).padding(.bottom, 12)
            .transition(.move(edge: .bottom).combined(with: .opacity))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("save-progress")
            .task(id: job.phase) {
                guard case .saved = job.phase else { return }
                try? await Task.sleep(for: .seconds(2.5))
                withAnimation { saver.seen(job.id) }
            }
        }
    }

    /// what's happening, or how it ended
    @ViewBuilder private func words(_ job: FileSaver.Job) -> some View {
        switch job.phase {
        case .downloading(let received, let total):
            VStack(alignment: .leading, spacing: 4) {
                Text("Downloading \(job.name)").font(.footnote.weight(.semibold)).lineLimit(stacked ? nil : 1)
                if let total, total > 0 {
                    ProgressView(value: Double(min(received, total)), total: Double(total))
                    Text("\(Fmt.bytes(Int(received))) of \(Fmt.bytes(Int(total)))").font(.mono(.caption2)).foregroundStyle(.secondary)
                } else {
                    ProgressView()
                    Text(Fmt.bytes(Int(received))).font(.mono(.caption2)).foregroundStyle(.secondary)
                }
            }
        case .handing:
            HStack(spacing: Space.s) {
                MarkLoader().controlSize(.small)
                Text("Adding \(job.name) to Photos…").font(.footnote.weight(.medium)).lineLimit(stacked ? nil : 1)
            }
        case .saved(let words):
            HStack(spacing: Space.s) {
                Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.new)
                Text(words).font(.footnote.weight(.medium))
            }
        case .failed(let words):
            HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou)
                Text(words).font(.footnote.weight(.medium)).lineLimit(stacked ? nil : 3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("save-failure")
            }
        }
    }

    /// Cancel while it downloads; Retry and Close once it failed
    @ViewBuilder private func buttons(_ job: FileSaver.Job) -> some View {
        switch job.phase {
        case .downloading:
            Button("Cancel") { withAnimation { saver.cancel() } }
                .buttonStyle(.bordered).controlSize(.small)
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier("save-cancel")
        case .failed:
            HStack(spacing: Space.xs) {
                Button("Retry") { withAnimation { saver.retry() } }    // no Return: it answers anywhere in the window
                    .buttonStyle(.bordered).controlSize(.small)
                    .accessibilityLabel("Retry saving \(job.name)")
                    .accessibilityIdentifier("save-retry")
                Button { withAnimation { saver.seen(job.id) } } label: { Image(systemName: "xmark") }
                    .buttonStyle(.plain).frame(minWidth: 44, minHeight: 44)
                    .keyboardShortcut(.cancelAction)
                    .accessibilityLabel("Close")
                    .accessibilityIdentifier("save-close")
            }
        case .handing, .saved:
            EmptyView()
        }
    }
}

extension View {
    /// a save's progress and result over this screen (SaveProgress)
    @MainActor
    func saveProgress() -> some View {
        overlay(alignment: .bottom) { SaveProgress() }
            .animation(.default, value: FileSaver.shared.job?.phase)
    }
}
