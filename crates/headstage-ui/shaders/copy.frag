#version 150 core
in vec2 v_uv;
uniform sampler2D u_src;
uniform vec3 u_mode;    // weight, dither strength, 1 when the window converts to sRGB itself
out vec4 o_color;
void main() {
    vec3 c = texture(u_src, v_uv).rgb;
    // A fixed fine pattern hides steps in the dark gradients. It does not move between pictures.
    float d = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715)))) - 0.5;
    c += d * u_mode.y;
    if (u_mode.z > 0.5) c = mix(c / 12.92, pow((max(c, 0.0) + 0.055) / 1.055, vec3(2.4)), step(0.04045, c));
    o_color = vec4(c, u_mode.x);
}
