import AVFoundation
import CryptoKit
import IrohLib
import Network
import SwiftUI
import XCTest
@testable import MessageBoard

/// Call panes (Panes/PaneCall.swift, Panes/CallSound.swift; docs/dev/call.md; VOICE-10): frames on the wire and the
/// attach as the doc's known answers have them (node/src/call.rs tests the same), the key sealed with kind `call`, the
/// call's events, the jitter buffer and a flush, Opus through AVAudioConverter, and a feed against fake paths, then
/// against a stand-in node speaking call.md over a real WebSocket on 127.0.0.1 and over real iroh. The sound card is a
/// stand-in throughout: nothing here touches the microphone, the board, the Keychain or ~/.config.
@MainActor
final class CallPaneTests: XCTestCase {
    static let key = SymmetricKey(data: Data(0..<32))
    static let captured: UInt64 = 1_760_576_400_123
    static let packet = Data([0xfc, 0xff, 0xfe])

    override func setUp() {
        super.setUp()
        CallFeed.makeSound = { _, ends in FakeCallSound(ends) }          // never the microphone
        FakeCallSound.made = []
        TermAttach.network = { true }                                   // fakes dial; a test build lists no LAN otherwise
    }

    override func tearDown() {
        CallFeed.noPathAfter = .seconds(10)
        CallFeed.pingEvery = 5
        CallFeed.silence = 15
        CallFeed.ownAddresses = LocalAddresses.mine
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        CallFeed.makeSound = { _, ends in FakeCallSound(ends) }         // and none after either
        super.tearDown()
    }

    // MARK: - the doc's known answers

    /// docs/dev/call.md, "Known answers": key bytes 0…31, the packet fc ff fe, captured_ms 1760576400123
    func testFramesOnTheWireAreTheDocs() throws {
        let sound = try CallFrame.sealSound(.init(capturedMs: Self.captured, seq: 7, opus: Self.packet), direction: CallFrame.sound, key: Self.key)
        XCTAssertEqual(sound.hex, "000000020000000000000007f82b23073b441d4d3289693023f6173218741c40ba5e893e219f810112a3c501791ee1")
        let mic = try CallFrame.sealSound(.init(capturedMs: Self.captured, seq: 0, opus: Self.packet), direction: CallFrame.mic, key: Self.key)
        XCTAssertEqual(mic.hex, "000000030000000000000000c9a8e9d404e9a85411a9ddcc767ce223ef7a6b61338d22882fc01ca0de207f52451368")
        let flush = try CallFrame.seal(Data(#"{"kind":"flush"}"#.utf8), direction: CallFrame.event, seq: 0, key: Self.key)
        XCTAssertEqual(flush.hex, "0000000400000000000000005a59001362dd694d2eddfbfe1248437f09beb63d1f36381507f41d86b282193c")

        XCTAssertEqual(try CallFrame.openSound(sound, key: Self.key), CallFrame.Sound(capturedMs: Self.captured, seq: 7, opus: Self.packet))
        XCTAssertEqual(try CallFrame.openSound(mic, direction: CallFrame.mic, key: Self.key).seq, 0)
        let event = try CallFrame.openJSON(flush, key: Self.key)
        XCTAssertEqual(event.seq, 0)
        XCTAssertEqual(event.object["kind"] as? String, "flush")
    }

    /// HKDF-SHA256(key, no salt, "pointman-call-attach-v1"), the proofs for pane_40, and the call's route and ALPN
    func testTheAttachIsACallsOwn() {
        let attach = TermAttach.key(Self.key, .call)
        XCTAssertEqual(attach.withUnsafeBytes { Data($0) }.hex, "96bef9e77af871a7cb77daa58d61d4c032354a1457091b97edfda9efef8f966f")
        XCTAssertNotEqual(attach, TermAttach.key(Self.key, .video), "never a video pane's")
        XCTAssertEqual(TermAttach.proof("app", challenge: Data(16..<32), id: "pane_40", key: attach).base64EncodedString(),
                       "wjmufAO6WwD0lOCj1Hf0/p1mXSs9BjkIWZqplZtqraE=")
        XCTAssertEqual(TermAttach.proof("node", challenge: Data(32..<48), id: "pane_40", key: attach).base64EncodedString(),
                       "DaiTjarawpD4hMuVvm9ZM7JUP0+brhIsO5xnbtlo3WM=")
        let info = DirectInfo(port: 7744, addrs: ["192.168.1.20", "fd7a::1"])
        XCTAssertEqual(info.lan(.call).map(\.absoluteString), ["ws://192.168.1.20:7744/call", "ws://[fd7a::1]:7744/call"])
        XCTAssertEqual(DirectKind.call.alpn, Data("pointman/call/1".utf8))
        XCTAssertEqual(DirectKind.call.attach, "call_attach")
        XCTAssertEqual(DirectKind.call.attached, "call_attached")
    }

    /// Sealed as a video pane's key, kind `call`: the node's `unseal_terminal_key(sealed, key, machine, "call")` opens it
    func testTheKeyIsSealedWithKindCall() throws {
        let sealed = try TermCipher(key: Self.key).sealed(to: TerminalTests.pub, machine: "mac-m4", kind: PaneFormat.call.rawValue)
        XCTAssertEqual(try TerminalTests.unsealTerminalKey(sealed, machine: "mac-m4", kind: "call"), Data(0..<32))
        XCTAssertThrowsError(try TerminalTests.unsealTerminalKey(sealed, machine: "mac-m4", kind: "video"), "never a video pane's")
        XCTAssertThrowsError(try TerminalTests.unsealTerminalKey(sealed, machine: "nixos", kind: "call"), "another machine's")
    }

    /// What doesn't open: another direction, a tag that doesn't check, an inner seq that isn't its nonce's, another key,
    /// a packet over 4000 bytes, a frame over 128 KiB
    func testFramesThatDontOpen() throws {
        let sound = try CallFrame.sealSound(.init(capturedMs: 1, seq: 3, opus: Self.packet), direction: CallFrame.sound, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openSound(sound, direction: CallFrame.mic, key: Self.key), "not the direction asked for")
        var tampered = sound
        tampered[tampered.count - 1] ^= 1
        XCTAssertThrowsError(try CallFrame.openSound(tampered, key: Self.key))
        var moved = sound
        moved[11] = 4
        XCTAssertThrowsError(try CallFrame.openSound(moved, key: Self.key), "a seq changed in the clear")
        XCTAssertThrowsError(try CallFrame.openSound(sound, key: SymmetricKey(size: .bits256)))
        let inner = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: sound), using: Self.key)
        let lying = try CallFrame.seal(inner, direction: CallFrame.sound, seq: 4, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openSound(lying, key: Self.key), "inner seq 3 under nonce 4")
        let big = try CallFrame.sealSound(.init(capturedMs: 1, seq: 0, opus: Data(count: 4001)), direction: CallFrame.sound, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openSound(big, key: Self.key), "more than one Opus packet can be")
        XCTAssertNil(CallFrame.place(Data(count: CallFrame.most + 1)), "over 128 KiB")
        XCTAssertNil(CallFrame.place(Data(count: 27)), "shorter than a nonce and a tag")
    }

    /// `opened`'s `call`: Opus at one of its rates both ways, mono or stereo; else nothing this app does
    func testWhatTheOpenedSays() throws {
        func opened(_ call: [String: Any]) -> Components.Schemas.PaneCtlFrameOpenedCall? {
            PaneFrames.opened("pane_40", "call", ["call": call]).paneCtl?.opened?.call
        }
        let good = CallInfo(opened(["down": ["codec": "opus", "rate": 48000, "channels": 1],
                                            "up": ["codec": "opus", "rate": 16000, "channels": 1]]))
        XCTAssertEqual(good, CallInfo(down: .init(rate: 48000), up: .init(rate: 16000)))
        XCTAssertEqual(good?.up.frameCount, 320, "20 ms at 16 kHz")
        XCTAssertNil(CallInfo(opened(["down": ["codec": "opus", "rate": 44100, "channels": 1],
                                              "up": ["codec": "opus", "rate": 16000, "channels": 1]])), "not a rate Opus takes")
        // no `up`: stream.proto's Call needs both, so the frame doesn't read at all (PaneFrames would stop the run on it)
        let noUp = try JSONSerialization.data(withJSONObject: ["paneCtl": ["id": "pane_40", "opened": [
            "format": "PANE_FORMAT_CALL", "call": ["down": ["codec": "opus", "rate": 48000, "channels": 1]]]]])
        XCTAssertNil(StreamFrames.frame(noUp)?.paneCtl?.opened?.call, "no up: no call")
        XCTAssertNil(CallInfo(opened(["down": ["codec": "aac", "rate": 48000, "channels": 1],
                                              "up": ["codec": "opus", "rate": 16000, "channels": 1]])), "v1 is Opus")
        XCTAssertNil(CallInfo(opened(["down": ["codec": "opus", "rate": 48000, "channels": 3],
                                              "up": ["codec": "opus", "rate": 16000, "channels": 1]])))
    }

    // MARK: - the call's events

    func testEventsTellWhoIsInAndWhoIsTalking() {
        var room = CallRoom()
        room.take(["kind": "joined", "handle": "james", "role": "person"])
        room.take(["kind": "joined", "handle": "loupe", "role": "agent", "voice": "af_heart"])    // a field it doesn't know
        room.take(["kind": "joined", "handle": "cairn", "role": "agent"])
        XCTAssertEqual(room.members.map(\.handle), ["james", "loupe", "cairn"])
        XCTAssertEqual(room.members.map(\.role), [.person, .agent, .agent])
        room.take(["kind": "speaking", "handle": "loupe", "on": true])
        XCTAssertEqual(room.speaking, ["loupe"])
        room.take(["kind": "speaking", "handle": "loupe", "on": false])
        room.take(["kind": "speaking", "handle": "james", "on": true])
        XCTAssertEqual(room.speaking, ["james"])
        room.take(["kind": "left", "handle": "cairn", "role": "agent"])
        XCTAssertEqual(room.members.map(\.handle), ["james", "loupe"])
        room.take(["kind": "joined", "handle": "james", "role": "person"])
        XCTAssertEqual(room.members.count, 2, "joined twice is one")
        let before = room
        room.take(["kind": "dance", "handle": "loupe"])
        room.take(["kind": "speaking", "handle": "loupe"])                                 // no `on`
        room.take(["handle": "loupe"])
        XCTAssertEqual(room, before, "a kind it doesn't know, or one missing what it needs, changes nothing")
        XCTAssertNil(room.take(["kind": "speaking", "handle": "loupe", "on": false]), "only flush answers")
        XCTAssertEqual(room.take(["kind": "flush", "through": 41]), CallRoom.Flush(through: 41))
        XCTAssertEqual(room.take(["kind": "flush"]), CallRoom.Flush(through: nil), "no sound had gone down")
        XCTAssertEqual(room, before, "a flush is the sound's")
    }

    /// A replay (each path that attaches) starts with `members`: the whole list, so anyone who left in the gap goes; who's
    /// talking and whose hands are up come after it (voicelab, 17032 [20416])
    func testMembersIsTheWholeList() {
        var room = CallRoom()
        room.take(["kind": "joined", "handle": "james", "role": "person"])
        room.take(["kind": "joined", "handle": "loupe", "role": "agent"])
        room.take(["kind": "joined", "handle": "cairn", "role": "agent"])
        room.take(["kind": "speaking", "handle": "loupe", "on": true])
        room.take(["kind": "floor", "hands": ["cairn"]])
        room.take(["kind": "members", "members": [["handle": "loupe", "role": "agent"], ["handle": "james", "role": "person"],
                                                  ["handle": "loupe", "role": "agent"], ["role": "agent"], "scene"]])
        XCTAssertEqual(room.members.map(\.handle), ["loupe", "james"], "cairn left in the gap; a copy or a broken one is passed over")
        XCTAssertEqual(room.members.map(\.role), [.agent, .person])
        XCTAssertEqual(room.speaking, [], "until the replay's `speaking` says")
        room.take(["kind": "speaking", "handle": "loupe", "on": true])
        XCTAssertEqual(room.speaking, ["loupe"])
        let before = room
        room.take(["kind": "members"])
        XCTAssertEqual(room, before, "no list: nothing changes")
    }

