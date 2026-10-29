#!/usr/bin/env python3
"""Run the real stream modules offline without compiling the full node.

Protocol/Event/Outcome declarations and wake model validators are extracted;
the decoders, keeper, account-limit reader and fake-process tests compile directly
from their files.
This intentionally does not check the rest of the node or manifest dispatch.
"""

import pathlib
import json
import subprocess
import tempfile


def main():
    node = pathlib.Path(__file__).resolve().parents[1]
    spec = (node / "src/clientspec.rs").read_text()
    protocol = spec[
        spec.index("#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]") :
        spec.index("/// How MCP servers reach")
    ]
    events = spec[
        spec.index("#[derive(Debug, Clone, PartialEq)]") :
        spec.index("/// One coding client:")
    ]
    wakes = (node / "src/wakes.rs").read_text()
    validators = wakes[wakes.index("pub fn valid_uuid(") : wakes.index("/// An `agent.wake`'s params")]
    test_start = wakes.index("    fn uuids_tools_models()")
    validator_test = wakes[test_start : wakes.index("\n    }", test_start) + len("\n    }")]
    with tempfile.TemporaryDirectory(prefix="pointman-clientstream-") as scratch:
        root = pathlib.Path(scratch)
        (root / "src").mkdir()
        (root / "Cargo.toml").write_text(
            '[package]\nname="pointman-clientstream-check"\nversion="0.1.0"\nedition="2021"\n'
            '[dependencies]\nserde={version="1",features=["derive"]}\nserde_json="1"\nregex="1"\nlibc="0.2"\n'
        )
        # Rust string literals accept the JSON spelling of a filesystem path.
        module = json.dumps(str(node / "src/clientstream/mod.rs"))
        limits = json.dumps(str(node / "src/limits.rs"))
        (root / "src/lib.rs").write_text(
            "#![allow(dead_code)]\nmod clientspec { use serde_json::Value;\n"
            + protocol + events + "}\n"
            + "mod wakes {\n" + validators
            + "#[cfg(test)] mod tests { use super::*; #[test]\n" + validator_test + "\n}}\n"
            + f"#[path={module}] mod clientstream;\n"
            + f"#[path={limits}] mod limits;\n"
            + '#[test] fn opencode_protocol_spelling() {\n'
            + 'assert_eq!(serde_json::from_str::<clientspec::Protocol>(r#""opencode-stream""#).unwrap(), '
            + 'clientspec::Protocol::OpencodeStream);\n}\n'
        )
        subprocess.run(
            ["cargo", "test", "--offline", "--manifest-path", str(root / "Cargo.toml"),
             "--target-dir", str(root / "target")],
            check=True,
        )


if __name__ == "__main__":
    main()
