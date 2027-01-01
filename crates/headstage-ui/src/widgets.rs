//! Buttons, sliders and numbers, and the bookkeeping that turns them into begin, set and end.

use crate::theme::{BODY, Colors, SMALL, bold, text};
use crate::{
    Action, BandKind, ChainAction, Control, FilmAction, GuideAction, HeadphoneAction, Model,
};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align, Align2, Color32, CursorIcon, Event, EventFilter, FontId, Galley, Id, Key, LayerId,
    Order, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

/// Nothing to click is smaller than this.
pub(crate) const TARGET: f32 = 28.0;
/// A host may need a moment to report a new value back. Until then the window shows the one it
/// sent, in seconds.
const LINGER: f64 = 0.2;
/// Pointer travel for the whole range of a knob.
const TRAVEL: f32 = 220.0;
/// Seconds the pointer has to rest before a tip appears.
const TIP_AFTER: f32 = 0.5;

/// A change on its way to the host.
struct Sent {
    control: Control,
    value: f32,
    moved: bool,
    held: bool,
    /// The widget said in this frame that it is still being moved.
    driven: bool,
    until: f64,
}

struct Edit {
    control: Control,
    text: String,
    /// Select everything, so that typing replaces it.
    select: bool,
    fresh: bool,
    seen: bool,
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub(crate) struct Spot {
    pub rect: Rect,
    pub name: String,
    pub tip: String,
    pub id: Id,
    /// A part is scrolled out of sight.
    pub cut: bool,
}

/// What the user's hands are doing, kept between frames.
#[derive(Default)]
pub(crate) struct Hands {
    sent: Vec<Sent>,
    edit: Option<Edit>,
    /// Widget under the pointer button, and where on it (or at which position) the drag began.
    grab: Option<(Id, Vec2)>,
    /// Part of a wheel notch not yet used, and the widget it was turned over.
    wheel: (Option<Id>, f32),
    /// The last input came from the keyboard, so show where the focus is.
    by_key: bool,
    pub out: Vec<Action>,
    /// The same for the headphone correction of an app.
    pub cans: Vec<HeadphoneAction>,
    /// And for its films.
    pub films: Vec<FilmAction>,
    /// And for its sound chain.
    pub chain: Vec<ChainAction>,
    /// And for workflow / render-safety choices on the Guide page.
    pub guide: Vec<GuideAction>,
    #[cfg(test)]
    pub spots: Vec<Spot>,
}

impl Hands {
    pub fn start(&mut self, ui: &Ui) {
        #[cfg(test)]
        self.spots.clear();
        ui.input(|i| {
            if i.pointer.any_pressed() {
                self.by_key = false;
            } else if i.events.iter().any(|e| {
                matches!(e, Event::Key { key, pressed: true, .. }
                    if matches!(key, Key::Tab | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight))
            }) {
                self.by_key = true;
            }
        });
    }

    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// The model with the values that are still on their way to the host.
    pub fn ahead(&self, model: &Model, now: f64) -> Model {
        let mut m = model.clone();
        for s in &self.sent {
            if s.moved && (s.held || now < s.until) {
                m.set(s.control, s.value);
            }
        }
        m
    }

    /// The control is being moved in this frame.
    fn hold(&mut self, control: Control, value: f32) {
        self.sent.retain(|s| s.held || s.control != control);
        match self.sent.iter_mut().find(|s| s.control == control) {
            Some(s) => s.driven = true,
            None => {
                self.out.push(Action::Begin(control));
                self.sent.push(Sent {
                    control,
                    value,
                    moved: false,
                    held: true,
                    driven: true,
                    until: 0.0,
                });
            }
        }
    }

    /// Moves a control that is being held.
    fn set(&mut self, control: Control, value: f32) {
        let held = self
            .sent
            .iter_mut()
            .find(|s| s.held && s.control == control);
        if let Some(s) = held.filter(|s| s.value != value) {
            s.value = value;
            s.moved = true;
            self.out.push(Action::Set(control, value));
        }
    }

    pub fn drag(&mut self, m: &Model, control: Control, value: f32) {
        self.hold(control, m.value(control));
        self.set(control, value);
    }

    pub fn is_held(&self, control: Control) -> bool {
        self.sent.iter().any(|s| s.held && s.control == control)
    }

    /// One finished change, or one more step of the change in progress.
    pub fn once(&mut self, m: &Model, control: Control, value: f32) {
        if self.is_held(control) {
            return self.set(control, value);
        }
        // Speakers at different angles are never "already there".
        let apart = |[a, b]: [f32; 2]| a != b;
        let there = m.value(control) == value
            && !(control == Control::Angle && apart(m.angles()))
            && !(control == Control::Height && apart(m.heights()));
        if there {
            return;
        }
        self.sent.retain(|s| s.control != control);
        self.out.extend([
            Action::Begin(control),
            Action::Set(control, value),
            Action::End(control),
        ]);
        self.sent.push(Sent {
            control,
            value,
            moved: true,
            held: false,
            driven: false,
            until: f64::INFINITY,
        });
    }

