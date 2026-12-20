import AVFoundation
import SwiftUI

// The voice picker (VOICE-8; Profiles/AgentVoice.swift): an agent's voice in calls and how fast it speaks. The Voice row
// in How it runs shows both and opens the picker for owners and admins; others see the row as it is. Each voice has its
// name, accent and gender and a play button for a sample saying "Hi, I'm <name>…" (a spinner while it's made: the first
// after the model loads takes about 5.5 s); one another agent has is marked with its name and can't be picked. While the
// model downloads, its progress shows instead of the list. On the Mac it's the `voice` place's keys (keys.toml): ↑↓
// through the voices, Space plays, Return picks, ⌥←/→ the speed, Esc closes. Shared with the Mac.

/// The Voice row: "Heart · 1.2×", opening the picker for owners and admins.
struct AgentVoiceRow: View {
    let agent: BoardV1.Agent
    let canEdit: Bool
    let open: () -> Void

    var body: some View {
        if canEdit {
            Button(action: open) {
                HStack {
                    Text("Voice").foregroundStyle(.primary)
                    Spacer(minLength: Space.s)
                    Text(AgentVoices.summary(agent)).foregroundStyle(.secondary)
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Voice: \(AgentVoices.summary(agent)). Change it")
            .accessibilityIdentifier("agent-voice")
        } else {
            LabeledContent("Voice", value: AgentVoices.summary(agent))
                .accessibilityIdentifier("agent-voice")
        }
    }
}

/// The picker, in a sheet: the voices on the agent's machine and the speed. Picking one (a tap, or Return on the Mac)
/// saves it with the speed and closes; one another agent has can't be picked.
struct VoicePicker: View {
    /// the agent as the profile has it
    let agent: BoardV1.Agent
    let desk: VoiceDesk
    /// the agent as core has it after a pick
    let saved: (BoardV1.Agent) -> Void
    let close: () -> Void

    @State private var list: VoiceList?
    @State private var failure: String?
    /// voice id → the handle of the agent that has it
    @State private var taken: [String: String] = [:]
    /// the row the keys are on (the Mac's), or a click's
    @State private var selected: String?
    @State private var speed = 1.0
    /// why the last pick wasn't saved
    @State private var problem: String?
    /// core said this isn't an owner or admin (their role changed since the profile opened)
    @State private var readOnly = false
    @State private var saving = false
    @State private var loads = 0
    @State private var player: VoicePlayer

    /// `player`: a stand-in's for renders, which show a sample on its way
    @MainActor init(agent: BoardV1.Agent, desk: VoiceDesk, saved: @escaping (BoardV1.Agent) -> Void, close: @escaping () -> Void,
                    player: VoicePlayer? = nil) {
        self.agent = agent
        self.desk = desk
        self.saved = saved
        self.close = close
        _player = State(initialValue: player ?? VoicePlayer())
    }

    var body: some View {
        NavigationStack {
            content
                .navigationTitle("Voice for @\(agent.handle)")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Done", action: close).keyboardShortcut(.cancelAction)
                    }
                }
        }
        .task(id: loads) { await load() }
        .onDisappear { player.stop() }
    }

