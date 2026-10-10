import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Settings › Devices (MB-323; Support/TrustedDevices.swift): where each device is trusted, which
/// Trust on … and Remove from … this device can sign, what it signs, and the two routes core takes
/// them on (docs/dev/terminals-signing.md, D2–D3). Compiled into the Mac's tests too.
final class TrustedDevicesTests: XCTestCase {
    static let mac = "CA7B-1CD5-F5D4-94AD"
    static let phone = "D8B2-0000-1111-2222"
    static let old = "293E-24DF-B015-BC17"

    func testWhatThisDeviceCanSignFollowsWhereItsTrusted() {
        let trust = DeviceTrust(pinned: ["mac-m4": [Self.mac, Self.old], "nixos": [Self.phone], "studio": []], me: Self.mac)
        XCTAssertEqual(trust.mine, ["mac-m4"])
        XCTAssertEqual(trust.trusting(Self.phone), ["nixos"])
        XCTAssertEqual(trust.canTrust(Self.phone), ["mac-m4"], "only where this device is trusted: not studio or nixos")
        XCTAssertEqual(trust.canTrust(Self.mac), [], "it's trusted there already")
        XCTAssertEqual(trust.canRemove(Self.phone), [], "nixos trusts the phone, but not this device")
        XCTAssertEqual(trust.canRemove(Self.old), ["mac-m4"])
    }

    /// Never itself, so a slip can't cut this device off (and it's never a machine's last device).
    func testNotItself() {
        let trust = DeviceTrust(pinned: ["mac-m4": [Self.mac, Self.phone]], me: Self.mac)
        XCTAssertEqual(trust.canRemove(Self.mac), [])
        XCTAssertEqual(trust.canRemove(Self.phone), ["mac-m4"])
    }

    func testADeviceTrustedNowhereCanSignNothing() {
        let trust = DeviceTrust(pinned: ["mac-m4": [Self.mac]], me: Self.phone)
        XCTAssertEqual(trust.mine, [])
        XCTAssertEqual(trust.canTrust(Self.old), [])
        XCTAssertEqual(trust.canRemove(Self.mac), [])
        XCTAssertEqual(DeviceTrust(pinned: ["mac-m4": [Self.mac]], me: nil).mine, [], "no key: nothing to sign with")
    }

    /// A machine pins a key that isn't among your devices on the board (the Mac's retired 293E after
    /// 7a72071, 4551 [5361]): shown on the machines that trust this device, with Remove.
    func testKeysAMachinePinsThatArentYourDevices() {
        let trust = DeviceTrust(pinned: ["mac-m4": [Self.mac, Self.old], "nixos": ["AAAA-BBBB-CCCC-DDDD"]], me: Self.mac)
        let others = trust.others(known: [Self.mac, Self.phone])
        XCTAssertEqual(others.map(\.machine), ["mac-m4"], "not nixos: this device can't sign there")
        XCTAssertEqual(others.first?.fingerprints, [Self.old])
        XCTAssertEqual(trust.canRemove(Self.old), ["mac-m4"])
    }

    func testFingerprintsMatchHoweverTheyreWritten() {
        let trust = DeviceTrust(pinned: ["mac-m4": ["ca7b1cd5f5d494ad"]], me: "CA7B-1CD5-F5D4-94AD")
        XCTAssertEqual(trust.mine, ["mac-m4"])
        XCTAssertEqual(DeviceApproval.plain("d8b2 0000 1111 2222"), Self.phone)
        XCTAssertTrue(DeviceApproval.same("ca7b-1cd5-f5d4-94ad", Self.mac))
    }

    /// A machine-key check asked while another is still open (Open tapped again): the first is a no, not a
    /// wait for ever, and the second is the one on screen (iobugs, thread 7376).
    @MainActor func testASecondKeyCheckAnswersTheFirst() async {
        let model = AppModel()
        let answered = expectation(description: "the first is answered")
        final class Said: @unchecked Sendable { var yes: Bool? }
        let first = Said()
        Task { @MainActor in first.yes = await model.confirmMachineKey("mac-m4", fingerprint: "AAAA"); answered.fulfill() }
        while model.keyCheck == nil { await Task.yield() }
        let second = Task { await model.confirmMachineKey("mac-m4", fingerprint: "BBBB") }
        await fulfillment(of: [answered], timeout: 2)
        XCTAssertEqual(first.yes, false)
        XCTAssertEqual(model.keyCheck?.fingerprint, "BBBB", "the second stays up")
        model.keyCheck?.answer(true)
        let secondSaid = await second.value
        XCTAssertTrue(secondSaid)
        XCTAssertNil(model.keyCheck)
    }

