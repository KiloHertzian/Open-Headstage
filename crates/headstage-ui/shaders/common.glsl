#version 150 core
in vec3 v_pos;
in vec3 v_nrm;
in vec2 v_uv;
in vec2 v_luv;
in vec2 v_ao;
flat in int v_mat;
uniform vec4 u_base[32];    // colour, wood grain strength
uniform sampler2D u_wood;
out vec4 o_color;
// Grain is stored as a square root around an average of 1; one repeat covers 0.6 m.
vec3 grain(vec2 uv, float strength) {
    vec3 g = texture(u_wood, uv * 1.6667).rgb;
    return mix(vec3(1.0), 2.0 * g * g, strength);
}
// The picture is stored ready for the screen, which is cheaper than keeping it linear.
void put(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    o_color = vec4(mix(c * 12.92, 1.055 * pow(c, vec3(0.41667)) - 0.055, step(0.0031308, c)), 1.0);
}