    /// A caption with the same id replaces the last until it's final; after that, nothing more. A final shorter than
    /// what was heard before it was cut there.
    func testCaptionsAreReplacedUntilFinalAndCutShortAtABargeIn() {
        var room = CallRoom()
        room.take(["kind": "caption", "id": "c1", "handle": "james", "text": "Loupe, which", "final": false])
        room.take(["kind": "caption", "id": "c1", "handle": "james", "text": "Loupe, which voice is quicker?", "final": false])
        XCTAssertEqual(room.captions.count, 1)
        XCTAssertFalse(room.captions[0].final)
        room.take(["kind": "caption", "id": "c1", "handle": "james", "text": "Loupe, which voice is quicker?", "final": true])
        room.take(["kind": "caption", "id": "c1", "handle": "james", "text": "something else", "final": true])
        XCTAssertEqual(room.captions[0].text, "Loupe, which voice is quicker?", "after its final, nothing more")
        XCTAssertFalse(room.captions[0].cut)

        room.take(["kind": "caption", "id": "c2", "handle": "loupe", "text": "Kokoro, by a long way. I've put both on screen.", "final": false])
        room.take(["kind": "caption", "id": "c2", "handle": "loupe", "text": "Kokoro, by a long way.", "final": true])
        XCTAssertEqual(room.captions.map(\.id), ["c1", "c2"], "in the order each was first heard")
        XCTAssertEqual(room.captions[1].text, "Kokoro, by a long way.")
        XCTAssertTrue(room.captions[1].final)
        XCTAssertTrue(room.captions[1].cut, "what was heard, cut where James spoke")

        room.take(["kind": "caption", "id": "c3", "handle": "loupe", "text": "Sure", "final": true])
        XCTAssertFalse(room.captions[2].cut, "a final with no partial before it")
        room.take(["kind": "caption", "id": "", "handle": "loupe", "text": "no id"])
        room.take(["kind": "caption", "id": "c4", "text": "no handle"])
        XCTAssertEqual(room.captions.count, 3)
        XCTAssertTrue(CallRoom.cutShort("I think", from: "I think so"))
        XCTAssertFalse(CallRoom.cutShort("I think so", from: "I think so"))
        XCTAssertFalse(CallRoom.cutShort("Sure.", from: "I think so"), "a different sentence isn't a cut one")
    }

    /// What an agent shows: a block each, replaced by one with its id; who ended the call, and why
    func testBlocksAndTheEnd() {
        var room = CallRoom()
        room.take(["kind": "joined", "handle": "loupe", "role": "agent"])
        room.take(["kind": "speaking", "handle": "loupe", "on": true])
        room.take(["kind": "block", "handle": "loupe", "block": ["id": "t1", "type": "table", "columns": ["Voice", "First audio"],
                                                                "rows": [["id": "r1", "cells": ["Kokoro", "0.1 s"]]]]])
        room.take(["kind": "block", "handle": "loupe", "block": ["id": "s1", "type": "stat", "label": "Calls", "value": "3"]])
        room.take(["kind": "block", "handle": "loupe", "block": ["id": "t1", "type": "table", "columns": ["Voice", "First audio"],
                                                                "rows": [["id": "r1", "cells": ["Kokoro", "0.09 s"]]]]])
        room.take(["kind": "block", "handle": "loupe", "block": ["type": "stat", "label": "no id"]])
        XCTAssertEqual(room.shown.map(\.id), ["t1", "s1"], "the same id replaces it in its place")
        XCTAssertEqual(PaneBlocks.decode(.array([room.shown[0].block])).blocks.count, 1, "drawn as any pane's blocks")

        room.take(["kind": "ended", "reason": "ended", "by": "james"])
        XCTAssertEqual(room.ended, CallRoom.Ended(reason: "ended", by: "james"))
        XCTAssertEqual(room.speaking, [], "nobody talks after the end")
        XCTAssertEqual(CallRoom.words(room.ended!, me: "james"), "You ended the call.")
        XCTAssertEqual(CallRoom.words(room.ended!, me: "sam"), "@james ended the call.")
        XCTAssertEqual(CallRoom.words(room.ended!, me: "sam", name: { $0 == "james" ? "James" : "@" + $0 }), "James ended the call.",
                       "the call view says the name, as its faces do")
        XCTAssertEqual(CallRoom.words(.init(reason: "shutdown", by: nil), me: nil), "The call ended: its machine stopped it.")
        XCTAssertEqual(CallRoom.words(.init(reason: "error", by: nil), me: nil), "The call ended: something went wrong on its machine.")
    }

    /// The action view's lines: a lookup's end replaces its start in place, among what's shown, in the order they came.
    func testStepsAndWhatIsShownKeepTheirOrder() {
        var room = CallRoom()
        room.take(["kind": "step", "id": "1", "handle": "loupe", "text": "Read the build log", "state": "start", "at": 100_000])
        room.take(["kind": "block", "handle": "loupe", "block": ["id": "s1", "type": "stat", "label": "Calls", "value": "3"]])
        room.take(["kind": "step", "id": "2", "handle": "loupe", "text": "Open the last check", "state": "start", "at": 104_000])
        room.take(["kind": "step", "id": "1", "handle": "loupe", "text": "", "state": "end"])
        XCTAssertEqual(room.actions.map(\.id), ["step:1", "shown:s1", "step:2"])
        XCTAssertEqual(room.steps.map(\.done), [true, false])
        XCTAssertEqual(room.steps[0].text, "Read the build log", "an end with no words keeps its start's")
        XCTAssertEqual(room.steps[0].at, Date(timeIntervalSince1970: 100))
        room.take(["kind": "step", "id": "1", "handle": "loupe", "text": "Read the build log", "state": "start"])
        XCTAssertTrue(room.steps[0].done, "a late start doesn't undo its end")
        room.take(["kind": "step", "id": "3", "handle": "loupe", "text": "", "state": "start"])
        XCTAssertEqual(room.actions.count, 3, "no words, no line")
    }

    /// The first line in sight is a whole one: the room that's left goes under the newest.
    func testTheActionViewStartsOnAWholeLine() {
        XCTAssertEqual(CallActions.spare([20, 100, 20], in: 200), 0, "all of it fits")
        XCTAssertEqual(CallActions.spare([20, 100, 20], in: 170), 10, "the card and the step after it, whole")
        XCTAssertEqual(CallActions.spare([20, 100, 20], in: 150), 0, "the step alone would leave most of it empty")
        XCTAssertEqual(CallActions.spare([], in: 0), 0)
    }

    // MARK: - the jitter buffer

    /// 60 ms held before it plays; in seq order; an old one or a copy dropped; run dry, it fills up again
    func testTheJitterBufferHoldsSixtyMilliseconds() {
        var j = CallJitter(rate: 1000, channels: 1)                       // 20 samples a packet, 60 held
        XCTAssertEqual(j.target, 60)
        XCTAssertTrue(j.put(0, Self.samples(0)))
        XCTAssertTrue(j.put(1, Self.samples(1)))
        XCTAssertEqual(j.pull(20), [Float](repeating: 0, count: 20), "40 ms held: silence yet")
        XCTAssertFalse(j.playing)
        XCTAssertTrue(j.put(3, Self.samples(3)))                         // out of order
        XCTAssertTrue(j.put(2, Self.samples(2)))
        XCTAssertFalse(j.put(2, Self.samples(9)), "a copy")
        XCTAssertEqual(j.pull(30), Self.samples(0) + Array(Self.samples(1).prefix(10)), "80 ms held: it plays, in order")
        XCTAssertTrue(j.playing)
        XCTAssertFalse(j.put(0, Self.samples(0)), "at or below what played")
        XCTAssertEqual(j.pull(50), Array(Self.samples(1).suffix(10)) + Self.samples(2) + Self.samples(3))
        XCTAssertEqual(j.pull(10), [Float](repeating: 0, count: 10), "run dry: silence")
        XCTAssertFalse(j.playing)
        XCTAssertEqual(j.underruns, 1)
        j.put(4, Self.samples(4))
        XCTAssertEqual(j.pull(20), [Float](repeating: 0, count: 20), "filling up again")
        j.put(5, Self.samples(5))
        j.put(6, Self.samples(6))
        XCTAssertEqual(j.pull(20), Self.samples(4))
        XCTAssertEqual(j.pull(60), Self.samples(5) + Self.samples(6) + [Float](repeating: 0, count: 20))
        XCTAssertEqual(j.underruns, 2)
    }

    /// A barge-in: what's held through `through` goes, the one playing too, and anything older still coming
    func testAFlushDropsWhatsHeldThroughItsSeq() {
        var j = CallJitter(rate: 1000, channels: 1)
        for seq in 0..<6 { j.put(UInt64(seq), Self.samples(seq)) }
        XCTAssertEqual(j.pull(10), Array(Self.samples(0).prefix(10)))
        j.flush(through: 3)
        XCTAssertEqual(j.floor, 3)
        XCTAssertFalse(j.put(2, Self.samples(2)), "older, still arriving: dropped")
        XCTAssertEqual(j.held, 40, "4 and 5 were sent after it")
        XCTAssertEqual(j.pull(40), Self.samples(4) + Self.samples(5), "the rest of 0 went with it")
        for seq in 6..<9 { j.put(UInt64(seq), Self.samples(seq)) }
        j.flush(through: nil)
        XCTAssertEqual(j.held, 0, "no `through`: everything held")
        XCTAssertFalse(j.playing)
        XCTAssertEqual(j.pull(20), [Float](repeating: 0, count: 20))
        XCTAssertFalse(j.put(8, Self.samples(8)), "nothing it held comes back")
        XCTAssertTrue(j.put(9, Self.samples(9)))
    }

    /// More than half a second held (a burst after a stall): the oldest go, so it catches up
    func testABurstPastHalfASecondDropsTheOldest() {
        var j = CallJitter(rate: 1000, channels: 2)
        for seq in 0..<30 { j.put(UInt64(seq), [Float](repeating: Float(seq), count: 40)) }   // 20 ms each, stereo
        XCTAssertEqual(j.held, 500)
        XCTAssertEqual(j.dropped, 5)
        XCTAssertEqual(j.floor, 4)
        XCTAssertEqual(j.pull(20).first, 5, "the oldest left plays first")
    }

    // MARK: - Opus through AVAudioConverter

