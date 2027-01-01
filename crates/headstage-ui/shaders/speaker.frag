uniform vec3 u_key;
uniform vec3 u_fill;
uniform float u_far;        // distance to the listener
uniform float u_inner;      // which way the middle of the room lies: 1 right, -1 left
// Numbers match mat.rs.
const int SLAB = 16, WALNUT = 17, GAP = 18, FLANGE = 19, ROLL = 20, CONE = 21, CAP = 22, GUIDE = 23, DOME = 24, RIM = 25;
void main() {
    vec4 base = u_base[v_mat];
    vec3 c = base.rgb;
    vec3 n = normalize(v_nrm);
    vec3 view = normalize(vec3(0.0, 0.0, u_far) - v_pos);
    // One wide soft lamp above and in front; the console below sends some light back up.
    const vec3 L = vec3(0.0, 0.83, 0.56);
    float open = v_ao.x;
    bool sunken = v_mat == CONE || v_mat == GUIDE || v_mat == FLANGE;
    float lamp = dot(n, L);
    // The lamp grazes the front, so a sunken cone is bright below and dark under its top edge.
    float key = sunken ? 3.1 * pow(max(lamp * 0.95 + 0.03, 0.0), 3.4) : max(lamp * 0.85 + 0.15, 0.0) * mix(1.0, open, 0.6);
    if (sunken) {
        // The light gathers at the foot of the cone and fades towards the cap and the edge.
        float foot = max(n.y, 0.0) / max(length(n.xy), 1e-3), r = v_uv.y;
        key *= 0.62 + 0.68 * foot * foot * foot * foot;
        if (v_mat == CONE) key *= 1.0 - 0.65 * smoothstep(0.029, 0.0157, r) - 0.25 * smoothstep(0.036, 0.046, r);
        if (v_mat == GUIDE) key *= 1.0 - 0.45 * smoothstep(0.022, 0.012, r);
    }
    float fill = (0.62 + 0.38 * n.z - (sunken ? -0.6 : 0.25) * n.y) * open * (v_mat == FLANGE ? 0.45 : sunken ? 0.18 : 1.0);
    if (base.a > 0.0) c *= grain(v_uv, base.a);
    vec3 col = c * (u_key * key + u_fill * fill);
    // Sheen: strength and tightness per part.
    vec2 s = v_mat == CAP || v_mat == DOME ? vec2(0.200, 40.0)
           : v_mat == CONE || v_mat == GUIDE ? vec2(0.040, 9.0)
           : v_mat == RIM ? vec2(0.150, 6.0)
           : v_mat == FLANGE ? vec2(0.045, 12.0)
           : v_mat == ROLL ? vec2(0.030, 24.0)
           : v_mat == WALNUT ? vec2(0.016, 20.0)
           : v_mat == GAP ? vec2(0.0, 1.0) : vec2(0.012, 10.0);
    vec3 h = normalize(L + view);
    col += u_key * s.x * pow(max(dot(n, h), 0.0), s.y) * open;
    // The half nearer the wall gets less light than the half nearer the middle of the room.
    if (v_mat == WALNUT) col *= 0.72 + 0.46 * smoothstep(-0.13, 0.13, v_pos.x * u_inner);
    if (v_mat == SLAB) col *= (1.0 + 2.2 * v_pos.y) * (1.0 + 2.6 * u_inner * v_pos.x);
    put(col);
}
