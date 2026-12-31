#version 100

//_DEFINES_

// What a program drew, cut to the round corners of its window.

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif
uniform float alpha;
uniform vec4 area;
uniform float corner;
varying vec2 v_coords;

//_ROUND_

void main() {
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0);
#endif
    gl_FragColor = color * alpha * inside(gl_FragCoord.xy, area, corner);
}
