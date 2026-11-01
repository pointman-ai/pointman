import AppKit
import SwiftUI

// The voice picker's keys (VOICE-8, keys.toml's voice.*; loupe, thread 17032 [18842]): @ux2's picker (Heart at 1.2×) in a
// window of its own off screen, taking real keyDowns, its voices, samples and saves from a stand-in desk: no board, no
// node, and the samples are silence. ↑↓ and j/k move through the voices, Space plays the one the keys are on (and stops
// it; a second play of one comes from what's kept), ⌥←/→ change the speed within 0.5–2, Return picks: one @scene has is
// refused here; core's 409 (@loupe took Emma since the list came) is said as it comes and Emma is marked @loupe's after it;
// a free one is saved with the speed and closes the picker. Esc closes without saving; a 403 turns it read-only; while the
// model downloads, the progress shows instead of the list, and the list once it's in. In the main window, ⌥⌘V (Choose
// Voice…, profile.choose_voice) opens the picker from an agent's profile, and does nothing on a person's. What it shows
// is read from VoicePickerProbe. With KEYS_SMOKE_SHOTS set: the profile with its Voice row, the picker with a sample on its
// way, a 409 said, and the download, by day and by night. `KEYS_SMOKE_ONLY=voice` runs just these.

/// A stand-in desk's record: each sample asked and each save's body, as "sample af_heart 1.2" and "save {…}".
final class VoiceDeskLog: @unchecked Sendable {
    let lines = Locked<[String]>([])
    func note(_ line: String) { lines.withLock { $0.append(line) } }
    var all: [String] { lines.withLock { $0 } }
    func clear() { lines.withLock { $0.removeAll() } }
}

/// `seconds` of silence as the extension's samples are: a 24 kHz mono 16-bit WAV.
func silentWAV(seconds: Double = 3, rate: Int = 24_000) -> Data {
    let samples = Int(Double(rate) * seconds)
    var d = Data()
    func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
    func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { d.append(contentsOf: $0) } }
    d.append(contentsOf: Array("RIFF".utf8)); u32(UInt32(36 + samples * 2)); d.append(contentsOf: Array("WAVE".utf8))
    d.append(contentsOf: Array("fmt ".utf8)); u32(16); u16(1); u16(1); u32(UInt32(rate)); u32(UInt32(rate * 2)); u16(2); u16(16)
    d.append(contentsOf: Array("data".utf8)); u32(UInt32(samples * 2)); d.append(Data(count: samples * 2))
    return d
}