    /// A tone encoded at each rate a call can want, 20 ms a packet, and decoded back (loupe checked 16 and 48 kHz on
    /// the Mac, 17032 [17576]; this runs on the iPhone too)
    func testOpusBothWaysAtEveryRate() throws {
        let mic = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000, channels: 1, interleaved: false))
        for rate in [8000, 12000, 16000, 24000, 48000] {
            let up = CallInfo.Sound(rate: rate)
            let encoder = try XCTUnwrap(OpusEncoder(from: mic, to: up), "\(rate)")
            var packets: [Data] = []
            for chunk in 0..<50 {                                         // a second, as a mic gives it: 20 ms at a time
                packets += encoder.encode(Self.tone(mic, from: chunk * 960, count: 960))
            }
            XCTAssertGreaterThanOrEqual(packets.count, 45, "\(rate): about 50 packets a second")
            XCTAssertLessThanOrEqual(packets.count, 50, "\(rate)")
            XCTAssertTrue(packets.allSatisfy { !$0.isEmpty && $0.count <= CallFrame.mostOpus }, "\(rate)")
            let decoder = try XCTUnwrap(OpusDecoder(rate: rate, channels: 1))
            let decoded = packets.compactMap { decoder.decode($0) }
            XCTAssertEqual(decoded.count, packets.count, "\(rate): each one decodes")
            XCTAssertTrue(decoded.dropFirst().allSatisfy { $0.count == up.frameCount }, "\(rate): 20 ms each, \(decoded.map(\.count).prefix(3))")
            XCTAssertGreaterThan(decoded.suffix(10).flatMap { $0 }.map(abs).max() ?? 0, 0.05, "\(rate): the tone comes back")
        }
        // the echo's case (voicelab's 0.3.0; cairn, 17032 [21174]): mic packets made at 16 kHz, decoded at the voices' 24 kHz
        let mic16 = try XCTUnwrap(OpusEncoder(from: mic, to: .init(rate: 16000)))
        var packets16: [Data] = []
        for chunk in 0..<50 { packets16 += mic16.encode(Self.tone(mic, from: chunk * 960, count: 960)) }
        let at24 = try XCTUnwrap(OpusDecoder(rate: 24000, channels: 1))
        let heard = packets16.compactMap { at24.decode($0) }
        XCTAssertEqual(heard.count, packets16.count, "16 kHz packets decode at 24 kHz")
        XCTAssertTrue(heard.dropFirst().allSatisfy { $0.count == 480 }, "20 ms each at 24 kHz, \(heard.map(\.count).prefix(3))")
        XCTAssertGreaterThan(heard.suffix(10).flatMap { $0 }.map(abs).max() ?? 0, 0.05, "the tone comes back")

        let decoder = try XCTUnwrap(OpusDecoder(rate: 48000, channels: 1))
        // a fresh decoder holds back the start of its first packet (Opus's pre-skip: 840 of 960 on mac-m4), then 20 ms each
        XCTAssertEqual(decoder.decode(Self.packet).map { $0.count > 0 && $0.count <= 960 }, true, "the doc's packet decodes")
        XCTAssertEqual(decoder.decode(Self.packet)?.count, 960, "a 20 ms frame")
        XCTAssertNil(decoder.decode(Data()), "nothing isn't a packet")
    }

    /// The mic's buffers through the ring as the sound card gives them, about 11 ms each: in order, none lost while the
    /// queue keeps up, the newest dropped when it's full, and the encoder makes the same packets of them
    func testTheMicsRing() throws {
        let mic = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000, channels: 1, interleaved: false))
        let ring = try XCTUnwrap(MicRing(mic, slots: 4, most: 512)), encoder = try XCTUnwrap(OpusEncoder(from: mic, to: .init(rate: 16000)))
        var times: [UInt64] = [], packets: [Data] = []
        for n in 0..<94 {                                                 // a second
            XCTAssertTrue(ring.put(Self.tone(mic, from: n * 512, count: 512).audioBufferList, frames: 512, at: UInt64(n)))
            ring.drain { buffer, at in
                times.append(at)
                XCTAssertEqual(buffer.frameLength, 512)
                packets += encoder.encode(buffer)
            }
        }
        XCTAssertEqual(times, Array(0..<94))
        XCTAssertTrue((45...51).contains(packets.count), "\(packets.count): about 50 packets a second")
        let decoder = try XCTUnwrap(OpusDecoder(rate: 16000, channels: 1))
        XCTAssertGreaterThan(packets.compactMap { decoder.decode($0) }.suffix(10).flatMap { $0 }.map(abs).max() ?? 0, 0.05, "the tone comes back")

        let one = Self.tone(mic, from: 0, count: 512)
        XCTAssertEqual((0..<5).map { ring.put(one.audioBufferList, frames: 512, at: UInt64($0)) }, [true, true, true, true, false], "full")
        times = []
        ring.drain { times.append($1) }
        XCTAssertEqual(times, [0, 1, 2, 3])
        XCTAssertFalse(ring.put(one.audioBufferList, frames: 513, at: 0), "more than a slot holds")
    }

    /// Each packet's captured time: the buffer's clock, then 20 ms a packet, taken afresh when that's 200 ms out
    func testTheMicsClock() {
        var clock = MicClock()
        XCTAssertEqual(clock.times(2, buffer: 1000), [1000, 1020])
        XCTAssertEqual(clock.times(1, buffer: 1045), [1040], "a little behind the buffers is the encoder's delay")
        XCTAssertEqual(clock.times(0, buffer: 1060), [])
        XCTAssertEqual(clock.times(2, buffer: 5000), [5000, 5020], "a stall: taken afresh")
        XCTAssertEqual(clock.count, 5)
    }

    // MARK: - a pane's session

    func testTheSessionCarriesTheCall() throws {
        var opened = PaneOpened(id: "pane_40", extension: "voice", open: "call", machine: "mac-m4", state: "opening")
        opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let pane = PaneSession(opened, request: PaneRequest(ext: "voice", open: "call", target: .object([:])), link: nil)
        XCTAssertEqual(pane.format, .call)
        XCTAssertTrue(pane.direct)
        let feed = try XCTUnwrap(pane.call)
        XCTAssertNil(pane.video)
        pane.receive(Self.openedFrame(addrs: []))
        XCTAssertEqual(pane.title, "Call in UI/UX")
        XCTAssertEqual(feed.info, CallInfo(down: .init(rate: 48000), up: .init(rate: 16000)))
        XCTAssertEqual(FakeCallSound.made.count, 1, "its sound started (a stand-in here)")
        pane.receive(PaneFrames.ctl("pane_40", "closed", ["reason": "node_gone"]))
        XCTAssertTrue(FakeCallSound.made[0].stopped, "closed: the mic and voices stop")
        XCTAssertFalse(pane.reopens, "a call is joined by asking, never again by itself")

        var again = PaneOpened(id: "pane_41", extension: "voice", open: "call", machine: "mac-m4", state: "opening")
        again.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let ended = PaneSession(again, link: nil)
        ended.call?.stage([["kind": "ended", "reason": "ended", "by": "james"]])
        ended.receive(PaneFrames.ctl("pane_41", "closed", ["reason": "node_gone"]))
        XCTAssertFalse(ended.reopens, "a call that ended isn't joined again")

        let plain = PaneSession(PaneOpened(id: "pane_9", extension: "rota", state: "opening", format: .blocks), link: nil)
        XCTAssertNil(plain.call)
    }

    /// A call's pane (VOICE-16) names its call and no extension: it opens with its own key (kind `call`), never plain
    /// or as video, and only for a call this device started or joined. An extension's pane whose manifest says call
    /// (the voice extension's, before calls were built in) opens nothing and says why.
    func testACallsPaneOpensAsACallOnlyOnceJoinedHere() async throws {
        let before = ExtensionPanes.formats
        defer { ExtensionPanes.formats = before }
        ExtensionPanes.formats = ["voice/call": "call"]
        var asked: [String] = []
        var joined: Set<String> = []
        func open(_ r: PaneRequest) async throws -> PaneOpened {
            try await AppModel.openPane(r, list: { [] },
                                        plain: { asked.append("plain"); throw TerminalProblem("no") },
                                        video: { asked.append("video"); throw TerminalProblem("no") },
                                        call: { asked.append("call"); return PaneOpened(id: "pane_40", extension: "") },
                                        mayOpen: { joined.contains($0) })
        }
        let r = PaneRequest.call("call_1", machine: "mac-m4")
        XCTAssertEqual(r.target, .object(["call": .string("call_1")]))
        do {
            _ = try await open(r)
            XCTFail("not joined here")
        } catch is CallNotJoined {}
        XCTAssertEqual(asked, [], "no key sealed, core never asked")
        joined.insert("call_1")                                          // started or joined here (CallStore)
        let opened = try await open(r)
        XCTAssertEqual(asked, ["call"])
        XCTAssertEqual(opened.id, "pane_40")
        do {
            _ = try await open(PaneRequest(ext: "voice", open: "call", target: .object(["call": .string("call_1")])))
            XCTFail("an extension's call pane")
        } catch {
            XCTAssertEqual(LoadFailure(error).message, AppModel.callsBuiltIn)
        }
        XCTAssertEqual(asked, ["call"])
    }

    /// A call panel that comes back with a saved layout (a cold launch, the iPad's layout arriving late: loupe, 17032
    /// [20398]) opens no call: the hub's open is refused before any key is sealed or core is asked, no session takes the
    /// slot, no sound starts, and it isn't tried again. Joined here, it opens; closed under it, it isn't joined again.
    func testARestoredCallPaneOpensNoCall() async throws {
        var calls = 0
        var joined: Set<String> = []
        var sockets: [PaneHubTests.FakeSocket] = []
        defer { sockets.forEach { $0.close() } }                        // its reader goes with it
        let hub = PaneHub(connect: {
            let s = PaneHubTests.FakeSocket()
            sockets.append(s)
            return s
        }, open: { r in
            try await AppModel.openPane(r, list: { [] }, plain: { throw TerminalProblem("not plain") },
                                        video: { throw TerminalProblem("not video") }, call: {
                calls += 1
                var opened = PaneOpened(id: "pane_\(40 + calls)", extension: "", machine: "mac-m4", state: "opening")
                opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
                return opened
            }, mayOpen: { joined.contains($0) })
        }, close: { _ in })
        let spec = PaneLayout.Spec.call(CallState(id: "call_1", channel: 7, machine: "mac-m4"))
        XCTAssertEqual(spec.kind, "call")
        let restored = try XCTUnwrap(spec.request())
        XCTAssertEqual(restored, .call("call_1", machine: "mac-m4"), "a layout's call panel asks for its call's pane")
        let slot = UUID()
        do {
            try await hub.open(restored, in: slot)
            XCTFail("a restored call panel opened a call")
        } catch is CallNotJoined {}
        XCTAssertEqual(calls, 0, "no key sealed, core never asked")
        XCTAssertNil(hub.session(slot), "nothing in its slot: the panel says it isn't joined here")
        XCTAssertTrue(FakeCallSound.made.isEmpty, "no sound card, so no mic")

        joined.insert("call_1")                                          // Join
        try await hub.open(restored, in: slot)
        XCTAssertEqual(calls, 1)
        let pane = try XCTUnwrap(hub.session(slot))
        XCTAssertEqual(pane.format, .call)
        XCTAssertEqual(pane.request?.call, "call_1")
        pane.receive(PaneFrames.ctl(pane.id, "closed", ["reason": "node_gone"]))
        XCTAssertFalse(pane.reopens, "closed under it, it isn't joined again by itself")
        hub.close(slot)
    }

    /// A call's pane's open is signed for the call (shipwright, 21420 [21519]): `call` in place of `extension` and `open`,
    /// which aren't there at all.
    func testACallsOpenIsSignedForTheCall() throws {
        let sealed = Data(repeating: 1, count: 92).base64EncodedString()
        let payload = try TerminalSigning.callOpenPayload(call: "call_4", target: ["call": "call_4"], machine: "mac-m4", ws: "ws_1",
                                                          sealedKey: sealed, openID: "AAECAwQFBgcICQoLDA0ODxAR",
                                                          now: Date(timeIntervalSince1970: 1_791_800_000),
                                                          nonce: "000102030405060708090a0b0c0d0e0f")
        XCTAssertEqual(payload, #"{"call":"call_4","machine":"mac-m4","nonce":"000102030405060708090a0b0c0d0e0f","op":"pane.open","open_id":"AAECAwQFBgcICQoLDA0ODxAR","sealed_key_sha256":"8681f4a931cc91f7bd66ac8ae2ae8b228782c22a0740bf45890e681f8bb0cef2","target":{"call":"call_4"},"ts":1791800000,"ws":"ws_1"}"#)
    }

    // MARK: - the feed, on fake paths

    func testItAttachesTakesEventsAndPlaysTheVoices() async throws {
        CallFeed.ownAddresses = { [] }
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("192.168.1.20", .attaches)
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        XCTAssertEqual(feed.path, .home)
        XCTAssertEqual(net.dialed.map(\.url), ["ws://192.168.1.20:7744/call"])
        let link = try XCTUnwrap(net.attached.first)
        XCTAssertEqual(link.lines.first?["t"] as? String, "call_attach")
        XCTAssertTrue(feed.line().hasSuffix("direct"), feed.line())

        link.push(try Self.event(0, ["kind": "joined", "handle": "loupe", "role": "agent"]))
        link.push(try Self.event(1, ["kind": "speaking", "handle": "loupe", "on": true]))
        link.push(try Self.event(1, ["kind": "speaking", "handle": "loupe", "on": false]))   // a copy: taken once
        link.push(try Self.event(2, ["kind": "caption", "id": "c1", "handle": "loupe", "text": "Hello.", "final": true]))
        try await waitFor { feed.room.captions.count == 1 }
        XCTAssertEqual(feed.room.members.map(\.handle), ["loupe"])
        XCTAssertEqual(feed.room.speaking, ["loupe"], "the copy of seq 1 was dropped")

        // a floor: whose hands are up, this person's too
        feed.me = "james"
        feed.setHand(true)
        link.push(try Self.event(4, ["kind": "floor", "hands": ["loupe"]]))
        try await waitFor { !feed.hand }
        XCTAssertFalse(feed.hand, "called on: their hand comes down")
        XCTAssertEqual(feed.room.members.first?.hand, true)

        // the voices: real Opus, decoded into the jitter buffer by seq
        let packets = try Self.opusPackets(rate: 48000, count: 6)
        for (seq, p) in packets.enumerated() { link.push(try Self.sound(UInt64(seq), p)) }
        try await waitFor { FakeCallSound.made.first?.ends.player.jitter?.snapshot.held ?? 0 >= 960 * 5 + 1 }
        let jitter = try XCTUnwrap(FakeCallSound.made.first?.ends.player.jitter)
        XCTAssertGreaterThan(jitter.snapshot.held, 960 * 5, "six 20 ms packets held at 48 kHz (the first may be shorter)")
        link.push(try Self.event(5, ["kind": "flush", "through": 3]))
        try await waitFor { jitter.snapshot.held == 960 * 2 }
        XCTAssertEqual(jitter.snapshot.floor, 3, "a barge-in: held sound through seq 3 went")

        feed.stop()
        XCTAssertTrue(link.closed, "closed: its path goes")
        XCTAssertTrue(FakeCallSound.made[0].stopped)
    }

    /// The mic: each packet sealed once with the next seq; muted, nothing goes and no seq is spent. The controls go on
    /// direction 5, with their own seq, and wait for a path when there's none.
    func testTheMicAndTheControlsGoUp() async throws {
        CallFeed.ownAddresses = { [] }
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("192.168.1.20", .attaches)
        let feed = feed(net)
        feed.setHand(true)                                             // before any path: kept for it
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        let link = try XCTUnwrap(net.attached.first)
        feed.mic(Self.packet, capturedMs: 100)
        feed.mic(Self.packet, capturedMs: 120)
        feed.setMuted(true)
        feed.mic(Self.packet, capturedMs: 140)                         // muted: nothing
        XCTAssertTrue(FakeCallSound.made[0].muted, "the sound card hears it too")
        feed.setMuted(false)
        feed.mic(Self.packet, capturedMs: 160)
        feed.setHand(false)
        feed.mic(Data(count: 4001), capturedMs: 180)                    // not one packet: never sent
        try await waitFor { link.frames.count == 7 }

        let frames = link.frames
        XCTAssertEqual(frames.count, 7)
        let hand = try CallFrame.openJSON(frames[0], direction: CallFrame.control, key: Self.key)
        XCTAssertEqual(hand.seq, 0)
        XCTAssertEqual(hand.object["kind"] as? String, "hand")
        XCTAssertEqual(hand.object["up"] as? Bool, true, "said while no path was attached, sent when one was")
        let mics = try frames.filter { CallFrame.place($0)?.direction == CallFrame.mic }.map { try CallFrame.openSound($0, direction: CallFrame.mic, key: Self.key) }
        XCTAssertEqual(mics.map(\.seq), [0, 1, 2], "muted spent no seq")
        XCTAssertEqual(mics.map(\.capturedMs), [100, 120, 160])
        XCTAssertEqual(mics.first?.opus, Self.packet)
        let controls = try frames.filter { CallFrame.place($0)?.direction == CallFrame.control }
            .map { try CallFrame.openJSON($0, direction: CallFrame.control, key: Self.key) }
        XCTAssertEqual(controls.map(\.seq), [0, 1, 2, 3])
        XCTAssertEqual(controls.map { $0.object["kind"] as? String }, ["hand", "mute", "mute", "hand"])
        XCTAssertEqual(controls.map { ($0.object["on"] ?? $0.object["up"]) as? Bool }, [true, true, false, false])
        XCTAssertEqual(feed.micSent, 3)
        feed.stop()
    }

    /// A control sent on a path that dies on the way is lost, so each path that attaches hears where mute and hand are
    /// now, with fresh seqs (cairn, 17032 [20412]); one never said isn't sent. A path that goes leaves no face lit, and
    /// `ended` stops the sound card at once: no mic after the call is over.
    func testANewPathHearsWhereMuteAndHandAreAndEndedStopsTheSound() async throws {
        CallFeed.ownAddresses = { [] }
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("192.168.1.20", .attaches)
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        let first = try XCTUnwrap(net.attached.first)
        XCTAssertTrue(first.frames.isEmpty, "nothing said yet: nothing sent")
        feed.setMuted(true)
        first.push(try Self.event(0, ["kind": "speaking", "handle": "loupe", "on": true]))
        try await waitFor { feed.room.speaking == ["loupe"] }
        first.push(Data(count: 27))                                     // not a frame: the path goes
        try await waitFor { first.closed && feed.path == nil }
        XCTAssertEqual(feed.room.speaking, [], "no path, no voice: no face stays lit")
        try await waitFor(seconds: 5) { net.attached.count == 2 && feed.path != nil }
        let second = try XCTUnwrap(net.attached.last)
        try await waitFor { !second.frames.isEmpty }
        let resaid = try second.frames.map { try CallFrame.openJSON($0, direction: CallFrame.control, key: Self.key) }
        XCTAssertEqual(resaid.map(\.seq), [1], "a fresh seq, after the mute on the first path (0)")
        XCTAssertEqual(resaid.first?.object["kind"] as? String, "mute")
        XCTAssertEqual(resaid.first?.object["on"] as? Bool, true, "where it is now; the hand, never said, isn't sent")

        let sound = try XCTUnwrap(FakeCallSound.made.first)
        XCTAssertFalse(sound.stopped)
        second.push(try Self.event(1, ["kind": "ended", "reason": "ended", "by": "james"]))
        try await waitFor { sound.stopped }
        XCTAssertTrue(sound.stopped, "ended: the mic and voices stop before the node closes the pane")
        feed.mic(Self.packet, capturedMs: 1)
        XCTAssertTrue(second.frames.count == 1, "and nothing more goes up from it")
        let dialed = net.dialed.count
        second.push(Data(count: 27))                                    // its node lets the path go
        try await waitFor { second.closed && feed.path == nil }
        try await Task.sleep(for: .seconds(1.5))                         // past the first try again's wait (1 s)
        XCTAssertEqual(net.dialed.count, dialed, "ended, a path that goes isn't looked for again")
        XCTAssertFalse(feed.noPath, "nor said to be missing")
        feed.stop()
    }

    /// A post's buttons keep the command each runs
    func testAPostButtonKeepsItsCommand() throws {
        let block = PostBlock(.object(["type": .string("actions"), "buttons": .array([
            .object(["title": .string("Open"), "command": .string("linear.open"), "params": .object(["issue": .string("ENG-1")])]),
            .object(["title": .string("Assign"), "command": .string("linear.assign")])])]))
        guard case .actions(let buttons)? = block else { return XCTFail("an actions block") }
        XCTAssertEqual(buttons.map(\.command), ["linear.open", "linear.assign"])
        XCTAssertEqual(PostBlock(block!.json), block, "and through its JSON again")
    }

    /// What ends a path, not the pane: a frame that doesn't open, one of the app's own directions, text. It looks again.
    func testWhatEndsAPath() async throws {
        CallFeed.ownAddresses = { [] }
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("192.168.1.20", .attaches)
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        for (n, bad) in [try CallFrame.seal(Data("{}".utf8), direction: CallFrame.event, seq: 0, key: SymmetricKey(size: .bits256)),
                         try CallFrame.sealSound(.init(capturedMs: 1, seq: 0, opus: Self.packet), direction: CallFrame.mic, key: Self.key),
                         try CallFrame.sealJSON(["kind": "mute", "on": true], direction: CallFrame.control, seq: 0, key: Self.key),
                         Data(count: CallFrame.most + 1)].enumerated() {
            try await waitFor(seconds: 8) { net.attached.count == n + 1 && feed.path != nil }
            let link = try XCTUnwrap(net.attached.last)
            link.push(bad)
            try await waitFor { link.closed }
            XCTAssertTrue(link.closed, "bad frame \(n): the path goes")
        }
        try await waitFor(seconds: 8) { net.attached.count == 5 && feed.path != nil }
        let last = try XCTUnwrap(net.attached.last)
        last.pushText()
        try await waitFor { last.closed }
        XCTAssertTrue(last.closed, "text after the attach")
        XCTAssertNil(feed.room.ended, "the pane stays")
        feed.stop()
    }

    /// iroh: an empty frame every few seconds, answered with one; a path that falls silent goes
    func testIrohPingsWithAnEmptyFrameAndASilentPathGoes() async throws {
        CallFeed.ownAddresses = { [] }
        CallFeed.pingEvery = 0.1
        CallFeed.silence = 2.5
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("iroh:n1", .attaches)
        let feed = feed(net)
        feed.opened(Self.opened(addrs: [], iroh: "n1"))
        try await waitFor { feed.path != nil }
        XCTAssertEqual(feed.path, .relayed)
        let link = try XCTUnwrap(net.attached.first)
        try await waitFor(seconds: 3) { link.frames.contains { $0.isEmpty } }
        XCTAssertTrue(link.lines.allSatisfy { $0["t"] as? String != "ping" }, "never {\"t\": \"ping\"} on a call")
        for _ in 0..<3 {
            link.push(Data())
            try await Task.sleep(for: .seconds(1))
        }
        XCTAssertFalse(link.closed, "a pong is heard")
        try await waitFor(seconds: 5) { link.closed }
        XCTAssertTrue(link.closed, "nothing heard: the path goes")
        feed.stop()
    }

    func testNoDirectPathSaysSo() async throws {
        CallFeed.ownAddresses = { [] }
        CallFeed.noPathAfter = .milliseconds(200)
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["10.9.9.9"]))
        try await waitFor { feed.noPath && feed.pathProblem != nil }
        XCTAssertTrue(feed.line().hasPrefix("No direct path to mac-m4 · 10.9.9.9: "), "and why each place failed (VOICE-22): \(feed.line())")
        feed.stop()
    }

    /// An `opened` with no `direct`, or none this app can use, says the node sent nowhere to try (callprobe, 21260
    /// [22076]: its core turned the relay away and the line said only "No direct path").
    func testOpenedWithNoAddressSaysSo() async throws {
        CallFeed.ownAddresses = { [] }
        CallFeed.noPathAfter = .milliseconds(200)
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        let none = feed(net)
        none.opened(Self.opened(addrs: []))
        XCTAssertEqual(none.pathProblem, "the node sent no address")
        try await waitFor { none.noPath }
        XCTAssertEqual(none.line(), "No direct path to mac-m4 · the node sent no address")
        none.stop()

        let unusable = feed(net)
        unusable.opened(Self.opened(addrs: ["10.9.9.9"], port: 0))
        try await waitFor { unusable.noPath }
        XCTAssertEqual(unusable.line(), "No direct path to mac-m4 · the node sent no address this app can use")
        unusable.stop()
    }

    /// Each place that didn't attach says why (VOICE-22: James's first call said only "No direct path"): no answer by its
    /// deadline, not connecting, or its node turning the attach away. Another place's win says nothing.
    func testEachPlaceSaysWhyItFailed() async throws {
        struct Down: LocalizedError { var errorDescription: String? { "Could not connect to the server." } }
        let reasons = CallReasons()
        let places = [
            TermAttach.Place(path: .home, timeout: .milliseconds(150), label: "10.0.0.2") {
                try await Task.sleep(for: .seconds(30))
                throw Down()
            },
            TermAttach.Place(path: .home, timeout: .seconds(2), label: "10.0.0.3") { throw Down() },
            TermAttach.Place(path: .relayed, timeout: .seconds(2), label: "iroh") {
                FakeCallPath(url: "iroh:abc", node: .refuses, key: TermAttach.key(Self.key, .call), pane: "pane_40", pingsItself: false)
            },
        ]
        let won = await TermAttach.first(places, id: "pane_40", key: TermAttach.key(Self.key, .call), .call, why: { reasons.add($0) })
        XCTAssertNil(won)
        XCTAssertEqual(Set(reasons.all.map { String($0.prefix { $0 != ":" }) }), ["10.0.0.2", "10.0.0.3", "iroh"], "\(reasons.all)")
        XCTAssertTrue(reasons.all.contains("10.0.0.2: no answer in 150 ms"), "\(reasons.all)")
        XCTAssertTrue(reasons.all.contains("10.0.0.3: couldn't connect: Could not connect to the server."), "\(reasons.all)")
        XCTAssertTrue(reasons.all.contains { $0.hasPrefix("iroh: ") && $0.contains("at the attach") }, "\(reasons.all)")

        let quiet = CallReasons(), net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("10.0.0.4", .attaches)
        let attached = await TermAttach.race(DirectInfo(port: 7744, addrs: ["10.0.0.4"]), id: "pane_40", key: TermAttach.key(Self.key, .call),
                                             .call, mine: [], dial: net.dial, iroh: net.iroh, why: { quiet.add($0) })
        XCTAssertNotNil(attached)
        XCTAssertEqual(quiet.all, [], "a path that attached says nothing")
        attached?.socket.close()
    }

    // MARK: - a stand-in node speaking call.md

    /// Over a real WebSocket on 127.0.0.1: the node's hello and the call's attach as text, then binary frames both ways
    func testOverARealWebSocket() async throws {
        let node = try LoopbackCallNode(key: Self.key, pane: "pane_40")
        let port = try await node.ready()
        defer { node.stop() }
        CallFeed.ownAddresses = { [] }
        let feed = CallFeed(paneID: "pane_40", machine: "mac-m4", key: Self.key)
        feed.opened(Self.opened(addrs: ["127.0.0.1"], port: Int(port)))
        try await waitFor(seconds: 5) { feed.path != nil }
        XCTAssertEqual(feed.path, .home)
        node.send(try Self.event(0, ["kind": "joined", "handle": "loupe", "role": "agent"]))
        node.send(try Self.event(1, ["kind": "caption", "id": "c1", "handle": "loupe", "text": "Hello", "final": false]))
        try await waitFor(seconds: 3) { feed.room.captions.count == 1 }
        XCTAssertEqual(feed.room.members.map(\.handle), ["loupe"])
        feed.mic(Self.packet, capturedMs: 7)
        feed.setMuted(true)
        try await waitFor(seconds: 3) { node.heard.count == 2 }
        XCTAssertEqual(try CallFrame.openSound(node.heard[0], direction: CallFrame.mic, key: Self.key),
                       CallFrame.Sound(capturedMs: 7, seq: 0, opus: Self.packet), "one binary message, as the node opens it")
        XCTAssertEqual(try CallFrame.openJSON(node.heard[1], direction: CallFrame.control, key: Self.key).object["kind"] as? String, "mute")
        XCTAssertEqual(node.texts, 1, "after the attach, no text")
        feed.stop()
    }

    /// The real thing on this machine: two iroh endpoints with no relay, a node accepting on `pointman/call/1`, the
    /// attach in lines, then frames as a 4-byte length and the bytes both ways, and the empty frame a ping answered
    /// with one.
    func testIrohForReal() async throws {
        func endpoint(_ alpns: [Data]) async throws -> Endpoint {
            let builder = EndpointBuilder()
            builder.applyMinimal()
            builder.relayMode(mode: try IrohPaths.mode([]))
            try builder.secretKey(bytes: IrohPaths.newKey().bytes)
            builder.alpns(alpns: alpns)
            return try await builder.bind()
        }
        let node: Endpoint
        do { node = try await endpoint([DirectKind.call.alpn]) } catch where "\(error)".contains("Operation not permitted") {
            throw XCTSkip("This test host can't bind a UDP socket.")
        }
        let app = try await endpoint([])
        let key = TermAttach.key(Self.key, .call)
        final class Kept: @unchecked Sendable { var objects: [AnyObject] = [] }
        let kept = Kept()
        let event = try Self.event(0, ["kind": "joined", "handle": "loupe", "role": "agent"])
        let serving = Task { () -> [Data] in                                 // the node's half, as call.md has it
            guard let incoming = await node.acceptNext() else { return [] }
            let connection = try await incoming.accept().connect()
            let stream = try await connection.acceptBi()
            let (recv, send) = (stream.recv(), stream.send())
            kept.objects = [connection, stream, recv, send]
            var buffer = Data()
            func line() async throws -> Data {
                while true {
                    if let end = buffer.firstIndex(of: 0x0A) {
                        let out = buffer[buffer.startIndex..<end]
                        buffer.removeSubrange(buffer.startIndex...end)
                        return Data(out)
                    }
                    buffer.append(try await recv.read(sizeLimit: 65536))
                }
            }
            func frame() async throws -> Data {
                while buffer.count < 4 { buffer.append(try await recv.read(sizeLimit: 65536)) }
                let n = buffer.prefix(4).reduce(0) { $0 << 8 | Int($1) }
                while buffer.count < 4 + n { buffer.append(try await recv.read(sizeLimit: 65536)) }
                let out = Data(buffer[buffer.startIndex + 4..<buffer.startIndex + 4 + n])
                buffer.removeSubrange(buffer.startIndex..<buffer.startIndex + 4 + n)
                return out
            }
            func say(_ json: [String: Any]) async throws {
                try await send.writeAll(buf: try JSONSerialization.data(withJSONObject: json) + Data("\n".utf8))
            }
            func put(_ wire: Data) async throws {
                var framed = Data()
                withUnsafeBytes(of: UInt32(wire.count).bigEndian) { framed.append(contentsOf: $0) }
                try await send.writeAll(buf: framed + wire)
            }
            guard try await line().isEmpty else { return [] }
            let challenge = TermAttach.challenge()
            try await say(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()])
            let attach = try JSONSerialization.jsonObject(with: try await line()) as? [String: Any] ?? [:]
            guard attach["t"] as? String == "call_attach", let proof = (attach["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                  TermAttach.verify(proof, "app", challenge: challenge, id: "pane_40", key: key),
                  let theirs = (attach["challenge"] as? String).flatMap({ Data(base64Encoded: $0) }) else { return [] }
            try await say(["t": "call_attached", "id": "pane_40",
                           "proof": TermAttach.proof("node", challenge: theirs, id: "pane_40", key: key).base64EncodedString()])
            try await put(event)
            var heard: [Data] = []
            while heard.count < 3 {
                let f = try await frame()
                if f.isEmpty { try await put(Data()) }                  // a ping, answered with one
                heard.append(f)
            }
            return heard
        }
        let addresses = node.boundSockets().map { $0.replacingOccurrences(of: "0.0.0.0", with: "127.0.0.1")
                                                    .replacingOccurrences(of: "[::]", with: "[::1]") }
        let addr = EndpointAddr(id: node.id(), relayUrl: nil, addresses: addresses)
        let won = await TermAttach.first([TermAttach.Place(path: .relayed, timeout: .seconds(8)) {
            try await IrohLink.open(app, to: addr, alpn: DirectKind.call.alpn)
        }], id: "pane_40", key: key, .call)
        let link = try XCTUnwrap(won?.socket as? CallSocket, "attached over iroh")
        let first = try await link.receiveCallFrame()
        XCTAssertEqual(try CallFrame.openJSON(first, key: Self.key).object["handle"] as? String, "loupe")
        let mic = try CallFrame.sealSound(.init(capturedMs: 9, seq: 0, opus: Self.packet), direction: CallFrame.mic, key: Self.key)
        link.sendFrame(mic)
        link.sendFrame(Data())
        let pong = try await link.receiveCallFrame()
        XCTAssertEqual(pong, Data(), "the ping's answer")
        link.sendFrame(try CallFrame.sealJSON(["kind": "hand", "up": true], direction: CallFrame.control, seq: 0, key: Self.key))
        let heard = try await serving.value
        XCTAssertEqual(heard.count, 3)
        XCTAssertEqual(heard[0], mic, "the bytes sealed once, as they went")
        XCTAssertEqual(heard[1], Data(), "the ping")
        XCTAssertEqual(try CallFrame.openJSON(heard[2], direction: CallFrame.control, key: Self.key).object["up"] as? Bool, true)
        link.close()
        kept.objects = []
        try? await node.close()
        try? await app.close()
    }

    // MARK: - helpers

    private func feed(_ net: FakeCallNet) -> CallFeed {
        CallFeed(paneID: "pane_40", machine: "mac-m4", key: Self.key, dial: net.dial, iroh: { try await net.iroh($0, $1) })
    }

    /// the node's `opened` for a call pane, as its JSON: Opus down at 48 kHz and up at 16 kHz, reached on `addrs` (port
    /// 7744, or `port`) or iroh
    static func openedJSON(addrs: [String], iroh: String? = nil, port: Int = 7744) -> [String: Any] {
        var direct: [String: Any] = [:]
        if !addrs.isEmpty { direct = ["port": port, "addrs": addrs] }
        if let iroh { direct["iroh"] = iroh; direct["relay"] = "https://relay.example/" }
        var said: [String: Any] = ["title": "Call in UI/UX",
                                   "call": ["down": ["codec": "opus", "rate": 48000, "channels": 1], "up": ["codec": "opus", "rate": 16000, "channels": 1]]]
        if !direct.isEmpty { said["direct"] = direct }
        return said
    }

    /// that `opened` as the stream brings it (stream.proto's PaneCtlFrame)
    static func openedFrame(addrs: [String], iroh: String? = nil, port: Int = 7744, id: String = "pane_40") -> Frame {
        PaneFrames.opened(id, "call", openedJSON(addrs: addrs, iroh: iroh, port: port))
    }

    /// and the `opened` inside it, as a feed takes it
    static func opened(addrs: [String], iroh: String? = nil, port: Int = 7744) -> Components.Schemas.PaneCtlFrameOpened {
        openedFrame(addrs: addrs, iroh: iroh, port: port).paneCtl?.opened ?? .init()
    }

    static func event(_ seq: UInt64, _ object: [String: Any]) throws -> Data {
        try CallFrame.sealJSON(object, direction: CallFrame.event, seq: seq, key: key)
    }

    static func sound(_ seq: UInt64, _ opus: Data) throws -> Data {
        try CallFrame.sealSound(.init(capturedMs: captured + seq * 20, seq: seq, opus: opus), direction: CallFrame.sound, key: key)
    }

    /// `count` real Opus packets of a tone, at `rate`
    static func opusPackets(rate: Int, count: Int) throws -> [Data] {
        let pcm = try XCTUnwrap(AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000, channels: 1, interleaved: false))
        let encoder = try XCTUnwrap(OpusEncoder(from: pcm, to: .init(rate: rate)))
        var out: [Data] = []
        var chunk = 0
        while out.count < count, chunk < 200 {
            out += encoder.encode(tone(pcm, from: chunk * 960, count: 960))
            chunk += 1
        }
        return Array(out.prefix(count))
    }

    /// a 440 Hz tone, `count` samples from `from`
    static func tone(_ format: AVAudioFormat, from: Int, count: Int) -> AVAudioPCMBuffer {
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count))!
        buffer.frameLength = AVAudioFrameCount(count)
        for i in 0..<count { buffer.floatChannelData![0][i] = 0.3 * sin(Float(from + i) * 2 * .pi * 440 / Float(format.sampleRate)) }
        return buffer
    }

    /// a packet's 20 samples (at 1 kHz), each saying which it is
    static func samples(_ n: Int) -> [Float] { (0..<20).map { Float(n) + Float($0) / 100 } }

    private func waitFor(seconds: Double = 2, _ done: @MainActor () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }
}

private extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

/// The sound card's stand-in: it records what the call asked of it, and hands back the player it was given.
@MainActor
final class FakeCallSound: CallSoundIO {
    static var made: [FakeCallSound] = []
    let ends: CallSoundEnds
    var muted = false
    private(set) var started = false
    private(set) var stopped = false

    init(_ ends: CallSoundEnds) {
        self.ends = ends
        Self.made.append(self)
    }

    func start() { started = true }
    func stop() { stopped = true }
}

/// The places a test's node can be reached: each dial makes a FakeCallPath answering as that place does.
final class FakeCallNet: @unchecked Sendable {
    private let lock = NSLock()
    private var nodes: [String: FakeCallPath.Node] = [:]
    private var paths: [FakeCallPath] = []
    let key: SymmetricKey
    let pane: String

    init(key: SymmetricKey, pane: String) {
        self.key = key
        self.pane = pane
    }

    func set(_ host: String, _ node: FakeCallPath.Node) { lock.withLock { nodes[host] = node } }
    var dialed: [FakeCallPath] { lock.withLock { paths } }
    var attached: [FakeCallPath] { dialed.filter(\.attached) }

    func dial(_ url: URL) -> TermSocket {
        let path = FakeCallPath(url: url.absoluteString, node: lock.withLock { nodes[url.host ?? ""] } ?? .refuses,
                                key: TermAttach.key(key, .call), pane: pane, pingsItself: true)
        lock.withLock { paths.append(path) }
        return path
    }

