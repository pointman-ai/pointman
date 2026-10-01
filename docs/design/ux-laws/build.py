"""Build the UX-laws design review as one self-contained page for Spacesheep:

    python3 docs/design/ux-laws/build.py            # -> docs/design/ux-laws/out/index.html

index.html is the source. The build inlines style.css, mockups.html and the screenshots in shots/
(as data URIs), and gives every block a stable data-ss-id, as the developer docs do, so comments on
the published page stay on their block across edits.
"""

from __future__ import annotations

import base64
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
THEME_JS = """<script>
(function(){var k='mb-docs-theme',r=document.documentElement;try{var t=localStorage.getItem(k);if(t)r.dataset.theme=t}catch(e){}
document.addEventListener('DOMContentLoaded',function(){var b=document.querySelector('.theme');if(!b)return;
b.onclick=function(){var dark=r.dataset.theme?r.dataset.theme==='dark':matchMedia('(prefers-color-scheme: dark)').matches;
r.dataset.theme=dark?'light':'dark';try{localStorage.setItem(k,r.dataset.theme)}catch(e){}}})})();
</script>"""


BLOCK = re.compile(r"<(p|ul|ol|table|figure|div)(\s[^>]*)?>")
DIVS = re.compile(r'class="(note|law|tbl|listcheck|tldr|keys|mocks)\b')


def anchor(body: str) -> str:
    """Each h2 starts a <section data-ss-section>; blocks without an id are numbered within it."""
    out = []
    for part in re.split(r'(?=<h2 id=")', body):
        m = re.match(r'<h2 id="([^"]+)"', part)
        sec = m.group(1) if m else "intro"
        counts: dict[str, int] = {}

        def block(b: re.Match) -> str:
            tag, attrs = b.group(1), b.group(2) or ""
            if "data-ss-id" in attrs:
                return b.group(0)
            kind = tag
            if tag == "div":
                c = DIVS.search(attrs)
                if not c:
                    return b.group(0)
                kind = c.group(1)
            counts[kind] = counts.get(kind, 0) + 1
            return f'<{tag} data-ss-id="{sec}-{kind}-{counts[kind]}"{attrs}>'

        part = re.sub(r'<(h[1-4]) id="([^"]+)"(?! data-ss-id)', r'<\1 id="\2" data-ss-id="\2"', part)
        part = BLOCK.sub(block, part)
        out.append(f'<section data-ss-section="{sec}">{part}</section>' if m else part)
    return "".join(out)


def main() -> None:
    page = (HERE / "index.html").read_text()
    page = page.replace("<!--STYLE-->", f"<style>{(HERE / 'style.css').read_text()}</style>{THEME_JS}")
    page = page.replace("<!--MOCKUPS-->", (HERE / "mockups.html").read_text().split("-->", 1)[1])

    def shot(m: re.Match) -> str:
        f = HERE / "shots" / m.group(1)
        mime = "image/png" if f.suffix == ".png" else "image/jpeg"
        return f'src="data:{mime};base64,{base64.b64encode(f.read_bytes()).decode()}"'

    page = re.sub(r'src="shots/([^"]+)"', shot, page)
    head, body = page.split("<main>", 1)
    page = head + "<main>" + anchor(body)
    out = HERE / "out"
    out.mkdir(exist_ok=True)
    (out / "index.html").write_text(page)
    print(out / "index.html", f"{len(page) // 1024} KB")


if __name__ == "__main__":
    main()
