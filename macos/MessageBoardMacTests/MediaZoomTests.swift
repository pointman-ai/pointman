import AppKit
import XCTest
@testable import Message_Board

/// Scrolling over a file's media zooms it at the pointer (James, thread 649 [11158]): the arithmetic behind the image's,
/// the video's and the PDF's zoom, and what each scroll gesture does (MediaZoom.swift).
final class MediaZoomTests: XCTestCase {
    private let box = CGSize(width: 1000, height: 600)
    private var fit: CGSize { ImageZoom.fitted(aspect: 1.5, in: box) }          // 900×600

    private func fromCentre(_ p: CGPoint) -> CGSize { CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2) }

    func testAScrollZoomsAboutThePointer() throws {
        // an image as wide as its box, so the zoom is never held to the box's middle (a narrower one is centred
        // across until it's wider than the box)
        let fit = box, pointer = CGPoint(x: 820, y: 130)
        var zoom = ImageZoom()
        let spot = try XCTUnwrap(zoom.spot(at: pointer, fit: fit, box: box))
        for dy in [40.0, 25, 60, -30, 12] as [CGFloat] {                          // in and out, a trackpad's moves and a wheel's click
            zoom = zoom.zoomed(to: zoom.scale * ImageZoom.scrolled(dy), at: fromCentre(pointer), fit: fit, box: box)
            let under = try XCTUnwrap(zoom.spot(at: pointer, fit: fit, box: box))
            XCTAssertEqual(under.x, spot.x, accuracy: 0.0001, "at \(zoom.scale)×")
            XCTAssertEqual(under.y, spot.y, accuracy: 0.0001, "at \(zoom.scale)×")
        }
        XCTAssertGreaterThan(zoom.scale, 2)
        XCTAssertGreaterThan(ImageZoom.scrolled(12), 1, "up the page zooms in")
        XCTAssertLessThan(ImageZoom.scrolled(-12), 1, "down the page zooms out")
        XCTAssertEqual(ImageZoom.scrolled(12) * ImageZoom.scrolled(-12), 1, accuracy: 0.0001, "and back where it was")
    }

    func testItRunsFromFitToTwelveTimes() {
        let pointer = fromCentre(CGPoint(x: 900, y: 500))
        var zoom = ImageZoom()
        for _ in 0..<200 { zoom = zoom.zoomed(to: zoom.scale * ImageZoom.scrolled(60), at: pointer, fit: fit, box: box) }
        XCTAssertEqual(zoom.scale, ImageZoom.most)
        XCTAssertEqual(ImageZoom.most, 12, "the viewer's maximum as it was (loupe, 649 [11204])")
        for _ in 0..<200 { zoom = zoom.zoomed(to: zoom.scale * ImageZoom.scrolled(-60), at: pointer, fit: fit, box: box) }
        XCTAssertEqual(zoom, ImageZoom(), "never smaller than fit, and centred there")
        XCTAssertEqual(ImageZoom().zoomed(to: 0.2, at: pointer, fit: fit, box: box), ImageZoom())
    }

    func testTheKeysStepAboutTheMiddleAndFit() {
        let one = ImageZoom().stepped(1, fit: fit, box: box)
        XCTAssertEqual(one, ImageZoom(scale: 1.5))
        XCTAssertEqual(one.stepped(1, fit: fit, box: box).scale, 2.25, accuracy: 0.0001)
        XCTAssertEqual(ImageZoom().stepped(-1, fit: fit, box: box), ImageZoom(), "out at fit stays at fit")
        let far = ImageZoom(scale: 5, offset: CGSize(width: 300, height: -200))
        XCTAssertEqual(far.stepped(0, fit: fit, box: box), ImageZoom(), "⌘0 fits")
    }

    func testPanningStaysOverTheBox() {
        let zoom = ImageZoom(scale: 2)                                           // 1800×1200 over 1000×600: 400 across, 300 down
        XCTAssertEqual(zoom.panned(CGSize(width: 50, height: -20), fit: fit, box: box).offset, CGSize(width: 50, height: -20))
        XCTAssertEqual(zoom.panned(CGSize(width: 5000, height: -5000), fit: fit, box: box).offset, CGSize(width: 400, height: -300))
        XCTAssertEqual(ImageZoom().panned(CGSize(width: 80, height: 80), fit: fit, box: box), ImageZoom(), "nothing to pan at fit")
    }

    /// A video's zoom is its layer's transform: the point under the pointer stays there, whichever way the layer's y goes
    /// and wherever its anchor is (the probe on AVPlayerView found its picture's layer y-up, anchored in the middle).
    func testALayersTransformKeepsThePointersSpot() {
        let bounds = CGRect(origin: .zero, size: box)
        let pointer = CGPoint(x: 160, y: 100)                                   // from the top left
        let zoom = ImageZoom().zoomed(to: 3, at: fromCentre(pointer), fit: fit, box: box)
        for anchor in [CGPoint(x: 0.5, y: 0.5), .zero] {
            for flipped in [false, true] {
                let t = zoom.transform(bounds: bounds, anchor: anchor, flipped: flipped)
                let a = CGPoint(x: anchor.x * bounds.width, y: anchor.y * bounds.height)
                // in the layer's own points, y up unless flipped; drawn about its anchor
                let p = CGPoint(x: pointer.x, y: flipped ? pointer.y : bounds.height - pointer.y)
                let q = CGPoint(x: p.x - a.x, y: p.y - a.y).applying(t)
                XCTAssertEqual(q.x + a.x, p.x, accuracy: 0.001, "anchor \(anchor), flipped \(flipped)")
                XCTAssertEqual(q.y + a.y, p.y, accuracy: 0.001, "anchor \(anchor), flipped \(flipped)")
            }
        }
        XCTAssertTrue(ImageZoom().transform(bounds: bounds, anchor: CGPoint(x: 0.5, y: 0.5), flipped: false).isIdentity)
    }

    func testWhatAScrollOverMediaDoes() {
        func use(_ dx: CGFloat, _ dy: CGFloat, _ keys: NSEvent.ModifierFlags = [], zoomed: Bool = false, scrolled: Bool = false) -> ScrollUse {
            ScrollUse.overMedia(dx: dx, dy: dy, modifiers: keys, zoomedIn: zoomed, pageScrolled: scrolled)
        }
        XCTAssertEqual(use(0, 10), .zoom, "at fit, in")
        XCTAssertEqual(use(0, -10), .pass, "at fit, out: nothing to zoom out to, so the page scrolls to the notes")
        XCTAssertEqual(use(0, -10, zoomed: true), .zoom, "zoomed in, out")
        XCTAssertEqual(use(0, 10, scrolled: true), .pass, "the page scrolled it part-way off: the page scrolls on")
        XCTAssertEqual(use(0, 10, .command, scrolled: true), .zoom, "⌘ zooms wherever")
        XCTAssertEqual(use(0, 10, .option, zoomed: true), .pan, "⌥ pans")
        XCTAssertEqual(use(0, 10, .option), .pass, "nothing to pan at fit")
        XCTAssertEqual(use(30, 4, zoomed: true), .pan, "sideways pans once zoomed in")
        XCTAssertEqual(use(30, 4), .pass)
        XCTAssertEqual(ScrollUse.overDocument(modifiers: []), .pass, "a PDF, a text or a page scrolls")
        XCTAssertEqual(ScrollUse.overDocument(modifiers: .command), .zoom)
    }

    func testAGestureDecidesOnceAtItsStart() {
        var latch = ScrollLatch()
        var asked = 0
        func take(_ phase: NSEvent.Phase, _ momentum: NSEvent.Phase = [], moved: Bool = true, over: Bool = true, at t: TimeInterval,
                  _ use: ScrollUse) -> ScrollUse {
            latch.take(phase: phase, momentum: momentum, moved: moved, over: over, at: t) { asked += 1; return use }
        }
        // a trackpad's: still at its start (the page sees it begin), then its first move decides, to its momentum's end
        XCTAssertEqual(take(.mayBegin, moved: false, at: 0, .zoom), .pass)
        XCTAssertEqual(take(.began, moved: false, at: 0.01, .zoom), .pass)
        XCTAssertEqual(take(.changed, at: 0.02, .zoom), .zoom)
        XCTAssertEqual(take(.changed, at: 0.03, .pass), .zoom, "kept, whatever its later moves")
        XCTAssertEqual(take(.ended, moved: false, at: 0.04, .pass), .pass)
        XCTAssertEqual(take([], .began, at: 0.05, .pass), .zoom, "its momentum is the zoom's (which takes it and doesn't coast)")
        XCTAssertEqual(take([], .changed, at: 0.06, .pass), .zoom)
        XCTAssertEqual(asked, 1)
        // the next gesture: at fit, out, so the page's; and its momentum too, though it then slides the media under the pointer
        XCTAssertEqual(take(.began, at: 1, .pass), .pass)
        XCTAssertEqual(take(.changed, at: 1.01, .zoom), .pass)
        XCTAssertEqual(take([], .changed, at: 1.1, .zoom), .pass)
        XCTAssertEqual(asked, 2)
        // one that starts away from the media is the page's throughout, never asked
        XCTAssertEqual(take(.began, over: false, at: 2, .zoom), .pass)
        XCTAssertEqual(take(.changed, over: true, at: 2.01, .zoom), .pass)
        XCTAssertEqual(take([], .changed, over: true, at: 2.1, .zoom), .pass)
        XCTAssertEqual(asked, 2)
    }

    func testAWheelsClicksAreAGestureUntilAPause() {
        var latch = ScrollLatch()
        var asked = 0
        func click(at t: TimeInterval, over: Bool = true, _ use: ScrollUse) -> ScrollUse {
            latch.take(phase: [], momentum: [], moved: true, over: over, at: t) { asked += 1; return use }
        }
        XCTAssertEqual(click(at: 0, .zoom), .zoom)
        XCTAssertEqual(click(at: 0.1, .pass), .zoom)
        XCTAssertEqual(click(at: 0.25, .pass), .zoom)
        XCTAssertEqual(asked, 1)
        XCTAssertEqual(click(at: 0.25 + ScrollLatch.pause + 0.05, .pass), .pass, "after a pause, a new gesture")
        XCTAssertEqual(asked, 2)
        XCTAssertEqual(click(at: 2, over: false, .zoom), .pass, "begun away from the media")
        XCTAssertEqual(click(at: 2.1, over: true, .zoom), .pass)
        XCTAssertEqual(asked, 2)
    }
}

