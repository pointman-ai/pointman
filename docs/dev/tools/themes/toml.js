// A small TOML reader for theme files (docs/dev/themes.md), with no dependencies, for the theme gallery.
// It reads what the format uses and a little more: comments, bare, quoted and dotted keys, [tables],
// [[arrays of tables]], strings (basic, literal and multi-line), integers, floats, booleans, arrays and
// inline tables. A mistake throws an Error naming the line: "line 12: ...". Dates aren't read.
//
//   const doc = PointmanToml.parse(text)

(function (root) {
  "use strict";

  function parse(text) {
    let i = 0, line = 1;
    const out = {};
    let table = out;
    // tables a file defines, so [a] twice is an error but [a.b] after [a] is not
    const defined = new Set();

    const fail = (message) => { throw new Error(`line ${line}: ${message}`); };
    const peek = (n = 0) => text[i + n];
    const at = (s) => text.startsWith(s, i);

    function skipSpace() { while (peek() === " " || peek() === "\t") i++; }
    function skipComment() { if (peek() === "#") while (i < text.length && peek() !== "\n") i++; }
    function skipBlank() {      // spaces, newlines and comments, inside arrays
      for (;;) {
        skipSpace(); skipComment();
        if (peek() === "\n") { i++; line++; } else if (at("\r\n")) { i += 2; line++; } else return;
      }
    }
    function endOfLine() {
      skipSpace(); skipComment();
      if (i >= text.length) return;
      if (peek() === "\n") { i++; line++; return; }
      if (at("\r\n")) { i += 2; line++; return; }
      fail(`unexpected "${peek()}" after a value`);
    }

    function bareKey() {
      const start = i;
      while (i < text.length && /[A-Za-z0-9_-]/.test(peek())) i++;
      if (i === start) fail(`expected a key, found "${peek() ?? "the end"}"`);
      return text.slice(start, i);
    }
    function key() {            // a dotted key: a.b."c d"
      const parts = [];
      for (;;) {
        skipSpace();
        parts.push(peek() === '"' ? basicString() : peek() === "'" ? literalString() : bareKey());
        skipSpace();
        if (peek() !== ".") return parts;
        i++;
      }
    }

    function basicString() {
      if (at('"""')) return multiline('"""', true);
      i++;
      let s = "";
      for (;;) {
        const c = peek();
        if (c === undefined || c === "\n") fail("a string isn't closed");
        i++;
        if (c === '"') return s;
        s += c === "\\" ? escape() : c;
      }
    }
    function literalString() {
      if (at("'''")) return multiline("'''", false);
      i++;
      const end = text.indexOf("'", i);
      const nl = text.indexOf("\n", i);
      if (end < 0 || (nl >= 0 && nl < end)) fail("a string isn't closed");
      const s = text.slice(i, end);
      i = end + 1;
      return s;
    }
    function multiline(quote, escapes) {
      i += 3;
      if (peek() === "\n") { i++; line++; } else if (at("\r\n")) { i += 2; line++; }
      let s = "";
      for (;;) {
        if (i >= text.length) fail("a string isn't closed");
        if (at(quote)) { i += 3; return s; }
        const c = peek();
        i++;
        if (c === "\n") line++;
        if (escapes && c === "\\") {
          if (/^[ \t]*\r?\n/.test(text.slice(i, i + 256))) {   // a line-ending backslash: the line goes on
            while (/\s/.test(peek() ?? "")) { if (peek() === "\n") line++; i++; }
            continue;
          }
          s += escape();
        } else s += c;
      }
    }
    function escape() {
      const c = peek();
      i++;
      const simple = { b: "\b", t: "\t", n: "\n", f: "\f", r: "\r", '"': '"', "\\": "\\", e: "\x1b" };
      if (c in simple) return simple[c];
      if (c === "u" || c === "U") {
        const n = c === "u" ? 4 : 8;
        const hex = text.slice(i, i + n);
        if (!/^[0-9A-Fa-f]+$/.test(hex) || hex.length !== n) fail(`"\\${c}${hex}" isn't an escape`);
        i += n;
        return String.fromCodePoint(parseInt(hex, 16));
      }
      fail(`"\\${c}" isn't an escape`);
    }

    function value() {
      skipSpace();
      const c = peek();
      if (c === '"') return basicString();
      if (c === "'") return literalString();
      if (c === "[") return array();
      if (c === "{") return inlineTable();
      if (at("true")) { i += 4; return true; }
      if (at("false")) { i += 5; return false; }
      const m = /^[+-]?(inf|nan|0x[0-9A-Fa-f_]+|0o[0-7_]+|0b[01_]+|[0-9_]+(\.[0-9_]+)?([eE][+-]?[0-9_]+)?)/.exec(text.slice(i, i + 64));
      if (!m) fail(`expected a value, found "${c ?? "the end"}"`);
      i += m[0].length;
      const raw = m[0].replace(/_/g, "");
      if (/inf$/.test(raw)) return raw.startsWith("-") ? -Infinity : Infinity;
      if (/nan$/.test(raw)) return NaN;
      if (/^[+-]?0[xob]/.test(raw)) {
        const sign = raw.startsWith("-") ? -1 : 1;
        return sign * parseInt(raw.replace(/^[+-]?0[xob]/, ""), { x: 16, o: 8, b: 2 }[raw.replace(/^[+-]/, "")[1]]);
      }
      return Number(raw);
    }
    function array() {
      i++;
      const items = [];
      for (;;) {
        skipBlank();
        if (peek() === "]") { i++; return items; }
        items.push(value());
        skipBlank();
        if (peek() === ",") { i++; continue; }
        if (peek() === "]") { i++; return items; }
        fail(`expected "," or "]" in an array, found "${peek() ?? "the end"}"`);
      }
    }
    function inlineTable() {
      i++;
      const t = {};
      skipSpace();
      if (peek() === "}") { i++; return t; }
      for (;;) {
        const k = key();
        if (peek() !== "=") fail(`expected "=" after "${k.join(".")}"`);
        i++;
        assign(t, k, value());
        skipSpace();
        if (peek() === ",") { i++; continue; }
        if (peek() === "}") { i++; return t; }
        fail(`expected "," or "}" in an inline table, found "${peek() ?? "the end"}"`);
      }
    }

    function assign(into, path, v) {
      let t = into;
      for (const part of path.slice(0, -1)) {
        if (t[part] === undefined) t[part] = {};
        else if (typeof t[part] !== "object" || Array.isArray(t[part])) fail(`"${part}" is already a value`);
        t = t[part];
      }
      const last = path[path.length - 1];
      if (last in t) fail(`"${path.join(".")}" is set twice`);
      t[last] = v;
    }
    function open(path, many) {   // [a.b] or [[a.b]]: the table that keys go into from here
      let t = out;
      path.forEach((part, n) => {
        const lastPart = n === path.length - 1;
        if (lastPart && many) {
          if (t[part] === undefined) t[part] = [];
          if (!Array.isArray(t[part])) fail(`"${path.join(".")}" isn't an array of tables`);
          t[part].push({});
          t = t[part][t[part].length - 1];
          return;
        }
        if (t[part] === undefined) t[part] = {};
        let next = t[part];
        if (Array.isArray(next)) next = next[next.length - 1];     // [a.b] after [[a]]: into the last a
        if (typeof next !== "object" || next === null) fail(`"${part}" is already a value`);
        t = next;
      });
      if (!many) {
        const name = path.join("\u0000");
        if (defined.has(name)) fail(`[${path.join(".")}] is there twice`);
        defined.add(name);
      }
      return t;
    }

    while (i < text.length) {
      skipBlank();
      if (i >= text.length) break;
      if (peek() === "[") {
        const many = at("[[");
        i += many ? 2 : 1;
        const path = key();
        if (!at(many ? "]]" : "]")) fail(`a table's name isn't closed with "${many ? "]]" : "]"}"`);
        i += many ? 2 : 1;
        table = open(path, many);
        endOfLine();
        continue;
      }
      const k = key();
      if (peek() !== "=") fail(`expected "=" after "${k.join(".")}"`);
      i++;
      const v = value();
      assign(table, k, v);
      endOfLine();
    }
    return out;
  }

  root.PointmanToml = { parse };
  if (typeof module !== "undefined") module.exports = root.PointmanToml;
})(typeof window !== "undefined" ? window : globalThis);
