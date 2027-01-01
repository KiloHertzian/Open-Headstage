//! The window: top bar, stage, side column, and what is kept between frames.

use crate::cans::Page;
use crate::cinema::FilmPage;
use crate::ears::Sticks;
use crate::knobs;
use crate::sheets::{Sheet, arrow};
use crate::side::{Meters, QUIETEST, WIDTH, Wish};
use crate::studio::Studio;
use crate::theme::{self, BODY, Colors, TITLE, bold, text};
use crate::widgets::{Hands, Kit, TARGET};
use crate::{
    Action, ChainAction, Control, FilmAction, GuideAction, HeadphoneAction, Model, PluginGuide,
    View,
};
use egui::{
    Align2, CentralPanel, CursorIcon, Frame, Galley, Key, Rect, Sense, Stroke, StrokeKind, pos2,
    vec2,
};
use std::sync::Arc;
use std::time::Duration;

/// Size to open the window with, in points.
pub const DEFAULT_SIZE: [f32; 2] = [1160.0, 710.0];
/// Everything fits down to this size. A smaller window cuts off the right and the bottom.
pub const LEAST_SIZE: [f32; 2] = [900.0, 560.0];

const BAR: f32 = 60.0;
const EDGE: f32 = 24.0;
/// How fast a meter falls, dB per second.
pub(crate) const FALL: f32 = 24.0;
/// How long a meter says that the sound was too loud, seconds.
const OVER: f64 = 2.0;
/// Between two pictures of a moving meter in an app, which may stay open all day.
const SLOW: Duration = Duration::from_millis(200);
/// The same while the user works in another window. Wayland does not tell a program that its
/// window is minimised, so this is also all that a hidden one costs there.
const AWAY: Duration = Duration::from_secs(1);

/// The window's own state. Keep it as long as the plugin lives: it survives closing and opening
/// the window, also with a new egui or OpenGL context.
pub struct Window {
    view: View,
    pub(crate) sheet: Option<Sheet>,
    /// Which speaker the ears view shows.
    speaker: usize,
    pub(crate) hands: Hands,
    /// The page for the headphones of an app.
    pub(crate) cans: Page,
    /// The page for the films of an app.
    pub(crate) films: FilmPage,
    studio: Studio,
    sticks: Option<Sticks>,
    plugin_guide: PluginGuide,
    last_guide: Option<PluginGuide>,
    last: Option<Model>,
    meters: Meters,
    over_until: [f64; 2],
    time: f64,
}

impl Default for Window {
    fn default() -> Self {
        Self::new(View::default())
    }
}

