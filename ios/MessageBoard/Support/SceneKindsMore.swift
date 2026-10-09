import SwiftUI

// The scene layer kinds beyond today's (MB-381, docs/dev/themes.md › Scene layers): flow, grid,
// scanlines, waves, blobs, grain, pixels. Each is a SceneKind (SceneLayers.swift) whose keys are a
// `[layer.<kind>]` in themes/schema.toml. Shared with the Mac.

extension SceneKinds {
    static let more: [SceneKind] = []
}
