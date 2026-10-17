// A theme's scene on a canvas: the same drawing as the apps' ThemeScene (Backdrops.swift for today's
// kinds, SceneKindsMore.swift for the rest), kind by kind and with the same numbers, so the theme
// gallery shows what the apps will. docs/dev/themes.md lists every kind and its keys.
//
//   PointmanScene.draw(ctx, width, height, theme, seconds)   // theme: PointmanToml.parse(file)
//   PointmanScene.moves(theme)                               // whether it has anything moving
//
// Time 0 is the still frame: what shows with Motion off, and what screenshots take.

(function (root) {
  "use strict";

  const TAU = Math.PI * 2;

  // ---- colours -------------------------------------------------------------------------------------

  // The system's colours (system.<name>), as iOS draws them by day and by night.
  const SYSTEM = {
    light: { red: "#FF3B30", orange: "#FF9500", yellow: "#FFCC00", green: "#34C759", mint: "#00C7BE", teal: "#30B0C7",
             cyan: "#32ADE6", blue: "#007AFF", indigo: "#5856D6", purple: "#AF52DE", pink: "#FF2D55", brown: "#A2845E",
             gray: "#8E8E93" },
    dark: { red: "#FF453A", orange: "#FF9F0A", yellow: "#FFD60A", green: "#30D158", mint: "#63E6E2", teal: "#40C8E0",
            cyan: "#64D2FF", blue: "#0A84FF", indigo: "#5E5CE6", purple: "#BF5AF2", pink: "#FF375F", brown: "#AC8E68",
            gray: "#8E8E93" },
  };

  /** "#RRGGBB", "#RRGGBBAA" or "system.<name>" → [r, g, b, a], each 0 to 1. */
  function color(value, scheme) {
    if (typeof value !== "string") throw new Error(`not a colour: ${JSON.stringify(value)}`);
    if (value.startsWith("system.")) {
      const hex = SYSTEM[scheme === "light" ? "light" : "dark"][value.slice(7)];
      if (!hex) throw new Error(`no system colour "${value}"`);
      return color(hex, scheme);
    }
    const m = /^#([0-9A-Fa-f]{6})([0-9A-Fa-f]{2})?$/.exec(value);
    if (!m) throw new Error(`not a colour: "${value}"`);
    const n = parseInt(m[1], 16);
    return [(n >> 16 & 255) / 255, (n >> 8 & 255) / 255, (n & 255) / 255, m[2] ? parseInt(m[2], 16) / 255 : 1];
  }

  function css(c, alpha = 1) {
    const b = (v) => Math.round(Math.min(1, Math.max(0, v)) * 255);
    return `rgba(${b(c[0])},${b(c[1])},${b(c[2])},${Math.min(1, Math.max(0, c[3] * alpha))})`;
  }

  /** Between two colours in sRGB, as a gradient goes (u 0 to 1). */
  function lerp(a, b, u) { return a.map((v, i) => v + (b[i] - v) * u); }

  /** Along a list of colours spread evenly, at u (0 to 1). */
  function along(list, u) {
    if (list.length === 1) return list[0];
    const x = Math.min(1, Math.max(0, u)) * (list.length - 1);
    const i = Math.min(list.length - 2, Math.floor(x));
    return lerp(list[i], list[i + 1], x - i);
  }

  /** SwiftUI's Color.mix(with:by:) (perceptual: in Oklab). */
  function mixPerceptual(a, b, u) {
    const lin = (v) => (v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4));
    const gam = (v) => (v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055);
    const toLab = (c) => {
      const [r, g, bl] = [lin(c[0]), lin(c[1]), lin(c[2])];
      const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * bl);
      const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * bl);
      const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * bl);
      return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
              0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
    };
    const [L, A, B] = lerp(toLab(a), toLab(b), u);
    const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
    const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
    const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
    return [gam(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s), gam(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            gam(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s), a[3] + (b[3] - a[3]) * u];
  }

  // ---- numbers -------------------------------------------------------------------------------------

  /** Backdrops.swift's Seeded: a fixed sequence in 0..<1, the same as the apps' (64-bit LCG). */
  class Seeded {
    constructor(state) { this.state = BigInt.asUintN(64, BigInt(state)); }
    next() {
      this.state = BigInt.asUintN(64, this.state * 6364136223846793005n + 1442695040888963407n);
      return Number(this.state >> 11n) / 2 ** 53;
    }
  }

  const fract = (v) => v - Math.floor(v);
  const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

  // themes/schema.toml, once given (useSchema): its defaults win over the ones written below, as the
  // apps take theirs from it.
  let schema = null;
  function useSchema(parsed) { schema = parsed; }

  /** A file's mistakes in its scene, as the apps' check names them: too many layers, unknown kinds and
   *  keys, missing required ones, and numbers, lists and strings outside the schema's min and max (a
   *  number has to be finite). Needs useSchema first; [] without it. */
  function check(theme) {
    if (!schema) return [];
    const out = [];
    const sized = (where, v, spec) => {
      const lo = spec.min ?? -Infinity, hi = spec.max ?? Infinity;
      if (spec.type === "int" || spec.type === "number") {
        if (typeof v !== "number" || !Number.isFinite(v)) out.push(`${where} isn't a plain number`);
        else if (spec.type === "int" && !Number.isInteger(v)) out.push(`${where} should be a whole number`);
        else if (v < lo || v > hi) out.push(`${where} is ${v}; it's ${lo} to ${hi}`);
      } else if (Array.isArray(v) && (spec.type === "colors" || spec.type === "color_or_colors" || spec.type === "layers")) {
        if (v.length < lo || v.length > hi) out.push(`${where} has ${v.length}; it takes ${lo === -Infinity ? 0 : lo} to ${hi}`);
      } else if (typeof v === "string" && spec.type === "string" && [...v].length > hi) {
        out.push(`${where} is ${[...v].length} characters; it can be at most ${hi}`);
      }
    };
    for (const [k, spec] of Object.entries(schema.scene?.keys ?? {})) {
      if (theme.scene?.[k] !== undefined) sized(`scene.${k}`, theme.scene[k], spec);
    }
    (theme.scene?.layer ?? []).forEach((layer, n) => {
      const kind = schema.layer?.[layer.kind];
      if (!kind) { out.push(`layer ${n + 1}: no kind "${layer.kind}"`); return; }
      for (const k of Object.keys(layer)) {
        if (k === "kind") continue;
        if (!kind.keys[k]) out.push(`layer ${n + 1} (${layer.kind}): no key "${k}"`);
        else sized(`layer ${n + 1} (${layer.kind}) ${k}`, layer[k], kind.keys[k]);
      }
      for (const [k, spec] of Object.entries(kind.keys)) if (spec.required && layer[k] === undefined) out.push(`layer ${n + 1} (${layer.kind}): "${k}" is required`);
    });
    return out;
  }

  // A layer's keys, with the schema's defaults: what a kind reads. Numbers are held to the schema's min
  // and max (a nan to its min), as the apps' kinds hold them, so nothing a file slips past the checks can
  // hang a draw.
  function reader(layer, scheme) {
    const keys = schema?.layer?.[layer.kind]?.keys ?? {};
    const value = (k) => (layer[k] !== undefined ? layer[k] : keys[k]?.default);
    const has = (k) => value(k) !== undefined && value(k) !== "";
    const or = (k, d) => (has(k) ? value(k) : d);
    const held = (k, n) => {
      const lo = keys[k]?.min ?? -Infinity, hi = keys[k]?.max ?? Infinity;
      return Number.isNaN(n) ? (Number.isFinite(lo) ? lo : 0) : Math.min(hi, Math.max(lo, n));
    };
    return {
      has,
      num: (k, d) => held(k, Number(or(k, d))),
      int: (k, d) => held(k, Math.trunc(Number(or(k, d)))),
      bool: (k, d) => !!or(k, d),
      str: (k, d) => String(or(k, d)),
      color: (k, d) => color(or(k, d), scheme),
      /** a colour or a list of them, as a list */
      colors: (k) => (has(k) ? [].concat(value(k)).map((c) => color(c, scheme)) : []),
    };
  }

  function ellipse(ctx, x, y, w, h) {   // SwiftUI's Path(ellipseIn:)
    ctx.ellipse(x + w / 2, y + h / 2, w / 2, h / 2, 0, 0, TAU);
  }

  /** Something drawn into its own layer with a Gaussian blur (SwiftUI's drawLayer + .blur). */
  function blurred(ctx, w, h, radius, draw) {
    const scale = ctx.getTransform().a || 1;
    const off = layerCanvas(Math.ceil(w * scale), Math.ceil(h * scale));
    const o = off.getContext("2d");
    o.setTransform(scale, 0, 0, scale, 0, 0);
    o.clearRect(0, 0, w, h);
    draw(o);
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.filter = `blur(${radius * scale}px)`;
    ctx.drawImage(off, 0, 0);
    ctx.restore();
  }
  const canvases = [];
  let canvasTurn = 0;
  function layerCanvas(w, h) {        // two kept and reused, so a frame makes none
    const i = canvasTurn++ % 2;
    let c = canvases[i];
    if (!c) c = canvases[i] = typeof OffscreenCanvas !== "undefined" ? new OffscreenCanvas(w, h) : document.createElement("canvas");
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
    return c;
  }

  const BLEND = { normal: "source-over", add: "lighter", screen: "screen", multiply: "multiply" };

  // ---- today's kinds (Backdrops.swift) -------------------------------------------------------------

  const KINDS = {};

  KINDS.sun = {
    moves: () => false,
    draw(ctx, w, h, L) {
      const r = w * L.num("size"), cx = w * L.num("x"), cy = h * L.num("y");
      const glow = L.color("glow");
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r * 3);
      g.addColorStop(0, css(glow));
      g.addColorStop(1, css(glow, 0));
      ctx.fillStyle = g;
      ctx.beginPath(); ellipse(ctx, cx - r * 3, cy - r * 3, r * 6, r * 6); ctx.fill();

      const disc = L.colors("disc");
      ctx.save();
      const stripes = L.int("stripes", 0);
      if (stripes > 0) {               // bands cut out of its lower half, wider toward the bottom
        ctx.beginPath();
        ctx.rect(cx - r - 1, cy - r - 1, r * 2 + 2, r + 1);
        const slot = r / stripes;
        for (let k = 0; k < stripes; k++) {
          const gap = slot * (0.25 + 0.5 * (k + 1) / stripes);
          ctx.rect(cx - r - 1, cy + k * slot, r * 2 + 2, slot - gap);
        }
        ctx.clip();
      }
      if (disc.length === 1) ctx.fillStyle = css(disc[0]);
      else {
        const d = ctx.createLinearGradient(0, cy - r, 0, cy + r);
        disc.forEach((c, i) => d.addColorStop(i / (disc.length - 1), css(c)));
        ctx.fillStyle = d;
      }
      ctx.beginPath(); ellipse(ctx, cx - r, cy - r, r * 2, r * 2); ctx.fill();
      ctx.restore();
    },
  };

  KINDS.stars = {
    moves: (L) => L.bool("twinkle", false),
    draw(ctx, w, h, L, t) {
      const c = L.color("color", "#FFFFFF"), twinkle = L.bool("twinkle", false);
      const seed = new Seeded(L.int("seed", 7));
      for (let i = 0, n = L.int("count"); i < n; i++) {
        const ux = seed.next(), uy = seed.next(), ud = seed.next(), ua = seed.next();
        const x = ux * w, y = uy * h * 0.6, d = 0.6 + ud * 1.4;
        let a = 0.3 + ua * 0.55;
        if (twinkle) a *= 0.65 + 0.35 * Math.sin(t * (0.8 + 2.4 * fract(ux * 7.31 + uy * 3.17)) + TAU * fract(ux * 13.7 + ud * 5.3));
        ctx.fillStyle = css(c, a);
        ctx.beginPath(); ellipse(ctx, x, y, d, d); ctx.fill();
      }
    },
  };

  KINDS.ribbon = {
    moves: (L) => L.num("drift", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const y0 = L.num("y"), depth = L.num("depth"), c = L.color("color");
      const sway = t * L.num("drift", 0), phase = L.num("phase") + sway;
      const top = (u) => h * (y0 + 0.05 * Math.sin(u * 7 + phase) + 0.03 * Math.sin(u * 13 + sway * 0.6));
      blurred(ctx, w, h, w * 0.05, (o) => {
        o.beginPath();
        o.moveTo(0, top(0));
        for (let i = 1; i <= 60; i++) { const u = i / 60; o.lineTo(w * u, top(u)); }
        for (let i = 60; i >= 0; i--) {
          const u = i / 60;
          o.lineTo(w * u, top(u) + h * depth * (0.6 + 0.4 * Math.sin(u * 5 + phase)));
        }
        o.closePath();
        const g = o.createLinearGradient(0, h * y0, 0, h * (y0 + depth));
        g.addColorStop(0, css(c));
        g.addColorStop(1, css(c, 0));
        o.fillStyle = g;
        o.fill();
      });
    },
  };

  KINDS.ridge = {
    moves: () => false,
    draw(ctx, w, h, L) {
      const base = L.num("base"), rise = L.num("rise"), waves = L.num("waves"), phase = L.num("phase");
      const top = (u) => h * (base - rise * (0.6 * Math.sin(u * waves + phase) + 0.3 * Math.sin(u * waves * 2.3 + phase * 1.7)
                                              + 0.1 * Math.sin(u * waves * 5.1)));
      ctx.beginPath();
      ctx.moveTo(0, h);
      for (let i = 0; i <= 90; i++) { const u = i / 90; ctx.lineTo(w * u, top(u)); }
      ctx.lineTo(w, h);
      ctx.closePath();
      const g = ctx.createLinearGradient(0, h * (base - rise), 0, h);
      g.addColorStop(0, css(L.color("top")));
      g.addColorStop(1, css(L.color("bottom")));
      ctx.fillStyle = g;
      ctx.fill();
      if (!L.has("stroke")) return;
      const s = L.color("stroke"), mesh = L.int("mesh", 0);
      ctx.lineJoin = "round";
      if (mesh > 0) {                  // a wireframe: the top's line again lower down, and lines straight down
        ctx.beginPath();
        for (let m = 1; m <= mesh; m++) {
          const k = Math.pow(m / (mesh + 1), 1.5);
          for (let i = 0; i <= 90; i++) {
            const u = i / 90, y = top(u);
            if (i === 0) ctx.moveTo(0, y + (h - y) * k); else ctx.lineTo(w * u, y + (h - y) * k);
          }
        }
        for (let j = 0, n = mesh * 3; j < n; j++) {
          const u = (j + 0.5) / n;
          ctx.moveTo(w * u, top(u));
          ctx.lineTo(w * u, h);
        }
        ctx.strokeStyle = css(s, 0.5);
        ctx.lineWidth = 1;
        ctx.stroke();
      }
      ctx.beginPath();
      for (let i = 0; i <= 90; i++) { const u = i / 90; if (i === 0) ctx.moveTo(0, top(u)); else ctx.lineTo(w * u, top(u)); }
      ctx.strokeStyle = css(s);
      ctx.lineWidth = 1.5;
      ctx.stroke();
    },
  };

  const KATAKANA = "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾜﾝ0123456789Z:.=*+<>";

  KINDS.rain = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {          // columns of code, each a trail fading up from a bright head
      const glyphs = Array.from(L.str("glyphs", KATAKANA));
      const c = L.color("color"), size = L.num("size"), step = size * 1.25, speed = L.num("speed", 0);
      const head = mixPerceptual([0.9, 0.9, 0.9, 1], c, 0.4);
      const code = new Seeded(1999);
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      let x = size * 0.3;
      while (x < w) {
        const length = 6 + Math.floor(code.next() * 18);
        let headY = h * (0.15 + code.next() * 0.95);
        if (speed !== 0) {             // falling, each column at its own pace, round again from the top
          const lo = -step, hi = h * 1.2 + length * step;
          headY = lo + (((headY - lo + t * speed * step * (0.6 + 0.8 * fract(length * 0.618))) % (hi - lo)) + (hi - lo)) % (hi - lo);
        }
        for (let i = 0; i < length; i++) {
          const y = headY - (length - 1 - i) * step;
          const glyph = glyphs[Math.floor(code.next() * glyphs.length) % glyphs.length];
          if (!(y > -step && y < h + step)) continue;
          const last = i === length - 1;
          ctx.globalAlpha = last ? 0.95 : 0.12 + 0.6 * Math.pow(i / length, 1.6);
          ctx.font = `${last ? 600 : 400} ${size}px ui-monospace, SFMono-Regular, Menlo, monospace`;
          ctx.fillStyle = css(last ? head : c);
          ctx.fillText(glyph, x, y);
        }
        x += size * (1.05 + code.next() * 0.5);
      }
      ctx.globalAlpha = 1;
    },
  };

  KINDS.skyline = {
    moves: () => false,
    draw(ctx, w, h, L) {
      const base = L.num("base"), rise = L.num("rise"), c = L.color("color"), win = L.color("window");
      let x = -w * 0.02;
      const lots = new Seeded(L.int("seed", 21));
      while (x < w) {                  // buildings, left to right, with lit windows
        const width = w * (0.06 + lots.next() * 0.09);
        const top = h * (base - rise * (0.3 + lots.next() * 0.7));
        ctx.fillStyle = css(c);
        ctx.fillRect(x, top, width, h - top);
        const pane = Math.max(2, w * 0.008), step = pane * 2.6;
        let wy = top + step;
        while (wy < h * base) {
          let wx = x + step * 0.6;
          while (wx + pane < x + width - step * 0.4) {
            if (lots.next() < 0.22) {
              ctx.fillStyle = css(win, 0.25 + lots.next() * 0.35);
              ctx.fillRect(wx, wy, pane, pane * 1.3);
            }
            wx += step;
          }
          wy += step * 1.3;
        }
        x += width + w * 0.006;
      }
      ctx.fillStyle = css(c);
      ctx.fillRect(0, h * base, w, h * (1 - base));
    },
  };

  // ---- new kinds (SceneKindsMore.swift) ------------------------------------------------------------

  // flow: rings round a centre (often off the scene), glowing, coloured by angle as in thread 5827
  // [6198]'s picture: `colors` spread over `sweep` degrees clockwise from `angle` (0 is to the right,
  // -90 straight up), then back to the first over the rest of the turn. Moving, they spread outward,
  // `speed` rings a second.
  KINDS.flow = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const cx = w * L.num("x"), cy = h * L.num("y");
      const inner = L.num("inner", 0.1), gap = L.num("gap", 0.06), rings = L.int("rings"), squash = L.num("squash", 1);
      const width = L.num("width", 2), glow = L.num("glow", 10), angle = L.num("angle", -90) * Math.PI / 180;
      const cols = L.colors("colors"), sweep = clamp(L.num("sweep", 360), 0, 360) / 360, p = fract(t * L.num("speed", 0));
      if (rings <= 0) return;
      const shade = (c) => {
        const g = c.createConicGradient(angle, cx, cy);
        cols.forEach((col, k) => g.addColorStop(cols.length > 1 ? sweep * k / (cols.length - 1) : 0, css(col)));
        g.addColorStop(1, css(cols[0]));
        return g;
      };
      const path = (c, from, to) => {
        c.beginPath();
        for (let i = from; i < to; i++) {
          const r = w * (inner + (i + p) * gap);
          c.moveTo(cx + r, cy);
          c.ellipse(cx, cy, r, r * squash, 0, 0, TAU);
        }
      };
      // in three strokes while they move: the first ring fading in, the last fading out, the rest
      const groups = p === 0 || rings < 2 ? [[0, rings, 1]] : [[0, 1, p], [1, rings - 1, 1], [rings - 1, rings, 1 - p]];
      ctx.globalCompositeOperation = "lighter";
      if (glow > 0) {
        blurred(ctx, w, h, glow * 0.6, (o) => {
          o.strokeStyle = shade(o);
          o.lineWidth = glow;
          for (const [a, b, alpha] of groups) if (b > a) { o.globalAlpha = 0.45 * alpha; path(o, a, b); o.stroke(); }
        });
      }
      ctx.strokeStyle = shade(ctx);
      ctx.lineWidth = width;
      for (const [a, b, alpha] of groups) if (b > a) { ctx.globalAlpha = alpha; path(ctx, a, b); ctx.stroke(); }
    },
  };

  // grid: a floor of lines running to the horizon from a vanishing point; moving, it comes toward you,
  // `speed` rows a second.
  KINDS.grid = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const hy = h * L.num("horizon"), vx = w * L.num("x", 0.5), c = L.color("color");
      const spacing = w * L.num("spacing", 0.08), rows = L.int("rows", 12), line = L.num("line", 1.5);
      const p = fract(t * L.num("speed", 0)), deep = h - hy;
      if (L.has("floor")) {
        const f = L.colors("floor");
        if (f.length === 1) ctx.fillStyle = css(f[0]);
        else {
          const g = ctx.createLinearGradient(0, hy, 0, h);
          f.forEach((col, i) => g.addColorStop(i / (f.length - 1), css(col)));
          ctx.fillStyle = g;
        }
        ctx.fillRect(0, hy, w, deep);
      }
      const lines = (c2) => {
        c2.beginPath();
        for (let k = 0; k <= rows; k++) {          // across, nearer ones further apart
          const y = hy + deep / (k + 1 - p);
          if (y > h + line) continue;
          c2.moveTo(0, y); c2.lineTo(w, y);
        }
        const reach = Math.ceil(Math.max(vx, w - vx) / spacing) * 4;
        for (let k = -reach; k <= reach; k++) {   // toward the vanishing point
          c2.moveTo(vx, hy); c2.lineTo(vx + k * spacing * 4, hy + deep * 4);
        }
      };
      const fade = (c2, col, alpha) => {
        const g = c2.createLinearGradient(0, hy, 0, h);
        g.addColorStop(0, css(col, 0));
        g.addColorStop(0.35, css(col, alpha));
        g.addColorStop(1, css(col, alpha));
        return g;
      };
      if (L.has("glow")) {
        const gc = L.color("glow");
        const band = ctx.createLinearGradient(0, hy - h * 0.08, 0, hy + h * 0.04);
        band.addColorStop(0, css(gc, 0));
        band.addColorStop(0.67, css(gc));
        band.addColorStop(1, css(gc, 0));
        ctx.fillStyle = band;
        ctx.fillRect(0, hy - h * 0.08, w, h * 0.12);
        blurred(ctx, w, h, line * 2.5, (o) => {
          o.save(); o.beginPath(); o.rect(0, hy, w, deep); o.clip();
          o.strokeStyle = fade(o, gc, 1); o.lineWidth = line * 3; lines(o); o.stroke();
          o.restore();
        });
      }
      ctx.save();
      ctx.beginPath(); ctx.rect(0, hy, w, deep); ctx.clip();
      ctx.strokeStyle = fade(ctx, c, 1);
      ctx.lineWidth = line;
      lines(ctx);
      ctx.stroke();
      ctx.restore();
    },
  };

  // scanlines: a CRT's lines (or ruled paper's: `weight` is how much of each step is line), its aperture