    /// Ends what is no longer being moved. Returns whether a value is still on its way.
    pub fn finish(&mut self, now: f64) -> bool {
        for s in &mut self.sent {
            if s.held && !s.driven {
                s.held = false;
                s.until = f64::INFINITY;
                self.out.push(Action::End(s.control));
            }
            s.driven = false;
            if s.until == f64::INFINITY {
                s.until = now + LINGER;
            }
        }
        self.sent.retain(|s| s.held || (s.moved && now < s.until));
        if self
            .edit
            .as_mut()
            .is_some_and(|e| !std::mem::take(&mut e.seen))
        {
            self.edit = None;
        }
        self.sent.iter().any(|s| !s.held)
    }

    /// Ends everything at once, for a window that goes away.
    pub fn let_go(&mut self) -> Vec<Action> {
        self.edit = None;
        self.grab = None;
        std::mem::take(&mut self.sent)
            .into_iter()
            .filter(|s| s.held)
            .map(|s| Action::End(s.control))
            .collect()
    }

    fn open(&mut self, control: Control, text: String, select: bool) {
        self.edit = Some(Edit {
            control,
            text,
            select,
            fresh: true,
            seen: true,
        });
    }
}

/// How a control moves and reads.
#[derive(Clone, Debug)]
pub(crate) struct Spec {
    pub control: Control,
    pub name: String,
    pub tip: &'static str,
    /// Smallest step of a drag, and one notch of the wheel.
    step: f32,
    notch: f32,
}

impl Spec {
    pub fn of(control: Control) -> Self {
        let band = |i: u8, what: &str| format!("Band {} {what}", i + 1);
        let (name, tip, step, notch) = match control {
            Control::Angle => (
                "Angle".into(),
                "How far each speaker stands from the middle. 30° is the usual studio setup.",
                1.0,
                1.0,
            ),
            Control::Height => (
                "Height".into(),
                "How far the speakers are above or below your ears.",
                1.0,
                1.0,
            ),
            Control::Level => (
                "Level".into(),
                "Loudness of what you hear. Turn it down if a meter reaches the end.",
                0.1,
                0.5,
            ),
            Control::Volume => (
                "Volume".into(),
                "Loudness of everything that goes through Open Headstage.",
                0.5,
                0.5,
            ),
            Control::BandFrequency(i) => (
                band(i, "frequency"),
                "The pitch this band works at. Drag up or down.",
                0.0,
                0.0,
            ),
            Control::BandGain(i) => (
                band(i, "gain"),
                "How much louder or softer this band makes its pitch range.",
                0.1,
                0.5,
            ),
            Control::BandQ(i) => (
                band(i, "Q"),
                "How narrow the band is. A higher number is narrower.",
                0.0,
                0.0,
            ),
            Control::BandOn(i) => (band(i, "on"), "Uses or skips this band.", 1.0, 1.0),
            Control::BandKind(i) => (band(i, "type"), "The shape of this band.", 1.0, 1.0),
            Control::HeadphonesOnly | Control::Correction => (String::new(), "", 1.0, 1.0),
        };
        Self {
            control,
            name,
            tip,
            step,
            notch,
        }
    }

