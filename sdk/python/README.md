# pointman-extension

The extension side of a Pointman node's extension protocol (`pointman_extension`), its messages as
standard-library dataclasses generated from the protocol's .proto (`pointman_extension_types`), and a
stand-in node to test an extension against (`pointman_extension_testing`). Standard library only.

A node already puts `pointman_extension` on an extension's path, so an extension needs this package only
for its own tests and editor. See docs/dev/extensions.md, "An extension in its own repo".
