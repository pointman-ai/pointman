import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Settings › Devices and the waiting card (N3; Support/TrustedDevices.swift): who's in, what this device
/// can do about the others, what Let in and Remove sign, and the routes they go to
/// (docs/dev/terminals-signing.md, "One check per device: joining the network"). Compiled into the Mac's tests too.
final class TrustedDevicesTests: XCTestCase {
    static let mac = MyDevice(id: "dev_1", name: "James's MacBook Pro", key: "BMac", fingerprint: "CA7B-1CD5-F5D4-94AD",
                              current: true, state: .root, rootsOn: ["mac-m4", "nixos"])
    static let ipad = MyDevice(id: "dev_2", name: "James's iPad", key: "BPad", fingerprint: "1A2B-3C4D-5E6F-7A8B",
                               state: .joined, approvedBy: "ca7b1cd5f5d494ad")
    static let phone = MyDevice(id: "dev_3", name: "James's iPhone", key: "BPhone", fingerprint: "D8B2-3032-8BB5-B46F",
                                state: .waiting)

    /// Let in signs a join for the waiting device: its fingerprint, the key it registered and its name, with
    /// no machine (it holds on every machine), as core and the nodes check it.
    func testWhatLetInSigns() throws {
        let payload = try DeviceJoin.joinPayload(Self.phone, ws: "ws_1", now: Date(timeIntervalSince1970: 1791800000.7),
                                                 nonce: "00112233445566778899aabbccddeeff")
        XCTAssertEqual(payload, #"{"device":"D8B2-3032-8BB5-B46F","key":"BPhone","name":"James's iPhone","nonce":"00112233445566778899aabbccddeeff","op":"device.join","ts":1791800000,"ws":"ws_1"}"#)
        let leave = try DeviceJoin.leavePayload(Self.ipad, ws: "ws_1", now: Date(timeIntervalSince1970: 1791800000),
                                                nonce: "ffeeddccbbaa99887766554433221100")
        XCTAssertEqual(leave, #"{"device":"1A2B-3C4D-5E6F-7A8B","nonce":"ffeeddccbbaa99887766554433221100","op":"device.leave","ts":1791800000,"ws":"ws_1"}"#)
        XCTAssertFalse(leave.contains("machine"))
    }

    /// While this device is in: Let in a waiting one, Remove any that's in (itself included), Not mine for a
    /// waiting one. While it's waiting itself: nothing but Not mine, and no card.
    func testWhatThisDeviceCanDo() {
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, Self.phone])
        XCTAssertTrue(net.thisIsIn)
        XCTAssertTrue(net.canLetIn(Self.phone))
        XCTAssertFalse(net.canLetIn(Self.ipad), "in already")
        XCTAssertTrue(net.canLeave(Self.ipad))
        XCTAssertTrue(net.canLeave(Self.mac), "itself too")
        XCTAssertFalse(net.canLeave(Self.phone), "never in: nothing to leave")
        XCTAssertTrue(net.canForget(Self.phone))
        XCTAssertEqual(net.waitingForMe, [Self.phone])
        var otherRoot = Self.ipad
        otherRoot.state = .root
        otherRoot.approvedBy = nil
        XCTAssertTrue(net.canLetIn(otherRoot), "a root elsewhere with no join yet: let in, so either can be pinned (8284 [8315])")
        XCTAssertFalse(net.canLetIn(Self.mac), "not itself")

        var me = Self.phone
        me.current = true
        var mac = Self.mac
        mac.current = false
        let waiting = DeviceNetwork(devices: [mac, me])
        XCTAssertFalse(waiting.thisIsIn)
        XCTAssertFalse(waiting.canLetIn(me))
        XCTAssertFalse(waiting.canLeave(mac), "a device that isn't in signs nothing")
        XCTAssertEqual(waiting.waitingForMe, [], "no card on a device that can't let anyone in")
        XCTAssertEqual(waiting.letInFrom, mac)
        XCTAssertFalse(waiting.canForget(me), "not itself")
    }