    /// The end of a tip, for a control that a double click puts back.
    fn back(&self, end: &'static str) -> &'static str {
        if self.control.home().is_some() {
            end
        } else {
            "."
        }
    }

    /// Frequency and Q feel even when they grow by a factor.
    fn log(&self) -> bool {
        self.step == 0.0
    }

    /// Position of a value on the whole range, 0 to 1.
    pub fn share(&self, value: f32) -> f32 {
        let (lo, hi, _) = self.control.range();
        let v = value.clamp(lo, hi);
        if self.log() {
            (v / lo).ln() / (hi / lo).ln()
        } else {
            (v - lo) / (hi - lo)
        }
    }

    pub fn at_share(&self, share: f32, fine: bool) -> f32 {
        let (lo, hi, _) = self.control.range();
        let t = share.clamp(0.0, 1.0);
        let v = if self.log() {
            lo * (hi / lo).powf(t)
        } else {
            lo + (hi - lo) * t
        };
        self.round(v, fine)
    }

    pub fn round(&self, v: f32, fine: bool) -> f32 {
        let (lo, hi, _) = self.control.range();
        let grid = if self.log() {
            // Three digits, or four when fine.
            let digits = if fine { 3 } else { 2 };
            10f32.powi(v.max(1e-3).log10().floor() as i32 - digits)
        } else if fine {
            self.step * 0.1
        } else {
            self.step
        };
        // Dividing by the whole number of steps in 1 keeps 0.1 exact.
        let v = if grid < 1.0 {
            let per = (1.0 / grid).round();
            (v * per).round() / per
        } else {
            (v / grid).round() * grid
        };
        v.clamp(lo, hi)
    }

    /// The value some wheel notches away.
    fn nudge(&self, value: f32, notches: f32, fine: bool) -> f32 {
        let n = if fine { notches * 0.1 } else { notches };
        let moved = if self.log() {
            value * 2f32.powf(n / 12.0)
        } else {
            value + n * self.notch
        };
        self.round(moved, fine)
    }

    /// Reads what the user typed. Accepts a comma, a unit and "k" for thousand.
    pub fn parse(&self, typed: &str) -> Option<f32> {
        let s = typed.trim().replace(',', ".").replace(['−', '–'], "-");
        let end = s
            .find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c)))
            .unwrap_or(s.len());
        let (number, unit) = s.split_at(end);
        let mut v: f32 = number.parse().ok()?;
        if matches!(self.control, Control::BandFrequency(_))
            && unit.trim().to_lowercase().starts_with('k')
        {
            v *= 1000.0;
        }
        if self.control == Control::Volume {
            // "20" means 20 dB down, not as loud as possible.
            v = -v.abs();
        }
        let (lo, hi, _) = self.control.range();
        v.is_finite().then(|| v.clamp(lo, hi))
    }
}

/// A number without needless zeros and with a real minus sign.
pub(crate) fn number(v: f32, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    if s == "-0" {
        "0".into()
    } else {
        s.replace('-', "−")
    }
}

fn signed(v: f32, digits: usize) -> String {
    let s = format!("{v:+.digits$}");
    if s[1..].bytes().all(|b| b == b'0' || b == b'.') {
        s[1..].into()
    } else {
        s.replace('-', "−")
    }
}

pub(crate) fn degrees(v: f32) -> String {
    format!("{}°", number(v, 1))
}

pub(crate) fn shown(control: Control, v: f32) -> String {
    match control {
        Control::Angle => degrees(v),
        Control::Height => {
            let s = number(v, 1);
            format!("{}{s}°", if v > 0.0 && s != "0" { "+" } else { "" })
        }
        Control::Level | Control::Volume => format!("{} dB", signed(v, 1).trim_start_matches('+')),
        Control::BandFrequency(_) if v >= 999.5 => format!("{} kHz", number(v / 1000.0, 2)),
        Control::BandFrequency(_) => format!("{} Hz", number(v, if v < 100.0 { 1 } else { 0 })),
        Control::BandGain(_) => format!("{} dB", signed(v, 1)),
        Control::BandQ(_) => format!("{v:.2}"),
        Control::BandKind(_) => BandKind::from_value(v).name().into(),
        Control::BandOn(_) | Control::HeadphonesOnly | Control::Correction => {
            if v >= 0.5 { "On" } else { "Off" }.into()
        }
    }
}

/// Both sides of a pair, or one number if they agree.
pub(crate) fn pair([a, b]: [f32; 2], one: impl Fn(f32) -> String) -> String {
    let (a, b) = (one(a), one(b));
    if a == b { a } else { format!("{a} | {b}") }
}

/// Explains what the pointer rests on.
///
/// egui's own tips are widgets: for one frame they can lie over the control they explain and
/// swallow a click. These are only painted.
pub(crate) fn show_tip(ui: &Ui, r: &Response, tip: &str) {
    if !r.hovered() {
        return;
    }
    let (rested, clicked, down) = ui.input(|i| {
        let p = &i.pointer;
        (
            p.time_since_last_movement(),
            p.time_since_last_click(),
            p.any_down(),
        )
    });
    if down || clicked < rested {
        return;
    }
    if rested < TIP_AFTER {
        let wait = Duration::from_secs_f32(TIP_AFTER - rested + 0.01);
        return ui.ctx().request_repaint_after(wait);
    }
    paint_tip(ui, r.rect, tip);
}

