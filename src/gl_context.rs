//! Ends the OpenGL context of the window, which baseview makes but never ends.
//!
//! Without this, everything that was drawn stays in the host's memory after the window closed:
//! drivers keep what a context used for as long as the context lives, even deleted objects.

use egui_glow::CallbackFn;
use nih_plug_egui::egui::{Context, Id, LayerId, PaintCallback};
use std::sync::{Arc, OnceLock};
use std::thread::{self, ThreadId};
use x11::glx::{glXDestroyContext, glXGetCurrentContext, glXGetCurrentDisplay};

/// Belongs to the egui context of one window. baseview drops that on the thread of the window
/// after the last frame, when no context is current and the X display is still open.
#[derive(Default)]
struct Ender {
    found: OnceLock<Found>,
}

/// The addresses are numbers here because egui wants to be able to send what it keeps.
struct Found {
    display: usize,
    context: usize,
    thread: ThreadId,
}

impl Drop for Ender {
    fn drop(&mut self) {
        let Some(found) = self.found.get() else {
            return;
        };
        // On another thread the display may be closed already. Then the memory is lost as before.
        if found.thread != thread::current().id() {
            return;
        }
        // SAFETY: both were current in a frame of this window, on this thread. The thread ends
        // with the window, so the display is still open, and nobody else ends the context.
        unsafe { glXDestroyContext(found.display as _, found.context as _) };
    }
}

/// Call this in every frame. Only the painter has the context at hand, so it is found there.
pub fn end_with_window(ctx: &Context) {
    let id = Id::new("OpenGL context of the window");
    let ender: Arc<Ender> = ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Ender>>(id).clone());
    if ender.found.get().is_some() {
        return;
    }
    let find = CallbackFn::new(move |_, _| {
        // SAFETY: these only read what is current on this thread.
        let (display, context) = unsafe { (glXGetCurrentDisplay(), glXGetCurrentContext()) };
        if !display.is_null() && !context.is_null() {
            ender.found.get_or_init(|| Found {
                display: display as usize,
                context: context as usize,
                thread: thread::current().id(),
            });
        }
    });
    ctx.layer_painter(LayerId::background()).add(PaintCallback {
        rect: ctx.screen_rect(),
        callback: Arc::new(find),
    });
}