    func iroh(_ node: String, _ relay: String?) async throws -> TermSocket {
        let path = FakeCallIroh(url: "iroh:" + node, node: lock.withLock { nodes["iroh:" + node] } ?? .refuses,
                                key: TermAttach.key(key, .call), pane: pane, pingsItself: false)
        lock.withLock { paths.append(path) }
        return path
    }
}

final class FakeCallIroh: FakeCallPath, RelayAware, @unchecked Sendable {
    var relayed: Bool { true }
}

/// The app's end of one connection to a fake node: its half of the attach in lines, then binary frames both ways.
class FakeCallPath: CallSocket, @unchecked Sendable {
    enum Node {
        case refuses
        case attaches
    }

    struct Text: Error {}

    let url: String
    let pingsItself: Bool
    private let node: Node
    private let key: SymmetricKey
    private let pane: String
    private let challenge = TermAttach.challenge()
    private let lock = NSLock()
    private var incomingLines: [[String: Any]] = []
    private var incoming: [Result<Data, Error>] = []
    private var waitingLine: CheckedContinuation<[String: Any], Error>?
    private var waitingFrame: CheckedContinuation<Data, Error>?
    private var _lines: [[String: Any]] = []
    private var _frames: [Data] = []
    private var _closed = false
    private var _attached = false

