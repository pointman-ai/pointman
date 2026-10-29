#!/usr/bin/env python3
"""Compile the actual OpenCode config module offline without building the full node.

The node's uv lookup is a stand-in; environment, MCP and managed-file tests use
the production module. Metadata DB tests are tests/test_opencode_config.py.
"""
import json
from pathlib import Path
import subprocess
import tempfile


if __name__ == "__main__":
    node = Path(__file__).resolve().parents[1]
    with tempfile.TemporaryDirectory(prefix="pointman-opencode-config-") as scratch:
        root = Path(scratch)
        (root / "src").mkdir()
        (root / "Cargo.toml").write_text('[package]\nname="pointman-opencode-config-check"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nserde_json="1"\n')
        module = json.dumps(str(node / "src/clientmanifest/opencode.rs"))
        (root / "src/lib.rs").write_text('#![allow(dead_code)]\nmod config { pub fn find_uv()->Option<std::path::PathBuf> {None} }\n' + f'#[path={module}] mod opencode;\n')
        subprocess.run(["cargo", "test", "--offline", "--manifest-path", str(root / "Cargo.toml")], check=True)