@MainActor func voiceChecks(model: AppModel, nav: Navigator, main: SmokeWindow) async {
    let voices: [VoiceOption] = [
        .init(id: "af_heart", name: "Heart", language: "en-US", gender: "female"),
        .init(id: "af_bella", name: "Bella", language: "en-US", gender: "female"),
        .init(id: "bf_emma", name: "Emma", language: "en-GB", gender: "female"),
        .init(id: "am_fenrir", name: "Fenrir", language: "en-US", gender: "male"),
        .init(id: "am_michael", name: "Michael", language: "en-US", gender: "male"),
        .init(id: "bm_george", name: "George", language: "en-GB", gender: "male"),
        .init(id: "bm_fable", name: "Fable", language: "en-GB", gender: "male"),
        .init(id: "af_sky", name: "Sky", language: "en-US", gender: "female"),
    ]
    // as ListAgents and GetAgent answer them
    let agentsJSON = """
    [{"id": "mem_12", "handle": "ux2", "name": "UX2", "machine": {"name": "mac-m4"}, "voice": "af_heart", "voiceSpeed": 1.2},
     {"id": "mem_14", "handle": "scene", "name": "Scene", "machine": {"name": "nixos"}, "voice": "af_bella", "voiceSpeed": 1},
     {"id": "mem_15", "handle": "cairn", "name": "Cairn", "machine": {"name": "mac-m4"}, "voice": "bm_george"}]
    """
    let loupeJSON = #"{"id": "mem_16", "handle": "loupe", "name": "Loupe", "machine": {"name": "mac-m4"}, "voice": "bf_emma"}"#
    guard let all = (try? BoardV1.decode([Components.Schemas.Agent].self, from: Data(agentsJSON.utf8)))?
            .compactMap({ BoardV1.Agent($0, linked: .none) }), let ux2 = all.first,
          let loupe = (try? BoardV1.decode(Components.Schemas.Agent.self, from: Data(loupeJSON.utf8))).flatMap({ BoardV1.Agent($0, linked: .none) }) else {
        check("voice: the stand-in agents", false)
        return
    }
    // @loupe takes Emma after the list came: core's 409 names it, and the agents asked for after it have it
    let taken409 = "@loupe has the voice bf_emma already: one agent per voice in a workspace."
    let emmaTaken = Locked(false)
    let log = VoiceDeskLog()
    /// closed (false) while a check wants to see the spinner: the stand-in holds its sample until the check has seen it, however
    /// late the main actor gets to look (nov01-d's run read `loading` 0.1 s after Space and found the sample already in)
    let sampleGate = Locked(true)
    /// `answers`: voice.voices' answers in turn, the last one kept; `refuse`: a save's status for a voice
    func desk(_ answers: [VoiceList], refuse: [String: Int] = [:]) -> VoiceDesk {
        let asks = Locked(0)
        return VoiceDesk(
            voices: {
                let n = asks.withLock { (n: inout Int) -> Int in
                    n += 1
                    return n - 1
                }
                return answers[min(n, answers.count - 1)]
            },
            sample: { voice, speed in
                log.note("sample \(voice) \(AgentVoices.speedLabel(speed))")
                try await Task.sleep(for: .milliseconds(300))
                for _ in 0..<250 where !sampleGate.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(20)) }   // 5 s at most
                return silentWAV()
            },
            agents: { emmaTaken.withLock { $0 } ? all + [loupe] : all },
            save: { change in
                let encoder = JSONEncoder()
                encoder.outputFormatting = .sortedKeys
                let body = String(decoding: (try? encoder.encode(change.request("ux2"))) ?? Data(), as: UTF8.self)
                log.note("save \(body)")
                let voice = change.voice.flatMap { $0 } ?? ux2.voice ?? ""
                switch refuse[voice] {
                case 409:
                    emmaTaken.withLock { $0 = true }
                    throw APIError.http(409, taken409)
                case 403: throw APIError.http(403, "Owners and admins only.")
                default: break
                }
                var a = ux2
                if let v = change.voice { a.voice = v }
                if let s = change.speed { a.voiceSpeed = s ?? 1 }
                return a
            })
    }
    let ready = VoiceList(ready: true, voices: voices)

    VoicePickerProbe.on = true
    defer { VoicePickerProbe.on = false }
    var closed = 0
    var saved: BoardV1.Agent?
    let rect = NSRect(x: -9000, y: 100, width: 520, height: 680)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("voice-smoke")          // not the main window: PanelKeys leaves it be
    window.isReleasedWhenClosed = false
    defer { window.orderOut(nil) }
    /// a picker of its own (a new one each time, as the sheet makes one)
    func open(_ d: VoiceDesk, player: VoicePlayer? = nil) async {
        VoicePickerProbe.seen = nil
        window.contentView = NSHostingView(rootView: VoicePicker(agent: ux2, desk: d, saved: { saved = $0 }, close: { closed += 1 },
                                                                 player: player)
            .environment(model)
            .background(Color(nsColor: .windowBackgroundColor))
            .lookScheme())
        window.setFrame(rect, display: true)
        window.orderFrontRegardless()
        window.makeKey()
        await settle(1.2)
    }
    func seen() -> VoicePickerProbe.Seen? { VoicePickerProbe.seen }
    func keys(_ specs: String...) async {
        for s in specs { await press(s, window: window, gap: 0.12) }
        await settle(0.3)
    }
    func shots(_ name: String, of w: NSWindow) async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
            w.appearance = nil
        }
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            UserDefaults.standard.set(look == "light" ? "day" : "night", forKey: Look.key)     // Pointman's Day and Night
            ActiveLook.shared.reload()
            w.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            guard let image = capture(w) else { continue }
            let url = URL(fileURLWithPath: dir).appending(path: "mac-voice-\(name)-\(look).png")
            try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            print("shot:", url.path)
        }
    }

    // the list, @ux2's own voice and speed to start from, who has which, and the keys on the list. The Space check reads
    // its player: what a sample's arrival changes shows in the probe only once the window draws, which waits with the
    // display asleep (the keys draw at once)
    let player = VoicePlayer()
    await open(desk([ready]), player: player)
    let start = seen()
    check("voice: the picker lists the voices, starts on @ux2's own (Heart, 1.2×) with the keys, and marks @scene's and @cairn's",
          start?.voices == voices.map(\.id) && start?.selected == "af_heart" && abs((start?.speed ?? 0) - 1.2) < 0.001
            && start?.taken == ["af_bella": "scene", "bm_george": "cairn"] && start?.keys == true && start?.downloading == false,
          "voices \(start?.voices.count ?? 0), on \(start?.selected ?? "none"), speed \(start?.speed ?? 0), taken \(start?.taken ?? [:]), "
            + "keys \(start?.keys ?? false)")

    // ↓ ↓ ↑, then j and k
    await keys("down", "down")
    let downTwo = seen()?.selected
    await keys("up")
    let upOne = seen()?.selected
    await keys("j")
    let j = seen()?.selected
    await keys("k", "k", "k")
    check("voice: ↓↑ and j/k move through the voices, and stop at the top",
          downTwo == "bf_emma" && upOne == "af_bella" && j == "bf_emma" && seen()?.selected == "af_heart",
          "↓↓ → \(downTwo ?? "none"), ↑ → \(upOne ?? "none"), j → \(j ?? "none"), k×3 → \(seen()?.selected ?? "none")")

    // Space: a sample at the speed set (a spinner while it's made), Space again stops it, and a third comes from what's kept
    log.clear()
    sampleGate.withLock { $0 = false }
    await press("space", window: window)
    for _ in 0..<40 where player.loading == nil { await settle(0.05) }       // the spinner, held until it's been seen
    let making = player.loading
    sampleGate.withLock { $0 = true }
    for _ in 0..<40 where player.playing == nil { await settle(0.05) }
    let playing = player.playing
    await keys("space")
    let stopped = player.playing
    await keys("space")
    let again = player.playing
    await keys("space")
    check("voice: Space plays Heart's sample at 1.2× (a spinner first), Space stops it, and playing it again asks for nothing new",
          making == "af_heart" && playing == "af_heart" && stopped == nil && again == "af_heart" && log.all == ["sample af_heart 1.2×"],
          "making \(making ?? "none"), then \(playing ?? "none"), Space → \(stopped ?? "stopped"), Space → \(again ?? "none"), asked \(log.all), "
            + "said \(player.failure ?? "nothing")")

    // ⌥→ and ⌥←, within 0.5–2
    await keys("opt+right", "opt+right", "opt+right")
    let faster = seen()?.speed ?? 0
    for _ in 0..<20 { await press("opt+right", window: window, gap: 0.04) }
    await settle(0.3)
    let top = seen()?.speed ?? 0
    for _ in 0..<20 { await press("opt+left", window: window, gap: 0.04) }
    await settle(0.3)
    let bottom = seen()?.speed ?? 0
    for _ in 0..<8 { await press("opt+right", window: window, gap: 0.06) }
    await settle(0.3)
    check("voice: ⌥→ and ⌥← change the speed a step at a time, from 0.5 to 2",
          abs(faster - 1.5) < 0.001 && abs(top - 2) < 0.001 && abs(bottom - 0.5) < 0.001 && abs((seen()?.speed ?? 0) - 1.3) < 0.001,
          "⌥→×3 → \(faster), ⌥→×20 → \(top), ⌥←×20 → \(bottom), ⌥→×8 → \(seen()?.speed ?? 0)")

    // Return on @scene's Bella: refused here, nothing sent
    log.clear()
    await keys("down", "enter")
    let refused = seen()?.problem
    check("voice: Return on a voice @scene has says so and sends nothing",
          seen()?.selected == "af_bella" && refused == "@scene has Bella already: pick another." && log.all.isEmpty && closed == 0,
          "on \(seen()?.selected ?? "none"), said \(refused ?? "nothing"), sent \(log.all), closed \(closed)")

    // Return on Emma, which core says @loupe took since the list came: its 409 as it comes, still open, and Emma marked
    // @loupe's once the agents are asked for again
    await open(desk([ready], refuse: ["bf_emma": 409]))
    log.clear()
    await keys("down", "down", "opt+left")
    await keys("enter")
    for _ in 0..<40 where seen()?.taken["bf_emma"] == nil { await settle(0.05) }
    let conflict = seen()?.problem
    check("voice: core's 409 is said as it comes, the picker stays open, the pick sent the voice and speed, and Emma is @loupe's after",
          conflict == taken409 && closed == 0 && log.all == [#"save {"agent":{"name":"ux2"},"changes":{"voice":"bf_emma","voiceSpeed":1.1},"updateMask":"voice,voiceSpeed"}"#]
            && seen()?.taken["bf_emma"] == "loupe",
          "said \(conflict ?? "nothing"), closed \(closed), sent \(log.all), Emma's \(seen()?.taken["bf_emma"] ?? "nobody's")")
    await shots("409", of: window)

    // Return on Fenrir: saved with the speed, and closed
    log.clear()
    await keys("down", "opt+right", "opt+right")
    await keys("enter")
    await settle(0.4)
    check("voice: Return on a free voice saves it with the speed and closes the picker",
          closed == 1 && saved?.voice == "am_fenrir" && abs((saved?.voiceSpeed ?? 0) - 1.3) < 0.001
            && log.all == [#"save {"agent":{"name":"ux2"},"changes":{"voice":"am_fenrir","voiceSpeed":1.3},"updateMask":"voice,voiceSpeed"}"#],
          "closed \(closed), saved \(saved?.voice ?? "none") at \(saved?.voiceSpeed ?? 0), sent \(log.all)")

    // Esc closes without a save; Return on its own voice at its own speed sends nothing either
    await open(desk([ready]))
    log.clear()
    await keys("escape")
    let escaped = closed
    await keys("enter")
    check("voice: Esc closes without saving, and Return on its own voice at its own speed sends nothing",
          escaped == 2 && closed == 3 && log.all.isEmpty, "Esc → closed \(escaped), Return → closed \(closed), sent \(log.all)")

    // a 403 (the role changed since the profile opened): read-only after
    await open(desk([ready], refuse: ["af_sky": 403]))
    log.clear()
    await keys("shift+g")                                             // not a voice key: stays on Heart
    for _ in 0..<7 { await press("down", window: window, gap: 0.06) }
    await keys("enter")
    await settle(0.3)
    let readOnly = seen()
    await keys("opt+right", "up", "enter")
    check("voice: a 403 says only owners and admins change it, and the picker is read-only after",
          readOnly?.selected == "af_sky" && readOnly?.readOnly == true && readOnly?.problem == "Only owners and admins can change @ux2's voice."
            && log.all.count == 1 && abs((seen()?.speed ?? 0) - 1.2) < 0.001 && closed == 3,
          "on \(readOnly?.selected ?? "none"), read-only \(readOnly?.readOnly ?? false), said \(readOnly?.problem ?? "nothing"), "
            + "sent \(log.all.count), speed \(seen()?.speed ?? 0)")

    // the model downloading: its progress instead of the list, then the list once it's in (asked again every 2 s)
    let downloading = VoiceList(ready: false, progress: 0.4, voices: voices)
    await open(desk([downloading, downloading, ready]))
    let waiting = seen()
    await shots("downloading", of: window)
    for _ in 0..<40 where seen()?.downloading != false { await settle(0.2) }
    await settle(0.3)
    check("voice: while the model downloads its progress shows instead of the list, and the list once it's in",
          waiting?.downloading == true && seen()?.downloading == false && seen()?.selected == "af_heart" && seen()?.keys == true,
          "first \(waiting?.downloading == true ? "downloading" : "not downloading"), then \(seen()?.downloading == false ? "the list" : "still downloading"), "
            + "on \(seen()?.selected ?? "none")")

    // ⌥⌘V (Choose Voice…) in the main window: the picker from @ux2's profile on top of the pages, nothing from a person's.
    // Its core, its members and its desk are stand-ins, put back after.
    if let api = model.api {
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            for (handle, kind) in [("ux2", "KIND_AGENT"), ("james", "KIND_PERSON")] where path.contains("/members/\(handle)") {   // GetProfile
                return (200, Data(#"{"member": {"id": "mem_1", "handle": "\#(handle)", "name": "\#(handle)", "kind": "\#(kind)"}, "profile": {}}"#.utf8))
            }
            if path.hasSuffix("/agents/ux2") {
                return (200, Data(#"{"agent": {"id": "mem_12", "handle": "ux2", "name": "UX2", "machine": {"name": "mac-m4"}, "clientExtension": {"id": "claude"}, "tools": "TOOLS_BOARD", "resident": false, "voice": "af_heart", "voiceSpeed": 1.2, "source": "SOURCE_NODE", "wakes": true}}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        _ = try? await model.workspaceID(BoardV1(api))                 // an owner's: owners and admins choose voices
        let keptMembers = model.members, keptMake = VoiceDesk.make
        model.members = keptMembers.filter { !["ux2", "james"].contains($0.handle) }
            + [Member(id: 12, handle: "ux2", name: "UX2", kind: "agent", description: nil, lastSeen: nil, wake: true),
               Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)]
        VoiceDesk.make = { _, _ in desk([ready]) }
        window.contentView = nil                                      // only the sheet's picker notes what it shows
        window.orderOut(nil)
        await settle(0.3)
        VoicePickerProbe.seen = nil
        main.makeFirstResponder(nil)
        nav.open(.profile("james"))
        await settle(1.5)
        await press("opt+cmd+v", window: main)
        await settle(0.8)
        let onPerson = main.attachedSheet != nil
        nav.open(.profile("ux2"))
        await settle(1.5)
        let live = MacActions(model: model, nav: nav).can("profile.choose_voice")
        await press("opt+cmd+v", window: main)
        // the picker with its list and the keys' row: what it shows as it loads isn't the check
        for _ in 0..<60 where main.attachedSheet == nil || (seen()?.voices.isEmpty ?? true) || seen()?.selected == nil {
            await settle(0.05)
        }
        let sheet = main.attachedSheet
        let opened = seen()
        if let sheet { await press("escape", window: sheet) }
        for _ in 0..<20 where main.attachedSheet != nil { await settle(0.05) }
        let closedByEsc = main.attachedSheet == nil
        check("voice: ⌥⌘V (Choose Voice…) opens @ux2's picker from its profile, Esc closes it, and it does nothing on a person's",
              !onPerson && live && sheet != nil && opened?.voices == voices.map(\.id) && opened?.selected == "af_heart" && closedByEsc,
              "on @james's \(onPerson ? "a sheet" : "nothing"), live on @ux2's \(live), sheet \(sheet != nil), "
                + "voices \(opened?.voices.count ?? 0) on \(opened?.selected ?? "none"), closed by Esc \(closedByEsc)")
        nav.closeRoutes()
        await settle(0.5)
        if let left = main.attachedSheet { main.endSheet(left) }
        model.members = keptMembers
        VoiceDesk.make = keptMake
    } else {
        check("voice: the main window's API", false)
    }

    // shots: Fenrir's sample on its way (the stand-in's never comes) with the note after 5 s; the profile's Voice row
    if ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil {
        var slow = desk([ready])
        slow.sample = { _, _ in try await Task.sleep(for: .seconds(3600)); return Data() }
        let player = VoicePlayer()
        await open(slow, player: player)
        await keys("down", "down", "down")
        player.toggle("am_fenrir", speed: 1.2, desk: slow)
        await settle(5.6)
        await shots("picker", of: window)
        player.stop()
        await profileShot(model: model, shots: shots)
    }
}

/// @ux2's profile, as the Mac's detail shows it, with Heart at 1.2× in How it runs, from a stand-in core.
@MainActor private func profileShot(model: AppModel, shots: (String, NSWindow) async -> Void) async {
    let api = API(baseURL: URL(string: "https://voice.smoke")!, token: "keys-smoke-voice")
    BoardV1.answer(api, with: StubTransport { _, path, _ in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if path.contains("/members/ux2") {                            // with ?limit=
            return (200, Data(#"{"member": {"id": "mem_12", "handle": "ux2", "name": "UX2", "kind": "KIND_AGENT", "description": "Designer and UI/UX engineer for the apps."}, "profile": {}}"#.utf8))
        }
        if path.hasSuffix("/agents/ux2") {
            return (200, Data(#"{"agent": {"id": "mem_12", "handle": "ux2", "name": "UX2", "machine": {"name": "mac-m4"}, "folder": "~/agents/ux2", "clientExtension": {"id": "claude"}, "model": "opus", "tools": "TOOLS_BOARD", "resident": false, "voice": "af_heart", "voiceSpeed": 1.2, "source": "SOURCE_NODE", "wakes": true}}"#.utf8))
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    let mine = AppModel(api: api)
    _ = try? await mine.workspaceID(BoardV1(api))                     // an owner's: the row opens the picker
    let rect = NSRect(x: -9000, y: 100, width: 760, height: 720)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("voice-profile-smoke")
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: NavigationStack { ProfileView(handle: "ux2") }
        .environment(mine)
        .background(Color(nsColor: .windowBackgroundColor))
        .lookScheme())
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    await settle(2)
    await shots("profile", window)
    window.orderOut(nil)
}