// grille (rgb), a vignette, and a bright band rolling down.
  KINDS.scanlines = {
    moves: (L) => L.num("roll", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const spacing = Math.max(1, L.num("spacing", 3)), c = L.color("color", "#000000"), weight = L.num("weight", 0.5);
      ctx.fillStyle = css(c, L.num("opacity", 0.25));
      ctx.beginPath();
      for (let y = 0; y < h; y += spacing) ctx.rect(0, y, w, spacing * weight);
      ctx.fill();
      const rgb = L.num("rgb", 0);
      if (rgb > 0) {
        ctx.save();
        ctx.globalCompositeOperation = "multiply";
        const third = spacing / 3;
        [[1, 0, 0, 1], [0, 1, 0, 1], [0, 0, 1, 1]].forEach((tint, n) => {
          ctx.fillStyle = css(tint, rgb * 0.5);
          ctx.beginPath();
          for (let x = n * third; x < w; x += spacing) ctx.rect(x, 0, third, h);
          ctx.fill();
        });
        ctx.restore();
      }
      const roll = L.num("roll", 0);
      if (roll !== 0) {
        const y = fract(t * roll) * h * 1.3 - h * 0.15;
        const g = ctx.createLinearGradient(0, y - h * 0.15, 0, y + h * 0.15);
        g.addColorStop(0, "rgba(255,255,255,0)");
        g.addColorStop(0.5, "rgba(255,255,255,0.05)");
        g.addColorStop(1, "rgba(255,255,255,0)");
        ctx.fillStyle = g;
        ctx.fillRect(0, y - h * 0.15, w, h * 0.3);
      }
      const v = L.num("vignette", 0.35);
      if (v > 0) {
        const reach = Math.hypot(w, h) / 2;
        const g = ctx.createRadialGradient(w / 2, h / 2, reach * 0.45, w / 2, h / 2, reach);
        g.addColorStop(0, "rgba(0,0,0,0)");
        g.addColorStop(1, `rgba(0,0,0,${v})`);
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, w, h);
      }
    },
  };

  // waves: lines rippling across a band, the lower ones larger (nearer); filled, a sea of layers.
  KINDS.waves = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const n = L.int("count"), top = L.num("top"), bottom = L.num("bottom"), cols = L.colors("color");
      const amp = h * L.num("amplitude", 0.02), len = w * L.num("length", 0.35), phase = L.num("phase", 0);
      const fill = L.bool("fill", false), line = L.num("line", 1.5), s = t * L.num("speed", 0);
      for (let i = 0; i < n; i++) {
        const u = n > 1 ? i / (n - 1) : 0;
        const y0 = h * (top + (bottom - top) * u), a = amp * (0.5 + 0.5 * u);
        ctx.beginPath();
        for (let k = 0; k <= 48; k++) {
          const x = w * k / 48, th = TAU * x / len;
          const y = y0 + a * (0.7 * Math.sin(th + phase + i * 0.9 + s) + 0.3 * Math.sin(th * 2.3 - phase * 1.3 + i * 2.1 - s * 1.6));
          if (k === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
        }
        const c = along(cols, u);
        if (fill) {
          ctx.lineTo(w, h); ctx.lineTo(0, h); ctx.closePath();
          ctx.fillStyle = css(c);
          ctx.fill();
        } else {
          ctx.strokeStyle = css(c);
          ctx.lineWidth = line;
          ctx.stroke();
        }
      }
    },
  };

  // blobs: soft discs of colour drifting up and down; `softness` 0 is a hard edge. With `goo` they
  // merge like a lava lamp's wax: drawn blurred, cut at half strength, and filled with `colors` top
  // to bottom.
  KINDS.blobs = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const cols = L.colors("colors"), count = L.int("count", 0) || cols.length;
      const size = L.num("size", 0.25), soft = clamp(L.num("softness", 0.6), 0, 1), goo = L.bool("goo", false);
      const top = L.num("top", 0), bottom = L.num("bottom", 1), s = t * L.num("speed", 0);
      const seed = new Seeded(L.int("seed", 3));
      const each = (fn) => {
        for (let i = 0; i < count; i++) {
          const bx = seed.next(), by = seed.next(), bs = seed.next(), ph = seed.next();
          const r = w * size * (0.6 + 0.8 * bs);
          const cx = w * bx + w * 0.05 * Math.sin(s * 0.7 * (0.5 + bs) + ph * 12);
          const cy = h * (top + (bottom - top) * by) + h * (bottom - top) * 0.25 * Math.sin(s * (0.5 + ph) + ph * TAU);
          fn(cx, cy, r, cols[i % cols.length]);
        }
      };
      ctx.globalCompositeOperation = BLEND[L.str("blend", "normal")] || "source-over";
      if (goo) {
        const scale = ctx.getTransform().a || 1, pw = Math.ceil(w * scale), ph = Math.ceil(h * scale);
        const off = layerCanvas(pw, ph), o = off.getContext("2d", { willReadFrequently: true });
        o.setTransform(1, 0, 0, 1, 0, 0);
        o.clearRect(0, 0, pw, ph);
        o.filter = `blur(${w * size * 0.4 * scale}px)`;
        o.setTransform(scale, 0, 0, scale, 0, 0);
        o.fillStyle = "#fff";
        each((cx, cy, r) => { o.beginPath(); ellipse(o, cx - r, cy - r, r * 2, r * 2); o.fill(); });
        o.filter = "none";
        o.setTransform(1, 0, 0, 1, 0, 0);
        const img = o.getImageData(0, 0, pw, ph);
        for (let i = 3; i < img.data.length; i += 4) img.data[i] = img.data[i] >= 128 ? 255 : 0;
        o.putImageData(img, 0, 0);
        o.setTransform(scale, 0, 0, scale, 0, 0);
        o.globalCompositeOperation = "source-atop";
        const g = o.createLinearGradient(0, h * top, 0, h * bottom);
        cols.forEach((c, i) => g.addColorStop(cols.length > 1 ? i / (cols.length - 1) : 0, css(c)));
        o.fillStyle = g;
        o.fillRect(0, 0, w, h);
        o.globalCompositeOperation = "source-over";
        ctx.save();
        ctx.setTransform(1, 0, 0, 1, 0, 0);
        ctx.drawImage(off, 0, 0);
        ctx.restore();
        return;
      }
      each((cx, cy, r, c) => {
        const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r);
        g.addColorStop(0, css(c));
        g.addColorStop(Math.max(0.001, 1 - soft), css(c));
        g.addColorStop(1, css(c, 0));
        ctx.fillStyle = g;
        ctx.beginPath(); ellipse(ctx, cx - r, cy - r, r * 2, r * 2); ctx.fill();
      });
    },
  };

  // grain: film grain, a tile of noise made once; moving, it jumps `speed` times a second.
  const TILE = 96;
  const tiles = new Map();
  function grainTile(seed, c, opacity) {
    const key = `${seed}|${c.join(",")}|${opacity}`;
    if (tiles.has(key)) return tiles.get(key);
    const can = typeof OffscreenCanvas !== "undefined" ? new OffscreenCanvas(TILE, TILE) : Object.assign(document.createElement("canvas"), { width: TILE, height: TILE });
    const g = can.getContext("2d");
    const img = g.createImageData(TILE, TILE);
    const noise = new Seeded(seed);
    for (let i = 0; i < TILE * TILE; i++) {
      const a = noise.next() * opacity * c[3];
      img.data[i * 4] = Math.round(c[0] * 255);
      img.data[i * 4 + 1] = Math.round(c[1] * 255);
      img.data[i * 4 + 2] = Math.round(c[2] * 255);
      img.data[i * 4 + 3] = Math.round(a * 255);
    }
    g.putImageData(img, 0, 0);
    tiles.set(key, can);
    return can;
  }
  KINDS.grain = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const size = Math.max(0.5, L.num("size", 1)), seed = L.int("seed", 5), speed = L.num("speed", 0);
      const tile = grainTile(seed, L.color("color", "#000000"), L.num("opacity", 0.08));
      let ox = 0, oy = 0;
      if (speed !== 0) {
        const frame = Math.floor((t * speed) % 1e9);       // as Swift's, wrapping in 64 bits
        const jump = new Seeded(BigInt.asUintN(64, BigInt(seed) + BigInt(frame) * 7919n));
        ox = jump.next() * TILE * size; oy = jump.next() * TILE * size;
      }
      const pattern = ctx.createPattern(tile, "repeat");
      pattern.setTransform(new DOMMatrix().translate(ox, oy).scale(size));
      ctx.save();
      ctx.imageSmoothingEnabled = false;
      ctx.fillStyle = pattern;
      ctx.fillRect(0, 0, w, h);
      ctx.restore();
    },
  };

  // pixels: a grid of dots (or squares) over a band, their size going from `from` at its top to `to`
  // at its bottom (a halftone), turned by `angle`, blended as `blend` says (two inks overprinting:
