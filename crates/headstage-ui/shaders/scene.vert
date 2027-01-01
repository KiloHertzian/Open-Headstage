#version 150 core
in vec3 a_pos;
in vec3 a_nrm;
in vec2 a_uv;
in vec2 a_luv;
in vec4 a_tag;
uniform vec3 u_xf[4];   // place, then the right, up and front axes; right is squeezed (see README)
uniform vec4 u_view;    // half width, half height, vertical shift, curvature
uniform vec2 u_jitter;  // sub-pixel offset in clip units
const vec3 EYE = vec3(0.0, 1.2, 0.0);
out vec3 v_pos;
out vec3 v_nrm;
out vec2 v_uv;
out vec2 v_luv;
out vec2 v_ao;
flat out int v_mat;
void main() {
    vec3 p = u_xf[0] + u_xf[1] * a_pos.x + u_xf[2] * a_pos.y + u_xf[3] * a_pos.z;
    // Monitors are lit in their own axes, so they need nothing turned; the room is not turned at all.
    v_pos = a_pos;
    v_nrm = a_nrm;
    v_uv = a_uv;
    v_luv = a_luv;
    v_ao = a_tag.yz;
    v_mat = int(a_tag.x * 255.0 + 0.5);
    // Every direction from the eye is exact. With curvature 0 this is an ordinary camera; as
    // the speakers move out it bends into a wide view that keeps upright lines upright.
    vec3 e = p - EYE;
    float k = u_view.w;
    float w = (k * length(e.xz) + e.z) / (k + 1.0);
    float n0 = 0.08, f0 = FAR_LIMIT;
    gl_Position = vec4(e.x / u_view.x + u_jitter.x * w, (e.y + u_view.z * w) / u_view.y + u_jitter.y * w,
                       (w * (f0 + n0) - 2.0 * f0 * n0) / (f0 - n0), w);
}
