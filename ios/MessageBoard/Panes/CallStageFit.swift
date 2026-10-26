import CoreGraphics

// Where the call's stage goes in the call view, by the room it has (VOICE-36): the iPhone's full-screen call, upright or
// on its side, and an iPad tile at any size. Upright, the share on top with the faces in a row under it, as tall as
// the picture needs and no taller, so the captions keep their room; on its side (or a wide, short tile), the stage
// fills the height and the captions go beside it; a wide tile, the faces beside the share. Shared with the Mac, whose
// panels take the same rules.

struct CallStageFit: Equatable {
    let layout: CallStage.Layout
    /// the stage's height, its others and faces included
    let height: CGFloat
    /// the captions beside the stage rather than under it
    let captionsBeside: Bool

    /// under the share in `.below`: the other shares' row and the faces' row, with their gaps
    static let belowRows: CGFloat = 63 + 64 + 2 * 8
    /// beside the share in `.beside`: the column of other shares and faces
    static let besideColumn: CGFloat = 132
    /// what the status line and the controls take, about, around the stage
    static let around: CGFloat = 150
    /// the captions keep at least this
    static let captions: CGFloat = 120
    /// the captions' column, beside a stage
    static let captionsWidth: CGFloat = 280

    /// The stage in `size` (the call view's), for a share whose picture is `aspect` wide to 1 high (nil: not known yet).
    static func fit(_ size: CGSize, aspect: CGFloat? = nil) -> CallStageFit {
        let w = size.width, h = size.height
        let room = max(160, h - around)                                     // between the status line and the controls
        if h < 480, w >= 560 {
            // a phone on its side, a wide short tile: the stage the whole height, the captions beside it
            return CallStageFit(layout: .beside, height: room, captionsBeside: true)
        }
        if w >= 520 {
            // an iPad tile, a Mac panel: the faces beside the share, the captions under; no taller than the picture is at
            // the width it has, so a wide picture doesn't sit in bars and the captions get the rest
            let most = min(room - captions, max(200, h * 0.58))
            guard let aspect, aspect > 0 else { return CallStageFit(layout: .beside, height: most, captionsBeside: false) }
            let picture = (w - 2 * 16 - besideColumn - 12) / aspect
            return CallStageFit(layout: .beside, height: max(200, min(most, picture)), captionsBeside: false)
        }
        // upright: the share as tall as its picture is at this width, and its rows under it, leaving the captions theirs
        let most = max(220, min(room - captions, h * 0.68))
        guard let aspect, aspect > 0 else { return CallStageFit(layout: .below, height: max(220, min(most, h * 0.6)), captionsBeside: false) }
        let picture = (w - 2 * 16) / aspect
        return CallStageFit(layout: .below, height: max(220, min(most, picture + belowRows)), captionsBeside: false)
    }
}
