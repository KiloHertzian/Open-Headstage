//! Pages that take the place of the picture for a while: choosing a room, and the headphone
//! correction.

use crate::theme::{BODY, Colors, SMALL, TITLE, bold, text};
use crate::widgets::{Kit, Spec, TARGET, number, shown};
use crate::{Action, BandKind, Control, Room};
use egui::{
    Align, Align2, CursorIcon, Id, PopupCloseBehavior, Pos2, Rect, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, UiBuilder, pos2, vec2,
};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Sheet {
    Rooms,
    Correction,
    /// Only in an app.
    Headphones,
    /// Only in an app.
    Outputs,
    /// When the room plays. Only in an app.
    Rules,
    /// Films in 5.1 and 7.1. Only in an app.
    Films,
    /// Sound chain, custom transients, SADIE ears, and computed studio.
    Chain,
    /// Workflow modes, mastering render safety, BRIR papers, and feature requests.
    Guide,
}

/// Height of the ten bands with their heading.
const TABLE: f32 = 20.0 + 10.0 * TARGET;
/// The curve can be read down to this height.
const LOW_CURVE: f32 = 120.0;

pub(crate) fn size(room: &Room) -> String {
    let mut parts = Vec::new();
    if let (Some(w), Some(d)) = (room.width_m, room.depth_m) {
        let about = if room.rough_size { "About " } else { "" };
        parts.push(format!(
            "{about}{} m wide, {} m deep",
            number(w, 2),
            number(d, 2)
        ));
    }
    if let Some(h) = room.height_m {
        parts.push(format!("{} m high", number(h, 2)));
    }
    if parts.is_empty() {
        "Size not recorded".into()
    } else {
        parts.join(", ")
    }
}

