import CryptoKit
import SwiftUI
import XCTest
@testable import MessageBoard

/// Settings › Devices and the waiting card (N3; Support/TrustedDevices.swift): who's in, what this device
/// can do about the others, what Let in and Remove sign, and the routes they go to
/// (docs/dev/terminals-signing.md, "One check per device: joining the network"). Compiled into the Mac's tests too.
final class TrustedDevicesTests: XCTestCase {
    static let mac = MyDevice(id: "dev_1", name: "James's MacBook Pro", key: "BMac", fingerprint: "CA7B-1CD5-F5D4-94AD",
                              current: true, state: .root)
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
        XCTAssertFalse(net.canLetIn(otherRoot), "Let in is for a waiting device only (8284 [8585])")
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

    /// In or Waiting, and never a machine (James, 1018 [8579], [8580]).
    func testWhatEachSays() {
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, Self.phone])
        XCTAssertEqual(net.stateLine(Self.mac), "In")
        XCTAssertEqual(net.stateLine(MyDevice(id: "dev_7", name: "James's iPhone", key: "k", fingerprint: "D8B2-3032-8BB5-B46F",
                                              state: .root)), "In")
        XCTAssertEqual(net.stateLine(Self.ipad), "In · let in by James's MacBook Pro", "the approver by name, however its fingerprint is written")
        XCTAssertEqual(net.stateLine(Self.phone), "Waiting to be let in")
        var stranger = Self.ipad
        stranger.approvedBy = "9999-0000-1111-2222"
        XCTAssertEqual(net.stateLine(stranger), "In · let in by 9999-0000-1111-2222")
        var both = Self.mac
        both.approvedBy = "1A2B3C4D5E6F7A8B"
        XCTAssertEqual(net.stateLine(both), "In · let in by James's iPad")
        XCTAssertTrue(DevicesSection.footer(net).hasPrefix("A device you let in can open terminals on all your machines"))
        XCTAssertEqual(DevicesSection.footer(DeviceNetwork(devices: [MyDevice(id: "dev_1", name: "Mac", key: "k", fingerprint: "AAAA-BBBB-CCCC-DDDD", current: true)])),
                       "This board doesn't say yet which of your devices are in.")
        XCTAssertTrue(DevicesSection.removing(Self.mac, net: net).contains("run `pointman devices remove CA7B-1CD5-F5D4-94AD` at each too"))
        var lone = Self.phone
        lone.current = true
        let none = DeviceNetwork(devices: [lone])
        for words in [DevicesSection.footer(none), ThisDeviceSection.footer(none)] {
            XCTAssertTrue(words.contains("`pointman init`"), words)
            XCTAssertFalse(words.contains("devices add"), "add is gone (8284 [8611])")
        }
        for words in [DevicesSection.footer(net), ThisDeviceSection.footer(net), DevicesSection.removing(Self.mac, net: net)]
            + net.devices.map(net.stateLine) {
            XCTAssertFalse(words.contains("mac-m4") || words.contains("nixos"), words)
        }
        XCTAssertTrue(DevicesSection.removing(Self.phone, net: net).contains("comes off your list"))
    }

    /// Nothing is let in without a person's Let in (shipwright, 8284 [8850]): a root with no join is no
    /// card and no Let in, and a device that left waits for a Let in like any new one.
    func testNothingLetsItselfIn() {
        let pinnedPhone = MyDevice(id: "dev_3", name: "James's iPhone", key: "BPhone", fingerprint: "D8B2-3032-8BB5-B46F",
                                   state: .root)
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, pinnedPhone])
        XCTAssertEqual(net.summary, "this CA7B-1CD5-F5D4-94AD root; 1A2B-3C4D-5E6F-7A8B joined by CA7B-1CD5-F5D4-94AD; D8B2-3032-8BB5-B46F root")
        XCTAssertEqual(net.waitingForMe, [], "no card")
        XCTAssertFalse(net.canLetIn(pinnedPhone), "no Let in either")
        var left = pinnedPhone
        left.state = .waiting
        XCTAssertEqual(DeviceNetwork(devices: [Self.mac, left]).waitingForMe, [left], "left: a card, for a person to let it back in")
    }

    /// A device whose sign-in was paired as one is in with nothing to tap (James, channel 1018 [10387]: "once it's in
    /// it's in"): one that's in lets it in by itself. One signed in some other way waits for a person's Let in, and
    /// one that isn't in lets nobody in.
    func testAPairedDeviceIsInWithNothingToTap() {
        var ipad = Self.ipad, phone = Self.phone
        ipad.state = .waiting
        ipad.app = "app_19"
        phone.app = "app_7"
        let net = DeviceNetwork(devices: [Self.mac, ipad, phone])
        XCTAssertEqual(net.pairedWaiting(["app_19"]), [ipad], "the paired iPad; the phone's sign-in isn't a paired device")
        XCTAssertEqual(net.pairedWaiting([]), [], "no paired sign-in: a person's Let in")
        var machine = phone
        machine.kind = "machine"
        XCTAssertEqual(DeviceNetwork(devices: [Self.mac, machine]).pairedWaiting(["app_7"]), [], "never a machine's key")
        var out = Self.mac
        out.state = .waiting
        XCTAssertEqual(DeviceNetwork(devices: [out, ipad]).pairedWaiting(["app_19"]), [], "only a device that's in lets one in")
    }

    /// Remove says what happens to a device's sign-in to the board, and signs it out when it has its own
    /// (loupe, channel 9175 [9208]): James's removed iPhone could still read the board, on the Mac's sign-in.
    func testRemoveSaysWhatHappensToItsSignIn() throws {
        var mac = Self.mac, ipad = Self.ipad, phone = Self.phone
        (mac.app, ipad.app, phone.app) = ("app_9", "app_12", "app_9")
        let studio = MyDevice(id: "dev_9", name: "studio", key: "k", fingerprint: "5757-0000-1111-2222", state: .joined,
                              approvedBy: Self.mac.fingerprint, kind: "machine")
        let net = DeviceNetwork(devices: [mac, ipad, phone, studio])
        XCTAssertEqual(net.signIn(of: ipad), .signsOut("app_12"))
        XCTAssertEqual(net.signIn(of: phone), .sharesThis, "the Mac's own sign-in: never signed out from here")
        XCTAssertEqual(net.signIn(of: studio), .node)
        XCTAssertEqual(net.signIn(of: mac), .none, "this device")
        var gone = ipad
        gone.app = nil
        XCTAssertEqual(net.signIn(of: gone), .none, "signed out already")

        XCTAssertEqual(DevicesSection.removeTitle(ipad, net: net), "Remove and Sign Out")
        XCTAssertEqual(DevicesSection.removeTitle(phone, net: net), "Remove")
        XCTAssertTrue(DevicesSection.removing(ipad, net: net).hasSuffix("It's signed out of the board too, and needs a new pairing to come back."))
        XCTAssertTrue(DevicesSection.removing(phone, net: net).contains("It stays signed in to the board: it shares this device's sign-in."))
        XCTAssertTrue(DevicesSection.removing(studio, net: net).hasSuffix("Its node stays connected to the board."))
        var waiting = ipad
        waiting.state = .waiting
        XCTAssertEqual(DevicesSection.removing(waiting, net: DeviceNetwork(devices: [mac, waiting])),
                       "James's iPad comes off your list and is signed out of the board: it needs a new pairing to come back.")
        let decoded = try BoardV1.decode(Components.Schemas.Device.self, from: Data(
            #"{"id": "dev_2", "name": "iPad", "key": "k", "fingerprint": "1A2B-3C4D-5E6F-7A8B", "app": {"id": "app_12"}}"#.utf8))
        XCTAssertEqual(MyDevice(decoded).app, "app_12")
    }

    /// This device is the one with this app's key, whatever core says is current: the Mac and the iPhone
    /// shared a sign-in, so core marked both (8284 [8683]), and the iPhone was never let in.
    func testThisDeviceIsTheOneWithThisKey() {
        let phone = MyDevice(id: "dev_3", name: "Pointman on this iPhone", key: "BPhone", fingerprint: "D8B2-3032-8BB5-B46F",
                             current: true, state: .waiting)
        let both = [Self.mac, phone]
        XCTAssertEqual(DeviceNetwork(devices: both).waitingForMe, [], "as core had it: both this device")
        let mine = DeviceRegistration.thisByKey(both, key: "ca7b1cd5f5d494ad")
        XCTAssertEqual(mine.filter(\.current).map(\.id), ["dev_1"])
        XCTAssertEqual(DeviceNetwork(devices: mine).waitingForMe.map(\.id), ["dev_3"])
        XCTAssertEqual(DeviceRegistration.thisByKey(both, key: nil), both, "no key: core's word")
    }

    /// This device first, then those that are in, then the waiting ones, each by name.
    func testTheOrder() {
        XCTAssertEqual(DeviceNetwork.sorted([Self.phone, Self.ipad, Self.mac]).map(\.name),
                       ["James's MacBook Pro", "James's iPad", "James's iPhone"])
    }

    /// Core's list (ListDevices, N2): `state` and `approvedBy` per device (its `rootsOn` isn't read); one that doesn't
    /// say its state, or says one this app doesn't know, has none.
    func testCoresList() throws {
        let json = #"""
        {"devices": [
          {"id": "dev_1", "name": "James's MacBook Pro", "key": "BMac", "fingerprint": "CA7B-1CD5-F5D4-94AD",
           "createdAt": "2026-10-08T00:00:00Z", "current": true, "state": "STATE_ROOT", "rootsOn": [{"name": "mac-m4"}, {"name": "nixos"}]},
          {"id": "dev_3", "name": "James's iPhone", "key": "BPhone", "fingerprint": "D8B2-3032-8BB5-B46F",
           "createdAt": "2026-10-12T00:00:00Z", "state": "STATE_WAITING"},
          {"id": "dev_4", "name": "Old", "key": "k", "fingerprint": "0000-0000-0000-0000", "createdAt": "2026-10-01T00:00:00Z"},
          {"id": "dev_5", "name": "Later", "key": "k", "fingerprint": "0000-0000-0000-0001", "state": "STATE_PAUSED"}]}
        """#
        let got = try BoardV1.decode(Components.Schemas.ListDevicesResponse.self, from: Data(json.utf8)).devices?.map(MyDevice.init) ?? []
        XCTAssertEqual(got[0], Self.mac)
        XCTAssertEqual(got[1], Self.phone)
        XCTAssertNil(got[2].state)
        XCTAssertFalse(DeviceNetwork(devices: [got[2]]).told)
        XCTAssertNil(got[3].state, "a state a newer core adds: none, not a failure")

        let machine = MyDevice(try BoardV1.decode(Components.Schemas.Device.self, from: Data(
            #"{"id": "dev_9", "name": "studio", "key": "k", "fingerprint": "5757-0000-1111-2222", "state": "STATE_WAITING", "kind": "KIND_MACHINE"}"#.utf8)))
        XCTAssertTrue(machine.isMachine)
        XCTAssertEqual(machine.symbol, "server.rack")
        XCTAssertFalse(Self.mac.isMachine)
    }

    /// A machine (kind `machine`; 8284 [8608]) is a device like any: In or Waiting, Let in and Remove, its own
    /// words on the card. The push's sheet says what's what when there's no card to show.
    func testMachinesAndThePush() {
        let studio = MyDevice(id: "dev_9", name: "studio", key: "k", fingerprint: "5757-0000-1111-2222", state: .waiting, kind: "machine")
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, studio])
        XCTAssertEqual(net.stateLine(studio), "Waiting to be let in")
        XCTAssertTrue(net.canLetIn(studio))
        XCTAssertEqual(net.waitingForMe, [studio])
        XCTAssertTrue(DeviceWaitingCard.words(studio).hasPrefix("A new machine of yours is waiting."))
        XCTAssertTrue(DeviceWaitingCard.words(Self.phone).hasPrefix("A new device of yours is waiting."))

        XCTAssertNil(LetInSheet.words("dev_9", net: net, loaded: true), "the card")
        XCTAssertEqual(LetInSheet.words("dev_2", net: net, loaded: true), "James's iPad is in.")
        XCTAssertEqual(LetInSheet.words("dev_404", net: net, loaded: false), "…")
        XCTAssertEqual(LetInSheet.words("dev_404", net: net, loaded: true), "That device isn't on your list any more.")
        // a device named opens its row in Settings › Account & devices (MB-660): the first is the section's own stop
        XCTAssertEqual(DeviceWaitingCard.link(Self.mac, among: net.devices).absoluteString, "pointman://settings/account#account.devices")
        XCTAssertEqual(DeviceWaitingCard.link(studio, among: net.devices).absoluteString, "pointman://settings/account#account.device.dev_9")
        XCTAssertEqual(SettingsNav.link(DeviceWaitingCard.link(studio, among: net.devices))?.1, "account.device.dev_9")
        var mac = Self.mac
        mac.current = false
        var me = Self.phone
        me.current = true
        XCTAssertEqual(LetInSheet.words("dev_9", net: DeviceNetwork(devices: [mac, me, studio]), loaded: true),
                       "This device isn't in itself, so it can't let studio in. Let it in from another of yours that is.")
    }

    /// Let in and Remove go to the device's own calls (JoinDevice, DeleteDevice), with the signed envelope as core's
    /// `Signed` takes it.
    func testTheRoutes() async throws {
        CoreRoutes.start { _, path in   // the joined device back, as JoinDevice answers
            path.hasSuffix(":join") ? (200, #"{"device": {"id": "dev_3", "name": "iPhone", "key": "k", "state": "STATE_JOINED"}}"#) : (200, "{}")
        }
        let v1 = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: CoreRoutes.transport)
        let signed = SignedRequest(device: "CA7B-1CD5-F5D4-94AD", payload: "{}", signature: "sig")
        let joined = try await v1.joinDevice("dev_3", signed: signed)
        XCTAssertEqual(joined.id, "dev_3")
        try await v1.removeDevice("dev_3")
        let asked = CoreRoutes.asked.withLock { $0 }
        XCTAssertEqual(asked.map(\.method), ["POST", "DELETE"])
        XCTAssertEqual(asked.map(\.url), ["https://core.test\(Typed.v1("/me/devices/dev_3:join"))", "https://core.test\(Typed.v1("/me/devices/dev_3"))"])
        XCTAssertEqual(asked.map(\.auth), ["Bearer tok", "Bearer tok"])
        XCTAssertEqual(asked[0].body, .object(["device": .object(["id": .string("dev_3")]),
                                               "signed": .object(["device": .string("CA7B-1CD5-F5D4-94AD"), "payload": .string("{}"),
                                                                  "signature": .string("sig")])]))
        XCTAssertNil(asked[1].body)
    }

    /// An answer without its device fails in core's words for it, rather than as a device with no id whose next call
    /// would be a puzzling 404.
    func testAnAnswerWithoutItsDeviceFails() async throws {
        CoreRoutes.start { _, _ in (201, "{}") }     // CreateDevice's 201, with nothing in it
        let v1 = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: CoreRoutes.transport)
        do {
            _ = try await v1.addDevice(name: "iPhone", key: "k", kind: "mobile")
            XCTFail("a device with no id")
        } catch let failure as BoardV1.Failure {
            XCTAssertEqual(failure.message, "Core's answer had no device.")
        }
    }

    /// CreateDevice takes the device's name as its `label` (its `name` is core's own): sent as `name`, core answered
    /// 422 and no new iPhone could register (MB-1194).
    func testANewDeviceSendsItsLabel() async throws {
        CoreRoutes.start { _, _ in (201, #"{"device": {"id": "dev_3", "label": "James's iPhone", "name": "iphone", "key": "k", "state": "STATE_JOINED"}}"#) }
        let v1 = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: CoreRoutes.transport)
        _ = try await v1.addDevice(name: "James's iPhone", key: "k", kind: "mobile")
        XCTAssertEqual(CoreRoutes.asked.withLock { $0 }.map(\.body), [.object(["device": .object([
            "label": .string("James's iPhone"), "key": .string("k"), "kind": .string("KIND_MOBILE")])])])
    }

    /// A registration core refuses says why and stays undone, to be tried again; a core without the route stays quiet.
    func testARefusedRegistrationSaysWhy() async throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("on a device this would make the app's real key")
        #else
        try XCTSkipUnless(DeviceKey.available, "no key can be had here")
        let kept = UserDefaults.standard.string(forKey: DeviceRegistration.registeredKey)
        defer { UserDefaults.standard.set(kept, forKey: DeviceRegistration.registeredKey) }
        UserDefaults.standard.removeObject(forKey: DeviceRegistration.registeredKey)
        let base = URL(string: "https://core.test")!, api = API(baseURL: base, token: "tok")
        let v1 = BoardV1(base: base, token: "tok", transport: CoreRoutes.transport)
        CoreRoutes.start { _, _ in (422, #"{"error": {"code": "invalid_request", "message": "name: String should have at least 1 character"}}"#) }
        let refused = await DeviceRegistration.ensure(api, v1: v1)
        XCTAssertEqual(refused?.message, "Name: string should have at least 1 character")
        XCTAssertFalse(DeviceRegistration.registered)
        CoreRoutes.start { _, _ in (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#) }
        let old = await DeviceRegistration.ensure(api, v1: v1)
        XCTAssertNil(old)
        #endif
    }

    /// A leave takes out everything a device let in, all the way down: Remove says which, this device too.
    func testWhatLeavesWithIt() {
        var phone = Self.phone
        phone.state = .joined
        phone.approvedBy = Self.ipad.fingerprint
        let net = DeviceNetwork(devices: [Self.mac, Self.ipad, phone])
        XCTAssertEqual(net.leavingWith(Self.mac).map(\.name), ["James's iPad", "James's iPhone"])
        XCTAssertEqual(net.leavingWith(Self.ipad).map(\.name), ["James's iPhone"])
        XCTAssertEqual(net.leavingWith(phone), [])
        let words = DevicesSection.removing(Self.mac, net: net)
        XCTAssertTrue(words.contains("So do the devices it let in: James's iPad, James's iPhone."), words)
        XCTAssertTrue(words.contains("This device then opens nothing"), "the Mac is this device")
    }

    /// A key that asked is replaced without leaving the device waiting (8284 [8334]): the old key signs the
    /// new one's join, its fingerprint, key and name, which checks against the old key, and the new one
    /// shows as this device's, the old one as its old key.
    func testAReplacedKeyIsLetInByTheOldOne() throws {
        let old = P256.Signing.PrivateKey(), next = P256.Signing.PrivateKey()
        let oldFP = DeviceKey.fingerprint(of: old.publicKey.x963Representation)
        let device = MyDevice(id: "dev_9", name: "James's iPhone", key: next.publicKey.x963Representation.base64EncodedString(),
                              fingerprint: DeviceKey.fingerprint(of: next.publicKey.x963Representation))
        let signed = try DeviceRegistration.joinSigned(device, by: old, ws: "ws_1", now: Date(timeIntervalSince1970: 1791800000),
                                                       nonce: "00112233445566778899aabbccddeeff")
        XCTAssertEqual(signed.device, oldFP, "signed by the old key")
        XCTAssertTrue(signed.payload.contains(#""device":"\#(device.fingerprint)""#))
        XCTAssertTrue(signed.payload.contains(#""op":"device.join""#))
        XCTAssertTrue(signed.payload.contains(#""replaces":"\#(oldFP)""#), "says it replaces its signer (8284 [8692])")
        XCTAssertFalse(try DeviceJoin.joinPayload(device, ws: "ws_1").contains("replaces"), "Let in replaces nothing")
        let sig = try P256.Signing.ECDSASignature(rawRepresentation: XCTUnwrap(Data(base64Encoded: signed.signature)))
        XCTAssertTrue(old.publicKey.isValidSignature(sig, for: Data((DeviceKey.domain + signed.payload).utf8)))

        let was = MyDevice(id: "dev_3", name: "James's iPhone", key: "k", fingerprint: oldFP, state: .root)
        var now = device
        now.current = true
        now.state = .joined
        now.approvedBy = oldFP
        let net = DeviceNetwork(devices: [now, was, Self.ipad])
        XCTAssertTrue(net.isOldKeyOfThis(was))
        XCTAssertFalse(net.isOldKeyOfThis(Self.ipad))
        XCTAssertTrue(DevicesSection.removing(was, net: net).contains("James's iPhone (this device)"), "removing the old key takes this one too")
    }

    func testFingerprintsMatchHoweverTheyreWritten() {
        XCTAssertEqual(DeviceJoin.plain("d8b2 3032 8bb5 b46f"), "D8B2-3032-8BB5-B46F")
        XCTAssertTrue(DeviceJoin.same("ca7b1cd5f5d494ad", "CA7B-1CD5-F5D4-94AD"))
    }

    /// A machine-key check asked while another is still open (Open tapped again): the first is a no, not a
    /// wait for ever, and the second is the one on screen (iobugs, channel 7376).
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

    /// The rows and the card as they show (ImageRenderer draws no Form, so a grouped look by hand): this Mac,
    /// the iPad it let in, the iPhone and a machine waiting. Writes PNGs to the simulator's tmp folder.
    @MainActor func testRenderRows() throws {
        let studio = MyDevice(id: "dev_9", name: "studio", key: "k", fingerprint: "5757-0000-1111-2222", state: .waiting, kind: "machine")
        var mac = Self.mac, ipad = Self.ipad, phone = Self.phone
        (mac.kind, ipad.kind, phone.kind) = ("desktop", "mobile", "mobile")
        let net = DeviceNetwork(devices: [mac, ipad, phone, studio])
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
}

/// A stand-in core on https://core.test for a typed call's whole request (StubTransport's closure sees no body): each
/// request's method, address, token and JSON body, kept in order, and `answer`'s status and body for it (`{}` unless a
/// test says). The device calls' tests here, and Pairing's and Timings'.
final class CoreRoutes: URLProtocol, @unchecked Sendable {
    struct Asked { let method: String; let url: String; let auth: String?; let body: JSONValue?; var secret: String? = nil }
    static let asked = Locked<[Asked]>([])
    static let answer = Locked<@Sendable (_ method: String, _ path: String) -> (Int, String)>({ _, _ in (200, "{}") })
    /// a client's transport to it
    static let transport = H3Transport(wire: Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] })

    /// Nothing asked yet, and every answer `{}` unless `answer` says otherwise.
    static func start(_ answer: @escaping @Sendable (_ method: String, _ path: String) -> (Int, String) = { _, _ in (200, "{}") }) {
        asked.withLock { $0 = [] }
        self.answer.withLock { $0 = answer }
    }

    /// core.test, and a board on your Wi-Fi's address (PinnedTrustTests)
    override class func canInit(with request: URLRequest) -> Bool { ["core.test", "192.168.1.20"].contains(request.url?.host) }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        var data = request.httpBody
        if data == nil, let stream = request.httpBodyStream {
            stream.open()
            var all = Data(), buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                all.append(buffer, count: n)
            }
            stream.close()
            data = all.isEmpty ? nil : all
        }
        let asked = Asked(method: request.httpMethod ?? "GET", url: request.url?.absoluteString ?? "",
                          auth: request.value(forHTTPHeaderField: "Authorization"),
                          body: data.flatMap { try? JSONDecoder().decode(JSONValue.self, from: $0) },
                          secret: request.value(forHTTPHeaderField: "X-Claim-Secret"))
        Self.asked.withLock { $0.append(asked) }
        let answer = Self.answer.withLock { $0 }
        let (status, body) = answer(asked.method, request.url?.path ?? "")
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}

#if targetEnvironment(simulator)
/// Let in, Remove and a key's replacement against a real core (devjoin/core, N2; channel 8284): run with
/// TEST_RUNNER_DEVCORE_URL, TEST_RUNNER_DEVCORE_TOKEN (an app's, paired) and TEST_RUNNER_DEVCORE_TOKEN2 (another
/// of the same person's), on a throwaway local core whose first device a watcher makes a root on a machine, as
/// a node's heartbeat would. Skipped otherwise. The keys are the simulator's stand-ins, in the tests' Keychain.
final class DevicesLiveTests: XCTestCase {
    @MainActor func testAgainstACore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let url = env["DEVCORE_URL"].flatMap(URL.init(string:)), let token = env["DEVCORE_TOKEN"],
              let token2 = env["DEVCORE_TOKEN2"] else { throw XCTSkip("no DEVCORE_URL: run against a local core") }
        let api = API(baseURL: url, token: token), ipad = API(baseURL: url, token: token2)
        let ws = try await BoardV1(api).workspace().id
        func mine() async throws -> [MyDevice] { try await DeviceRegistration.mine(api: api) }
        func find(_ fp: String, in all: [MyDevice]) -> MyDevice? { all.first { DeviceJoin.same($0.fingerprint, fp) } }

        // this device's key from before N3, one that asked, registered and made a root on studio
        DeviceKey.forget()
        defer { DeviceKey.forget() }
        try DeviceKey.keepForTests(P256.Signing.PrivateKey().rawRepresentation, needs: nil)
        await DeviceRegistration.ensure(api)
        let old = try DeviceKey.fingerprint()
        var all: [MyDevice] = []
        for _ in 0..<80 {
            all = try await mine()
            if find(old, in: all)?.state == .root { break }
            try await Task.sleep(for: .milliseconds(250))
        }
        XCTAssertEqual(find(old, in: all)?.state, .root, "the watcher pinned it on studio")

        // replaced at launch: the old key lets the new one in, and the old one stays, unused
        await DeviceRegistration.replaceAskingKey(api: api, ws: ws)
        let new = try DeviceKey.fingerprint()
        XCTAssertNotEqual(new, old)
        all = try await mine()
        let replaced = try XCTUnwrap(find(new, in: all), "\(all)")
        XCTAssertTrue(replaced.isIn)
        XCTAssertEqual(replaced.approvedBy.map(DeviceJoin.plain), DeviceJoin.plain(old))
        XCTAssertEqual(find(old, in: all)?.state, .root, "the old one stays on the board")
        XCTAssertNil(try DeviceKey.askingKey(), "the new key asks for nothing")

        // another of James's devices (its own sign-in), waiting; this one lets it in, then removes it
        let other = P256.Signing.PrivateKey()
        let added = try await BoardV1(ipad).addDevice(name: "e2e iPad", key: other.publicKey.x963Representation.base64EncodedString(),
                                                      kind: "mobile")
        all = try await mine()
        let waiting = try XCTUnwrap(all.first { $0.id == added.id })
        XCTAssertEqual(waiting.state, .waiting)
        XCTAssertTrue(DeviceNetwork(devices: all).canLetIn(waiting))
        try await DeviceRegistration.letIn(waiting, ws: ws, api: api)
        all = try await mine()
        let joined = try XCTUnwrap(all.first { $0.id == added.id })
        XCTAssertEqual(joined.state, .joined)
        XCTAssertEqual(joined.approvedBy.map(DeviceJoin.plain), DeviceJoin.plain(new), "let in by the new key")
        try await DeviceRegistration.leave(joined, ws: ws, api: api)
        all = try await mine()
        XCTAssertEqual(all.first { $0.id == added.id }?.state, .waiting, "out again")
        try await DeviceRegistration.forget(try XCTUnwrap(all.first { $0.id == added.id }), api: api)
        let after = try await mine()
        XCTAssertNil(after.first { $0.id == added.id }, "off the list")
    }
}
#endif
