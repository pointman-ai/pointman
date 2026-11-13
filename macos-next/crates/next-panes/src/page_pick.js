// The picker a page panel's web view runs (next-panes' web.rs), in a content world of its own ("messageboard"), so
// the page's scripts can't see it or send it picks: Swift's PagePicker.script (ios/MessageBoard/Support/Docs.swift),
// word for word but for how it sends a pick, as JSON text. A right-click notes the element under it (the selected
// words' element, if you right-clicked a selection; a word in bold counts as its paragraph), outlines it while the menu
// shows, and names it by a selector that matches it alone. ACCENT is the outline's colour, filled in by web.rs.
(() => {
  if (window.__mbPick) return;
  const styling = new Set(['B', 'I', 'EM', 'STRONG', 'SPAN', 'SMALL', 'MARK', 'U', 'S', 'SUB', 'SUP', 'ABBR', 'CITE', 'Q', 'TIME', 'FONT']);
  const one = sel => { try { return document.querySelectorAll(sel).length === 1 } catch (_) { return false } };
  const byId = n => n.id && one('#' + CSS.escape(n.id)) ? '#' + CSS.escape(n.id) : null;
  function selector(el) {
    const parts = [];
    let short = null;
    for (let n = el, depth = 0; n && n.nodeType === 1; n = n.parentElement, depth++) {
      const id = byId(n);
      if (id) { parts.unshift(id); return parts.join(' > '); }
      if (short && depth >= 4) return short;
      const tag = n.tagName.toLowerCase();
      if (n === document.body || n === document.documentElement) { parts.unshift(tag); break; }
      const same = n.parentElement ? Array.from(n.parentElement.children).filter(c => c.tagName === n.tagName) : [];
      parts.unshift(same.length > 1 ? tag + ':nth-of-type(' + (same.indexOf(n) + 1) + ')' : tag);
      if (!short && one(parts.join(' > '))) short = parts.join(' > ');
    }
    return short || parts.join(' > ');
  }
  function words(el, quote) {
    let t = quote || el.innerText || el.getAttribute('alt') || el.getAttribute('aria-label') || el.getAttribute('title')
      || (el.currentSrc || el.getAttribute('src') || '').split(/[?#]/)[0].split('/').pop() || '';
    t = t.replace(/\s+/g, ' ').trim();
    return t.length > 80 ? t.slice(0, 79).trimEnd() + '…' : t;
  }
  function pick(target) {
    let el = target && target.nodeType === 1 ? target : target && target.parentElement;
    let quote = '';
    const s = window.getSelection();
    if (el && s && !s.isCollapsed && s.rangeCount && s.getRangeAt(0).intersectsNode(el)) {
      quote = String(s);
      const c = s.getRangeAt(0).commonAncestorContainer;
      el = c.nodeType === 1 ? c : c.parentElement;
    }
    while (el && !el.id && styling.has(el.tagName) && el.parentElement && el.parentElement !== document.body) el = el.parentElement;
    return { el, quote };
  }
  let last = null, marked = null, saved = null, timer = null;
  function mark(el) {
    unmark();
    marked = el;
    saved = [el.style.outline, el.style.outlineOffset];
    el.style.outline = '2px solid ACCENT';
    el.style.outlineOffset = '2px';
  }
  function unmark() {
    if (!marked) return;
    [marked.style.outline, marked.style.outlineOffset] = saved;
    marked = null;
  }
  addEventListener('contextmenu', e => {
    const { el, quote } = pick(e.target);
    if (!el) return;
    last = el;
    mark(el);
    window.webkit.messageHandlers.mbPick.postMessage(JSON.stringify({ selector: selector(el), text: words(el, quote) }));
  }, true);
  window.__mbPick = {
    selector, unmark,
    flash() { if (!last) return; mark(last); clearTimeout(timer); timer = setTimeout(unmark, 900); },
  };
})();