impl Window {
    pub fn new(view: View) -> Self {
        Self {
            view,
            sheet: None,
            speaker: 0,
            hands: Hands::default(),
            cans: Page::default(),
            films: FilmPage::default(),
            studio: Studio::default(),
            sticks: None,
            plugin_guide: PluginGuide::default(),
            last_guide: None,
            last: None,
            meters: Meters {
                db: [QUIETEST; 2],
                over: [false; 2],
            },
            over_until: [f64::NEG_INFINITY; 2],
            time: 0.0,
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    /// Goes to a view without reporting it.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.sheet = None;
    }

    /// Shows the simple drawn picture instead of the 3D studio, for a caller without OpenGL. The
    /// window also does this by itself when the studio cannot be drawn.
    pub fn use_simple_picture(&mut self, reason: &str) {
        self.studio.refused = Some(reason.into());
    }

    /// Call this when the window is about to close, and go on calling [`Window::show`] and painting
    /// until [`Window::is_free`]: only then the memory of the 3D studio can be given back.
    pub fn close(&mut self) {
        self.studio.close();
    }

    /// Whether the window holds no OpenGL objects of its own.
    pub fn is_free(&self) -> bool {
        self.studio.holds_nothing()
    }

    /// Call this when the window has closed. Returns the ends of changes that were still going on.
    /// The next time it opens, the 3D studio gets another chance if it failed.
    pub fn finish(&mut self) -> Vec<Action> {
        self.studio.forgive();
        self.hands.let_go()
    }

    /// Draws the window and returns what the user did. Call it inside an egui pass, every frame.
    ///
    /// It asks egui for another frame only when something changes: the model, a meter, or a
    /// picture that still gets cleaner.
    pub fn show(&mut self, ctx: &egui::Context, model: &Model) -> Vec<Action> {
        let now = ctx.input(|i| i.time);
        let c = Colors::of(model.look);
        let panel = CentralPanel::default().frame(Frame::NONE.fill(c.bg));
        if !theme::ready(ctx) {
            theme::setup(ctx);
            ctx.request_repaint();
            panel.show(ctx, |_| {});
            return Vec::new();
        }
        if ctx.style().visuals.panel_fill != c.bg {
            theme::dress(ctx, &c, model.look);
        }
        let pace = match model.app {
            None => Duration::ZERO,
            Some(_) if ctx.input(|i| i.focused) => SLOW,
            Some(_) => AWAY,
        };
        // An app holds its sound at -1 dB, a plugin lets it run up to full scale.
        let top = if model.app.is_some() { 0.891 } else { 1.0 };
        self.listen(ctx, model.peaks, top, now, pace);
        let shown = self.sheet == Some(Sheet::Films);
        let films = model.app.as_ref().and_then(|app| app.films.as_ref());
        let away = if ctx.input(|i| i.focused) {
            Duration::ZERO
        } else {
            AWAY
        };
        self.films.listen(ctx, films.filter(|_| shown), now, away);
        let mut quiet = Model {
            peaks: [0.0; 2],
            ..model.clone()
        }
        .tidy();
        if let Some(films) = quiet.app.as_mut().and_then(|app| app.films.as_mut()) {
            // Its meters have their own pace.
            films.levels = Default::default();
            films.bass = 0.0;
        }
        if self.last.as_ref() != Some(&quiet) || self.last_guide != Some(self.plugin_guide) {
            ctx.request_repaint();
        }
        let ahead = self.hands.ahead(&quiet, now);
        self.last = Some(quiet);
        self.last_guide = Some(self.plugin_guide);

        let typing = self.hands.editing();
        panel.show(ctx, |ui| {
            self.hands.start(ui);
            let all = ui.max_rect();
            let [w, h] = LEAST_SIZE;
            let all = Rect::from_min_size(all.min, all.size().max(vec2(w, h)));
            // Taken out so that the kit can hold them while the rest of the window is in use.
            let mut hands = std::mem::take(&mut self.hands);
            let mut kit = Kit {
                ui,
                m: &ahead,
                c,
                hands: &mut hands,
            };
            self.bar(&mut kit, all.with_max_y(all.top() + BAR));
            let body =
                Rect::from_min_max(all.min + vec2(EDGE, BAR + 8.0), all.max - vec2(EDGE, EDGE));
            self.body(&mut kit, body);
            self.hands = hands;
        });
        self.studio.free(ctx);

        let leave = ctx.input(|i| i.key_pressed(Key::Escape)) && !typing;
        if leave && self.sheet.is_some() && !ctx.memory(|m| m.any_popup_open()) {
            let page = self.sheet == Some(Sheet::Headphones);
            if !(page && self.cans.back(&mut self.hands)) {
                self.sheet = None;
            }
            ctx.request_repaint();
        }
        if self.hands.finish(now) {
            ctx.request_repaint_after(Duration::from_millis(210));
        }
        std::mem::take(&mut self.hands.out)
    }

    /// What the user did with the headphone correction of an app, oldest first. Call it after
    /// [`Window::show`]; the window keeps these apart because only an app with
    /// [`App::headphones`](crate::App::headphones) has them.
    pub fn headphone_actions(&mut self) -> Vec<HeadphoneAction> {
        std::mem::take(&mut self.hands.cans)
    }

    /// What the user did on the page of the films, oldest first. Call it after
    /// [`Window::show`]; only an app with [`App::films`](crate::App::films) has them.
    pub fn film_actions(&mut self) -> Vec<FilmAction> {
        std::mem::take(&mut self.hands.films)
    }

    /// What the user did on the sound-chain page, oldest first.
    pub fn chain_actions(&mut self) -> Vec<ChainAction> {
        std::mem::take(&mut self.hands.chain)
    }

    /// Sets the DAW plugin workflow and offline render-safety state shown on the Guide page.
    pub fn set_plugin_guide(&mut self, guide: PluginGuide) {
        self.plugin_guide = guide;
    }

    /// What the user did on the Guide page (workflow mode & offline render-safety), oldest first.
    pub fn guide_actions(&mut self) -> Vec<GuideAction> {
        std::mem::take(&mut self.hands.guide)
    }

    /// Whether the page of the films is open. Only then do new film levels
    /// ([`Films::levels`](crate::Films::levels)) need a new frame.
    pub fn films_open(&self) -> bool {
        self.sheet == Some(Sheet::Films)
    }

    fn listen(&mut self, ctx: &egui::Context, peaks: [f32; 2], top: f32, now: f64, pace: Duration) {
        let dt = (now - self.time).clamp(0.0, pace.as_secs_f64().max(0.25)) as f32;
        self.time = now;
        for (i, peak) in peaks.into_iter().enumerate() {
            let old = self.meters.db[i];
            let new = if peak > 0.0 && peak.is_finite() {
                20.0 * peak.log10()
            } else {
                QUIETEST
            };
            let db = new.max(old - FALL * dt).clamp(QUIETEST, 6.0);
            self.meters.db[i] = db;
            if peak > top {
                self.over_until[i] = now + OVER;
            }
            let over = now < self.over_until[i];
            if over {
                let left = Duration::from_secs_f64(self.over_until[i] - now + 0.01);
                ctx.request_repaint_after(left);
            }
            // A falling meter has to be drawn again until it lies still.
            if db != old || over != self.meters.over[i] {
                ctx.request_repaint_after(pace);
            }
            self.meters.over[i] = over;
        }
    }

    fn bar(&mut self, kit: &mut Kit, bar: Rect) {
        let c = kit.c;
        let m = kit.m;
        let y = bar.center().y;
        let high = 32.0;
        let title = kit.write(
            pos2(bar.left() + EDGE, y),
            Align2::LEFT_CENTER,
            "Open Headstage",
            bold(TITLE),
            c.ink,
        );
        let stopped = m.app.as_ref().is_some_and(|app| !app.running);
        let sound = match m.app {
            Some(_) => ["Room", "Bypass"],
            None => ["Speakers", "Headphones only"],
        };
        let sound_left = bar.right() - EDGE - kit.segments_width(&sound);
        let names = View::ALL.map(View::name);
        let tabs = kit.segments_width(&names);
        let name = m.playing().map_or("No room", |r| r.name.as_str());
        let left = title.right() + 16.0;
        // The button around the name: a margin on the left, the arrow on the right.
        let around = 40.0;
        let wanted = kit.line(name, text(BODY), c.ink, 1e4).size().x.ceil() + around;
        // The tabs sit in the middle unless the room's name needs the space.
        let tabs_left = (bar.center().x - tabs * 0.5)
            .max(left + wanted + 16.0)
            .min(sound_left - 16.0 - tabs)
            .ceil();
        let g = kit.room_name(name, text(BODY), c.ink, tabs_left - 16.0 - left - around);
        let room = Rect::from_min_size(pos2(left, y - high * 0.5), vec2(g.size().x + around, high));
        let tip = match m.playing().and_then(|r| r.credit.as_deref()) {
            Some(credit) => format!("{name}. Click to choose another room.\n\n{credit}"),
            None if m.app.is_some() => "Choose a measured studio.".into(),
            None => "Choose a measured studio, or speakers without a room.".into(),
        };
        if !stopped {
            self.room_button(kit, room, g, &tip);
        }

        let chosen = View::ALL.iter().position(|v| *v == self.view).unwrap_or(0);
        let picked = kit.segments(
            pos2(tabs_left, y - high * 0.5),
            high,
            chosen,
            &[
                (
                    names[0],
                    "The speakers as you would see them from your chair.",
                ),
                (names[1], "The speakers and you from above."),
                (names[2], "What arrives at each ear, measured in time."),
                (names[3], "The controls as large knobs."),
            ],
        );
        if let Some(i) = picked {
            self.sheet = None;
            if View::ALL[i] != self.view {
                self.view = View::ALL[i];
                kit.hands.out.push(Action::ChooseView(self.view));
            }
            kit.ui.ctx().request_repaint();
        }

        if stopped {
            return;
        }
        let tips = match m.app {
            Some(_) => [
                "Your headphones sound like the loudspeakers of the chosen studio.",
                "The original sound at the same loudness, without the room.",
            ],
            None => [
                "Your headphones sound like loudspeakers in front of you.",
                "Turns the speakers off, to compare. Headphone correction and level stay.",
            ],
        };
        let picked = kit.segments(
            pos2(sound_left, y - high * 0.5),
            high,
            usize::from(m.headphones_only),
            &[(sound[0], tips[0]), (sound[1], tips[1])],
        );
        if let Some(i) = picked {
            kit.hands.once(m, Control::HeadphonesOnly, i as f32);
        }
    }

    /// The name of the room, which opens the list.
    fn room_button(&mut self, kit: &mut Kit, room: Rect, name: Arc<Galley>, tip: &str) {
        let c = kit.c;
        let open = self.sheet == Some(Sheet::Rooms);
        let r = kit
            .target(room, "room button", Sense::click(), "Room", tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        kit.ui.painter().rect(
            room,
            7.0,
            kit.wash(&r),
            Stroke::new(1.0, if open { c.ink } else { c.line }),
            StrokeKind::Inside,
        );
        kit.put(
            room.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            name,
        );
        arrow(kit.ui.painter(), room.right_center() - vec2(15.0, 0.0), &c);
        kit.ring(&r, room.expand(2.0), 8.0);
        if r.clicked() {
            self.toggle(kit, Sheet::Rooms);
        }
    }

    fn toggle(&mut self, kit: &Kit, sheet: Sheet) {
        self.sheet = (self.sheet != Some(sheet)).then_some(sheet);
        kit.ui.ctx().request_repaint();
    }

    fn body(&mut self, kit: &mut Kit, body: Rect) {
        if kit.m.app.as_ref().is_some_and(|app| !app.running) && self.sheet != Some(Sheet::Guide) {
            self.sheet = None;
        }
        let wish = if self.view == View::Knobs && self.sheet.is_none() {
            let (top, panel) = knobs::split(body);
            let pictures = self.strip(kit, top);
            kit.small_pictures(pictures, &mut self.speaker, &mut self.sticks);
            kit.knob_panel(panel, &self.meters)
        } else {
            let (stage, side) = body.split_left_right_at_x(body.right() - WIDTH);
            let stage = stage.with_max_x(stage.right() - EDGE);
            let wish = kit.side(side, &self.meters);
            let stage = self.strip(kit, stage);
            let mut on = kit.on_stage();
            let done = match (self.sheet, self.view) {
                (Some(Sheet::Rooms), _) => on.rooms(stage),
                (Some(Sheet::Correction), _) => on.correction(stage),
                (Some(Sheet::Headphones), _) => on.headphones(stage, &mut self.cans),
                (Some(Sheet::Outputs), _) => on.outputs(stage),
                (Some(Sheet::Rules), _) => on.rules(stage),
                (Some(Sheet::Films), _) => on.films(stage, &self.films),
                (Some(Sheet::Chain), _) => on.chain_sheet(stage),
                (Some(Sheet::Guide), _) => on.guide_sheet(stage, self.plugin_guide),
                (None, View::Plan) => {
                    on.plan(stage, false);
                    false
                }
                (None, View::Ears) => {
                    on.ears(stage, false, &mut self.speaker, &mut self.sticks);
                    false
                }
                (None, _) => {
                    on.seat(stage, &self.studio);
                    false
                }
            };
            if done {
                self.sheet = None;
                kit.ui.ctx().request_repaint();
            }
            wish
        };
        match wish {
            Some(Wish::Correction) => self.toggle(kit, Sheet::Correction),
            Some(Wish::Outputs) => self.toggle(kit, Sheet::Outputs),
            Some(Wish::Headphones) => self.toggle(kit, Sheet::Headphones),
            Some(Wish::Films) => self.toggle(kit, Sheet::Films),
            Some(Wish::Chain) => self.toggle(kit, Sheet::Chain),
            Some(Wish::Guide) => self.toggle(kit, Sheet::Guide),
            None => {}
        }
        if self.sheet != Some(Sheet::Headphones) {
            self.cans.leave(kit.hands);
        }
    }

    /// Says under the pictures what they alone would hide: errors, speakers that are off, and
    /// speakers that are not there. Returns the space left for the pictures.
    fn strip(&mut self, kit: &mut Kit, area: Rect) -> Rect {
        let m = kit.m;
        if m.app.as_ref().is_some_and(|app| app.running) {
            let (left, rules) = kit.on_stage().state_strip(area);
            if rules {
                self.toggle(kit, Sheet::Rules);
            }
            return left;
        }
        let mut say: Vec<&str> = m.notice.as_deref().into_iter().collect();
        let mut offer = false;
        if m.app.is_some() {
            say.push(
                "Close this window. If Open Headstage is not running elsewhere, start it again.",
            );
        } else if m.headphones_only {
            say.push("The speakers are off. Headphone correction and level still work.");
        } else if m.response.is_none() && !m.busy {
            say.push("There are no speakers yet: the sound passes through. Choose an ear file or a room.");
            offer = m.ear_file.is_none() && m.playing().is_none();
        }
        if say.is_empty() {
            return area;
        }
        let mut kit = kit.on_stage();
        let c = kit.c;
        let button = if offer { 150.0 } else { 0.0 };
        let g = kit.lines(
            &say.join("\n"),
            text(BODY),
            c.ink,
            area.width() - 40.0 - button,
        );
        let high = (g.size().y + 20.0).max(TARGET + 14.0);
        let strip = area.with_min_y(area.bottom() - high);
        kit.ui.painter().rect_filled(strip, 8.0, c.stage);
        kit.put(
            pos2(strip.left() + 16.0, strip.center().y),
            Align2::LEFT_CENTER,
            g,
        );
        if offer {
            let at = Rect::from_center_size(
                pos2(strip.right() - 8.0 - 68.0, strip.center().y),
                vec2(136.0, TARGET),
            );
            if kit.button(
                at,
                "Choose ear file",
                "A SOFA file says how sound from every direction reaches a pair of ears.",
                true,
            ) {
                kit.hands.out.push(Action::OpenEarFile);
            }
        }
        area.with_max_y(strip.top() - 8.0)
    }
}