/// Under `around`, or over it if there is no space.
pub(crate) fn paint_tip(ui: &Ui, around: Rect, tip: &str) {
    let look = ui.visuals();
    let ink = look.override_text_color.unwrap_or(look.text_color());
    let mut job = LayoutJob::single_section(tip.into(), TextFormat::simple(text(SMALL), ink));
    job.wrap.max_width = 300.0;
    let g = ui.fonts(|f| f.layout_job(job));
    let size = g.size() + vec2(20.0, 14.0);
    let all = ui.ctx().screen_rect().shrink(4.0);
    let under = around.bottom() + 6.0;
    let y = if under + size.y <= all.bottom() {
        under
    } else {
        around.top() - 6.0 - size.y
    };
    let most = (all.max - size).max(all.min);
    let at = pos2(around.left(), y).clamp(all.min, most);
    let p = ui
        .ctx()
        .layer_painter(LayerId::new(Order::Tooltip, Id::new("headstage tip")));
    p.rect(
        Rect::from_min_size(at, size),
        7.0,
        look.window_fill,
        look.window_stroke,
        StrokeKind::Inside,
    );
    p.galley(at + vec2(10.0, 7.0), g, ink);
}

/// Everything a piece of the window needs to draw itself.
pub(crate) struct Kit<'a> {
    pub ui: &'a mut Ui,
    pub m: &'a Model,
    pub c: Colors,
    pub hands: &'a mut Hands,
}

