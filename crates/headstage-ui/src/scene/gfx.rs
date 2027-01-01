//! Thin helpers over glow: programs with cached uniform names, textures, vertex buffers.

use crate::scene::mesh::{Mesh, Vertex};
use glow::HasContext;
use std::cell::RefCell;
use std::collections::HashMap;

pub struct Program {
    pub raw: glow::Program,
    names: RefCell<HashMap<&'static str, Option<glow::UniformLocation>>>,
}

impl Program {
    pub unsafe fn new(
        gl: &glow::Context,
        label: &str,
        vs: &str,
        fs: &str,
    ) -> Result<Program, String> {
        let raw = gl.create_program()?;
        let mut parts = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let sh = gl.create_shader(kind)?;
            gl.shader_source(sh, src);
            gl.compile_shader(sh);
            if !gl.get_shader_compile_status(sh) {
                return Err(format!("{label}: {}", gl.get_shader_info_log(sh)));
            }
            gl.attach_shader(raw, sh);
            parts.push(sh);
        }
        for (i, n) in ["a_pos", "a_nrm", "a_uv", "a_luv", "a_tag"]
            .iter()
            .enumerate()
        {
            gl.bind_attrib_location(raw, i as u32, n);
        }
        gl.link_program(raw);
        for sh in parts {
            gl.detach_shader(raw, sh);
            gl.delete_shader(sh);
        }
        if !gl.get_program_link_status(raw) {
            return Err(format!("{label}: {}", gl.get_program_info_log(raw)));
        }
        Ok(Program {
            raw,
            names: RefCell::new(HashMap::new()),
        })
    }

    fn loc(&self, gl: &glow::Context, n: &'static str) -> Option<glow::UniformLocation> {
        *self
            .names
            .borrow_mut()
            .entry(n)
            .or_insert_with(|| unsafe { gl.get_uniform_location(self.raw, n) })
    }
    pub unsafe fn f1(&self, gl: &glow::Context, n: &'static str, v: f32) {
        gl.uniform_1_f32(self.loc(gl, n).as_ref(), v);
    }
    pub unsafe fn i1(&self, gl: &glow::Context, n: &'static str, v: i32) {
        gl.uniform_1_i32(self.loc(gl, n).as_ref(), v);
    }
    pub unsafe fn f2(&self, gl: &glow::Context, n: &'static str, v: [f32; 2]) {
        gl.uniform_2_f32(self.loc(gl, n).as_ref(), v[0], v[1]);
    }
    pub unsafe fn f3(&self, gl: &glow::Context, n: &'static str, v: [f32; 3]) {
        gl.uniform_3_f32(self.loc(gl, n).as_ref(), v[0], v[1], v[2]);
    }
    pub unsafe fn f4(&self, gl: &glow::Context, n: &'static str, v: [f32; 4]) {
        gl.uniform_4_f32(self.loc(gl, n).as_ref(), v[0], v[1], v[2], v[3]);
    }
    pub unsafe fn f3v(&self, gl: &glow::Context, n: &'static str, v: &[f32]) {
        gl.uniform_3_f32_slice(self.loc(gl, n).as_ref(), v);
    }
    pub unsafe fn f4v(&self, gl: &glow::Context, n: &'static str, v: &[f32]) {
        gl.uniform_4_f32_slice(self.loc(gl, n).as_ref(), v);
    }
}

pub struct TexSpec {
    pub format: u32,
    pub size: [i32; 2],
    pub mips: bool,
    /// GL wrap mode.
    pub wrap: u32,
}

