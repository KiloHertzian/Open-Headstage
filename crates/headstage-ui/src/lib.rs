//! The whole Open Headstage window, drawn with egui from plain data.
//!
//! The caller fills a [`Model`] every frame and calls [`Window::show`], which draws the window and
//! returns what the user did as a list of [`Action`]s. Nothing here knows the plugin or its host.
//! With [`Model::app`] it is the window of an app instead of a plugin.
//!
//! ```no_run
//! # let ctx = egui::Context::default();
//! headstage_ui::setup(&ctx); // once for every new egui context
//! let mut window = headstage_ui::Window::new(headstage_ui::View::Seat);
//! # let model = headstage_ui::Model::default();
//! // every frame, inside a pass:
//! for action in window.show(&ctx, &model) {
//!     // begin, set and end parameter changes, load files, ...
//! }
//! // an app with a headphone correction also asks for:
//! for action in window.headphone_actions() {
//!     // search, download, choose a target, ...
//! }
//! // and one with an output for films in 5.1 and 7.1:
//! for action in window.film_actions() {
//!     // choose a film room
//! }
//! ```

mod app;
mod cans;
mod chain;
mod cinema;
mod ears;
mod films;
mod filters;
mod guide;
mod headphones;
mod knobs;
mod model;
mod plan;
mod scene;
mod seat;
mod sheets;
mod side;
mod studio;
#[cfg(test)]
mod tests;
mod theme;
mod widgets;
mod window;

pub use chain::*;
pub use films::*;
pub use guide::*;
pub use headphones::*;
pub use model::*;
pub use scene::Look;
pub use theme::setup;
pub use window::{DEFAULT_SIZE, LEAST_SIZE, Window};
