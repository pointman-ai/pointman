import Foundation

// What a GitHub link shows, for the viewer (Support/GitHubViewer.swift; James, 649 [4424]). Nothing
// of it is in core (James, 649 [4443]): a node's `github` extension asks GitHub with the machine's own
// `gh` login, and the app asks it through core's jobs, as for any extension's command (patchbay, 649
// [4496], [4523]; pointman-ai/pointman-github). This is the one place that changes if that does; the
// shape stays.

extension BoardV1 {
    /// the extension's command that answers with a GitHubView
    static let gitHubViewJob = "github.view"

    /// A PR's or a commit's diff, or a file at a commit with its PR's change to it, and a PR's or an
    /// issue's conversation, as a job's result.
    /// Nil when no machine shows it (the job failed: a link GitHub doesn't show the machine's login, or
    /// none has `github` to take it): the link opens on GitHub.
    func gitHubView(_ url: String, in ws: String, queued: Duration = .seconds(8), at most: Duration = .seconds(45),
                    every pause: Duration = .milliseconds(400)) async throws -> GitHubView? {
        let job: Job
        do {
            job = try await newJob(Self.gitHubViewJob, params: ["url": .string(url)], in: ws)
        } catch let f as Failure where (400..<500).contains(f.status) {
            return nil                                    // core won't take it: no machine offers it
        }
        let clock = ContinuousClock(), start = clock.now
        while true {
            let now = try await self.job(job.id, in: ws)
            switch now.status {
            case "done":
                return now.result.flatMap { V1Models.decoded($0, as: GitHubView.self) }
            case "failed", "cancelled":
                return nil
            default:                                      // nobody took it, or it's taking too long
                let waited = clock.now - start
                if waited > most || (now.status == "queued" && waited > queued) {
                    _ = try? await cancel(job.id, in: ws)
                    return nil
                }
                try await Task.sleep(for: pause)
            }
        }
    }
}

/// What the viewer draws: a PR's or a commit's changed files, or a file at a commit (`file`) with
/// its PR's change to it in `files`, and a PR's or an issue's conversation (`thread`). `lines` is the
/// part a file link points at (#L10-L20).
struct GitHubView: Decodable, Equatable {
    var kind: String                // "file", "pull", "commit" or "issue"
    var repo: String
    var url: String
    var title: String
    var ref: String?
    var lines: [Int]?
    var pull: Pull?
    /// an issue link's issue: its number, title and state (open, closed)
    var issue: Pull?
    var file: File?
    var files: [FileDiff]
    /// a PR's or an issue's description, comments and reviews; nil for a commit or a file
    var thread: Thread?

    struct Pull: Decodable, Equatable {
        var number: Int
        var title: String
        var state: String           // open, draft, merged, closed
    }

    /// A PR's or an issue's conversation (James, 649 [4500]): its description, its comments, and a PR's
    /// reviews and comments on lines, each oldest first. Bodies are GitHub's markdown; an author is a
    /// login (nil for a deleted account), a time ISO 8601.
    struct Thread: Decodable, Equatable {
        var author: String?
        var body: String?
        var createdAt: String?
        var url: String?
        var comments: [Comment]
        var reviews: [Review]
        var reviewComments: [LineComment]

        struct Comment: Decodable, Equatable {
            var author: String?
            var body: String?
            var createdAt: String?
            var url: String?

            enum CodingKeys: String, CodingKey {
                case author, body, url
                case createdAt = "created_at"
            }
        }

        struct Review: Decodable, Equatable {
            var author: String?
            /// APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED or PENDING
            var state: String?
            var body: String?
            var submittedAt: String?
            /// …#pullrequestreview-<its id>
            var url: String?

            enum CodingKeys: String, CodingKey {
                case author, state, body, url
                case submittedAt = "submitted_at"
            }
        }

        /// A comment on a line of a PR's diff; a reply names the comment it answers in `inReplyTo`.
        struct LineComment: Decodable, Equatable {
            var author: String?
            var body: String?
            var createdAt: String?
            var path: String?
            var line: Int?
            /// …#discussion_r<its id>
            var url: String?
            var inReplyTo: Int?
            /// the review it was made in (GitHub's pull_request_review_id), when the view gives it
            var review: Int?

            enum CodingKeys: String, CodingKey {
                case author, body, path, line, url
                case createdAt = "created_at"
                case inReplyTo = "in_reply_to"
                case review = "review_id"
            }
        }