/// A plain texture, empty or filled with `data` (tightly packed 8-bit values).
pub unsafe fn texture(
    gl: &glow::Context,
    s: &TexSpec,
    data: Option<&[u8]>,
) -> Result<glow::Texture, String> {
    let t = gl.create_texture()?;
    let target = glow::TEXTURE_2D;
    gl.bind_texture(target, Some(t));
    let (fmt, ty) = match s.format {
        glow::SRGB8_ALPHA8 | glow::RGBA8 => (glow::RGBA, glow::UNSIGNED_BYTE),
        glow::RGB8 => (glow::RGB, glow::UNSIGNED_BYTE),
        glow::R8 => (glow::RED, glow::UNSIGNED_BYTE),
        glow::RGB10_A2 => (glow::RGBA, glow::UNSIGNED_INT_2_10_10_10_REV),
        _ => (glow::RGBA, glow::HALF_FLOAT),
    };
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
        target,
        0,
        s.format as i32,
        s.size[0],
        s.size[1],
        0,
        fmt,
        ty,
        glow::PixelUnpackData::Slice(data),
    );
    let min = if s.mips {
        glow::LINEAR_MIPMAP_LINEAR
    } else {
        glow::LINEAR
    };
    gl.tex_parameter_i32(target, glow::TEXTURE_MIN_FILTER, min as i32);
    gl.tex_parameter_i32(target, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
    gl.tex_parameter_i32(target, glow::TEXTURE_WRAP_S, s.wrap as i32);
    gl.tex_parameter_i32(target, glow::TEXTURE_WRAP_T, s.wrap as i32);
    if s.mips {
        gl.generate_mipmap(target);
        let ext = gl.supported_extensions();
        if ext.contains("GL_EXT_texture_filter_anisotropic")
            || ext.contains("GL_ARB_texture_filter_anisotropic")
        {
            gl.tex_parameter_f32(target, glow::TEXTURE_MAX_ANISOTROPY_EXT, 4.0);
        }
    } else {
        gl.tex_parameter_i32(target, glow::TEXTURE_MAX_LEVEL, 0);
    }
    Ok(t)
}

pub struct Buffers {
    pub vao: glow::VertexArray,
    vbo: glow::Buffer,
    ibo: glow::Buffer,
    pub count: i32,
}

impl Buffers {
    pub unsafe fn new(gl: &glow::Context) -> Result<Buffers, String> {
        let b = Buffers {
            vao: gl.create_vertex_array()?,
            vbo: gl.create_buffer()?,
            ibo: gl.create_buffer()?,
            count: 0,
        };
        gl.bind_vertex_array(Some(b.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(b.vbo));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(b.ibo));
        let stride = std::mem::size_of::<Vertex>() as i32;
        for (i, (n, ty, off)) in [
            (3, glow::FLOAT, 0),
            (3, glow::FLOAT, 12),
            (2, glow::FLOAT, 24),
            (2, glow::FLOAT, 32),
            (4, glow::UNSIGNED_BYTE, 40),
        ]
        .into_iter()
        .enumerate()
        {
            gl.enable_vertex_attrib_array(i as u32);
            gl.vertex_attrib_pointer_f32(i as u32, n, ty, ty == glow::UNSIGNED_BYTE, stride, off);
        }
        gl.bind_vertex_array(None);
        Ok(b)
    }

    pub unsafe fn upload(&mut self, gl: &glow::Context, m: &Mesh, usage: u32) {
        // Vertex is repr(C) with no padding, so viewing it as bytes is sound.
        let v = std::slice::from_raw_parts(
            m.verts.as_ptr() as *const u8,
            std::mem::size_of_val(&m.verts[..]),
        );
        let i = std::slice::from_raw_parts(
            m.idx.as_ptr() as *const u8,
            std::mem::size_of_val(&m.idx[..]),
        );
        gl.bind_vertex_array(Some(self.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, v, usage);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.ibo));
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, i, usage);
        self.count = m.idx.len() as i32;
    }

    pub unsafe fn delete(&self, gl: &glow::Context) {
        gl.delete_vertex_array(self.vao);
        gl.delete_buffer(self.vbo);
        gl.delete_buffer(self.ibo);
    }
}

