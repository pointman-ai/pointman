import Foundation

// An agent's voice in calls (VOICE-8; James picked Kokoro's fixed voices, one per agent, thread 17032 [17048]). The voices
// and their samples come from the voice extension on the agent's own machine, where its calls run (`voice.voices`,
// `voice.sample`: patchbay [17604]); a pick goes to core, which keeps one agent per voice in a workspace (PATCH
// …/agents/{handle} with only `voice` and `voice_speed`; a 409 names the agent that has it). The picker is
// Profiles/VoicePicker.swift. Shared with the Mac.

/// One of the voices the extension offers: Kokoro's id ("af_heart"), its name, its language and gender.
struct VoiceOption: Decodable, Hashable, Identifiable {
    let id: String
    let name: String
    let language: String
    let gender: String
}

/// `voice.voices`' answer: the voices, best first, and whether the model is on the machine yet. While it downloads,
/// `ready` is false and `progress` runs 0–1.
struct VoiceList: Equatable {
    var ready: Bool
    var progress: Double?
    var voices: [VoiceOption]

    init(ready: Bool, progress: Double? = nil, voices: [VoiceOption]) {
        self.ready = ready
        self.progress = progress
        self.voices = voices
    }

    /// nil for an answer without `ready`; a voice the app can't read is left out.
    init?(_ result: JSONValue) {
        guard let o = result.object, let ready = o["ready"]?.bool else { return nil }
        var listed: [JSONValue] = []
        if case .array(let a)? = o["voices"] { listed = a }
        let voices: [VoiceOption] = listed.compactMap { v in
            guard let v = v.object, let id = v["id"]?.string, AgentVoices.isID(id) else { return nil }
            return VoiceOption(id: id, name: v["name"]?.string ?? AgentVoices.name(of: id),
                               language: v["language"]?.string ?? "", gender: v["gender"]?.string ?? "")
        }
        self.init(ready: ready, progress: o["progress"]?.double.map { min(max($0, 0), 1) }, voices: voices)
    }
}

/// `voice.sample`'s answer: the file it published (a 24 kHz mono WAV of about 3 s), for the voice and speed it spoke at.
struct VoiceSample: Equatable {
    let assetID: Int
    let voice: String
    let speed: Double
    let seconds: Double

    init(assetID: Int, voice: String, speed: Double, seconds: Double) {
        self.assetID = assetID
        self.voice = voice
        self.speed = speed
        self.seconds = seconds
    }

    init?(_ result: JSONValue) {
        guard let o = result.object, let id = o["asset_id"]?.int, let voice = o["voice"]?.string else { return nil }
        self.init(assetID: id, voice: voice, speed: o["speed"]?.double ?? 1, seconds: o["seconds"]?.double ?? 0)
    }

    /// What the job takes: the voice, the speed, and the agent's name for "Hi, I'm <name>…".
    static func params(voice: String, speed: Double, name: String) -> [String: Any] {
        ["voice": voice, "speed": AgentVoices.decimal(speed), "name": name]
    }
}

/// What a pick sends core: only what changed. A voice of `.some(nil)` takes it away; a speed of `.some(nil)` puts it
/// back to 1.
struct VoiceChange: Equatable {
    var voice: String??
    var speed: Double??

    var isEmpty: Bool { voice == nil && speed == nil }

    /// UpdateAgent's request: each field changed in the mask, a cleared one with no value (core puts it back to none,
    /// or the speed to 1); a speed as the decimal shown.
    func request(_ handle: String) -> Components.Schemas.UpdateAgentRequest {
        var a = Components.Schemas.Agent(), mask: [String] = []
        if let voice { a.voice = voice; mask.append("voice") }
        if let speed { a.voiceSpeed = speed.map { AgentVoices.decimal($0).doubleValue }; mask.append("voiceSpeed") }
        return .init(agent: .init(handle: handle), changes: a, updateMask: mask.joined(separator: ","))
    }
}

/// Where the picker gets what it shows and saves a pick: core and the agent's machine (`live`), or a stand-in (tests,
/// keys-smoke, renders), so nothing of theirs reaches a board or a node.
struct VoiceDesk {
    /// `voice.voices` on the agent's machine
    var voices: () async throws -> VoiceList
    /// a sample's audio, a WAV: `voice.sample` in this voice at this speed, saying "Hi, I'm <name>…"
    var sample: (_ voice: String, _ speed: Double) async throws -> Data
    /// the workspace's agents, for who has which voice
    var agents: () async throws -> [BoardV1.Agent]
    /// sends a change to core; the agent as it is after
    var save: (_ change: VoiceChange) async throws -> BoardV1.Agent

    /// The desk the profile opens the picker with: `live` but in tests and keys-smoke, which put a stand-in here.
    @MainActor static var make: (API, BoardV1.Agent) -> VoiceDesk = live

