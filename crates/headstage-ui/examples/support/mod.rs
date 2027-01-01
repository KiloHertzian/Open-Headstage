//! An OpenGL 3.2 core context with no window, for the examples only.
//!
//! `SEAT_EGL=surfaceless` picks Mesa's windowless platform, which with
//! `LIBGL_ALWAYS_SOFTWARE=1` runs the shaders through the compiler Intel laptops use.
#![allow(dead_code, unsafe_op_in_unsafe_fn)]

use glow::HasContext;
use libloading::Library;
use std::ffi::{CString, c_char, c_void};

type P = *mut c_void;

pub struct Offscreen {
    pub gl: std::sync::Arc<glow::Context>,
    fbo: glow::Framebuffer,
    pub size: [i32; 2],
    _egl: Library,
}

impl Offscreen {
    pub unsafe fn new(size: [i32; 2]) -> Result<Offscreen, String> {
        let egl = Library::new("libEGL.so.1").map_err(|e| e.to_string())?;
        let sym = |n: &str| -> *mut c_void { *egl.get::<*mut c_void>(n.as_bytes()).unwrap() };
        let get_proc: extern "C" fn(*const c_char) -> P =
            std::mem::transmute(sym("eglGetProcAddress"));
        let proc = |n: &str| get_proc(CString::new(n).unwrap().as_ptr());
        let get_platform: extern "C" fn(u32, P, *const i32) -> P =
            std::mem::transmute(proc("eglGetPlatformDisplayEXT"));
        let init: extern "C" fn(P, *mut i32, *mut i32) -> u32 =
            std::mem::transmute(sym("eglInitialize"));
        let bind_api: extern "C" fn(u32) -> u32 = std::mem::transmute(sym("eglBindAPI"));
        let choose: extern "C" fn(P, *const i32, *mut P, i32, *mut i32) -> u32 =
            std::mem::transmute(sym("eglChooseConfig"));
        let create: extern "C" fn(P, P, P, *const i32) -> P =
            std::mem::transmute(sym("eglCreateContext"));
        let current: extern "C" fn(P, P, P, P) -> u32 = std::mem::transmute(sym("eglMakeCurrent"));

        let null: P = std::ptr::null_mut();
        let dpy = if std::env::var("SEAT_EGL").as_deref() == Ok("surfaceless") {
            get_platform(0x31DD, null, std::ptr::null()) // EGL_PLATFORM_SURFACELESS_MESA
        } else {
            let query: extern "C" fn(i32, *mut P, *mut i32) -> u32 =
                std::mem::transmute(proc("eglQueryDevicesEXT"));
            let mut devs = [null; 8];
            let mut n = 0;
            query(8, devs.as_mut_ptr(), &mut n);
            if n == 0 {
                return Err("no EGL device".into());
            }
            get_platform(0x313F, devs[0], std::ptr::null()) // EGL_PLATFORM_DEVICE_EXT
        };
        let (mut a, mut b) = (0, 0);
        if init(dpy, &mut a, &mut b) == 0 {
            return Err("eglInitialize failed".into());
        }
        bind_api(0x30A2); // EGL_OPENGL_API
        let mut cfg = null;
        let mut n = 0;
        // EGL_SURFACE_TYPE 0, EGL_RENDERABLE_TYPE OPENGL.
        choose(
            dpy,
            [0x3033, 0, 0x3040, 8, 0x3038].as_ptr(),
            &mut cfg,
            1,
            &mut n,
        );
        // Exactly what the plugin window asks for: 3.2 core.
        let ctx = create(
            dpy,
            cfg,
            null,
            [0x3098, 3, 0x30FB, 2, 0x30FD, 1, 0x3038].as_ptr(),
        );
        if ctx.is_null() || current(dpy, null, null, ctx) == 0 {
            return Err("no OpenGL 3.2 core context".into());
        }
        let gl = glow::Context::from_loader_function(|s| proc(s) as *const _);
        let (fbo, rb) = (gl.create_framebuffer()?, gl.create_renderbuffer()?);
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.bind_renderbuffer(glow::RENDERBUFFER, Some(rb));
        gl.renderbuffer_storage(glow::RENDERBUFFER, glow::RGBA8, size[0], size[1]);
        gl.framebuffer_renderbuffer(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::RENDERBUFFER,
            Some(rb),
        );
        gl.viewport(0, 0, size[0], size[1]);
        Ok(Offscreen {
            gl: gl.into(),
            fbo,
            size,
            _egl: egl,
        })
    }

    pub unsafe fn name(&self) -> String {
        format!(
            "{}, {}",
            self.gl.get_parameter_string(glow::RENDERER),
            self.gl.get_parameter_string(glow::VERSION)
        )
    }

    pub unsafe fn save(&self, path: &std::path::Path) {
        let [w, h] = self.size;
        let mut px = vec![0u8; (w * h * 4) as usize];
        self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
        self.gl.read_pixels(
            0,
            0,
            w,
            h,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut px)),
        );
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in (0..h).rev() {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgb.extend_from_slice(&px[i..i + 3]);
            }
        }
        let f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut e = png::Encoder::new(f, w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
}