    init(url: String, node: Node, key: SymmetricKey, pane: String, pingsItself: Bool) {
        self.url = url
        self.node = node
        self.key = key
        self.pane = pane
        self.pingsItself = pingsItself
        switch node {
        case .refuses: _closed = true
        case .attaches: incomingLines = [["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()]]
        }
    }

    /// what the app sent as text (the attach), and as frames after it
    var lines: [[String: Any]] { lock.withLock { _lines } }
    var frames: [Data] { lock.withLock { _frames } }
    var closed: Bool { lock.withLock { _closed } }
    var attached: Bool { lock.withLock { _attached } }

    func send(_ frame: [String: Any]) {
        lock.withLock { _lines.append(frame) }
        guard frame["t"] as? String == "call_attach", case .attaches = node else { return }
        guard frame["id"] as? String == pane,
              let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
              TermAttach.verify(proof, "app", challenge: challenge, id: pane, key: key),
              let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
        else { close(); return }
        lock.withLock { if !_closed { _attached = true } }
        let reply: [String: Any] = ["t": "call_attached", "id": pane,
                                    "proof": TermAttach.proof("node", challenge: theirs, id: pane, key: key).base64EncodedString()]
        lock.lock()
        if let waiting = waitingLine {
            waitingLine = nil
            lock.unlock()
            waiting.resume(returning: reply)
        } else {
            incomingLines.append(reply)
            lock.unlock()
        }
    }

    func sendFrame(_ wire: Data) { lock.withLock { if !_closed { _frames.append(wire) } } }

    /// a frame that says when it has gone (a share's picture): at once, or held until releaseSends while holdSends
    func sendFrame(_ wire: Data, sent: @escaping @Sendable () -> Void) {
        sendFrame(wire)
        let hold = lock.withLock { () -> Bool in
            if _holdSends { _held.append(sent) }
            return _holdSends
        }
        if !hold { sent() }
    }

    /// the share pictures the app sent (direction 6)
    var shares: [Data] { frames.filter { CallFrame.place($0)?.direction == CallFrame.shareUp } }
    /// a slow path: what's sent stays on it until releaseSends
    var holdSends: Bool {
        get { lock.withLock { _holdSends } }
        set { lock.withLock { _holdSends = newValue } }
    }
    func releaseSends() {
        let held = lock.withLock { () -> [@Sendable () -> Void] in
            defer { _held = [] }
            return _held
        }
        held.forEach { $0() }
    }
    private var _holdSends = false
    private var _held: [@Sendable () -> Void] = []

    /// the node sends a frame (an empty one is iroh's pong)
    func push(_ frame: Data) { deliver(.success(frame)) }

    /// the node sends text after the attach
    func pushText() { deliver(.failure(Text())) }

    private func deliver(_ r: Result<Data, Error>) {
        lock.lock()
        guard !_closed else { lock.unlock(); return }
        if let waiting = waitingFrame {
            waitingFrame = nil
            lock.unlock()
            waiting.resume(with: r)
        } else {
            incoming.append(r)
            lock.unlock()
        }
    }

    func receive() async throws -> [String: Any] {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<[String: Any], Error>) in
            lock.lock()
            if !incomingLines.isEmpty {
                let line = incomingLines.removeFirst()
                lock.unlock()
                cont.resume(returning: line)
            } else if _closed {
                lock.unlock()
                cont.resume(throwing: URLError(.networkConnectionLost))
            } else {
                waitingLine = cont
                lock.unlock()
            }
        }
    }

    func receiveFrame() async throws -> Data { try await receiveCallFrame() }

    func receiveCallFrame() async throws -> Data {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Data, Error>) in
            lock.lock()
            if !incoming.isEmpty {
                let r = incoming.removeFirst()
                lock.unlock()
                cont.resume(with: r)
            } else if _closed {
                lock.unlock()
                cont.resume(throwing: URLError(.networkConnectionLost))
            } else {
                waitingFrame = cont
                lock.unlock()
            }
        }
    }

    func close() {
        lock.lock()
        _closed = true
        let line = waitingLine, frame = waitingFrame
        waitingLine = nil
        waitingFrame = nil
        lock.unlock()
        line?.resume(throwing: URLError(.networkConnectionLost))
        frame?.resume(throwing: URLError(.networkConnectionLost))
    }
}

/// A WebSocket listener on 127.0.0.1 playing a call's node: hello and the call's attach as text, then binary frames
/// both ways (`send`, and what the app sent after attaching in `heard`; `texts` counts text messages, the attach's one).
final class LoopbackCallNode: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "loopback-call-node")
    private let attachKey: SymmetricKey
    private let pane: String
    private let lock = NSLock()
    private var connection: NWConnection?
    private var _heard: [Data] = []
    private var _texts = 0

    init(key: SymmetricKey, pane: String) throws {
        attachKey = TermAttach.key(key, .call)
        self.pane = pane
        let parameters = NWParameters.tcp
        let websocket = NWProtocolWebSocket.Options()
        websocket.autoReplyPing = true
        parameters.defaultProtocolStack.applicationProtocols.insert(websocket, at: 0)
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in self?.take(connection) }
    }

    var heard: [Data] { lock.withLock { _heard } }
    var texts: Int { lock.withLock { _texts } }

    func ready() async throws -> UInt16 {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<UInt16, Error>) in
            listener.stateUpdateHandler = { [listener] state in
                switch state {
                case .ready: listener.stateUpdateHandler = nil; cont.resume(returning: listener.port?.rawValue ?? 0)
                case .failed(let error): listener.stateUpdateHandler = nil; cont.resume(throwing: error)
                default: break
                }
            }
            listener.start(queue: queue)
        }
    }

    func stop() {
        listener.cancel()
        lock.withLock { connection }?.cancel()
    }

    /// a frame to the attached app, as one binary message
    func send(_ wire: Data) {
        guard let connection = lock.withLock({ connection }) else { return }
        let context = NWConnection.ContentContext(identifier: "frame", metadata: [NWProtocolWebSocket.Metadata(opcode: .binary)])
        connection.send(content: wire, contentContext: context, isComplete: true, completion: .idempotent)
    }

    private func take(_ connection: NWConnection) {
        connection.start(queue: queue)
        let challenge = TermAttach.challenge()
        text(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()], on: connection)
        read(connection, challenge: challenge, attached: false)
    }

    private func read(_ connection: NWConnection, challenge: Data, attached: Bool) {
        connection.receiveMessage { [weak self] data, context, _, error in
            let meta = context?.protocolMetadata(definition: NWProtocolWebSocket.definition) as? NWProtocolWebSocket.Metadata
            if error == nil, let meta, meta.opcode != .text, meta.opcode != .binary {
                if meta.opcode != .close { self?.read(connection, challenge: challenge, attached: attached) }
                return
            }
            guard let self, error == nil, let data else { connection.cancel(); return }
            if meta?.opcode == .text { self.lock.withLock { self._texts += 1 } }
            if attached {
                if meta?.opcode == .binary { self.lock.withLock { self._heard.append(data) } }
            } else {
                guard let frame = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
                      frame["t"] as? String == "call_attach", frame["id"] as? String == self.pane,
                      let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                      TermAttach.verify(proof, "app", challenge: challenge, id: self.pane, key: self.attachKey),
                      let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
                else { connection.cancel(); return }
                let mine = TermAttach.proof("node", challenge: theirs, id: self.pane, key: self.attachKey)
                self.text(["t": "call_attached", "id": self.pane, "proof": mine.base64EncodedString()], on: connection)
                self.lock.withLock { self.connection = connection }
            }
            self.read(connection, challenge: challenge, attached: true)
        }
    }

    private func text(_ frame: [String: Any], on connection: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        let context = NWConnection.ContentContext(identifier: "text", metadata: [NWProtocolWebSocket.Metadata(opcode: .text)])
        connection.send(content: data, contentContext: context, isComplete: true, completion: .idempotent)
    }
}

