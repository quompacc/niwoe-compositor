// A soft shadow round a window: black, fading from inside its edge to
// `blur` outside of it, as the shell draws it under its cards. The grain breaks
// up the few steps a dark ground has left, which would show as rings.

precision highp float;

uniform vec2 size;
uniform float alpha;
// The middle of what casts it, and from there to its edges, in pixels.
uniform vec2 middle;
uniform vec2 reach;
uniform float blur;
uniform float grain;
// The window itself, which shows none of it, and its corners.
uniform vec4 area;
uniform float corner;
varying vec2 v_coords;

//_ROUND_

float speckle(vec2 at) {
    vec3 p = fract(vec3(at.xyx) * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

void main() {
    vec2 past = abs(v_coords * size - middle) - reach + corner;
    float far = min(max(past.x, past.y), 0.0) + length(max(past, 0.0)) - corner;
    float dark = (1.0 - smoothstep(-blur, blur, far)) * alpha;
    dark += (speckle(gl_FragCoord.xy) - 0.5) * min(grain, 2.0 * dark);
    dark *= 1.0 - inside(v_coords * size, area, corner);
    gl_FragColor = vec4(0.0, 0.0, 0.0, dark);
}