/// The app's zoom steps (MB-738): each a whole number of sixteenths, which a double holds exactly, so SwiftUI's AppKit
/// fields laid out at the window's size over the zoom keep their min at or under their max; and a zoom kept from before
/// (1.1, which hung the window on 31 Oct) is read as its nearest step.
final class AppZoomStepsTests: XCTestCase {
    func testEveryStepIsAWholeNumberOfSixteenths() {
        for step in AppZoom.steps { XCTAssertEqual(step * 16, (step * 16).rounded(), "\(step)") }
        XCTAssertEqual(AppZoom.steps.first, 0.5)
        XCTAssertEqual(AppZoom.steps.last, 2)
        XCTAssertTrue(AppZoom.steps.contains(1))
    }

    func testAKeptZoomIsReadAsItsNearestStep() {
        XCTAssertEqual(AppZoom.clamped(1.1), 1.125)
        XCTAssertEqual(AppZoom.clamped(0.9), 0.875)
        XCTAssertEqual(AppZoom.clamped(0.67), 0.6875)
        XCTAssertEqual(AppZoom.clamped(1.25), 1.25)
        XCTAssertEqual(AppZoom.clamped(5), 2)
        XCTAssertEqual(AppZoom.clamped(0.1), 0.5)
        XCTAssertEqual(AppZoom.clamped(.nan), 1)
    }

    func testTheKeysStepFromOneStepToTheNext() {
        XCTAssertEqual(AppZoom.step(1, from: 1), 1.125)
        XCTAssertEqual(AppZoom.step(-1, from: 1), 0.875)
        XCTAssertEqual(AppZoom.step(1, from: 1.1), 1.125)      // from between two steps, the next one that way
        XCTAssertNil(AppZoom.step(1, from: 2))
    }
}
