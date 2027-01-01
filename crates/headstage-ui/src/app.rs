//! What an app shows where a plugin has its speakers, ear file and headphone correction.

use crate::side::{Meters, Wish, level_text, measured};
use crate::theme::{BODY, HEADING, SMALL, bold, text};
use crate::widgets::{Kit, TARGET, number};
use crate::{Action, App, Headphones, RoomState};
use egui::{Align2, Pos2, Rect, ScrollArea, UiBuilder, Vec2, pos2, vec2};

const ROW: f32 = 34.0;
/// A row in a window that has too little height for all of them.
const LOW_ROW: f32 = 30.0;
/// Between two lines of small text.
const LINE: f32 = 18.0;
const SAFETY: &str = "Set a safe level on your headphones' own output too: if this program stops, \
     sound goes straight there.";
const FOLLOW: &str = "Follow the system";
const SWITCH: &str = "The Room and Bypass switch above always works. What you choose there stays until \
     the headphones are plugged in or out, or Steam opens or closes.";

/// How the sound and the app are doing, as names and values.
fn vitals(app: &App) -> [(&'static str, String); 5] {
    let load = |i: usize| match app.load {
        Some(load) => format!("{:.1}% of one core", load[i]),
        None => "Not measured yet".into(),
    };
    [
        ("Processor, sound", load(0)),
        ("Processor, window", load(1)),
        ("Buffer", format!("{} ms", number(app.buffer_ms, 1))),
        ("Late blocks", app.late_blocks.to_string()),
        (
            "Limiter",
            match app.limited {
                0 => "Not needed".into(),
                1 => "Held back 1 sample".into(),
                n => format!("Held back {n} samples"),
            },
        ),
    ]
}

fn rows_high(rows: usize) -> f32 {
    (ROW + 6.0) * rows as f32 - 6.0
}

impl Kit<'_> {
    /// Name on the left, value on the right.
    fn fact(&self, at: Pos2, width: f32, name: &str, value: &str, size: f32) {
        let c = self.c;
        let name = self.write(at, Align2::LEFT_CENTER, name, text(size), c.ink);
        let room = width - name.width() - 12.0;
        let g = self.line(value, text(size), c.muted, room);
        self.put(at + vec2(width, 0.0), Align2::RIGHT_CENTER, g);
    }

    /// Where the measured speakers stood. Two lines, together 56 high if there is space.
    fn speakers(&self, at: Pos2, width: f32, line: f32) {
        if self.m.playing().is_none() {
            let s = "No room, so there are no speakers to hear.";
            let g = self.lines(s, text(SMALL), self.c.muted, width);
            self.put(at + vec2(0.0, 4.0), Align2::LEFT_TOP, g);
            return;
        }
        for (i, (name, value)) in ["Angle", "Height"]
            .into_iter()
            .zip(measured(self.m))
            .enumerate()
        {
            let y = line * (i as f32 + 0.5);
            self.fact(at + vec2(0.0, y), width, name, &value, BODY);
        }
    }

    fn output_row(&mut self, app: &App, at: Pos2, size: Vec2) -> Option<Wish> {
        let state = app.plays_to.as_deref().unwrap_or("Nowhere");
        let rect = Rect::from_min_size(at, size);
        let tip = "Where the sound goes. Click to choose another output.";
        self.row(rect, "To", state, tip).then_some(Wish::Outputs)
    }

    /// The headphone correction, if this app has one.
    fn headphone_row(&mut self, app: &App, at: Pos2, size: Vec2) -> Option<Wish> {
        let state = app.headphones.as_ref()?.state();
        let rect = Rect::from_min_size(at, size);
        let tip = "Makes the sound of your headphones even. Click to find them by name.";
        let clicked = self.row(rect, "Headphones", state, tip);
        clicked.then_some(Wish::Headphones)
    }

    /// The films in 5.1 and 7.1, if this app takes them.
    fn films_row(&mut self, app: &App, at: Pos2, size: Vec2) -> Option<Wish> {
        let state = app.films.as_ref()?.state();
        let rect = Rect::from_min_size(at, size);
        let tip = "Films in 5.1 and 7.1 from seven speakers around you. Click to see how.";
        self.row(rect, "Films", state, tip).then_some(Wish::Films)
    }

    /// Custom transient responses, SADIE ears, computed studio, tone & head tracking.
    fn chain_row(&mut self, app: &App, at: Pos2, size: Vec2) -> Option<Wish> {
        let state = app.chain.as_ref()?.state();
        let rect = Rect::from_min_size(at, size);
        let tip = "Custom speaker transient responses (.irs/.wav), ear fit, adjustable studio, tone and head tracking.";
        self.row(rect, "Chain", &state, tip).then_some(Wish::Chain)
    }

    /// Five lines, `line` apart.
    fn vital_signs(&self, app: &App, at: Pos2, width: f32, line: f32) {
        for (i, (name, value)) in vitals(app).into_iter().enumerate() {
            let y = line * (i as f32 + 0.5);
            self.fact(at + vec2(0.0, y), width, name, &value, SMALL);
        }
    }

    fn busy(&self, right: f32, y: f32) {
        if self.m.busy {
            let c = self.c;
            let at = pos2(right, y);
            self.write(at, Align2::RIGHT_CENTER, "Updating", text(SMALL), c.muted);
        }
    }

    /// What is left when the sound has stopped. The reason stands under the picture.
    fn stopped(&self, at: Pos2, width: f32) {
        self.heading(at, "Stopped");
        let s = "No sound goes through this window.";
        let g = self.lines(s, text(BODY), self.c.ink, width);
        self.put(at + vec2(0.0, 26.0), Align2::LEFT_TOP, g);
    }

    /// The whole column on the right.
    pub fn app_side(&mut self, rect: Rect, meters: &Meters) -> Option<Wish> {
        let m = self.m;
        let app = m.app.as_ref()?;
        let (x, w) = (rect.left(), rect.width());
        let guide = self.looks(pos2(x, rect.bottom() - TARGET), w);
        if !app.running {
            self.stopped(rect.min, w);
            return guide;
        }
        let safety = self.lines(SAFETY, text(SMALL), self.c.muted, w);
        let words = safety.size().y;
        // What the pieces below need without any air.
        let films = app.films.is_some();
        let chain = app.chain.is_some();
        let rows = 1
            + usize::from(app.headphones.is_some())
            + usize::from(films)
            + usize::from(chain);
        let needs = |row: f32, line: f32| {
            let rows = row * rows as f32;
            24.0 + 56.0 + 24.0 + rows + 57.0 + 24.0 + words + 24.0 + 5.0 * line + TARGET
        };
        // With three or four rows, a low window has too little room even without air: the rows
        // and the lines then get lower.
        let (mut high, mut space, mut line) = (ROW, 6.0, LINE);
        if rows >= 4 && needs(LOW_ROW + 4.0, 16.0) - 16.0 + 3.0 * 4.0 > rect.height() {
            (high, space, line) = (TARGET, 3.0, 14.5);
        } else if (films || chain) && needs(ROW + 6.0, LINE) - 16.0 + 3.0 * 4.0 > rect.height() {
            (high, space, line) = (LOW_ROW, 4.0, 16.0);
        }
        let need = needs(high + space, line);
        let spare = rect.height() - need;
        let gap = (spare / 4.0).clamp(2.0, 26.0);
        // With extra rows, the lines about the speakers move together in a low window.
        let max_less = if rows >= 4 { 20.0 } else { 16.0 };
        let less = if rows > 1 {
            (32.0 - spare).clamp(0.0, max_less)
        } else {
            0.0
        };
        let gap = gap.max(((spare + less) / 4.0).clamp(2.0, 8.0));
        let mut y = rect.top();
        self.heading(pos2(x, y), "Speakers");
        self.busy(x + w, y + HEADING * 0.5);
        y += 24.0;
        self.speakers(pos2(x, y), w, TARGET - less * 0.5);
        y += 56.0 - less + gap;
        self.heading(pos2(x, y), "Output");
        self.output_guard_pill(pos2(x, y), w);
        y += 24.0;
        let row = vec2(w, high);
        let wish = self.output_row(app, pos2(x, y), row);
        y += high + space;
        let mut wish = self.headphone_row(app, pos2(x, y), row).or(wish);
        if app.headphones.is_some() {
            y += high + space;
        }
        wish = self.films_row(app, pos2(x, y), row).or(wish);
        if films {
            y += high + space;
        }
        wish = self.chain_row(app, pos2(x, y), row).or(wish);
        if chain {
            y += high + space;
        }
        let volume = Rect::from_min_size(pos2(x, y), vec2(w, 56.0));
        self.slider(volume, m.loudness(), &level_text(m));
        y += 57.0;
        self.meters(pos2(x, y), w, meters);
        y += 24.0 + gap;
        self.put(pos2(x, y), Align2::LEFT_TOP, safety);
        y += words + gap;
        self.heading(pos2(x, y), "Status");
        self.vital_signs(app, pos2(x, y + 24.0), w, line);
        wish.or(guide)
    }

    /// The part under the pictures of the knobs view.
    pub fn app_panel(&mut self, rect: Rect, meters: &Meters) -> Option<Wish> {
        let m = self.m;
        let app = m.app.as_ref()?;
        let side = 300f32.min(rect.width() * 0.32);
        let right = rect.right() - side;
        let guide = self.looks(pos2(right, rect.bottom() - TARGET), side);
        if !app.running {
            self.stopped(rect.min, rect.width() - side - 28.0);
            return guide;
        }
        let left = rect.with_max_x(right - 28.0);
        let third = left.width() / 3.0;
        let radius = ((rect.height() - 118.0) * 0.5).clamp(40.0, 54.0);
        let center = pos2(left.left() + third * 0.5, rect.top() + radius + 14.0);
        self.knob(center, radius, m.loudness(), &level_text(m), false);

        let middle = left.with_min_x(left.left() + third);
        for x in [middle.left(), left.right() + 4.0] {
            let line = egui::Stroke::new(1.0, self.c.line);
            let span = (rect.top() + 6.0)..=rect.bottom();
            self.ui.painter().vline(x, span, line);
        }
        let (x, w) = (middle.left() + 24.0, middle.width() - 40.0);
        self.heading(pos2(x, rect.top()), "Output");
        self.output_guard_pill(pos2(x, rect.top()), w);
        let (cans, films, chain) = (
            app.headphones.is_some(),
            app.films.is_some(),
            app.chain.is_some(),
        );
        let extra = usize::from(cans) + usize::from(films) + usize::from(chain);
        let (high, step, line, first) = if extra >= 3 {
            (TARGET, TARGET + 3.0, 14.5, 20.0)
        } else if extra == 2 {
            (LOW_ROW, LOW_ROW + 4.0, 16.0, 22.0)
        } else {
            (ROW, ROW + 6.0, LINE, 24.0)
        };
        let row = vec2(w, high);
        let mut y = rect.top() + first;
        let mut wish = self.output_row(app, pos2(x, y), row);
        y += step;
        if cans {
            wish = self.headphone_row(app, pos2(x, y), row).or(wish);
            y += step;
        }
        if films {
            wish = self.films_row(app, pos2(x, y), row).or(wish);
            y += step;
        }
        if chain {
            wish = self.chain_row(app, pos2(x, y), row).or(wish);
            y += step;
        }
        // Under the last row.
        y = (y - step) + if extra >= 2 { high + 4.0 } else { ROW + 8.0 };
        let rows = extra > 0;
        self.vital_signs(app, pos2(x, y), w, line);
        if !rows {
            let g = self.lines(SAFETY, text(SMALL), self.c.muted, w);
            self.put(pos2(x, y + 98.0), Align2::LEFT_TOP, g);
        }

        self.heading(pos2(right, rect.top()), "Speakers");
        self.busy(right + side, rect.top() + HEADING * 0.5);
        if rows {
            // The row took the place of the advice, which moves here.
            let g = self.lines(SAFETY, text(SMALL), self.c.muted, side);
            let words = g.size().y;
            let need = 24.0 + 48.0 + 24.0 + 24.0 + words + TARGET;
            let gap = ((rect.height() - need) / 3.0).clamp(2.0, 12.0);
            let mut y = rect.top() + 24.0;
            self.speakers(pos2(right, y), side, 24.0);
            y += 48.0 + gap;
            self.heading(pos2(right, y), "Meters");
            self.meters(pos2(right, y + 24.0), side, meters);
            self.put(pos2(right, y + 48.0 + gap), Align2::LEFT_TOP, g);
            return wish.or(guide);
        }
        self.speakers(pos2(right, rect.top() + 24.0), side, TARGET);
        self.heading(pos2(right, rect.top() + 92.0), "Meters");
        self.meters(pos2(right, rect.top() + 116.0), side, meters);
        wish.or(guide)
    }

    /// The page where the output is chosen.
    pub fn outputs(&mut self, rect: Rect) -> bool {
        let (inside, done) = self.page(rect, "Output");
        let m = self.m;
        let Some(app) = &m.app else {
            return true;
        };
        let mut top = inside.top();
        if !app.follows_system && app.output.is_none() {
            let s = "The output you chose is not there now. Its turn comes again when it is back.";
            let g = self.lines(s, text(BODY), self.c.ink, inside.width());
            let r = self.put(pos2(inside.left(), top), Align2::LEFT_TOP, g);
            top = r.bottom() + 10.0;
        }
        let rows = app.outputs.len() + 1;
        self.list(inside.with_min_y(top), "outputs", rows, |kit, at, i| {
            let index = i.checked_sub(1);
            let (name, tip, chosen) = match index {
                None => (
                    FOLLOW,
                    "Uses the output that the system's sound settings choose.",
                    app.follows_system,
                ),
                Some(i) => (
                    app.outputs[i].as_str(),
                    "Always sends the sound to this output.",
                    !app.follows_system && app.output == index,
                ),
            };
            if kit.pick(at, i, name, "", tip, chosen) && !chosen {
                kit.hands.out.push(Action::ChooseOutput(index));
            }
        });
        done
    }

    /// Rows of one height, which scroll if there are too many.
    fn list(
        &mut self,
        list: Rect,
        name: &str,
        rows: usize,
        mut row: impl FnMut(&mut Kit, Rect, usize),
    ) {
        let bar = if rows_high(rows) <= list.height() {
            0.0
        } else {
            14.0
        };
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(list));
        let (m, c, hands) = (self.m, self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt(name)
            .auto_shrink(false)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for i in 0..rows {
                    let (_, at) = ui.allocate_space(vec2(list.width() - bar, ROW));
                    let mut kit = Kit {
                        ui: &mut *ui,
                        m,
                        c,
                        hands: &mut *hands,
                    };
                    row(&mut kit, at, i);
                }
            });
    }

    /// The page with the rules for when the room is on.
    pub fn rules(&mut self, rect: Rect) -> bool {
        let (inside, done) = self.page(rect, "When the room plays");
        let m = self.m;
        let Some(app) = &m.app else {
            return true;
        };
        let c = self.c;
        let note = self.lines(SWITCH, text(SMALL), c.muted, inside.width());
        let left = inside.left();
        let title = pos2(left, inside.top() + 8.0);
        let name = "Only with these headphones";
        self.write(title, Align2::LEFT_CENTER, name, bold(BODY), c.ink);

        // The chosen headphones stay in the list while they are unplugged.
        let absent = app.only_with.as_ref();
        let absent = absent.filter(|_| app.only_with_index.is_none());
        let rows = 1 + app.outputs.len() + usize::from(absent.is_some());
        let top = title.y + 18.0;
        let foot = 14.0 + ROW + 12.0 + note.size().y;
        let high = rows_high(rows).min(inside.bottom() - foot - top);
        let list = Rect::from_min_size(pos2(left, top), vec2(inside.width(), high));
        self.list(list, "only with", rows, |kit, at, i| {
            let index = i.checked_sub(1);
            let output = index.and_then(|i| app.outputs.get(i));
            let (name, state, tip, chosen) = match (index, output) {
                (None, _) => (
                    "Any output",
                    "",
                    "The room plays wherever the sound goes.",
                    app.only_with.is_none(),
                ),
                (_, Some(output)) => (
                    output.as_str(),
                    "",
                    "Sends the sound here whenever these are plugged in, and plays the room only \
                     then. Otherwise the original sound goes to the system's output.",
                    app.only_with_index == index,
                ),
                (_, None) => (
                    absent.map_or("", String::as_str),
                    "Not plugged in",
                    "The room plays again when these are back.",
                    true,
                ),
            };
            if kit.pick(at, ("only", i), name, state, tip, chosen) && !chosen {
                kit.hands.out.push(Action::OnlyWith(index));
            }
        });
        let steam =
            Rect::from_min_size(pos2(left, list.bottom() + 14.0), vec2(inside.width(), ROW));
        let tip = "Games bring their own sound for headphones. The room comes back when Steam is \
                   closed.";
        let on = app.off_for_steam;
        if self.check(steam, "Off while Steam is open", tip, on) {
            self.hands.out.push(Action::OffForSteam(!on));
        }
        self.put(pos2(left, steam.bottom() + 12.0), Align2::LEFT_TOP, note);
        done
    }

    /// Under the pictures: whether the room is on, and why not. Returns what is left of `area`
    /// and whether the user wants the rules.
    pub fn state_strip(&mut self, area: Rect) -> (Rect, bool) {
        let m = self.m;
        let Some(app) = &m.app else {
            return (area, false);
        };
        let c = self.c;
        let buttons = if app.background { 252.0 } else { 176.0 };
        let width = area.width() - 32.0 - buttons - 12.0;
        let notice = m.notice.as_deref();
        let notice = notice.map(|s| self.lines(s, text(BODY), c.ink, area.width() - 32.0));
        // The headphone correction is no part of the room, and the original sound may have it too.
        let cans = app.headphones.as_ref();
        let corrected = cans.is_some_and(Headphones::plays);
        let film = app.films.as_ref().is_some_and(|f| f.playing.is_some());
        let more = if app.room != RoomState::On {
            let sound = if film {
                "the film in stereo"
            } else {
                "the original sound"
            };
            let how = if cans.is_some_and(Headphones::rests) {
                ", without your headphone correction."
            } else if corrected {
                " with your headphone correction, at the same loudness."
            } else {
                ", at the same loudness."
            };
            Some(format!("You hear {sound}{how}"))
        } else if m.playing().is_none() && !m.room_missing {
            let words = if corrected {
                "No room is chosen: you hear the original sound with your headphone correction."
            } else {
                "No room is chosen: the sound passes through as it is."
            };
            Some(words.to_owned())
        } else {
            None
        };
        let more = more.map(|s| self.lines(&s, text(SMALL), c.muted, width));
        let below = more.as_ref().map_or(0.0, |g| g.size().y + 3.0);
        let state = (18.0 + below).max(TARGET - 6.0);
        let above = notice.as_ref().map_or(0.0, |g| g.size().y + 8.0);
        let strip = area.with_min_y(area.bottom() - above - state - 20.0);
        self.ui.painter().rect_filled(strip, 8.0, c.stage);
        let left = strip.left() + 16.0;
        if let Some(g) = notice {
            self.put(pos2(left, strip.top() + 10.0), Align2::LEFT_TOP, g);
        }
        let middle = strip.bottom() - 10.0 - state * 0.5;
        let line = middle - below * 0.5;
        let room = self.write(
            pos2(left, line),
            Align2::LEFT_CENTER,
            "Room",
            text(BODY),
            c.muted,
        );
        let words = app.room.words();
        let at = pos2(room.right() + 10.0, line);
        self.write(at, Align2::LEFT_CENTER, words, bold(BODY), c.ink);
        if let Some(g) = more {
            self.put(pos2(left, line + 12.0), Align2::LEFT_TOP, g);
        }
        let button = |right: f32, width: f32| {
            let at = pos2(right - width, middle - TARGET * 0.5);
            Rect::from_min_size(at, vec2(width, TARGET))
        };
        let mut right = strip.right() - 8.0;
        if app.background {
            let tip = "Stops the sound of Open Headstage. Closing the window does not.";
            if self.button(button(right, 68.0), "Quit", tip, false) {
                self.hands.out.push(Action::Quit);
            }
            right -= 76.0;
        }
        let tip = "Lets the room turn itself on and off: only with your headphones, or never while \
                   Steam is open.";
        let rules = self.button(button(right, 168.0), "When the room plays", tip, false);
        (area.with_max_y(strip.top() - 8.0), rules)
    }
}
