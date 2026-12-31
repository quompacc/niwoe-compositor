// The line round a window with round corners.

precision highp float;

uniform vec2 size;
uniform float alpha;
uniform vec4 color;
uniform float wide;
// The radius of its outer edge.
uniform float corner;
varying vec2 v_coords;

//_ROUND_

void main() {
    vec2 at = v_coords * size;
    float outer = inside(at, vec4(0.0, 0.0, size), corner);
    float inner = inside(at, vec4(vec2(wide), size - wide), corner - wide);
    gl_FragColor = color * alpha * max(outer - inner, 0.0);
}