    func testWhatEachSays() {
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, Self.phone])
        XCTAssertEqual(net.stateLine(Self.mac), "In · root on mac-m4, nixos")
        XCTAssertEqual(net.stateLine(Self.ipad), "In · let in by James's MacBook Pro", "the approver by name, however its fingerprint is written")
        XCTAssertEqual(net.stateLine(Self.phone), "Waiting to be let in")
        var stranger = Self.ipad
        stranger.approvedBy = "9999-0000-1111-2222"
        XCTAssertEqual(net.stateLine(stranger), "In · let in by 9999-0000-1111-2222")
        var both = Self.mac
        both.approvedBy = "1A2B3C4D5E6F7A8B"
        XCTAssertEqual(net.stateLine(both), "In · root on mac-m4, nixos · let in by James's iPad")
        XCTAssertTrue(DevicesSection.footer(net).hasPrefix("A device you let in is trusted on every machine"))
        XCTAssertEqual(DevicesSection.footer(DeviceNetwork(devices: [MyDevice(id: "dev_1", name: "Mac", key: "k", fingerprint: "AAAA-BBBB-CCCC-DDDD", current: true)])),
                       "This board doesn't say yet which of your devices are in.")
        XCTAssertTrue(DevicesSection.removing(Self.mac).contains("run `pointman devices remove CA7B-1CD5-F5D4-94AD` there too"))
        XCTAssertTrue(DevicesSection.removing(Self.phone).contains("comes off your list"))
    }

    /// This device first, then those that are in, then the waiting ones, each by name.
    func testTheOrder() {
        XCTAssertEqual(DeviceNetwork.sorted([Self.phone, Self.ipad, Self.mac]).map(\.name),
                       ["James's MacBook Pro", "James's iPad", "James's iPhone"])
    }

    /// Core's list (N2): `state`, `approved_by` and `roots_on` per device; a core before N2 leaves them out.
    func testCoresList() throws {
        let json = #"""
        [{"id": "dev_1", "name": "James's MacBook Pro", "key": "BMac", "fingerprint": "CA7B-1CD5-F5D4-94AD", "created_at": "2026-10-08T00:00:00Z",
          "current": true, "state": "root", "approved_by": null, "roots_on": ["mac-m4", "nixos"]},
         {"id": "dev_3", "name": "James's iPhone", "key": "BPhone", "fingerprint": "D8B2-3032-8BB5-B46F", "created_at": "2026-10-12T00:00:00Z",
          "state": "waiting", "roots_on": []},
         {"id": "dev_4", "name": "Old", "key": "k", "fingerprint": "0000-0000-0000-0000", "created_at": "2026-10-01T00:00:00Z"}]
        """#
        let got = try JSONDecoder().decode([MyDevice].self, from: Data(json.utf8))
        XCTAssertEqual(got[0], Self.mac)
        XCTAssertEqual(got[1], Self.phone)
        XCTAssertNil(got[2].state)
        XCTAssertFalse(DeviceNetwork(devices: [got[2]]).told)
    }

    /// Let in and Remove go to the device's own routes, with the signed envelope as core's `Signed` takes it.
    func testTheRoutes() throws {
        let api = API(baseURL: URL(string: "https://core.test")!, token: "tok")
        let signed = SignedRequest(device: "CA7B-1CD5-F5D4-94AD", payload: "{}", signature: "sig")
        let join = try DeviceRegistration.request("POST", "v1/me/devices/dev_3/join", ["signed": DeviceRegistration.envelope(signed)], api: api)
        XCTAssertEqual(join.httpMethod, "POST")
        XCTAssertEqual(join.url?.absoluteString, "https://core.test/v1/me/devices/dev_3/join")
        XCTAssertEqual(join.value(forHTTPHeaderField: "Authorization"), "Bearer tok")
        XCTAssertEqual(String(decoding: join.httpBody ?? Data(), as: UTF8.self),
                       #"{"signed":{"device":"CA7B-1CD5-F5D4-94AD","payload":"{}","signature":"sig"}}"#)
        let forget = try DeviceRegistration.request("DELETE", "v1/me/devices/dev_3", nil, api: api)
        XCTAssertNil(forget.httpBody)
    }

    func testFingerprintsMatchHoweverTheyreWritten() {
        XCTAssertEqual(DeviceJoin.plain("d8b2 3032 8bb5 b46f"), "D8B2-3032-8BB5-B46F")
        XCTAssertTrue(DeviceJoin.same("ca7b1cd5f5d494ad", "CA7B-1CD5-F5D4-94AD"))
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

    #if os(iOS)
    /// The rows and the card as they show (ImageRenderer draws no Form, so a grouped look by hand): this Mac
    /// a root on two machines, the iPad it let in, and the iPhone waiting. Writes PNGs to the simulator's tmp folder.
    @MainActor func testRenderRows() throws {
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, Self.phone])
        let model = AppModel()
        model.myDevices = net.devices
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 6) {
                DeviceWaitingCards().padding(.bottom, 16)
                Text("DEVICES").font(.footnote).foregroundStyle(.secondary).padding(.leading, 16)
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(net.devices) { d in
                        DeviceRow(device: d, net: net, progress: nil, letIn: {}, remove: {})
                        if d.id != net.devices.last?.id { Divider() }
                    }
                }
                .padding(16)
                .background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12))
                Text(DevicesSection.footer(net)).font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 16)
            }
            .padding(16)
            .frame(width: 402, alignment: .topLeading)
            .background(Color(uiColor: .systemGroupedBackground))
            .environment(model)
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
