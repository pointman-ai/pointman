"""Every error the apps show goes through LoadFailure (ios/MessageBoard/Support/LoadStates.swift), never raw: a
decision's answer that met a lost connection put the OpenAPI client's whole chain in a toast, `Error Domain=…
UserInfo=…` and all (James, thread 1018 [14026], [14080]). The Swift is read as text, as test_app_settings.py does.

A raw error is `.localizedDescription`, `"\\(error)"` or `String(describing: error)`. Any such line fails, wherever its
words go (a notice, a `Text`, an alert, a property a view shows later), unless it's a log (`log.`, `print(`, `NSLog(`)
or says why it's fine with a `// error-words: <why>` comment (a UTType's name isn't an error)."""

import re
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
# the apps' own sources (their tests and tools print errors for us, not for people)
SWIFT = [p for d in ("ios/MessageBoard", "macos/MessageBoardMac") for p in sorted((REPO / d).rglob("*.swift"))
         if "/Generated/" not in p.as_posix()]
# the one place an error's own description is read, to be put in words
WORDS = REPO / "ios" / "MessageBoard" / "Support" / "LoadStates.swift"

RAW = re.compile(r"\.localizedDescription\b"
                 r"|\\\(\s*(?:error|err)\s*\)"
                 r"|String\(describing:\s*(?:error|err)\s*\)")
LOG = re.compile(r"\b(?:log|logger|Log)\.\w+\(|\bprint\(|\bNSLog\(|\bos_log\(|\bdebugPrint\(")
ALLOWED = "// error-words:"


def raw_lines(text: str):
    """(line number, line) for each raw error in Swift source that isn't a log or allowed."""
    for n, line in enumerate(text.splitlines(), 1):
        code = line.split("//", 1)[0] if ALLOWED not in line else ""
        if code and RAW.search(code) and not LOG.search(code):
            yield n, line.strip()


def test_the_guard_sees_raw_errors():
    found = [line for _, line in raw_lines('''
        model.notice = "Couldn't answer: \\(error.localizedDescription)"
        Text(error.localizedDescription)
        failure = "Not saved: \\(error)"
        problems.append(String(describing: error))
        self.error = err.localizedDescription
        Self.log.error("register failed: \\(String(describing: error), privacy: .public)")
        print("failed: \\(error)")
        type(file)?.localizedDescription ?? "File"   // error-words: a UTType's name, not an error
        model.notice = LoadFailure.line("Couldn't answer", error)
        // the old way was error.localizedDescription
    ''')]
    assert found == ['model.notice = "Couldn\'t answer: \\(error.localizedDescription)"',
                     "Text(error.localizedDescription)",
                     'failure = "Not saved: \\(error)"',
                     "problems.append(String(describing: error))",
                     "self.error = err.localizedDescription"]


def test_the_apps_show_no_raw_errors():
    assert len(SWIFT) > 100, "the scan found the apps' Swift"
    raw = [f"{p.relative_to(REPO)}:{n}: {line}" for p in SWIFT if p != WORDS
           for n, line in raw_lines(p.read_text(encoding="utf-8"))]
    assert not raw, ("errors shown raw: put them through LoadFailure(error).message or LoadFailure.line(\"Couldn't …\", "
                     "error), or say why it's fine with // error-words:\n" + "\n".join(raw))
