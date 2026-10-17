#include <metal_stdlib>
#include <SwiftUI/SwiftUI_Metal.h>
using namespace metal;

// The `marble` scene layer (SceneKindsMore.swift): fluorescent paint folding through itself, the Blacklight
// direction James picked (#youtube "ideas" 3621 [12493]). The theme gallery's scene.js runs the same in
// WebGL, number for number, so keep the two in step.

namespace paint {

float ss(float a, float b, float x) {
    float t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// a hash of a point, 0 to 1; the lattice wraps every 1024 cells, which nothing reaches in the first
// minutes, so the hash stays as fine an hour or a day on as it starts
float h(float2 p) {
    p -= 1024.0 * floor((p + 512.0) / 1024.0);
    p = fract(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float n(float2 p) {
    float2 i = floor(p), f = fract(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return mix(mix(h(i), h(i + float2(1, 0)), u.x), mix(h(i + float2(0, 1)), h(i + float2(1, 1)), u.x), u.y);
}

float fbm(float2 p) {
    float v = 0.0, a = 0.5;
    float2x2 m = float2x2(float2(1.6, 1.2), float2(-1.2, 1.6));
    for (int i = 0; i < 5; i++) {
        v += a * n(p);
        p = m * p;
        a *= 0.5;
    }
    return v;
}

// along the bands at x (they repeat every 1), each turning into the next over the last 1 - sharp of it;
// a band's alpha dims its light
float3 pal(float x, float sharp, device const float *bands, int count) {
    x = fract(x) * float(count);
    int i = min(int(floor(x)), count - 1);
    int j = (i + 1) % count;
    float f = x - float(i);
    float3 a = float3(bands[i * 4], bands[i * 4 + 1], bands[i * 4 + 2]) * bands[i * 4 + 3];
    float3 b = float3(bands[j * 4], bands[j * 4 + 1], bands[j * 4 + 2]) * bands[j * 4 + 3];
    return mix(a, b, ss(sharp, 1.0, f));
}

// specks: one point in some cells, with a soft halo
float specks(float2 p, float scale, float size, float rate) {
    float2 g = p * scale;
    float2 i = floor(g);
    float2 f = g - i;
    float2 o = 0.2 + 0.6 * float2(h(i), h(i + 7.1));
    float d = length(f - o);
    float on = step(rate, h(i + 3.7));
    return on * (ss(size, size * 0.55, d) + 0.18 * ss(min(size * 1.6, 0.19), 0.0, d));
}

}

/// A fill: `frame` is the scene's width and height, the time (seconds × speed) and calm; `shape` is scale,
/// warp, sharp and the paint's threshold (0.75 − 0.5 × cover); `fold` its centre (x, y), swirl and glow;
/// `seed` the noise's offset; `speckle` and `sparks` their colours (alpha 0: none); `bands` the colours'
/// red, green, blue and alpha, four floats each.
[[ stitchable ]] half4 marble(float2 position, float4 frame, float4 shape, float4 fold, float2 seed,
                              float4 speckle, float4 sparks, device const float *bands, int floats) {
    using namespace paint;
    int count = floats / 4;
    if (count < 1) return half4(0);
    float t = frame.z, calm = frame.w;
    float scale = shape.x, warp = shape.y, sharp = min(shape.z, 0.999), cut = shape.w;
    float2 uv = position / frame.xy;
    float k = frame.x / frame.y;
    float2 p = float2(uv.x * k, uv.y) * scale;
    // a slow fold round a point
    float2 c = float2(fold.x * k, fold.y) * scale, d = p - c;
    float a = fold.z * exp(-length(d) * 0.7) + t * 0.15;
    p = c + float2(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a)) + seed;
    float2 q = float2(fbm(p + float2(0.0, t)), fbm(p + float2(5.2, 1.3 - t)));
    float2 r = float2(fbm(p + warp * q + float2(1.7 + 0.8 * t, 9.2 + 0.8 * t)),
                      fbm(p + warp * q + float2(8.3 - 0.6 * t, 2.8 - 0.6 * t)));
    float f = fbm(p + warp * r);
    float3 hue = pal(f * 3.0 + r.x * 1.2, sharp, bands, count);
    float paint = ss(cut, cut + 0.06, f + 0.16 * (r.x - 0.5));
    float core = ss(cut + 0.12, cut + 0.30, f);
    float glow = fold.w;
    float3 col = hue * paint * (0.75 + glow * core) + hue * (core * 0.5) * (core * 0.5) * (glow / 0.9);
    col += hue * ss(cut - 0.06, cut + 0.02, f) * (1.0 - paint) * 0.25;
    col += speckle.rgb * speckle.a * specks(p + r * 0.4, 7.0, 0.055, 0.74) * ss(cut - 0.10, cut + 0.05, f) * 1.4;
    col += sparks.rgb * sparks.a * specks(p + q, 12.0, 0.05, 0.9) * paint * 1.6;
    // the top stays dark, where Today's numbers sit
    col *= 1.0 - calm * (0.94 - 0.94 * ss(0.34, 0.80, uv.y));
    return half4(half3(1.0 - exp(-col * 1.6)), 1.0h);
}
