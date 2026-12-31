// How much of a pixel lies in `area` (left, top, right, bottom) with corners
// of this radius: 0 outside, 1 inside, between them on the edge.
float inside(vec2 at, vec4 area, float corner) {
    vec2 past = abs(at - (area.xy + area.zw) * 0.5) - (area.zw - area.xy) * 0.5 + corner;
    float far = min(max(past.x, past.y), 0.0) + length(max(past, 0.0)) - corner;
    return clamp(0.5 - far, 0.0, 1.0);
}
