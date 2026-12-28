#version 100

//_DEFINES_

// One step of the "dual Kawase" blur: each step down halves the picture and
// each step up doubles it again, mixing a few neighbours every time.

precision highp float;

uniform sampler2D tex;
uniform float alpha;
// How far the neighbours are away.
uniform vec2 reach;
// 1 on the way up.
uniform float up;
varying vec2 v_coords;

vec4 at(float x, float y) {
    return texture2D(tex, v_coords + reach * vec2(x, y));
}

void main() {
    vec4 corners = at(-1.0, -1.0) + at(1.0, -1.0) + at(-1.0, 1.0) + at(1.0, 1.0);
    if (up > 0.5) {
        vec4 sides = at(-2.0, 0.0) + at(2.0, 0.0) + at(0.0, -2.0) + at(0.0, 2.0);
        gl_FragColor = (corners * 2.0 + sides) / 12.0;
    } else {
        gl_FragColor = (at(0.0, 0.0) * 4.0 + corners) / 8.0;
    }
}
