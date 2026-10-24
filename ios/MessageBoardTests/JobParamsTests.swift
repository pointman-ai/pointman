import XCTest
@testable import MessageBoard

/// A job's params as CreateJob takes them (TYPES-6's JobParams, core's typed/jobparams.py): a built-in kind's in its own
/// member, publish's channel and thread as ids; an extension's command's whole in `extension`. And what a job gives back,
/// read without the member it's in.
final class JobParamsTests: XCTestCase {
    func testABuiltInKindsParamsAreItsOwnAndAnExtensionsAreWhole() throws {
        let publish = try BoardV1.jobParams("publish", ["path": .string("renders/a.mp4"), "channel_id": .number(3),
                                                        "thread_id": .number(649), "text": .string("Cut 2")])
        XCTAssertEqual(publish.publish?.path, "renders/a.mp4")
        XCTAssertEqual(publish.publish?.channelId?.value, "ch_3")
        XCTAssertEqual(publish.publish?.threadId?.value, "thr_649")
        XCTAssertEqual(publish.publish?.text, "Cut 2")
        XCTAssertNil(publish._extension)

        let render = try BoardV1.jobParams("resolve_render", ["timeline": .string("Main")])
        XCTAssertNil(render.publish)
        XCTAssertEqual(V1Models.jobFields(render), ["timeline": .string("Main")], "Resolve's render is the extension's own")
        XCTAssertEqual(V1Models.jobFields(try BoardV1.jobParams("rescan", [:])), [:])
    }

    func testAJobsResultIsItsKindsFields() throws {
        let fix = try BoardV1.decode(Components.Schemas.JobResult.self, from: Data(#"{"healthFix": {"url": "https://example.com/sign-in"}}"#.utf8))
        XCTAssertEqual(V1Models.jobFields(fix)?["url"]?.string, "https://example.com/sign-in")
        let voices = try BoardV1.decode(Components.Schemas.JobResult.self, from: Data(#"{"extension": {"voices": ["Ava"]}}"#.utf8))
        XCTAssertEqual(V1Models.jobFields(voices), ["voices": .array([.string("Ava")])])
    }
}