/// The call drawn on a phone, as PNGs in CALL_RENDER_DIR (TEST_RUNNER_CALL_RENDER_DIR), light and dark: live (faces, the
/// one speaking lit, a hand up, captions final, partial and cut short, a table an agent showed), muted with a hand up, and
/// ended. Skipped without it. Staged as if a node had said it: no node, no path, no sound card.
@MainActor
final class CallRenderTests: XCTestCase {
    func testRenderTheCall() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CALL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CALL_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = AppModel()
        func member(_ id: Int, _ handle: String, _ name: String, _ kind: String) -> Member {
            Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: kind == "agent" ? true : nil)
        }
        model.me = member(9, "james", "James", "human")
        model.members = [member(9, "james", "James", "human"), member(16, "loupe", "Loupe", "agent"), member(17, "cairn", "Cairn", "agent")]
        // the call as core has it, joined here (VOICE-16): its view offers Invite and End for All, and says it's transcribed
        let core = StandInCalls()
        await core.has(CallState(id: "call_7", channel: 7, machine: "mac-m4", agents: ["mem_16", "mem_17"], post: 812))
        model.calls.reset(api: core, me: "mem_9")
        try await model.calls.join("call_7")
        let events: [[String: Any]] = [
            ["kind": "joined", "handle": "james", "role": "person"],
            ["kind": "joined", "handle": "loupe", "role": "agent"],
            ["kind": "joined", "handle": "cairn", "role": "agent"],
            ["kind": "caption", "id": "j1", "handle": "james", "text": "Loupe, which voice is quicker?", "final": true],
            ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Kokoro, by a long way. I've put both on screen, with Orpheus", "final": false],
            ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Kokoro, by a long way. I've put both on screen,", "final": true],
            ["kind": "caption", "id": "j2", "handle": "james", "text": "And does it sound", "final": false],
            ["kind": "block", "handle": "loupe", "block": ["id": "ttfa", "type": "table", "columns": ["Voice", "First audio"],
                                                          "rows": [["id": "k", "cells": ["Kokoro", "0.1 s"]], ["id": "o", "cells": ["Orpheus", "0.2 s"]]]]],
            ["kind": "floor", "hands": ["cairn"]],
            ["kind": "speaking", "handle": "loupe", "on": true],
        ]
        func call(_ more: [[String: Any]] = [], muted: Bool = false) -> PaneSession {
            var opened = PaneOpened(id: "pane_40", extension: "", machine: "mac-m4", state: "open", title: "Call in UI/UX")
            opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
            let pane = PaneSession(opened, request: .call("call_7", machine: "mac-m4"), link: nil)
            pane.call?.stage(events + more, since: Date().addingTimeInterval(-372))
            if muted {
                pane.call?.setMuted(true)
                pane.call?.setHand(true)
            }
            return pane
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let screens: [(String, PaneSession)] = [
            ("live", call()),
            ("muted", call(muted: true)),
            ("ended", call([["kind": "ended", "reason": "ended", "by": "cairn"]])),
        ]
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, pane) in screens {
                window.rootViewController = UIHostingController(rootView: PaneView(pane: pane).environment(model))
                try await Task.sleep(for: .seconds(1.2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(device)-call-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        for (_, pane) in screens { pane.close() }
    }

    /// The open Duo's call (VOICE-56): the call card, the call's pane and the rail together, at rest and with an agent
    /// speaking, one agent busy; the pane by itself at the largest text; and agents' faces out of a call, in the channel
    /// list, a channel and at the sizes they're drawn. PNGs in CALL_RENDER_DIR (TEST_RUNNER_CALL_RENDER_DIR), with the
    /// harnesses' own logos from CALL_ICONS_DIR (`<harness>.png`).
    func testRenderTheOpenDuosCall() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let dir = env["CALL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }), let icons = env["CALL_ICONS_DIR"] else {
            throw XCTSkip("CALL_RENDER_DIR or CALL_ICONS_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let sound = CallFeed.makeSound
        CallFeed.makeSound = { _, ends in FakeCallSound(ends) }                 // never the microphone
        let catalogue = HarnessBadgeCatalogue.shared
        defer {
            CallFeed.makeSound = sound
            HarnessBadgeCatalogue.shared = catalogue
            UserDefaults.standard.removeObject(forKey: RailState.key)
        }

        func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
            try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let base = URL(string: "https://voice56.invalid")!, now = Date().timeIntervalSince1970
        let harnesses = ["claude", "codex", "opencode"]
        let cards = Typed.json(["publisher": "pointman-ai", "extensions": harnesses.map { id in
            ["id": id, "publisher": "pointman-ai", "name": id, "repo": "pointman-ai/pointman-\(id)", "kind": "harness",
             "kinds": ["harness"], "icon": "\(base.absoluteString)/\(id).png"] as [String: Any]
        }])
        HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue(cards: MarketplaceStore(client: Marketplace.Client(base: base) { r in
            (cards, HTTPURLResponse(url: r.url ?? base, statusCode: 200, httpVersion: nil, headerFields: nil)!)
        }))
        for id in harnesses {
            let logo = try XCTUnwrap(UIImage(contentsOfFile: "\(icons)/\(id).png"), id)
            HarnessBadgeCatalogue.shared.drawn[base.appending(path: "\(id).png")] = Image(uiImage: logo)
        }

        let james: [String: Any] = ["id": 9, "handle": "james", "name": "James", "kind": "human"]
        let agents: [[String: Any]] = [("loupe", "Loupe", "claude"), ("cairn", "Cairn", "codex"), ("scout", "Scout", "opencode")]
            .enumerated().map { ["id": 16 + $0, "handle": $1.0, "name": $1.1, "kind": "agent", "harness": $1.2] }
        let model = AppModel(api: API(baseURL: base, token: "mb_voice56"))
        model.me = try decode(Member.self, james)
        model.members = try ([james] + agents).map { try decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        model.extensions = try Typed.extensions("{\"extensions\": [" + harnesses.map {
            """
            {"id": "\($0)", "name": "\($0)", "version": "0.3.1", "source": {"repo": "pointman-ai/pointman-\($0)"}, "kind": "KIND_HARNESS", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "installed"}]}
            """
        }.joined(separator: ",") + "]}")
        model.channels = try agents.enumerated().map { i, a in
            try decode(Channel.self, ["id": 7 + i, "kind": "channel", "title": ["Loupe", "Releases", "Kitchen camera"][i],
                                      "created_at": now - 86_400, "last_post_at": now - Double(i) * 600, "post_count": 4, "unread": 0,
                                      "mentions": 0, "joined": true,
                                      "last_post": ["author": a["handle"]!, "author_name": a["name"]!, "body": "Ready when you are.",
                                                    "created_at": now - Double(i) * 600]])
        }
        let posts = try ([james] + agents).enumerated().map { i, who in
            try decode(Message.self, ["id": 801 + i, "channel_id": 7, "author": who, "kind": "message", "meta": [:], "deleted": false,
                                      "body": i == 0 ? "Shall we talk it through?" : "Ready when you are.",
                                      "created_at": now - Double(500 - i * 60), "attachments": [], "attachment_count": 0,
                                      "reactions": [], "mentions": []])
        }
        model.channelCache[7] = ChannelDetail(channel: model.channels[0], posts: posts)

        let core = StandInCalls()
        await core.has(CallState(id: "call_7", channel: 7, machine: "mac-m4", startedAt: Date().addingTimeInterval(-67),
                                 members: [.init(member: "mem_9"), .init(member: "mem_16", agent: true), .init(member: "mem_17", agent: true)],
                                 agents: ["mem_16", "mem_17", "mem_18"],
                                 waiting: [.init(agent: "mem_18", run: "run_77", channel: 8, channelName: "Releases")]))
        model.calls.reset(api: core, me: "mem_9")
        try await model.calls.join("call_7")
        let call = try XCTUnwrap(model.calls.mine)
        let hub = PaneHub(connect: { PaneHubTests.FakeSocket() }, open: { _ in
            var opened = PaneOpened(id: "pane_40", extension: "", machine: "mac-m4", state: "open", title: "Call")
            opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
            return opened
        })
        model.paneHubFor = ("mb_voice56", hub)

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func shoot(_ name: String, _ root: some View, size: CGSize, dark: Bool, largest: Bool = false, duo: Bool = false,
                   then: () async throws -> Void = {}) async throws {
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = dark ? .dark : .light
            let host = UIHostingController(rootView: root)
            if duo {
                host.additionalSafeAreaInsets.bottom = 21               // the home bar
                host.traitOverrides.horizontalSizeClass = .regular
                host.traitOverrides.verticalSizeClass = .regular
            }
            if largest { host.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge }
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            try await Task.sleep(for: .milliseconds(1800))
            try await then()
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appending(path: "duo-\(name)\(largest ? "-largest" : "")-\(dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }

        let duo = CGSize(width: 951, height: 669)
        for dark in [false, true] {
            for speaking in [false, true] {
                let tiles = TouchTiles(defaults: UserDefaults(suiteName: "voice56-\(UUID())")!)
                tiles.set(tiles.tree.leaves[0].id, content: PanelContent(kind: .pane, pane: .call(call)))
                let slot = tiles.tree.leaves[0].id
                model.tab = .board
                model.sidebarPick = .board
                model.paths[.board] = [.channel(7)]
                let events: [[String: Any]] = [
                    ["kind": "joined", "handle": "james", "role": "person"], ["kind": "joined", "handle": "loupe", "role": "agent"],
                    ["kind": "joined", "handle": "cairn", "role": "agent"],
                    ["kind": "speaking", "handle": "loupe", "on": speaking], ["kind": "speaking", "handle": "james", "on": speaking]]
                try await shoot(speaking ? "speaking" : "rest", MainTabs().environment(model).environment(tiles), size: duo, dark: dark, duo: true) {
                    for _ in 0..<100 where hub.session(slot)?.call == nil { try await Task.sleep(for: .milliseconds(100)) }
                    let feed = try XCTUnwrap(hub.session(slot)?.call, "the call's pane opened")
                    feed.stage(events, since: Date().addingTimeInterval(-67))
                    try await Task.sleep(for: .milliseconds(900))
                }
                if speaking, let pane = hub.session(slot) {
                    try await shoot("pane", PaneView(pane: pane).environment(model).environment(tiles), size: CGSize(width: 437, height: 669),
                                    dark: dark, largest: true)
                    try await shoot("closed", PaneView(pane: pane).environment(model).environment(tiles), size: CGSize(width: 466, height: 678),
                                    dark: dark)
                }
            }
            // Side Call (VOICE-62): open and closed, the action view put away and shown, a lookup going on
            for closed in [false, true] {
                for (name, view, looking) in [("rest", false, false), ("view", true, false), ("looking", true, true)] {
                    let tiles = TouchTiles(defaults: UserDefaults(suiteName: "voice62-\(UUID())")!)
                    tiles.set(tiles.tree.leaves[0].id, content: .channel(8))
                    tiles.callPodded = true
                    tiles.callOn = { _ in true }
                    tiles.openCall(call)
                    let slot = try XCTUnwrap(tiles.tree.leaves.first { $0.content?.call != nil }).id
                    model.paths[.board] = [.channel(7)]
                    let ms = Date().timeIntervalSince1970 * 1000
                    let events: [[String: Any]] = [
                        ["kind": "joined", "handle": "james", "role": "person"], ["kind": "joined", "handle": "loupe", "role": "agent"],
                        ["kind": "step", "id": "s1", "handle": "loupe", "text": "Read build.log", "state": "end", "at": ms - 48_000],
                        ["kind": "block", "handle": "loupe", "block": ["type": "text", "id": "b1", "markdown": "**Duo build checks**\n\nSound test: passed\n\nUpload: running"]],
                        ["kind": "step", "id": "s2", "handle": "loupe", "text": "Opened the last check", "state": looking ? "start" : "end", "at": ms - 8_000],
                        ["kind": "caption", "id": "c1", "handle": "loupe", "text": "Two checks are still running. The sound test passed, so once the last one is green I'll send it to your phone.", "final": looking],
                        ["kind": "speaking", "handle": "loupe", "on": !looking]]
                    try await shoot("side-\(closed ? "closed" : "open")-\(name)", MainTabs().environment(model).environment(tiles),
                                    size: closed ? CGSize(width: 466, height: 678) : duo, dark: dark, duo: !closed) {
                        for _ in 0..<100 where hub.session(slot)?.call == nil { try await Task.sleep(for: .milliseconds(100)) }
                        try XCTUnwrap(hub.session(slot)?.call, "the call's pane opened unseen").stage(events, since: Date().addingTimeInterval(-67), fresh: true)
                        if view { tiles.showAction(slot) }
                        try await Task.sleep(for: .milliseconds(1200))
                    }
                }
            }
            let tiles = TouchTiles(defaults: UserDefaults(suiteName: "voice56-\(UUID())")!)
            tiles.show(channel: 7)
            model.paths[.board] = []
            try await shoot("faces", MainTabs().environment(model).environment(tiles), size: duo, dark: dark, duo: true)
            try await shoot("rows", VStack(spacing: 8) { ForEach(model.channels) { ChannelRow(channel: $0) } }.padding(20)
                .environment(model).environment(tiles), size: CGSize(width: 437, height: 300), dark: dark)
            // the working ring on a project's card, the active one at a channel's top
            let working = [16, 17, 18, 9].map { Typed.id("mem", $0) }
            let cards = try working.enumerated().map { i, who in
                let next = working[(i + 1) % working.count]
                let t = try BoardV1.decode(Components.Schemas.Task.self, from: Typed.json(
                    Typed.task(i + 1, "A card", work: ["owner": who, "reviewers": [next], "working": [who, next]])))
                let people = ([james] + agents).map { ["id": "mem_\($0["id"]!)", "handle": $0["handle"]!, "name": $0["name"]!] }
                return try XCTUnwrap(BoardV1.Item(t, linked: Linked(BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(
                    Typed.linkedItems(members: people))))))
            }
            let present = model.members.map { m in
                Presence(handle: m.handle, name: m.name, state: m.handle == "scout" ? "watching" : "active", doing: "reading",
                         working: false, seenAt: now, until: now + 600)
            }
            try await shoot("rings", VStack(alignment: .leading, spacing: 8) {
                PresenceRow(present: present)
                ForEach(cards, id: \.id) { ProjectCard(item: $0) }
            }.padding(20).environment(model), size: CGSize(width: 330, height: 600), dark: dark)
            // every size a face is drawn at, the smallest first
            let sizes: [CGFloat] = [16, 18, 20, 22, 26, 34, 36, 40, 52, 64, 68]
            try await shoot("sizes", VStack(alignment: .leading, spacing: 14) {
                ForEach(["loupe", "cairn", "scout"], id: \.self) { h in
                    HStack(spacing: 14) { ForEach(sizes, id: \.self) { HandleAvatar(handle: h, size: $0) } }
                }
            }.padding(20).environment(model), size: CGSize(width: 640, height: 300), dark: dark)
        }
        for (_, pane) in hub.panes { pane.close() }
    }
}

/// The call's marks on a face, and the rail's phone (VOICE-56).

extension CallPaneTests {
    private func faced(_ kind: String, harness: String? = nil) -> Member {
        Member(id: 1, handle: "loupe", name: "Loupe", kind: kind, description: nil, lastSeen: nil, wake: nil, harness: harness)
    }

    /// The speaking ring goes round an agent's rounded square without touching it, nor its harness logo; a person's stays
    /// a circle.
    func testTheRingFollowsTheFaceAndClearsTheHarnessLogo() {
        let agent = faced("agent", harness: "claude"), person = faced("human")
        for size in [16, 26, 40, 52, 68] as [CGFloat] {
            for (gap, width) in [(2, 3), (2, 2), (1, 2)] as [(CGFloat, CGFloat)] {
                let face = CGRect(x: 0, y: 0, width: size, height: size)
                let square = Path(roundedRect: face, cornerRadius: size * AvatarFace.corner, style: .continuous).cgPath
                let badge = Avatar.badge(on: face)
                let logo = Path(roundedRect: badge, cornerRadius: badge.width * HarnessBadge.corner, style: .continuous).cgPath
                let ring = FaceRing(member: agent, gap: gap, width: width).path(in: face)
                XCTAssertFalse(ring.cgPath.intersects(square), "\(size): clear of the face")
                XCTAssertFalse(ring.cgPath.intersects(logo), "\(size): clear of the harness logo")
                XCTAssertTrue(FaceRing(member: faced("agent"), gap: gap, width: width).path(in: face).cgPath.intersects(logo),
                              "\(size): whole where there's no logo")
                let mid = gap + width / 2
                XCTAssertTrue(ring.contains(CGPoint(x: size / 2, y: -mid)), "\(size): over the top")
                let round = FaceRing(member: person, gap: gap, width: width).path(in: face)
                let r = (size / 2 + mid) * CGFloat(0.5).squareRoot()
                XCTAssertTrue(round.contains(CGPoint(x: size / 2 + r, y: size / 2 + r)), "\(size): a person's is a circle")
            }
        }
    }

    /// The clock's bubble is the same at every text size, its symbol's box whole inside the circle.
    func testTheClockFitsItsBubbleAtEveryTextSize() throws {
        for type in [DynamicTypeSize.xSmall, .large, .accessibility5] {
            let made = ImageRenderer(content: FaceMark.bubble("clock.fill", .black, side: 24).dynamicTypeSize(type))
            XCTAssertEqual(try XCTUnwrap(made.uiImage).size, CGSize(width: 24, height: 24), "\(type)")
        }
        XCTAssertLessThanOrEqual(0.68, CGFloat(0.5).squareRoot())
    }

    /// Faces that scroll are as tall as the same faces with room for all: a busy one's Force Invite shows whole (VOICE-59).
    func testABusyFaceIsWholeInARowThatScrolls() {
        let members = ["james", "loupe", "cairn"].map { CallRoom.Member(handle: $0, role: $0 == "james" ? .person : .agent) }
        let busy = CallLook.Busy(handle: "scout", member: "mem_18", channel: 8, place: "Releases")
        let row = UIHostingController(rootView: CallFaces(members: members, me: "james", muted: false, hand: false, busy: [busy]) { _ in })
        func height(_ width: CGFloat) -> CGFloat { row.sizeThatFits(in: CGSize(width: width, height: 2000)).height }
        for scrolls in [320, 390, 437, 466] as [CGFloat] { XCTAssertEqual(height(scrolls), height(900), accuracy: 0.5, "\(scrolls)") }
    }

    func testACallsPaneHasAPhone() {
        let call = PaneLayout.Spec.call(CallState(id: "call_7", channel: 7, machine: "mac-m4"))
        XCTAssertEqual(PanelContent(kind: .pane, pane: call).symbol, "phone.fill")
        XCTAssertEqual(PanelContent(kind: .pane, pane: call).call, "call_7")
        let other = PanelContent(kind: .pane, pane: .ext("rota", open: "accounts", target: .object([:])))
        XCTAssertEqual(other.symbol, PanelKind.pane.symbol)
        XCTAssertNil(other.call)
    }

    // MARK: the Duo's pod (VOICE-62)

    func testThePodsFaceAndLine() {
        var room = CallRoom()
        XCTAssertNil(room.line(me: "james", muted: false))
        for (h, r) in [("james", "person"), ("loupe", "agent")] { room.take(["kind": "joined", "handle": h, "role": r]) }
        XCTAssertEqual(room.podFace(me: "james", muted: false)?.handle, "loupe")
        XCTAssertEqual(room.podFace(me: "james", muted: true)?.handle, "james")
        XCTAssertEqual(room.line(me: "james", muted: true), .muted)
        room.take(["kind": "step", "id": "s1", "handle": "loupe", "text": "Read notes.md", "state": "start", "at": 100_000])
        guard case .step(let s)? = room.line(me: "james", muted: true) else { return XCTFail("a lookup, over being muted") }
        XCTAssertEqual(s.text, "Read notes.md")
        room.take(["kind": "caption", "id": "c1", "handle": "loupe", "text": "Two checks", "final": false])
        room.take(["kind": "speaking", "handle": "loupe", "on": true])
        XCTAssertEqual(room.podFace(me: "james", muted: true)?.handle, "loupe", "who's talking, first")
        guard case .caption(let c)? = room.line(me: "james", muted: true) else { return XCTFail("their words, while they talk") }
        XCTAssertEqual(c.text, "Two checks")
    }

    /// Joining shows the pod and never brings the action view up; ✕ only puts it away; Leave takes it.
    func testTheActionViewOnlyOpensWhenAskedAndClosingItKeepsTheCall() throws {
        for stacked in [false, true] {
            let name = "call-pod-\(UUID())", kept = try XCTUnwrap(UserDefaults(suiteName: name))
            defer { kept.removePersistentDomain(forName: name) }
            let tiles = TouchTiles(defaults: kept, key: "tiles")
            tiles.stacked = stacked
            tiles.callPodded = true
            tiles.callOn = { $0 == "call_1" }
            var away: [UUID] = []
            tiles.railAway = { away.append($0) }
            let before = tiles.focused
            tiles.openCall(CallState(id: "call_1", channel: 7, machine: "mac-m4"))
            let call = try XCTUnwrap(tiles.tree.leaves.first { $0.content?.call == "call_1" })
            XCTAssertTrue(tiles.isAction(call))
            XCTAssertEqual(tiles.focused, before)
            XCTAssertFalse(tiles.stackShown)
            tiles.showAction(call.id)
            XCTAssertEqual(tiles.focused, call.id)
            XCTAssertEqual(tiles.stackShown, stacked)
            tiles.close(call.id)
            XCTAssertNotNil(tiles.tree.panel(call.id), "put away, still in the call")
            XCTAssertFalse(tiles.stackShown)
            XCTAssertEqual(away, stacked ? [] : [call.id])
            tiles.close(call.id, leaving: true)
            XCTAssertNil(tiles.tree.panel(call.id))
        }
    }

    func testThePaneBesideTheActionView() {
        let a = UUID(), b = UUID()
        var rail = RailState()
        rail.reconcile([a, b], quiet: [b])                                    // top a, bottom b, not shown
        XCTAssertEqual(rail.visible, [a], "the action view doesn't come up by itself")
        rail.reconcile([a, b], quiet: [b])
        XCTAssertEqual(rail.visible, [a])
        rail.show(b)
        XCTAssertEqual(rail.visible, [a, b])
        XCTAssertEqual(rail.putAway(b), a)
        XCTAssertEqual(rail.visible, [a])
        XCTAssertNil(rail.beside(b), "each group has one")
        rail.toggle(focused: b)
        XCTAssertEqual(rail.visible, [b])
        XCTAssertEqual(rail.putAway(b), a, "one pane: the other takes the room")
        XCTAssertEqual(rail.visible, [a])
        XCTAssertEqual(rail.beside(b), a)
        XCTAssertEqual(rail.beside(a), b)
        rail.reconcile([a])
        XCTAssertNil(rail.beside(a))
    }

    func testThePodIsTheDuosAlone() {
        XCTAssertEqual(CallStrip.fits(CGSize(width: 466, height: 678)), OneRailView.applies, "closed")
        XCTAssertEqual(CallStrip.fits(CGSize(width: 951, height: 669)), OneRailView.applies, "open")
        XCTAssertFalse(CallStrip.fits(CGSize(width: 678, height: 466)), "closed, on its side")
        XCTAssertFalse(CallStrip.fits(CGSize(width: 440, height: 956)), "an iPhone Pro Max")
        XCTAssertFalse(CallStrip.fits(CGSize(width: 956, height: 440)), "an iPhone on its side")
    }

    /// A live call's tile pulses, shown or not; not once the call has ended, nor under Reduce Motion.
    func testTheRailsPhonePulsesOnlyWhileTheCallIsLive() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func faintest(shown: Bool, live: Bool, still: Bool = false) async throws -> Float {
            window.rootViewController = UIHostingController(rootView: RailTile(symbol: "phone.fill", shown: shown, fresh: false, live: live)
                .environment(\._accessibilityReduceMotion, still))
            try await Task.sleep(for: .milliseconds(500))
            var least: Float = 1
            func walk(_ l: CALayer) {
                if !l.isHidden { least = min(least, (l.presentation() ?? l).opacity) }
                l.sublayers?.forEach(walk)
            }
            for _ in 0..<25 { walk(window.layer); try await Task.sleep(for: .milliseconds(80)) }
            return least
        }
        for shown in [true, false] {
            let live = try await faintest(shown: shown, live: true)
            XCTAssertLessThan(live, 0.6, "it pulses (shown: \(shown))")
            let ended = try await faintest(shown: shown, live: false)
            XCTAssertEqual(ended, 1, "ended: still (shown: \(shown))")
            let reduced = try await faintest(shown: shown, live: true, still: true)
            XCTAssertEqual(reduced, 1, "Reduce Motion: still (shown: \(shown))")
        }
    }
}