        init(author: String? = nil, body: String? = nil, createdAt: String? = nil, url: String? = nil,
             comments: [Comment] = [], reviews: [Review] = [], reviewComments: [LineComment] = []) {
            self.author = author
            self.body = body
            self.createdAt = createdAt
            self.url = url
            self.comments = comments
            self.reviews = reviews
            self.reviewComments = reviewComments
        }

        enum CodingKeys: String, CodingKey {
            case author, body, url, comments, reviews
            case createdAt = "created_at"
            case reviewComments = "review_comments"
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            author = try c.decodeIfPresent(String.self, forKey: .author)
            body = try c.decodeIfPresent(String.self, forKey: .body)
            createdAt = try c.decodeIfPresent(String.self, forKey: .createdAt)
            url = try c.decodeIfPresent(String.self, forKey: .url)
            comments = try c.decodeIfPresent([Comment].self, forKey: .comments) ?? []
            reviews = try c.decodeIfPresent([Review].self, forKey: .reviews) ?? []
            reviewComments = try c.decodeIfPresent([LineComment].self, forKey: .reviewComments) ?? []
        }
    }

    struct File: Decodable, Equatable {
        var path: String
        var text: String
        var language: String?
        /// only the start of a long file came
        var truncated: Bool
        /// the line `text` starts at, when it's only the part around `lines`
        var start: Int?

        init(path: String, text: String, language: String? = nil, truncated: Bool = false, start: Int? = nil) {
            self.path = path
            self.text = text
            self.language = language
            self.truncated = truncated
            self.start = start
        }

        enum CodingKeys: String, CodingKey { case path, text, language, truncated, start }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            path = try c.decode(String.self, forKey: .path)
            text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            language = try c.decodeIfPresent(String.self, forKey: .language)
            truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
            start = try c.decodeIfPresent(Int.self, forKey: .start)
        }
    }

    struct FileDiff: Decodable, Equatable, Identifiable {
        var path: String
        var previousPath: String?
        var status: String          // added, removed, modified, renamed…
        var additions: Int
        var deletions: Int
        /// GitHub's unified diff for the file; nil for a binary file or one too big to show
        var patch: String?

        var id: String { path }

        enum CodingKeys: String, CodingKey {
            case path, status, additions, deletions, patch
            case previousPath = "previous_path"
        }

        init(path: String, previousPath: String? = nil, status: String, additions: Int, deletions: Int, patch: String?) {
            self.path = path
            self.previousPath = previousPath
            self.status = status
            self.additions = additions
            self.deletions = deletions
            self.patch = patch
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            path = try c.decode(String.self, forKey: .path)
            previousPath = try c.decodeIfPresent(String.self, forKey: .previousPath)
            status = try c.decodeIfPresent(String.self, forKey: .status) ?? "modified"
            additions = try c.decodeIfPresent(Int.self, forKey: .additions) ?? 0
            deletions = try c.decodeIfPresent(Int.self, forKey: .deletions) ?? 0
            patch = try c.decodeIfPresent(String.self, forKey: .patch)
        }
    }

    init(kind: String, repo: String, url: String, title: String, ref: String? = nil, lines: [Int]? = nil,
         pull: Pull? = nil, issue: Pull? = nil, file: File? = nil, files: [FileDiff] = [], thread: Thread? = nil) {
        self.kind = kind
        self.repo = repo
        self.url = url
        self.title = title
        self.ref = ref
        self.lines = lines
        self.pull = pull
        self.issue = issue
        self.file = file
        self.files = files
        self.thread = thread
    }

    enum CodingKeys: String, CodingKey { case kind, repo, url, title, ref, lines, pull, issue, file, files, thread }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        repo = try c.decodeIfPresent(String.self, forKey: .repo) ?? ""
        url = try c.decodeIfPresent(String.self, forKey: .url) ?? ""
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        ref = try c.decodeIfPresent(String.self, forKey: .ref)
        lines = try c.decodeIfPresent([Int].self, forKey: .lines)
        pull = try c.decodeIfPresent(Pull.self, forKey: .pull)
        issue = try c.decodeIfPresent(Pull.self, forKey: .issue)
        file = try c.decodeIfPresent(File.self, forKey: .file)
        files = try c.decodeIfPresent([FileDiff].self, forKey: .files) ?? []
        thread = try c.decodeIfPresent(Thread.self, forKey: .thread)
    }
}
