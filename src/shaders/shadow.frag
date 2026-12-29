// A soft shadow round a window: black, fading from inside its edge to
// `blur` outside of it, as the shell draws it under its cards.

precision highp float;

uniform vec2 size;
uniform float alpha;
// The middle of what casts it, and from there to its edges, in pixels.
uniform vec2 middle;
uniform vec2 reach;
uniform float blur;
varying vec2 v_coords;

void main() {
    vec2 past = abs(v_coords * size - middle) - reach;
    float far = min(max(past.x, past.y), 0.0) + length(max(past, 0.0));
    gl_FragColor = vec4(0.0, 0.0, 0.0, (1.0 - smoothstep(-blur, blur, far)) * alpha);
}
