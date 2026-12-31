#version 100

//_DEFINES_

// The blurred picture as glass: a little more colour, and a fine grain so
// that wide gradients show no steps.

precision highp float;

uniform sampler2D tex;
uniform float alpha;
uniform float saturation;
uniform float grain;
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
    vec3 color = texture2D(tex, v_coords).rgb;
    float grey = dot(color, vec3(0.2126, 0.7152, 0.0722));
    color = mix(vec3(grey), color, saturation);
    color += (speckle(gl_FragCoord.xy) - 0.5) * grain;
    gl_FragColor = vec4(clamp(color, 0.0, 1.0), 1.0) * inside(gl_FragCoord.xy, area, corner);
}
