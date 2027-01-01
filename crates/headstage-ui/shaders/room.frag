uniform sampler2D u_holes;
uniform sampler2D u_light;
uniform sampler2D u_desk;
uniform sampler2D u_hall;
uniform vec4 u_treat;       // hole strength, ceiling fabric, how many times to double the holes, unused
uniform vec4 u_day;         // daylight colour, share
uniform vec4 u_desk_grade;  // colour factor, power
uniform vec4 u_hall_grade;
uniform vec4 u_spot[2];     // under each speaker: x, z, reach, darkness
uniform vec4 u_rail[2];     // rail holding a speaker over the console: from x, z to x, z
const vec2 PIXELS = vec2(1440.0, 456.0);
// Numbers match mat.rs.
const int WOOD = 0, PERF = 1, BAND = 2, BAND_PERF = 3, JOINT = 4, CEIL = 5, CEIL_PERF = 6, TIMBER = 7,
          LINING = 8, SLOT = 9, HALL = 10, FLOOR = 11, STEEL = 12, DESK = 13, DESK_BODY = 14;

// Light on a panel, measured once from the target picture. Fades out behind the listener.
vec3 wall_light() {
    vec3 s = texture(u_light, v_luv).rgb;
    float past = max(v_luv.x - 1.0, 0.0);
    vec3 evening = 2.0 * s * s + vec3(0.17, 0.145, 0.12) * smoothstep(0.0, 0.5, past);
    return mix(evening, u_day.rgb * (0.80 + 0.20 * s.g), u_day.a) * exp2(-0.8 * past);
}
float under_speakers(vec2 p) {
    float d = 1.0;
    for (int i = 0; i < 2; i++) {
        vec2 q = (p - u_spot[i].xy) / u_spot[i].z;
        d *= 1.0 - u_spot[i].w * exp(-2.5 * dot(q, q));
    }
    return d;
}
// Tray and rail lie close over the console, so their shadow has a clear edge.
float under_rails(vec2 p) {
    float d = 1.0;
    for (int i = 0; i < 2; i++) {
        vec2 a = u_rail[i].xy, r = u_rail[i].zw - a, q = p - a;
        q -= r * clamp(dot(q, r) / max(dot(r, r), 1e-6), 0.0, 1.0);
        d *= 1.0 - 0.55 * smoothstep(0.070, 0.015, length(q));
    }
    return d;
}
// Far-off panels get holes of twice the size, or four times, so there is still something to see.
// The size only depends on the camera, so it is the same all over the picture.
float holes(vec2 uv) {
    float n = floor(u_treat.z), s = exp2(-n);
    float a = texture(u_holes, uv * s).r, t = smoothstep(0.30, 0.70, u_treat.z - n);
    return t > 0.0 ? mix(a, texture(u_holes, uv * s * 0.5).r, t) : a;
}
void main() {
    vec4 base = u_base[v_mat];
    vec3 c = base.rgb;
    if (v_mat <= CEIL_PERF) {
        bool perf = v_mat == PERF || v_mat == BAND_PERF || v_mat == CEIL_PERF;
        vec2 metres = perf ? v_uv * 0.16 + v_ao.y * vec2(5.0, 9.0) : v_uv;
        if (base.a > 0.0) c *= grain(metres.yx * vec2(1.0, 0.7) + v_ao.y, base.a);
        // Drilled veneer is a little blotchy, over a hand's width.
        if (perf && base.a > 0.0) {
            vec2 q = metres * 1.7 + v_ao.y;
            float g = textureLod(u_wood, q, 3.0).g * textureLod(u_wood, q.yx * 0.8 + 0.37, 3.0).g;
            c *= clamp(1.0 + 1.1 * (2.0 * g - 1.0) * (1.0 - 0.5 * u_day.a), 0.75, 1.25);
        }
        if (v_mat >= CEIL) c = mix(c, vec3(0.050, 0.036, 0.025) * (1.0 + 2.5 * u_day.a), u_treat.y);
        if (perf) c *= mix(1.0, holes(v_uv), u_treat.x);
        c *= wall_light();
    } else if (v_mat == DESK) {
        // The console's face as photographed from this very spot. Outer sections repeat the last
        // whole one in the photo.
        vec2 t = vec2(v_pos.x, 1.2 - v_pos.y) / v_pos.z;
        vec2 gx = dFdx(t) * 969.0 / PIXELS, gy = dFdy(t) * 969.0 / PIXELS;
        float n = max(floor((abs(v_pos.x) - 0.143) / 0.332), 0.0);
        t.x -= n * 0.332 * sign(v_pos.x) / v_pos.z;
        // The leather armrest carries on from the edge of the photo, back and forth over a short
        // piece of it, with a seam where a section starts.
        float s = abs(v_pos.x) - 0.143 - 0.332 * n, seam = 1.0;
        bool leather = n > 0.0 && t.y > 0.458;
        if (leather) {
            t.x = sign(v_pos.x) * (0.466 - 0.083 * abs(2.0 * fract(s * 6.024 + 0.5) - 1.0)) / v_pos.z;
            seam = 0.86 - 0.05 * n;
            seam *= 1.0 - 0.7 * smoothstep(0.005, 0.001, min(s, 0.332 - s));
        }
        c = textureGrad(u_desk, (vec2(720.0, -187.0) + 969.0 * t) / PIXELS, gx, gy).rgb;
        // The photo gets darker towards its sides; the repeats carry on from there.
        c *= (leather ? seam : n > 0.0 ? 0.78 - 0.10 * n : 1.0) * (1.0 - 0.97 * smoothstep(0.6265, 0.6285, t.y));
        c = pow(c, vec3(u_desk_grade.a)) * u_desk_grade.rgb;
        c *= under_speakers(v_pos.xz) * under_rails(v_pos.xz);
    } else if (v_mat == HALL) {
        vec2 t = v_uv / v_luv.x;
        vec2 px = vec2(352.0 + 969.0 * t.x, 137.0 + 969.0 * t.y) / vec2(704.0, 312.0);
        vec2 o = max(abs(px - 0.5) - 0.5, 0.0);
        c = texture(u_hall, px).rgb;
        c = pow(c, vec3(u_hall_grade.a)) * u_hall_grade.rgb * exp(-3.0 * (o.x + o.y));
    } else if (v_mat == SLOT) {
        c *= 0.6 + 1.2 * v_luv.y * v_luv.y;
    } else {
        vec3 n = normalize(v_nrm);
        if (base.a > 0.0) c *= grain((v_mat == DESK_BODY ? 2.0 : 1.0) * v_uv + v_ao.y, base.a);
        if (v_mat == FLOOR) {
            c *= under_speakers(v_pos.xz) * exp2(-0.35 * abs(v_pos.z - 1.6));
        } else {
            c *= 0.30 + 0.45 * max(-n.z, 0.0) + 0.55 * max(n.y, 0.0) + 0.30 * abs(n.x);
        }
        // Deep in the shade of the armrest.
        if (v_mat == DESK_BODY) c *= 0.05 + 0.40 * smoothstep(0.74, 0.35, v_pos.y) * smoothstep(-0.3, 0.45, v_pos.y);
        c *= v_ao.x;
        // Black steel shows by the light its edges catch.
        if (v_mat == STEEL) c += v_ao.x * vec3(0.17, 0.16, 0.15) * pow(max(dot(vec2(n.y, length(n.xz)), vec2(0.7071)), 0.0), 60.0);
    }
    put(c);
}