    /// Core, and the voice extension's jobs on the agent's machine.
    static func live(_ api: API, _ agent: BoardV1.Agent) -> VoiceDesk {
        let machine = agent.machine, handle = agent.handle, name = agent.name
        return VoiceDesk(
            voices: {
                let got = try await api.runCommand("voice.voices", machine: machine)
                guard let list = VoiceList(got) else { throw CommandFailed(message: "The voice extension's answer had no voices.") }
                return list
            },
            sample: { voice, speed in
                // the first in a fresh environment takes about 90 s (loupe, thread 17032 [18883]), the first after the
                // model loads about 5.5 s, and one asked before comes back at once
                let got = try await api.runCommand("voice.sample", machine: machine,
                                                   params: VoiceSample.params(voice: voice, speed: speed, name: name), wait: .seconds(180))
                guard let sample = VoiceSample(got) else { throw CommandFailed(message: "The voice extension's answer had no sample.") }
                return try await api.audio(asset: sample.assetID)
            },
            agents: { try await api.agents() },
            save: { change in try await api.setVoice(handle, change) })
    }
}

extension Notification.Name {
    /// object: an agent's handle, whose profile opens its voice picker (the Mac's Choose Voice…, ⌥⌘V)
    static let chooseVoice = Notification.Name("mb.chooseVoice")
}

enum AgentVoices {
    /// core's bounds for `voice_speed`, and the picker's step
    static let speeds: ClosedRange<Double> = 0.5...2
    static let step = 0.1

    /// A voice id as core takes it: 1–32 of a-z, 0-9 and _.
    static func isID(_ id: String) -> Bool {
        (1...32).contains(id.count) && id.allSatisfy { ("a"..."z").contains($0) || ("0"..."9").contains($0) || $0 == "_" }
    }

    /// A speed within core's bounds, to the step (tenths, so 1.2 is the double nearest it): 1.23 → 1.2, 3 → 2.
    static func speed(_ s: Double) -> Double {
        guard s.isFinite else { return 1 }
        return (min(max(s, speeds.lowerBound), speeds.upperBound) * 10).rounded() / 10
    }

    /// `steps` steps faster (or slower, below 0), within the bounds.
    static func nudge(_ s: Double, by steps: Int) -> Double { speed(speed(s) + Double(steps) * step) }

    /// "1.2×", "1×"
    static func speedLabel(_ s: Double) -> String { String(format: "%g×", (speed(s) * 10).rounded() / 10) }

    /// As the extension names one when the list isn't here: af_heart → Heart.
    static func name(of id: String) -> String {
        let word = id.split(separator: "_", maxSplits: 1).last.map(String.init) ?? id
        return word.prefix(1).uppercased() + word.dropFirst()
    }

    /// "American", "British", or the language as it came.
    static func accent(_ language: String) -> String {
        switch language {
        case "en-US": "American"
        case "en-GB": "British"
        default: language
        }
    }

    /// "American · female"
    static func detail(_ v: VoiceOption) -> String {
        [accent(v.language), v.gender].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// The Voice row's words: "Heart · 1.2×", or none yet.
    static func summary(_ agent: BoardV1.Agent, in list: VoiceList? = nil) -> String {
        guard let id = agent.voice, !id.isEmpty else { return "None yet" }
        let called = list?.voices.first { $0.id == id }?.name ?? Self.name(of: id)
        return "\(called) · \(speedLabel(agent.voiceSpeed ?? 1))"
    }

    /// Who has each voice, but `handle`: voice id → the agent's handle.
    static func taken(_ agents: [BoardV1.Agent], except handle: String) -> [String: String] {
        var out: [String: String] = [:]
        for a in agents where a.handle.caseInsensitiveCompare(handle) != .orderedSame {
            if let v = a.voice, !v.isEmpty, out[v] == nil { out[v] = a.handle }
        }
        return out
    }

    /// What picking `voice` at `speed` sends: only what's different from the agent now; empty when nothing is.
    static func change(from agent: BoardV1.Agent, voice: String?, speed: Double) -> VoiceChange {
        var c = VoiceChange()
        if voice != agent.voice { c.voice = .some(voice) }
        let now = Self.speed(agent.voiceSpeed ?? 1), new = Self.speed(speed)
        if voice != nil, abs(new - now) > step / 2 { c.speed = .some(new) }
        return c
    }

    /// What to say when a pick isn't saved, and whether the picker turns read-only: a 403 is someone who isn't an owner
    /// or admin (their role changed since the profile opened); anything else (the 409 naming who has the voice, a 422)
    /// as core says it.
    static func problem(_ error: Error, handle: String) -> (message: String, readOnly: Bool) {
        let status: Int? = switch error {
        case APIError.http(let code, _): code
        case let e as BoardV1.Failure: e.status
        default: nil
        }
        if status == 403 { return ("Only owners and admins can change @\(handle)'s voice.", true) }
        return (LoadFailure(error).message, false)
    }

    /// The decimal a speed is sent as: 1.2, never 1.2000000000000002.
    static func decimal(_ s: Double) -> NSDecimalNumber { NSDecimalNumber(string: String(format: "%.1f", speed(s))) }
}