    /// What Trust on … signs: the op and the other device's fingerprint, with the workspace, machine,
    /// time and nonce, as core's `checked` and the node's `signed::verify` read it.
    func testWhatItSigns() throws {
        let payload = try DeviceApproval.payload(DeviceApproval.allow, device: Self.phone, machine: "mac-m4", ws: "ws_1",
                                                 now: Date(timeIntervalSince1970: 1791340800.4),
                                                 nonce: "00112233445566778899aabbccddeeff")
        XCTAssertEqual(payload, #"{"device":"D8B2-0000-1111-2222","machine":"mac-m4","nonce":"00112233445566778899aabbccddeeff","op":"device.allow","ts":1791340800,"ws":"ws_1"}"#)
        let remove = try DeviceApproval.payload(DeviceApproval.remove, device: Self.old, machine: "mac-m4", ws: "ws_1", nonce: "n")
        XCTAssertTrue(remove.contains(#""op":"device.remove""#))
        XCTAssertTrue(remove.contains(#""device":"293E-24DF-B015-BC17""#))
    }

    /// The two routes, and the job core answers with (202).
    func testTheRoutes() async throws {
        let asked = Locked<[String]>([])
        let job = Data(#"{"id": "job_9", "kind": "device.allow", "status": "queued", "machine": "mac-m4", "created_at": "2026-10-09T05:00:00Z", "updated_at": "2026-10-09T05:00:00Z"}"#.utf8)
        let v1 = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: StubTransport { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            if path == "/v1/me/devices" {
                return (200, Data(#"[{"id": "dev_1", "name": "James's Mac", "key": "k", "fingerprint": "CA7B-1CD5-F5D4-94AD", "created_at": "2026-10-08T00:00:00Z", "current": true}]"#.utf8))
            }
            if path.hasSuffix("/machines/nixos/devices") {
                return (409, Data(#"{"error": {"code": "conflict", "message": "nixos's node isn't on the stream taking device approvals"}}"#.utf8))
            }
            return (202, job)
        })
        let signed = SignedRequest(device: Self.mac, payload: "{}", signature: "sig")
        let made = try await v1.trustDevice(on: "mac-m4", signed: signed, in: "ws_1")
        XCTAssertEqual(made.id, "job_9")
        _ = try await v1.untrustDevice(Self.old, on: "mac-m4", signed: signed, in: "ws_1")
        let mine = try await v1.myDevices()
        XCTAssertEqual(mine.first?.current, true)
        do {
            _ = try await v1.trustDevice(on: "nixos", signed: signed, in: "ws_1")
            XCTFail("409 is core's refusal")
        } catch let f as BoardV1.Failure {
            XCTAssertEqual(f.status, 409)
            XCTAssertTrue(f.localizedDescription.contains("isn't on the stream"))
        }
        XCTAssertEqual(asked.withLock { $0 }, ["POST /v1/workspaces/ws_1/machines/mac-m4/devices",
                                              "DELETE /v1/workspaces/ws_1/machines/mac-m4/devices/293E-24DF-B015-BC17",
                                              "GET /v1/me/devices",
                                              "POST /v1/workspaces/ws_1/machines/nixos/devices"])
    }
    #if os(iOS)
    /// The rows as Settings shows them (ImageRenderer draws no Form, so a grouped look by hand): this
    /// Mac trusted on mac-m4 and nixos, the iPhone just trusted on nixos from it, and the
    /// Mac's retired key still pinned on mac-m4. Writes PNGs to the simulator's tmp folder.
    @MainActor func testRenderRows() throws {
        let trust = DeviceTrust(pinned: ["mac-m4": [Self.mac, Self.old], "nixos": [Self.mac, Self.phone]], me: Self.mac)
        let progress = [TrustedDevicesSection.key(Self.phone, "nixos"):
                            TrustedDevicesSection.Progress(words: "nixos trusts James's iPhone (\(Self.phone)) now, approved by James's MacBook Pro",
                                                           running: false)]
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 6) {
                Text("DEVICES").font(.footnote).foregroundStyle(.secondary).padding(.leading, 16)
                VStack(alignment: .leading, spacing: 10) {
                    DeviceTrustRow(name: "James's MacBook Pro", fingerprint: Self.mac, isThis: true, trust: trust,
                                   progress: progress, change: { _, _ in })
                    Divider()
                    DeviceTrustRow(name: "James's iPhone", fingerprint: Self.phone, isThis: false, trust: trust,
                                   progress: progress, change: { _, _ in })
                    Divider()
                    DeviceTrustRow(name: nil, fingerprint: Self.old, isThis: false, trust: trust, progress: progress,
                                   onlyOn: "mac-m4", change: { _, _ in })
                }
                .padding(16)
                .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12))
                Text("A machine that trusts this device takes your others when it signs for them. The machine checks the signature itself, so the board can't add a device.")
                    .font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 16)
            }
            .padding(16)
            .frame(width: 402, alignment: .topLeading)
            .background(Color(uiColor: .systemGroupedBackground))
            .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 3
            let png = try XCTUnwrap(renderer.uiImage?.pngData())
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("devices-\(scheme == .dark ? "dark" : "light").png")
            try png.write(to: url)
            print("render:", url.path)
        }
    }
    #endif
}