// multiply); moving, a ripple runs through them.
  KINDS.pixels = {
    moves: (L) => L.num("speed", 0) !== 0,
    draw(ctx, w, h, L, t) {
      const c = L.color("color");
      let spacing = Math.max(2, L.num("spacing", 6));
      const from = L.num("from", 0.3), to = L.num("to", 0.3), square = L.str("shape", "dot") === "square";
      const top = h * L.num("top", 0), bottom = h * L.num("bottom", 1), s = t * L.num("speed", 0);
      const angle = L.num("angle", 0) * Math.PI / 180, cos = Math.cos(angle), sin = Math.sin(angle);
      const cx = w / 2, cy = (top + bottom) / 2, reach = Math.hypot(w, bottom - top) / 2;
      spacing = Math.max(spacing, reach / 250);          // at most 501 × 501 places to look at, however big the scene
      const n = Math.ceil(reach / spacing);
      ctx.globalCompositeOperation = BLEND[L.str("blend", "normal")] || "source-over";
      ctx.fillStyle = css(c);
      ctx.beginPath();
      for (let j = -n; j <= n; j++) {
        for (let i = -n; i <= n; i++) {
          const gx = i * spacing, gy = j * spacing;
          const x = cx + gx * cos - gy * sin, y = cy + gx * sin + gy * cos;
          if (x < -spacing || x > w + spacing || y < top || y > bottom) continue;
          let d = spacing * (from + (to - from) * (bottom > top ? (y - top) / (bottom - top) : 0));
          if (s !== 0) d *= 0.75 + 0.25 * Math.sin((x + y) * 0.035 - s * TAU);
          if (d < 0.3) continue;
          if (square) ctx.rect(x - d / 2, y - d / 2, d, d);
          else { ctx.moveTo(x + d / 2, y); ctx.ellipse(x, y, d / 2, d / 2, 0, 0, TAU); }
        }
      }
      ctx.fill();
    },
  };

  // marble: fluorescent paint folding through itself (Blacklight's), drawn by the GPU: Marble.metal's
  // shader in WebGL, number for number. Its light adds to what's below, so the sky shows between the bands;
  // moving, it flows, `speed` a second, its clock starting at 20 seconds (the still frame is the page's first).
  const MARBLE_FS = `#version 300 es
precision highp float;
uniform vec4 F, S, D, K, P;   // frame (w, h, time, calm); shape (scale, warp, sharp, cut); fold (x, y, swirl, glow); specks; sparks
uniform vec2 E;               // the seed's offset
uniform vec4 B[12];
uniform int N;
out vec4 o;
float ss(float a, float b, float x) { float t = clamp((x - a) / (b - a), 0.0, 1.0); return t * t * (3.0 - 2.0 * t); }
float h(vec2 p) { p -= 1024.0 * floor((p + 512.0) / 1024.0); p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float n(vec2 p) { vec2 i = floor(p), f = fract(p); vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(mix(h(i), h(i + vec2(1, 0)), u.x), mix(h(i + vec2(0, 1)), h(i + vec2(1, 1)), u.x), u.y); }
float fbm(vec2 p) { float v = 0.0, a = 0.5; mat2 m = mat2(1.6, 1.2, -1.2, 1.6);
  for (int i = 0; i < 5; i++) { v += a * n(p); p = m * p; a *= 0.5; } return v; }
vec3 pal(float x, float sharp) { x = fract(x) * float(N); int i = min(int(floor(x)), N - 1); int j = (i + 1) % N; float f = x - float(i);
  return mix(B[i].rgb * B[i].a, B[j].rgb * B[j].a, ss(sharp, 1.0, f)); }
float specks(vec2 p, float scale, float size, float rate) { vec2 g = p * scale; vec2 i = floor(g); vec2 f = g - i;
  vec2 c = 0.2 + 0.6 * vec2(h(i), h(i + 7.1)); float d = length(f - c); float on = step(rate, h(i + 3.7));
  return on * (ss(size, size * 0.55, d) + 0.18 * ss(min(size * 1.6, 0.19), 0.0, d)); }
void main() {
  float t = F.z, calm = F.w, scale = S.x, warp = S.y, sharp = min(S.z, 0.999), cut = S.w;
  vec2 uv = vec2(gl_FragCoord.x, F.y - gl_FragCoord.y) / F.xy;
  float k = F.x / F.y;
  vec2 p = vec2(uv.x * k, uv.y) * scale;
  vec2 c = vec2(D.x * k, D.y) * scale, d = p - c;
  float a = D.z * exp(-length(d) * 0.7) + t * 0.15;
  p = c + vec2(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a)) + E;
  vec2 q = vec2(fbm(p + vec2(0.0, t)), fbm(p + vec2(5.2, 1.3 - t)));
  vec2 r = vec2(fbm(p + warp * q + vec2(1.7 + 0.8 * t, 9.2 + 0.8 * t)), fbm(p + warp * q + vec2(8.3 - 0.6 * t, 2.8 - 0.6 * t)));
  float f = fbm(p + warp * r);
  vec3 hue = pal(f * 3.0 + r.x * 1.2, sharp);
  float paint = ss(cut, cut + 0.06, f + 0.16 * (r.x - 0.5));
  float core = ss(cut + 0.12, cut + 0.30, f);
  vec3 col = hue * paint * (0.75 + D.w * core) + hue * (core * 0.5) * (core * 0.5) * (D.w / 0.9);
  col += hue * ss(cut - 0.06, cut + 0.02, f) * (1.0 - paint) * 0.25;
  col += K.rgb * K.a * specks(p + r * 0.4, 7.0, 0.055, 0.74) * ss(cut - 0.10, cut + 0.05, f) * 1.4;
  col += P.rgb * P.a * specks(p + q, 12.0, 0.05, 0.9) * paint * 1.6;
  col *= 1.0 - calm * (0.94 - 0.94 * ss(0.34, 0.80, uv.y));
  o = vec4(1.0 - exp(-col * 1.6), 1.0);
}`;
  let marbleGL = null;                  // one WebGL canvas, kept and reused, so a frame makes none
  function marbleCanvas(w, h) {
    if (!marbleGL) {
      const can = typeof OffscreenCanvas !== "undefined" ? new OffscreenCanvas(w, h) : Object.assign(document.createElement("canvas"), { width: w, height: h });
      const gl = can.getContext("webgl2", { antialias: false, premultipliedAlpha: false, preserveDrawingBuffer: true });
      if (!gl) return null;
      const shader = (type, text) => { const o = gl.createShader(type); gl.shaderSource(o, text); gl.compileShader(o); return o; };
      const prog = gl.createProgram();
      gl.attachShader(prog, shader(gl.VERTEX_SHADER, "#version 300 es\nin vec2 a; void main() { gl_Position = vec4(a, 0.0, 1.0); }"));
      gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, MARBLE_FS));
      gl.linkProgram(prog);
      if (gl.getProgramParameter(prog, gl.LINK_STATUS) === false) throw new Error(`marble: ${gl.getProgramInfoLog(prog)}`);
      gl.useProgram(prog);
      gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
      const at = gl.getAttribLocation(prog, "a");
      gl.enableVertexAttribArray(at);
      gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
      const u = {};
      for (const name of ["F", "S", "D", "K", "P", "E", "B", "N"]) u[name] = gl.getUniformLocation(prog, name);
      marbleGL = { can, gl, u };
    }
    if (marbleGL.can.width !== w || marbleGL.can.height !== h) { marbleGL.can.width = w; marbleGL.can.height = h; }
    return marbleGL;
  }
  KINDS.marble = {
    moves: (L) => L.num("speed", 0.06) !== 0,
    draw(ctx, w, h, L, t) {
      const bands = L.colors("colors").slice(0, 12);
      if (bands.length < 2 || w <= 0 || h <= 0) return;
      // soft: at half the canvas's resolution, scaled up, as the apps draw it (ThemeScene)
      const scale = ctx.getTransform().a || 1, pw = Math.max(1, Math.round(w * scale / 2)), ph = Math.max(1, Math.round(h * scale / 2));
      const m = marbleCanvas(pw, ph);
      if (!m) return;
      const { gl, u } = m, seed = L.int("seed", 0);
      const dots = (k) => (L.has(k) ? L.color(k) : [0, 0, 0, 0]);
      gl.viewport(0, 0, pw, ph);
      gl.uniform4f(u.F, pw, ph, (t + 20) * L.num("speed", 0.06), L.num("calm", 0));
      gl.uniform4f(u.S, L.num("scale", 1.7), L.num("warp", 4), L.num("sharp", 0.82), 0.75 - 0.5 * L.num("cover", 0.5));
      gl.uniform4f(u.D, L.num("x", 0.62), L.num("y", 1.15), L.num("swirl", 1.1), L.num("glow", 0.9));
      gl.uniform4f(u.K, ...dots("specks"));
      gl.uniform4f(u.P, ...dots("sparks"));
      gl.uniform2f(u.E, fract(seed * 0.618034) * 64, fract(seed * 0.414214) * 64);
      const b = new Float32Array(48);
      bands.forEach((c, i) => b.set(c, i * 4));
      gl.uniform4fv(u.B, b);
      gl.uniform1i(u.N, bands.length);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.globalCompositeOperation = "lighter";
      ctx.drawImage(m.can, 0, 0, Math.round(w * scale), Math.round(h * scale));
      ctx.restore();
    },
  };

  // ---- a scene -------------------------------------------------------------------------------------

  function draw(ctx, w, h, theme, t = 0) {
    if (!schema) throw new Error("PointmanScene.useSchema(themes/schema.toml) first: a draw holds every number to its bounds");
    const scene = theme.scene;
    const scheme = theme.theme?.scheme ?? "dark";
    if (!scene) return;
    const sky = scene.sky.map((c) => color(c, scheme));
    const g = ctx.createLinearGradient(0, 0, 0, h);
    sky.forEach((c, i) => g.addColorStop(i / (sky.length - 1), css(c)));
    ctx.save();
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);
    ctx.restore();
    for (const layer of scene.layer ?? []) {
      const kind = KINDS[layer.kind];
      if (!kind) throw new Error(`no layer kind "${layer.kind}"`);
      ctx.save();
      kind.draw(ctx, w, h, reader(layer, scheme), t);
      ctx.restore();
    }
  }

  function moves(theme) {
    const scheme = theme.theme?.scheme ?? "dark";
    return (theme.scene?.layer ?? []).some((l) => KINDS[l.kind]?.moves(reader(l, scheme)));
  }

  root.PointmanScene = { draw, moves, check, useSchema, kinds: Object.keys(KINDS), color, Seeded };
  if (typeof module !== "undefined") module.exports = root.PointmanScene;
})(typeof window !== "undefined" ? window : globalThis);