impl Kit<'_> {
    /// The same kit with the colours of the dark stage.
    pub fn on_stage(&mut self) -> Kit<'_> {
        Kit {
            ui: self.ui,
            m: self.m,
            c: self.c.on_stage(),
            hands: self.hands,
        }
    }

    /// Text on one line, cut with "…" if it is wider than `width`.
    pub fn line(&self, s: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
        let mut job = LayoutJob::single_section(s.into(), TextFormat::simple(font, color));
        job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
        self.ui.fonts(|f| f.layout_job(job))
    }

    /// A room's name on one line. Without the space for all of it, the words go first that every
    /// room of this family begins with: "Room 7 (50 ms)" instead of "Some Control Room 7 (50 ms)".
    pub fn room_name(&self, name: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
        let same = |other: &str| {
            let pairs = name.split(' ').zip(other.split(' '));
            pairs.take_while(|(a, b)| a == b).count()
        };
        let others = self.m.rooms.iter().map(|room| room.name.as_str());
        let family = others.filter(|other| *other != name && same(other) > 0);
        let shared = family.map(same).min().unwrap_or(0);
        let starts = name.match_indices(' ').map(|(i, _)| i + 1);
        let mut shorter = name;
        for start in std::iter::once(0).chain(starts).take(shared + 1) {
            shorter = &name[start..];
            let whole = self.line(shorter, font.clone(), color, 1e4);
            if whole.size().x <= width {
                return whole;
            }
        }
        self.line(shorter, font, color, width)
    }

    pub fn lines(&self, s: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
        let mut job = LayoutJob::single_section(s.into(), TextFormat::simple(font, color));
        job.wrap.max_width = width.max(1.0);
        self.ui.fonts(|f| f.layout_job(job))
    }

    pub fn put(&self, at: Pos2, anchor: Align2, galley: Arc<Galley>) -> Rect {
        let r = anchor.anchor_size(at, galley.size());
        self.ui.painter().galley(r.min, galley, self.c.ink);
        r
    }

    pub fn write(&self, at: Pos2, anchor: Align2, s: &str, font: FontId, color: Color32) -> Rect {
        let g = self.line(s, font, color, f32::INFINITY);
        self.put(at, anchor, g)
    }

    /// Anything the pointer or the keyboard can act on. The name is for screen readers.
    pub fn target(
        &mut self,
        rect: Rect,
        id: impl std::hash::Hash,
        sense: Sense,
        name: &str,
        tip: &str,
    ) -> Response {
        let id = Id::new("headstage").with(id);
        let r = self.ui.interact(rect, id, sense);
        let kind = if sense.senses_drag() {
            WidgetType::Slider
        } else {
            WidgetType::Button
        };
        r.widget_info(|| WidgetInfo::labeled(kind, true, name));
        #[cfg(test)]
        self.hands.spots.push(Spot {
            rect: rect.intersect(self.ui.clip_rect()),
            name: name.into(),
            tip: tip.into(),
            id,
            cut: !self.ui.clip_rect().contains_rect(rect),
        });
        if (r.clicked() || r.drag_started()) && !r.has_focus() {
            r.request_focus();
        }
        if r.has_focus() && self.hands.by_key && !self.ui.clip_rect().contains_rect(rect) {
            r.scroll_to_me(None);
        }
        show_tip(self.ui, &r, tip);
        r
    }

    /// Words that the keyboard can stop on, so that it can read them and scroll to them.
    pub fn reading(&mut self, rect: Rect, id: impl std::hash::Hash, name: &str) -> Response {
        let id = Id::new("headstage").with(id);
        let r = self
            .ui
            .interact(rect, id, Sense::focusable_noninteractive());
        r.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, name));
        if r.has_focus() && self.hands.by_key && !self.ui.clip_rect().contains_rect(rect) {
            r.scroll_to_me(None);
        }
        self.ring(&r, rect.expand(2.0), 8.0);
        r
    }

    /// Shows the keyboard focus.
    pub fn ring(&self, r: &Response, around: Rect, radius: f32) {
        if r.has_focus() && self.hands.by_key {
            self.ui.painter().rect_stroke(
                around,
                radius,
                Stroke::new(2.0, self.c.ink),
                StrokeKind::Outside,
            );
        }
    }

    /// A bordered button. `strong` fills it.
    pub fn button(&mut self, rect: Rect, name: &str, tip: &str, strong: bool) -> bool {
        let r = self
            .target(rect, ("button", name), Sense::click(), name, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let c = self.c;
        let (fill, ink) = if strong { (c.ink, c.bg) } else { (c.bg, c.ink) };
        self.ui.painter().rect(
            rect,
            7.0,
            if strong { fill } else { self.wash(&r) },
            Stroke::new(1.0, if strong { fill } else { c.line }),
            StrokeKind::Inside,
        );
        let g = self.line(name, bold(BODY), ink, rect.width() - 16.0);
        self.put(rect.center(), Align2::CENTER_CENTER, g);
        self.ring(&r, rect.expand(2.0), 8.0);
        r.clicked()
    }

    /// A faint fill under the pointer.
    pub fn wash(&self, r: &Response) -> Color32 {
        if r.hovered() {
            self.c.ink.gamma_multiply(0.07)
        } else {
            Color32::TRANSPARENT
        }
    }

    /// Width that `segments` needs.
    pub fn segments_width(&self, names: &[&str]) -> f32 {
        names
            .iter()
            .map(|n| self.line(n, bold(BODY), self.c.ink, 1e4).size().x.ceil() + 28.0)
            .sum()
    }

    /// Choices side by side. Returns the one that was clicked.
    pub fn segments(
        &mut self,
        at: Pos2,
        height: f32,
        chosen: usize,
        items: &[(&str, &str)],
    ) -> Option<usize> {
        let c = self.c;
        let names: Vec<&str> = items.iter().map(|i| i.0).collect();
        let whole = Rect::from_min_size(at, vec2(self.segments_width(&names), height));
        let mut clicked = None;
        let mut x = at.x;
        for (i, (name, tip)) in items.iter().enumerate() {
            let rect =
                Rect::from_min_size(pos2(x, at.y), vec2(self.segments_width(&[name]), height));
            x = rect.right();
            let r = self
                .target(rect, ("segment", name), Sense::click(), name, tip)
                .on_hover_cursor(CursorIcon::PointingHand);
            if r.clicked() {
                clicked = Some(i);
            }
            let on = i == chosen;
            let mut corner = egui::CornerRadius::ZERO;
            if i == 0 {
                (corner.nw, corner.sw) = (7, 7);
            }
            if i + 1 == items.len() {
                (corner.ne, corner.se) = (7, 7);
            }
            let fill = if on { c.ink } else { self.wash(&r) };
            self.ui.painter().rect_filled(rect, corner, fill);
            let (font, ink) = if on {
                (bold(BODY), c.bg)
            } else {
                (text(BODY), c.ink)
            };
            self.write(rect.center(), Align2::CENTER_CENTER, name, font, ink);
            self.ring(&r, rect.expand(1.0), 7.0);
        }
        self.ui
            .painter()
            .rect_stroke(whole, 7.0, Stroke::new(1.0, c.line), StrokeKind::Inside);
        clicked
    }

    /// Wheel, arrow keys, double click and typing, which work the same on every number. On a
    /// careful one only the arrow keys do something here.
    fn inputs(&mut self, r: &Response, spec: &Spec) {
        let control = spec.control;
        let home = control.home();
        if let Some(home) = home.filter(|_| r.double_clicked()) {
            self.hands.once(self.m, control, home);
        }
        let notches = if control.careful() {
            0.0
        } else {
            self.notches(r)
        };
        if notches != 0.0 {
            let fine = self.ui.input(|i| i.modifiers.shift);
            let v = spec.nudge(self.m.value(control), notches, fine);
            self.hands.once(self.m, control, v);
        }
        if let Some(([x, y], fine)) = self.arrows(r) {
            let v = spec.nudge(self.m.value(control), x + y, fine);
            self.hands.once(self.m, control, v);
        }
        // A careful number opens with a click or the Enter key, not with the first digit.
        if !r.has_focus() || self.hands.editing() || control.careful() {
            return;
        }
        let typed = self.ui.input(|i| {
            if i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace) {
                return Some(None);
            }
            i.events.iter().find_map(|e| match e {
                Event::Text(t) if t.starts_with(|c: char| c.is_ascii_digit() || c == '-') => {
                    Some(Some(t.clone()))
                }
                _ => None,
            })
        });
        match typed {
            Some(Some(t)) if !matches!(control, Control::BandKind(_)) => {
                self.hands.open(control, t, false);
                self.ui.ctx().request_repaint();
            }
            Some(None) => {
                if let Some(home) = home {
                    self.hands.once(self.m, control, home);
                }
            }
            _ => {}
        }
    }

    /// Whole wheel notches turned over a widget in this frame.
    pub fn notches(&mut self, r: &Response) -> f32 {
        if !r.contains_pointer() {
            return 0.0;
        }
        let turned: f32 = self.ui.input(|i| {
            i.events
                .iter()
                .map(|e| match e {
                    Event::MouseWheel { unit, delta, .. } => {
                        // Some systems turn a wheel sideways while shift is down.
                        (delta.x + delta.y)
                            * match unit {
                                egui::MouseWheelUnit::Point => 1.0 / 40.0,
                                egui::MouseWheelUnit::Line => 1.0,
                                egui::MouseWheelUnit::Page => 10.0,
                            }
                    }
                    _ => 0.0,
                })
                .sum()
        });
        if self.hands.wheel.0 != Some(r.id) {
            self.hands.wheel = (Some(r.id), 0.0);
        }
        // A touchpad sends many small parts of a notch.
        let sum = self.hands.wheel.1 + turned;
        let whole = (sum + sum.signum() * 1e-3).trunc();
        self.hands.wheel.1 = sum - whole;
        whole
    }

    /// Arrow keys pressed while a widget has the focus: right and up are positive.
    pub fn arrows(&mut self, r: &Response) -> Option<([f32; 2], bool)> {
        if !r.has_focus() {
            return None;
        }
        // Otherwise egui would move the focus with them.
        let keep = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        self.ui.memory_mut(|m| m.set_focus_lock_filter(r.id, keep));
        self.ui.input(|i| {
            let count = |k| i.num_presses(k) as f32;
            let x = count(Key::ArrowRight) - count(Key::ArrowLeft);
            let y = count(Key::ArrowUp) - count(Key::ArrowDown);
            (x != 0.0 || y != 0.0).then_some(([x, y], i.modifiers.shift))
        })
    }

    /// Position on the range while a knob or number is dragged up or down.
    fn turned(&mut self, r: &Response, spec: &Spec) {
        if !r.dragged() {
            return;
        }
        let start = match self.hands.grab {
            Some((id, g)) if id == r.id => g.y,
            _ => spec.share(self.m.value(spec.control)),
        };
        let fine = self.ui.input(|i| i.modifiers.shift);
        let d = r.drag_delta();
        let t = start + (d.x - d.y) / TRAVEL * if fine { 0.1 } else { 1.0 };
        self.hands.grab = Some((r.id, vec2(0.0, t.clamp(0.0, 1.0))));
        self.hands
            .drag(self.m, spec.control, spec.at_share(t, fine));
    }

    pub fn released(&mut self, r: &Response) {
        if self.hands.grab.is_some_and(|g| g.0 == r.id) && !r.is_pointer_button_down_on() {
            self.hands.grab = None;
        }
    }

    /// Where a widget was grabbed: the first call of a drag keeps `first`.
    pub fn grab(&mut self, r: &Response, first: impl FnOnce() -> Vec2) -> Vec2 {
        match self.hands.grab {
            Some((id, g)) if id == r.id => g,
            _ => {
                let g = first();
                self.hands.grab = Some((r.id, g));
                g
            }
        }
    }

    /// A number that can be dragged, scrolled, typed over and reset.
    pub fn number(&mut self, rect: Rect, spec: &Spec, shown: &str, align: Align, boxed: bool) {
        let c = self.c;
        let control = spec.control;
        if self
            .hands
            .edit
            .as_ref()
            .is_some_and(|e| e.control == control)
        {
            return self.editor(rect, spec, align);
        }
        let back = if control.careful() {
            ", then press Enter."
        } else {
            spec.back(", double click to put it back.")
        };
        let tip = format!("{} Click to type a number{back}", spec.tip);
        let r = self
            .target(
                rect,
                ("number", control),
                Sense::click_and_drag(),
                &format!("{} value", spec.name),
                &tip,
            )
            .on_hover_cursor(CursorIcon::ResizeVertical);
        self.turned(&r, spec);
        self.released(&r);
        self.inputs(&r, spec);
        if r.clicked() && !r.double_clicked() {
            let v = self.m.value(control);
            let digits = if matches!(control, Control::BandQ(_)) {
                2
            } else {
                1
            };
            self.hands
                .open(control, number(v, digits).replace('−', "-"), true);
            self.ui.ctx().request_repaint();
        }
        let p = self.ui.painter();
        let stroke = if boxed || r.hovered() {
            Stroke::new(1.0, c.line)
        } else {
            Stroke::NONE
        };
        p.rect(rect, 6.0, self.wash(&r), stroke, StrokeKind::Inside);
        let font = if boxed { text(BODY) } else { bold(BODY) };
        let g = self.line(shown, font, c.ink, rect.width() - 12.0);
        let (x, anchor) = match align {
            Align::Center => (rect.center().x, Align2::CENTER_CENTER),
            _ => (rect.right() - 8.0, Align2::RIGHT_CENTER),
        };
        self.put(pos2(x, rect.center().y), anchor, g);
        self.ring(&r, rect.expand(1.0), 7.0);
    }

    fn editor(&mut self, rect: Rect, spec: &Spec, align: Align) {
        let c = self.c;
        let Some(mut edit) = self.hands.edit.take() else {
            return;
        };
        let id = Id::new("headstage").with(("edit", spec.control));
        #[cfg(test)]
        self.hands.spots.push(Spot {
            rect,
            name: format!("{} typed", spec.name),
            tip: "Type a number, then press Enter.".into(),
            id,
            cut: false,
        });
        self.ui
            .painter()
            .rect(rect, 6.0, c.bg, Stroke::new(2.0, c.ink), StrokeKind::Inside);
        let mut child = self.ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(6.0, 0.0)))
                .id_salt(id),
        );
        child.shrink_clip_rect(rect);
        let mut out = TextEdit::singleline(&mut edit.text)
            .id(id)
            .frame(false)
            .font(bold(BODY))
            .text_color(c.ink)
            .margin(vec2(2.0, 0.0))
            .horizontal_align(align)
            .vertical_align(Align::Center)
            .min_size(vec2(0.0, rect.height()))
            .desired_width(rect.width() - 16.0)
            .show(&mut child);
        if std::mem::take(&mut edit.fresh) {
            let end = edit.text.chars().count();
            let from = if edit.select { 0 } else { end };
            let range = CCursorRange::two(CCursor::new(from), CCursor::new(end));
            out.state.cursor.set_char_range(Some(range));
            out.state.store(self.ui.ctx(), id);
            out.response.request_focus();
        }
        let (twice, cancel) = self.ui.input(|i| {
            // Going elsewhere with half a number typed must not make it loud.
            let half = spec.control.careful() && !i.key_pressed(Key::Enter);
            (
                i.pointer
                    .button_double_clicked(egui::PointerButton::Primary)
                    && i.pointer.interact_pos().is_some_and(|p| rect.contains(p)),
                half || i.key_pressed(Key::Escape),
            )
        });
        let back = Id::new("headstage").with(("number", spec.control));
        let home = spec.control.home().filter(|_| twice && edit.select);
        if let Some(home) = home {
            // The first click of the two opened this field.
            self.hands.once(self.m, spec.control, home);
        } else if out.response.lost_focus() {
            if let Some(v) = spec.parse(&edit.text).filter(|_| !cancel) {
                self.hands.once(self.m, spec.control, v);
            }
        } else {
            edit.seen = true;
            self.hands.edit = Some(edit);
            return;
        }
        if !self.ui.input(|i| i.pointer.any_pressed()) {
            self.ui.memory_mut(|m| m.request_focus(back));
        }
        self.ui.ctx().request_repaint();
    }

    /// Name and number on one line with a slider under them. 56 high.
    pub fn slider(&mut self, rect: Rect, control: Control, shown: &str) {
        let c = self.c;
        let spec = Spec::of(control);
        let (top, bottom) = rect.split_top_bottom_at_y(rect.top() + TARGET);
        let w = self.line(shown, bold(BODY), c.ink, 1e4).size().x + 16.0;
        let value = Rect::from_min_max(
            pos2(top.right() - w.max(64.0) + 8.0, top.top()),
            pos2(top.right() + 8.0, top.bottom()),
        );
        self.write(
            top.left_center(),
            Align2::LEFT_CENTER,
            &spec.name,
            text(BODY),
            c.ink,
        );
        self.number(value, &spec, shown, Align::RIGHT, false);

        let tip = match control.home() {
            Some(_) => format!("{} Double click to put it back.", spec.tip),
            None => spec.tip.into(),
        };
        let r = self
            .target(
                Rect::from_min_size(bottom.min, vec2(bottom.width(), TARGET)),
                ("slider", control),
                Sense::click_and_drag(),
                &spec.name,
                &tip,
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let y = bottom.top() + 9.0;
        let line = (bottom.left() + 8.0)..=(bottom.right() - 8.0);
        let span = line.end() - line.start();
        let x_of = |share: f32| line.start() + span * share;
        let thumb = x_of(spec.share(self.m.value(control)));
        if let Some(p) = r
            .interact_pointer_pos()
            .filter(|_| r.is_pointer_button_down_on())
        {
            // Taking hold of the thumb must not move it.
            let g = self.grab(&r, || {
                let off = p.x - thumb;
                vec2(if off.abs() <= 10.0 { off } else { 0.0 }, p.x)
            });
            let fine = self.ui.input(|i| i.modifiers.shift);
            if p.x == g.y && g.x != 0.0 {
                self.hands.hold(control, self.m.value(control));
            } else {
                let v = spec.at_share((p.x - g.x - line.start()) / span, fine);
                self.hands.drag(self.m, control, v);
            }
        } else if let Some(p) = r
            .interact_pointer_pos()
            .filter(|_| r.clicked() && self.hands.grab.is_none_or(|g| g.0 != r.id))
            .filter(|p| (p.x - thumb).abs() > 10.0)
        {
            // A tap can press and let go between two pictures.
            let v = spec.at_share((p.x - line.start()) / span, false);
            self.hands.once(self.m, control, v);
        }
        self.released(&r);
        self.inputs(&r, &spec);

        let p = self.ui.painter();
        let bar = |a: f32, b: f32, color| {
            p.rect_filled(
                Rect::from_x_y_ranges(a.min(b)..=a.max(b), (y - 2.0)..=(y + 2.0)),
                2.0,
                color,
            );
        };
        bar(bottom.left(), bottom.right(), c.track);
        let (lo, _, _) = control.range();
        let from = if lo < 0.0 && control == Control::Height {
            x_of(spec.share(0.0))
        } else {
            bottom.left()
        };
        bar(from, thumb, c.ink);
        let size = if r.hovered() || r.is_pointer_button_down_on() {
            9.0
        } else {
            8.0
        };
        p.circle_filled(pos2(thumb, y), size, c.ink);
        self.ring(
            &r,
            Rect::from_center_size(pos2(thumb, y), Vec2::splat(22.0)),
            11.0,
        );
    }

    /// A large knob: name, number and dial. `fixed` replaces the number of a value that cannot be
    /// changed now.
    pub fn knob(&mut self, center: Pos2, radius: f32, control: Control, shown: &str, fixed: bool) {
        let c = self.c;
        let spec = Spec::of(control);
        let dial = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
        let r = (!fixed).then(|| {
            let back = spec.back(", or double click to put it back.");
            let tip = format!("{} Drag up or down{back}", spec.tip);
            let r = self
                .target(
                    dial,
                    ("knob", control),
                    Sense::click_and_drag(),
                    &spec.name,
                    &tip,
                )
                .on_hover_cursor(CursorIcon::ResizeVertical);
            self.turned(&r, &spec);
            self.released(&r);
            self.inputs(&r, &spec);
            r
        });
        let share = spec.share(self.m.value(control));
        let along = |t: f32| {
            let a = (-135.0 + 270.0 * t).to_radians();
            vec2(a.sin(), -a.cos())
        };
        let p = self.ui.painter();
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            let lit = !fixed && t <= share + 1e-3;
            let d = along(t);
            p.line_segment(
                [center + d * (radius + 6.0), center + d * (radius + 12.0)],
                Stroke::new(1.5, if lit { c.ink } else { c.line }),
            );
        }
        let faded = if fixed { 0.45 } else { 1.0 };
        p.circle_filled(center, radius, c.knob_edge.gamma_multiply(faded));
        p.circle_filled(center, radius * 0.86, c.knob.gamma_multiply(faded));
        if let Some(r) = &r {
            let d = along(share);
            let hand = c.on_stage().ink;
            p.line_segment(
                [center + d * (radius * 0.36), center + d * (radius * 0.78)],
                Stroke::new(3.0, hand),
            );
            self.ring(r, dial, radius);
        }
        let y = center.y + radius + 30.0;
        self.write(
            pos2(center.x, y),
            Align2::CENTER_CENTER,
            &spec.name,
            bold(BODY),
            c.ink,
        );
        let w = self.line(shown, bold(BODY), c.ink, 1e4).size().x + 20.0;
        let value = Rect::from_center_size(pos2(center.x, y + 25.0), vec2(w.max(72.0), TARGET));
        if fixed {
            self.write(
                value.center(),
                Align2::CENTER_CENTER,
                shown,
                text(BODY),
                c.muted,
            );
        } else {
            self.number(value, &spec, shown, Align::Center, false);
        }
    }

    /// Steps through a list with the wheel or the arrow keys.
    pub fn step_through(&mut self, r: &Response, spec: &Spec) {
        self.inputs(r, spec);
    }
}