/// The parts of GL state this crate changes, put back exactly as they were found.
pub struct Saved {
    pub target: Option<glow::Framebuffer>,
    read: Option<glow::Framebuffer>,
    viewport: [i32; 4],
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    array_buffer: Option<glow::Buffer>,
    unpack_buffer: Option<glow::Buffer>,
    renderbuffer: Option<glow::Renderbuffer>,
    unpack: i32,
    active: u32,
    tex: Vec<Option<glow::Texture>>,
    flags: Vec<(u32, bool)>,
    blend: [u32; 4],
    blend_eq: [u32; 2],
    depth_mask: bool,
    depth_func: u32,
    color_mask: [bool; 4],
    clear: [f32; 4],
    pub srgb: bool,
}

pub const UNITS: u32 = 5;

impl Saved {
    pub unsafe fn take(gl: &glow::Context) -> Saved {
        let mut viewport = [0; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        let mut clear = [0.0; 4];
        gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut clear);
        let active = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
        let tex = (0..UNITS)
            .map(|u| {
                gl.active_texture(glow::TEXTURE0 + u);
                gl.get_parameter_texture(glow::TEXTURE_BINDING_2D)
            })
            .collect();
        let g = |p| gl.get_parameter_i32(p) as u32;
        Saved {
            target: gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING),
            read: gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING),
            viewport,
            program: gl.get_parameter_program(glow::CURRENT_PROGRAM),
            vao: gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING),
            array_buffer: gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING),
            unpack_buffer: gl.get_parameter_buffer(glow::PIXEL_UNPACK_BUFFER_BINDING),
            renderbuffer: gl.get_parameter_renderbuffer(glow::RENDERBUFFER_BINDING),
            unpack: gl.get_parameter_i32(glow::UNPACK_ALIGNMENT),
            active,
            tex,
            flags: [
                glow::SCISSOR_TEST,
                glow::BLEND,
                glow::DEPTH_TEST,
                glow::CULL_FACE,
                glow::STENCIL_TEST,
                glow::FRAMEBUFFER_SRGB,
                glow::MULTISAMPLE,
            ]
            .into_iter()
            .map(|f| (f, gl.is_enabled(f)))
            .collect(),
            blend: [
                g(glow::BLEND_SRC_RGB),
                g(glow::BLEND_DST_RGB),
                g(glow::BLEND_SRC_ALPHA),
                g(glow::BLEND_DST_ALPHA),
            ],
            blend_eq: [g(glow::BLEND_EQUATION_RGB), g(glow::BLEND_EQUATION_ALPHA)],
            depth_mask: gl.get_parameter_bool(glow::DEPTH_WRITEMASK),
            depth_func: g(glow::DEPTH_FUNC),
            color_mask: gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK),
            clear,
            srgb: gl.is_enabled(glow::FRAMEBUFFER_SRGB),
        }
    }

    pub unsafe fn flag(gl: &glow::Context, f: u32, on: bool) {
        if on { gl.enable(f) } else { gl.disable(f) }
    }

    pub unsafe fn scissor_on(&self) -> bool {
        self.flags[0].1
    }

    pub unsafe fn restore(self, gl: &glow::Context) {
        for (u, t) in self.tex.iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + u as u32);
            gl.bind_texture(glow::TEXTURE_2D, *t);
        }
        gl.active_texture(self.active);
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, self.target);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.read);
        gl.viewport(
            self.viewport[0],
            self.viewport[1],
            self.viewport[2],
            self.viewport[3],
        );
        gl.use_program(self.program);
        gl.bind_vertex_array(self.vao);
        gl.bind_buffer(glow::ARRAY_BUFFER, self.array_buffer);
        gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, self.unpack_buffer);
        gl.bind_renderbuffer(glow::RENDERBUFFER, self.renderbuffer);
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, self.unpack);
        for (f, on) in self.flags {
            Self::flag(gl, f, on);
        }
        gl.blend_func_separate(self.blend[0], self.blend[1], self.blend[2], self.blend[3]);
        gl.blend_equation_separate(self.blend_eq[0], self.blend_eq[1]);
        gl.depth_mask(self.depth_mask);
        gl.depth_func(self.depth_func);
        let c = self.color_mask;
        gl.color_mask(c[0], c[1], c[2], c[3]);
        gl.clear_color(self.clear[0], self.clear[1], self.clear[2], self.clear[3]);
    }
}