    @ViewBuilder private var content: some View {
        if let failure {
            VStack(spacing: Space.m) {
                Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                    .multilineTextAlignment(.center)
                if agent.machine != nil { Button("Try Again") { self.failure = nil; loads += 1 } }
            }
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("voice-failure")
        } else if let list, !list.ready {
            downloading(list.progress)
        } else if let list {
            voices(list)
        } else {
            MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // MARK: the parts

    /// The model's download on the agent's machine, instead of the list.
    private func downloading(_ progress: Double?) -> some View {
        VStack(spacing: Space.m) {
            Image(systemName: "arrow.down.circle").font(.largeTitle).foregroundStyle(.secondary).accessibilityHidden(true)
            Text("Downloading the voice model").font(.headline)
            ProgressView(value: progress ?? 0).frame(maxWidth: 280)
            Text("\(Int(((progress ?? 0) * 100).rounded()))% on \(agent.machine ?? "its machine"). The voices show here once it's in.")
                .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("voice-downloading")
    }

    @ViewBuilder private func voices(_ list: VoiceList) -> some View {
        List {
            if problem != nil || player.failure != nil || player.slow || saving {
                Section { notes }
            }
            // the speed first: 28 voices put it out of sight below them
            Section {
                speedControl
            } header: {
                Text("Speed")
            } footer: {
                Text("How fast @\(agent.handle) speaks in calls, and in the samples here.")
            }
            Section {
                ForEach(list.voices) { v in
                    row(v).contentShape(Rectangle()).onTapGesture { pick(v.id) }
                }
            } header: {
                Text(voicesOn).linksLeaveSheet()
            } footer: {
                Text(readOnly ? "Owners and admins pick its voice." : "▶ plays a sample. Tap a voice to give it to @\(agent.handle).")
            }
        }
    }

    /// "Voices on mac-m4", the machine opening its page (MB-660)
    private var voicesOn: AttributedString {
        guard let machine = agent.machine else { return AttributedString("Voices on its machine") }
        var name = AttributedString(machine)
        name.link = RefTarget.machine(machine).url
        return AttributedString("Voices on ") + name
    }

    /// One voice: play, its name, accent and gender, then who has it, or a check for the agent's own.
    private func row(_ v: VoiceOption) -> some View {
        let owner = taken[v.id]
        let current = v.id == agent.voice
        return HStack(spacing: Space.m) {
            play(v)
            VStack(alignment: .leading, spacing: 2) {
                Text(v.name).fontWeight(current ? .semibold : .regular)
                Text(AgentVoices.detail(v)).font(.caption).foregroundStyle(.secondary)
            }
            .opacity(owner == nil ? 1 : 0.5)
            Spacer(minLength: Space.s)
            if let owner {
                RefLink(Ref.member(owner)) {          // who has it: their profile (MB-660)
                    (Text("@\(owner)").foregroundStyle(Tone.new) + Text(" has it").foregroundStyle(.secondary)).font(.caption)
                }
                .linksLeaveSheet()
            } else if current {
                Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(.tint).accessibilityLabel("Its voice now")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("voice-\(v.id)")
    }

    private func play(_ v: VoiceOption) -> some View {
        Button { player.toggle(v.id, speed: speed, desk: desk) } label: {
            Group {
                if player.loading == v.id {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: player.playing == v.id ? "stop.circle.fill" : "play.circle.fill")
                        .font(.title2).foregroundStyle(.tint)
                }
            }
            .frame(width: 28, height: 28)
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(player.playing == v.id ? "Stop \(v.name)'s sample" : "Play a sample of \(v.name)")
    }

    private var speedControl: some View {
        HStack(spacing: Space.m) {
            Image(systemName: "tortoise").foregroundStyle(.secondary).accessibilityHidden(true)
            Slider(value: Binding(get: { speed }, set: { speed = AgentVoices.speed($0) }), in: AgentVoices.speeds, step: AgentVoices.step)
                .accessibilityLabel("Speed")
                .accessibilityValue(AgentVoices.speedLabel(speed))
            Image(systemName: "hare").foregroundStyle(.secondary).accessibilityHidden(true)
            Text(AgentVoices.speedLabel(speed)).monospacedDigit().frame(minWidth: 36, alignment: .trailing)
                .accessibilityIdentifier("voice-speed")
        }
        .disabled(readOnly)
    }

    /// Why the last pick or sample didn't go, as it was said; and, past a 403, that only owners and admins pick.
    @ViewBuilder private var notes: some View {
        if let said = problem ?? player.failure {
            Label(said, systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(Tone.needsYou)
                .accessibilityIdentifier("voice-problem")
        }
        if player.slow, let v = player.loading {
            Text("Making \(AgentVoices.name(of: v))'s sample on \(agent.machine ?? "its machine"): the first one there can take a minute or two.")
                .font(.callout).foregroundStyle(.secondary)
        }
        if saving {
            HStack(spacing: Space.s) { MarkLoader().controlSize(.small); Text("Saving…").foregroundStyle(.secondary) }
        }
    }

    // MARK: what it does

    private func load() async {
        speed = AgentVoices.speed(agent.voiceSpeed ?? 1)
        guard agent.machine != nil else {
            failure = "@\(agent.handle) has no machine yet: give it one under How it runs, and its voices show here."
            return
        }
        async let others = try? desk.agents()
        while !Task.isCancelled {
            do {
                let got = try await desk.voices()
                list = got
                // a row for the keys as the list comes (the agent's own voice, else the first), not once the other
                // agents are in: a list with no row took no Return
                if !got.voices.contains(where: { $0.id == selected }) {
                    selected = got.voices.contains { $0.id == agent.voice } ? agent.voice : got.voices.first?.id
                }
                if got.ready { break }
            } catch {
                failure = LoadFailure(error).message
                break
            }
            try? await Task.sleep(for: .seconds(2))              // the model downloading: ask again
        }
        if let all = await others { taken = AgentVoices.taken(all, except: agent.handle) }
        // one another agent has is no place to start, but for this agent's own
        if let s = selected, s != agent.voice, taken[s] != nil, let free = list?.voices.first(where: { taken[$0.id] == nil }) {
            selected = free.id
        }
    }

    /// Saves `voice` (with the speed) and closes; one another agent has, or nothing changed, saves nothing.
    private func pick(_ voice: String) {
        guard !saving, !readOnly else { return }
        if let owner = taken[voice] {
            let name = list?.voices.first { $0.id == voice }?.name ?? AgentVoices.name(of: voice)
            problem = "@\(owner) has \(name) already: pick another."
            return
        }
        let change = AgentVoices.change(from: agent, voice: voice, speed: speed)
        guard !change.isEmpty else { return close() }
        saving = true
        problem = nil
        Task {
            defer { saving = false }
            do {
                saved(try await desk.save(change))
                close()
            } catch {
                let said = AgentVoices.problem(error, handle: agent.handle)
                problem = said.message
                if said.readOnly { readOnly = true }
                // a 409: someone took it since the list came, so mark who has what again
                if let all = try? await desk.agents() { taken = AgentVoices.taken(all, except: agent.handle) }
            }
        }
    }
}

/// Plays samples one at a time: a voice's is made (a spinner meanwhile), kept for the picker's life by voice and speed,
/// and played; pressing play again, or on another voice, stops it.
@MainActor @Observable final class VoicePlayer: NSObject, AVAudioPlayerDelegate {
    private(set) var loading: String?
    /// a sample on its way for a while: the first in a fresh environment takes about 90 s (loupe, channel 17032 [18883])
    private(set) var slow = false
    private(set) var playing: String?
    /// the last sample that didn't come, as the extension said why
    private(set) var failure: String?
    @ObservationIgnored private var kept: [String: Data] = [:]
    @ObservationIgnored private var audio: AVAudioPlayer?
    @ObservationIgnored private var making: Task<Void, Never>?

    func toggle(_ voice: String, speed: Double, desk: VoiceDesk) {
        let again = loading == voice || playing == voice
        stop()
        guard !again else { return }
        failure = nil
        let speed = AgentVoices.speed(speed), key = "\(voice) \(AgentVoices.speedLabel(speed))"
        if let data = kept[key] { return play(data, voice) }
        loading = voice
        making = Task {
            let wait = Task { @MainActor in
                try await Task.sleep(for: .seconds(5))
                if loading == voice { slow = true }
            }
            defer { wait.cancel() }
            do {
                let data = try await desk.sample(voice, speed)
                guard !Task.isCancelled else { return }
                kept[key] = data
                loading = nil
                slow = false
                play(data, voice)
            } catch {
                guard !Task.isCancelled else { return }
                loading = nil
                slow = false
                failure = LoadFailure(error).message
            }
        }
    }

    func stop() {
        making?.cancel()
        making = nil
        audio?.stop()
        audio = nil
        loading = nil
        slow = false
        playing = nil
    }

    private func play(_ data: Data, _ voice: String) {
        do {
            let p = try AVAudioPlayer(data: data)
            p.delegate = self
            audio = p
            p.play()
            playing = voice
        } catch {
            failure = "That sample can't be played: \(LoadFailure(error).message)"
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        let done = ObjectIdentifier(player)
        Task { @MainActor in
            guard let audio = self.audio, ObjectIdentifier(audio) == done else { return }
            self.audio = nil
            self.playing = nil
        }
    }
}