impl Kit<'_> {
    /// Fills the stage and puts a title and a way out on it. Returns the space below and whether
    /// the user is done.
    pub fn page(&mut self, rect: Rect, title: &str) -> (Rect, bool) {
        self.ui.painter().rect_filled(rect, 8.0, self.c.stage);
        let inside = rect.shrink2(vec2(20.0, 12.0));
        self.write(
            pos2(inside.left(), inside.top() + 14.0),
            Align2::LEFT_CENTER,
            title,
            bold(TITLE),
            self.c.ink,
        );
        let done = Rect::from_min_size(
            pos2(inside.right() - 72.0, inside.top()),
            vec2(72.0, TARGET),
        );
        let done = self.button(done, "Done", "Goes back to the picture.", false);
        (inside.with_min_y(inside.top() + 40.0), done)
    }

    pub fn rooms(&mut self, rect: Rect) -> bool {
        let (inside, done) = self.page(rect, "Room");
        let c = self.c;
        let m = self.m;

        // Who measured the rooms, always in sight.
        let mut words: Vec<&str> = Vec::new();
        if let Some(note) = m.playing().and_then(|r| r.note.as_deref()) {
            words.push(note);
        }
        if let Some(app) = m.app.as_ref().filter(|_| m.rooms.is_empty()) {
            words.push(&app.no_rooms);
        }
        for credit in m.rooms.iter().filter_map(|r| r.credit.as_deref()) {
            if !words.contains(&credit) {
                words.push(credit);
            }
        }
        let g = self.lines(&words.join("\n"), text(SMALL), c.muted, inside.width());
        let high = if words.is_empty() {
            0.0
        } else {
            g.size().y + 10.0
        };
        let foot = inside.bottom() - high;
        if !words.is_empty() {
            self.put(pos2(inside.left(), foot + 10.0), Align2::LEFT_TOP, g);
        }

        let list = inside.with_max_y(foot);
        let rows = m.rooms.len() + 1;
        let row = (list.height() / rows as f32 - 6.0).clamp(46.0, 60.0);
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(list));
        let hands = &mut *self.hands;
        ScrollArea::vertical()
            .id_salt("rooms")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let fits = (row + 6.0) * rows as f32 - 6.0 <= list.height() + 0.5;
                let width = list.width() - if fits { 0.0 } else { 14.0 };
                for i in 0..rows {
                    let (_, at) = ui.allocate_space(vec2(width, row));
                    let mut kit = Kit {
                        ui: &mut *ui,
                        m,
                        c,
                        hands: &mut *hands,
                    };
                    let index = i.checked_sub(1);
                    // "No room" also lets go of a chosen room that cannot be played.
                    let in_use = m.room == index && !(index.is_none() && m.room_missing);
                    if kit.room_row(at, index.map(|i| &m.rooms[i]), in_use, i) && !in_use {
                        hands.out.push(Action::ChooseRoom(index));
                    }
                }
            });
        done
    }

    fn room_row(&mut self, rect: Rect, room: Option<&Room>, chosen: bool, key: usize) -> bool {
        let (name, facts, tip) = match room {
            None => (
                "No room",
                if self.m.app.is_some() {
                    "The sound passes through as it is.".to_owned()
                } else {
                    "Speakers only. You choose their angle and height.".to_owned()
                },
                if self.m.app.is_some() {
                    "Leaves the sound as it is. The volume still works."
                } else {
                    "Plays the speakers without a room, through your ear file."
                },
            ),
            Some(room) => (
                room.name.as_str(),
                size(room),
                "Plays through this measured studio. Its speakers stay where they were measured.",
            ),
        };
        self.room_card(rect, ("room", key), room, [name, &facts, tip], chosen)
    }

    /// The row of a room or, without one, of playing with none: its outline, its name and facts,
    /// and whether it is in use. The words are the name, the facts and the tip.
    pub fn room_card(
        &mut self,
        rect: Rect,
        key: impl Hash,
        room: Option<&Room>,
        [name, facts, tip]: [&str; 3],
        chosen: bool,
    ) -> bool {
        let c = self.c;
        let r = self
            .target(rect, key, Sense::click(), name, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let edge = if chosen {
            Stroke::new(2.0, c.ink)
        } else {
            Stroke::new(1.0, c.line)
        };
        self.ui
            .painter()
            .rect(rect, 7.0, self.wash(&r), edge, StrokeKind::Inside);
        // The outline to scale: 8 m fill the square.
        let square = Rect::from_center_size(
            pos2(rect.left() + 12.0 + 18.0, rect.center().y),
            vec2(36.0, 36.0),
        );
        let thin = Stroke::new(1.5, c.muted);
        match room.and_then(|r| r.width_m.zip(r.depth_m)) {
            Some((w, d)) => {
                let s = 36.0 / w.max(d).max(8.0);
                let walls = Rect::from_center_size(square.center(), vec2(w, d) * s);
                self.ui
                    .painter()
                    .rect_stroke(walls, 0.0, thin, StrokeKind::Inside);
            }
            None if room.is_none() => {
                for x in [-8.0, 8.0] {
                    let r = Rect::from_center_size(square.center() + vec2(x, -5.0), vec2(7.0, 7.0));
                    self.ui.painter().rect_filled(r, 1.0, c.muted);
                }
                self.ui
                    .painter()
                    .circle_filled(square.center() + vec2(0.0, 9.0), 3.5, c.muted);
            }
            None => {
                self.ui
                    .painter()
                    .rect_stroke(square.shrink(5.0), 0.0, thin, StrokeKind::Inside);
            }
        }
        let x = square.right() + 14.0;
        let state = if chosen { "In use" } else { "" };
        let g = self.line(state, text(BODY), c.muted, 100.0);
        let room_for = rect.right() - x - 24.0 - g.size().x;
        self.put(
            rect.right_center() - vec2(14.0, 0.0),
            Align2::RIGHT_CENTER,
            g,
        );
        let g = self.line(name, bold(BODY), c.ink, room_for);
        self.put(pos2(x, rect.center().y + 1.0), Align2::LEFT_BOTTOM, g);
        let g = self.line(facts, text(SMALL), c.muted, room_for);
        self.put(pos2(x, rect.center().y + 3.0), Align2::LEFT_TOP, g);
        self.ring(&r, rect, 7.0);
        r.clicked()
    }

    pub fn correction(&mut self, rect: Rect) -> bool {
        let (inside, done) = self.page(rect, "Headphone correction");
        let on = self.m.correction.on;
        let mut y = inside.top();
        let w = inside.width();
        let at = |y: f32, w: f32| Rect::from_min_size(pos2(inside.left(), y), vec2(w, 32.0));
        if self.choice(
            at(y, w),
            "None, my headphones already correct themselves",
            "",
            "For headphones with their own correction, or when another program does it. Then \
             nothing here changes your headphones.",
            !on,
        ) {
            self.hands.once(self.m, Control::Correction, 0.0);
        }
        y += 38.0;
        let import = 122.0;
        let name = match &self.m.correction.name {
            Some(name) => name.clone(),
            None => "Own settings".into(),
        };
        if self.choice(
            at(y, w - import - 8.0),
            "Correct my headphones",
            &name,
            "Uses the ten bands below to make your headphones sound even.",
            on,
        ) {
            self.hands.once(self.m, Control::Correction, 1.0);
        }
        if self.button(
            Rect::from_min_size(pos2(inside.right() - import, y), vec2(import, 32.0)),
            "Import curve",
            "Reads a curve for your headphones into the ten bands. It is a CSV file with the \
             columns Filter-Type, Fc, Q and Gain.",
            false,
        ) {
            self.hands.out.push(Action::ImportCorrection);
        }
        y += 44.0;
        let below = inside.with_min_y(y);
        // The table needs this much. The curve stands beside it, or under it in a narrow window.
        let table = 430f32.min(below.width());
        let graph = below.with_min_x(below.left() + table + 24.0);
        if graph.width() >= 180.0 {
            self.table(below.with_max_x(below.left() + table));
            let high = graph.height().min(graph.width() * 1.1);
            self.curve(graph.with_max_y(graph.top() + high));
        } else if below.height() >= TABLE + LOW_CURVE + 16.0 {
            let (above, graph) = below.split_top_bottom_at_y(below.top() + TABLE);
            self.table(above);
            let graph = graph.with_min_y(graph.top() + 16.0);
            self.curve(graph.with_max_y(graph.bottom().min(graph.top() + 260.0)));
        } else {
            self.table(below.with_max_y(below.bottom() - 20.0));
            self.write(
                pos2(below.left(), below.bottom() - 7.0),
                Align2::LEFT_CENTER,
                "Make the window larger to see the curve.",
                text(SMALL),
                self.c.muted,
            );
        }
        done
    }

    fn choice(&mut self, rect: Rect, name: &str, state: &str, tip: &str, chosen: bool) -> bool {
        self.pick(rect, name, name, state, tip, chosen)
    }

    /// One of a few plain choices, with a round mark. The key tells apart those of one name.
    pub fn pick(
        &mut self,
        rect: Rect,
        key: impl Hash,
        name: &str,
        state: &str,
        tip: &str,
        chosen: bool,
    ) -> bool {
        let c = self.c;
        let r = self
            .target(rect, ("choice", key), Sense::click(), name, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let edge = if chosen { c.ink } else { c.line };
        let p = self.ui.painter();
        p.rect(
            rect,
            7.0,
            self.wash(&r),
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
        let dot = rect.left_center() + vec2(18.0, 0.0);
        p.circle_stroke(
            dot,
            7.0,
            Stroke::new(1.5, if chosen { c.ink } else { c.muted }),
        );
        if chosen {
            p.circle_filled(dot, 3.5, c.ink);
        }
        let font = if chosen { bold(BODY) } else { text(BODY) };
        let g = self.line(name, font, c.ink, rect.width() - 46.0);
        let left = self.put(
            pos2(rect.left() + 34.0, rect.center().y),
            Align2::LEFT_CENTER,
            g,
        );
        let g = self.line(
            state,
            text(BODY),
            c.muted,
            rect.right() - left.right() - 28.0,
        );
        self.put(
            rect.right_center() - vec2(12.0, 0.0),
            Align2::RIGHT_CENTER,
            g,
        );
        self.ring(&r, rect.expand(2.0), 8.0);
        r.clicked()
    }

    /// Something that is either on or off, with a square mark.
    pub fn check(&mut self, rect: Rect, name: &str, tip: &str, on: bool) -> bool {
        let c = self.c;
        let r = self
            .target(rect, ("check", name), Sense::click(), name, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let edge = Stroke::new(1.0, if on { c.ink } else { c.line });
        let p = self.ui.painter();
        p.rect(rect, 7.0, self.wash(&r), edge, StrokeKind::Inside);
        let mark = rect.left_center() + vec2(18.0, 0.0);
        tick(p, Rect::from_center_size(mark, vec2(16.0, 16.0)), on, &c);
        let font = if on { bold(BODY) } else { text(BODY) };
        let g = self.line(name, font, c.ink, rect.width() - 46.0);
        let at = pos2(rect.left() + 34.0, rect.center().y);
        self.put(at, Align2::LEFT_CENTER, g);
        self.ring(&r, rect.expand(2.0), 8.0);
        r.clicked()
    }

    /// The bands. They scroll when a message under the page takes their space.
    fn table(&mut self, rect: Rect) {
        if rect.height() >= TABLE {
            return self.bands(rect);
        }
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(rect));
        let (m, c, hands) = (self.m, self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt("bands")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                let (_, at) = ui.allocate_space(vec2(rect.width() - 12.0, TABLE));
                Kit { ui, m, c, hands }.bands(at);
            });
    }

    fn bands(&mut self, rect: Rect) {
        let c = self.c;
        let step = ((rect.height() - 20.0) / 10.0).clamp(TARGET, 36.0);
        let w = rect.width();
        // On and number, type, frequency, gain, Q.
        let gap = 6.0;
        let widths = [44.0, 0.0, 88.0, 84.0, 64.0];
        let kind = w - widths.iter().sum::<f32>() - 4.0 * gap;
        let column = |i: usize| {
            let wide = |k: usize| if k == 1 { kind } else { widths[k] };
            let x = rect.left() + (0..i).map(|k| wide(k) + gap).sum::<f32>();
            (x, wide(i))
        };
        for (i, name) in ["Band", "Type", "Frequency", "Gain", "Q"]
            .into_iter()
            .enumerate()
        {
            let (x, wide) = column(i);
            let (x, anchor) = if i < 2 {
                (x + if i == 0 { 0.0 } else { 10.0 }, Align2::LEFT_CENTER)
            } else {
                (x + wide - 8.0, Align2::RIGHT_CENTER)
            };
            self.write(
                pos2(x, rect.top() + 8.0),
                anchor,
                name,
                text(SMALL),
                c.muted,
            );
        }
        for i in 0..10u8 {
            let band = self.m.correction.bands[usize::from(i)];
            let y = rect.top() + 20.0 + step * f32::from(i);
            let cell = |k: usize| {
                let (x, wide) = column(k);
                Rect::from_min_size(pos2(x, y + (step - TARGET) * 0.5), vec2(wide, TARGET))
            };
            let spec = Spec::of(Control::BandOn(i));
            let r = self
                .target(cell(0), ("band", i), Sense::click(), &spec.name, spec.tip)
                .on_hover_cursor(CursorIcon::PointingHand);
            if r.clicked() {
                self.hands.once(self.m, spec.control, f32::from(!band.on));
            }
            let mark = Rect::from_center_size(
                pos2(cell(0).left() + 9.0, cell(0).center().y),
                vec2(16.0, 16.0),
            );
            tick(self.ui.painter(), mark, band.on, &c);
            self.write(
                mark.right_center() + vec2(7.0, 0.0),
                Align2::LEFT_CENTER,
                &format!("{}", i + 1),
                text(BODY),
                c.ink,
            );
            self.ring(&r, cell(0).shrink(1.0), 6.0);
            self.kind(cell(1), i, band.kind);
            for (k, control, value) in [
                (2, Control::BandFrequency(i), band.frequency_hz),
                (3, Control::BandGain(i), band.gain_db),
                (4, Control::BandQ(i), band.q),
            ] {
                let area = cell(k);
                self.number(
                    area,
                    &Spec::of(control),
                    &shown(control, value),
                    Align::RIGHT,
                    false,
                );
            }
        }
    }

    fn kind(&mut self, rect: Rect, i: u8, kind: BandKind) {
        let c = self.c;
        let spec = Spec::of(Control::BandKind(i));
        let r = self
            .target(rect, ("kind", i), Sense::click(), &spec.name, spec.tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        self.step_through(&r, &spec);
        let edge = if r.hovered() {
            c.line
        } else {
            egui::Color32::TRANSPARENT
        };
        let p = self.ui.painter();
        p.rect(
            rect,
            6.0,
            self.wash(&r),
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
        self.write(
            rect.left_center() + vec2(10.0, 0.0),
            Align2::LEFT_CENTER,
            kind.name(),
            text(BODY),
            c.ink,
        );
        arrow(self.ui.painter(), rect.right_center() - vec2(14.0, 0.0), &c);
        self.ring(&r, rect.shrink(1.0), 6.0);

        let id = Id::new("headstage").with(("kinds", i));
        if r.clicked() {
            self.ui.memory_mut(|m| m.toggle_popup(id));
        }
        let up = if rect.center().y > self.ui.ctx().screen_rect().center().y {
            egui::AboveOrBelow::Above
        } else {
            egui::AboveOrBelow::Below
        };
        let (m, hands) = (self.m, &mut *self.hands);
        egui::popup_above_or_below_widget(
            self.ui,
            id,
            &r,
            up,
            PopupCloseBehavior::CloseOnClick,
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (k, one) in BandKind::ALL.into_iter().enumerate() {
                    let (_, at) = ui.allocate_space(vec2(rect.width() - 14.0, TARGET));
                    let mut kit = Kit {
                        ui: &mut *ui,
                        m,
                        c,
                        hands: &mut *hands,
                    };
                    let r = kit
                        .target(
                            at,
                            ("kind choice", i, k),
                            Sense::click(),
                            one.name(),
                            hint(one),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    kit.ui.painter().rect_filled(at, 5.0, kit.wash(&r));
                    let font = if one == kind { bold(BODY) } else { text(BODY) };
                    kit.write(
                        at.left_center() + vec2(8.0, 0.0),
                        Align2::LEFT_CENTER,
                        one.name(),
                        font,
                        c.ink,
                    );
                    kit.ring(&r, at.shrink(1.0), 5.0);
                    if r.clicked() {
                        hands.once(m, Control::BandKind(i), k as f32);
                    }
                }
            },
        );
    }

    /// Gain of all bands together over the pitch range.
    fn curve(&mut self, rect: Rect) {
        let rate = self.m.response.as_ref().map_or(48_000.0, |r| r.sample_rate);
        let rate = f64::from(rate).max(8000.0);
        let points = (plot_area(rect).width() / 2.0) as usize;
        let gains: Vec<f32> = (0..=points)
            .map(|i| {
                let f = 20.0 * 1000f64.powf(i as f64 / points as f64);
                self.m.correction.gain_db(f.min(rate * 0.499), rate) as f32
            })
            .collect();
        self.plot(rect, &gains, self.m.correction.on);
    }

    /// Gains in dB at even steps from 20 Hz to 20 kHz on a logarithmic scale.
    pub fn plot(&mut self, rect: Rect, gains: &[f32], on: bool) {
        let c = self.c;
        let plot = plot_area(rect);
        let points = gains.len().saturating_sub(1).max(1);
        let far = gains.iter().fold(0f32, |m, g| m.max(g.abs()));
        let most = if far <= 11.0 { 12.0 } else { 24.0 };
        let y = |db: f32| plot.center().y - plot.height() * 0.5 * (db / most).clamp(-1.0, 1.0);
        for i in -2..=2 {
            let db = most * 0.5 * i as f32;
            let strong = if i == 0 { 1.0 } else { 0.45 };
            self.ui.painter().hline(
                plot.x_range(),
                y(db),
                Stroke::new(1.0, c.line.gamma_multiply(strong)),
            );
            let g = shown(Control::BandGain(0), db).replace(" dB", "");
            let g = if db == 0.0 {
                "0".into()
            } else {
                g.replace(".0", "")
            };
            self.write(
                pos2(plot.left() - 8.0, y(db)),
                Align2::RIGHT_CENTER,
                &g,
                text(SMALL),
                c.muted,
            );
        }
        for (f, name) in [
            (100.0f32, "100 Hz"),
            (1000.0, "1 kHz"),
            (10_000.0, "10 kHz"),
        ] {
            let x = plot.left() + plot.width() * (f / 20.0).ln() / 1000f32.ln();
            self.ui.painter().vline(
                x,
                plot.y_range(),
                Stroke::new(1.0, c.line.gamma_multiply(0.45)),
            );
            self.write(
                pos2(x, plot.bottom() + 15.0),
                Align2::CENTER_CENTER,
                name,
                text(SMALL),
                c.muted,
            );
        }
        let line = gains
            .iter()
            .enumerate()
            .map(|(i, g)| pos2(plot.left() + plot.width() * i as f32 / points as f32, y(*g)));
        self.ui.painter().add(Shape::line(
            line.collect(),
            Stroke::new(2.0, if on { c.ink } else { c.line }),
        ));
    }
}

/// The part of a curve's space that its axes leave.
fn plot_area(rect: Rect) -> Rect {
    Rect::from_min_max(rect.min + vec2(34.0, 8.0), rect.max - vec2(4.0, 26.0))
}

fn hint(kind: BandKind) -> &'static str {
    match kind {
        BandKind::Peak => "Lifts or lowers the range around the frequency.",
        BandKind::LowShelf => "Lifts or lowers everything below the frequency.",
        BandKind::HighShelf => "Lifts or lowers everything above the frequency.",
        BandKind::LowPass => "Removes what is above the frequency.",
        BandKind::HighPass => "Removes what is below the frequency.",
        BandKind::BandPass => "Keeps only the range around the frequency.",
        BandKind::Notch => "Removes a narrow range at the frequency.",
        BandKind::AllPass => "Changes the timing around the frequency, not the loudness.",
    }
}

fn tick(p: &egui::Painter, r: Rect, on: bool, c: &Colors) {
    p.rect(
        r,
        4.0,
        if on {
            c.ink
        } else {
            egui::Color32::TRANSPARENT
        },
        Stroke::new(1.5, if on { c.ink } else { c.muted }),
        StrokeKind::Inside,
    );
    if on {
        let at = |x: f32, y: f32| r.lerp_inside(vec2(x, y));
        p.add(Shape::line(
            vec![at(0.25, 0.52), at(0.43, 0.70), at(0.76, 0.32)],
            Stroke::new(2.0, c.bg),
        ));
    }
}

/// A small mark that says "opens".
pub(crate) fn arrow(p: &egui::Painter, at: Pos2, c: &Colors) {
    p.add(Shape::line(
        vec![
            at + vec2(-4.0, -2.0),
            at + vec2(0.0, 2.0),
            at + vec2(4.0, -2.0),
        ],
        Stroke::new(1.5, c.muted),
    ));
}
