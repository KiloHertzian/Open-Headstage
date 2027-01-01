//! The page of an app where headphones are found by name and corrected.

use crate::theme::{BODY, SMALL, bold, text};
use crate::widgets::{Hands, Kit, TARGET, number};
use crate::{App, Form, Headphone, HeadphoneAction, Headphones, Import, Target};
use egui::text::{CCursor, CCursorRange};
use egui::{
    Align, Align2, CursorIcon, Galley, Id, Key, Margin, Modifiers, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};
use std::sync::Arc;

/// Height of a plain choice and of the search field.
const CHOICE: f32 = 32.0;
const ROW: f32 = 34.0;
/// Height of a headphone in the list, and the space under it.
const FOUND: f32 = 48.0;
const GAP: f32 = 6.0;
/// Next to a scroll bar.
const BAR: f32 = 14.0;
/// The list stands beside the curve from this width on.
const WIDE: f32 = 600.0;
/// The curve can be read down to this height.
const LOW_CURVE: f32 = 120.0;
/// Less than this and a list is no use.
const LOW_LIST: f32 = 2.5 * (FOUND + GAP);
/// Height of a measuring device in the list.
const DEVICE: f32 = 30.0;
const LOW_TARGETS: f32 = 250.0;
const LOW_IMPORT: f32 = 300.0;

const CREDIT: &str = "Headphone corrections: AutoEq by Jaakko Pasanen (MIT).";
const NETWORK: &str = "Downloads come from GitHub, when you pick a headphone.";
const AUTOEQ: &str = "AutoEq's own";
const RESTS: &str = "Not used now";
const REMOVE: &str = "Remove all downloads and your choice?";

/// What takes the place of a part of the page for a while.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Part {
    #[default]
    Main,
    Targets,
    Licence,
    /// The question before the downloads go.
    Remove,
}

/// What the page keeps between frames.
#[derive(Default)]
pub(crate) struct Page {
    /// In the search field.
    pub text: String,
    /// Put the cursor into the search field.
    focus: bool,
    /// The result that the Enter key picks.
    mark: usize,
    /// The mark was moved, so the list has to follow.
    moved: bool,
    /// Enter was pressed before the results were there.
    enter: bool,
    pub part: Part,
    /// The headphone picked last and what was typed then. Once it is in use, the field is emptied.
    waiting: Option<(Headphone, String)>,
    device: Option<usize>,
    form: Option<Form>,
}

impl Page {
    /// Goes one step back. Returns false if there was nothing to go back from.
    pub fn back(&mut self, hands: &mut Hands) -> bool {
        if self.part != Part::Main {
            self.part = Part::Main;
        } else if !self.text.is_empty() {
            self.type_over("", hands);
            self.focus = true;
        } else {
            return false;
        }
        true
    }

    /// The page is not shown: the next time it starts afresh.
    pub fn leave(&mut self, hands: &mut Hands) {
        if !self.text.is_empty() {
            self.type_over("", hands);
        }
        *self = Self::default();
    }

    fn type_over(&mut self, text: &str, hands: &mut Hands) {
        self.text = text.into();
        self.typed(hands);
    }

    fn typed(&mut self, hands: &mut Hands) {
        (self.mark, self.enter) = (0, false);
        self.moved = true;
        let text = self.text.clone();
        hands.cans.push(HeadphoneAction::Search(text));
    }

    /// Brings the page in line with what the app says now.
    fn follow(&mut self, h: &Headphones, hands: &mut Hands) {
        let done = |(one, _): &mut (Headphone, String)| h.uses(one);
        if let Some((_, text)) = self.waiting.take_if(done) {
            if text == self.text && !text.is_empty() {
                self.type_over("", hands);
            }
        }
        if h.import.is_none() {
            (self.device, self.form) = (None, None);
        }
        let gone = match self.part {
            Part::Main => false,
            Part::Targets => !h.on || h.picked.is_none() || h.no_targets.is_some(),
            Part::Licence => h.licence.is_empty(),
            Part::Remove => !h.removable(),
        };
        if gone {
            self.part = Part::Main;
        }
    }
}

impl Headphones {
    /// Whether this measurement is the one in use.
    fn uses(&self, one: &Headphone) -> bool {
        // Whether it is on the computer says nothing about which one it is.
        let key = |h: &Headphone| (h.name.clone(), h.measurer.clone(), h.device.clone(), h.form);
        self.on && self.picked.as_ref().is_some_and(|h| key(h) == key(one))
    }

    /// The correction that has a curve and a target.
    fn active(&self) -> Option<&Headphone> {
        self.picked.as_ref().filter(|_| self.on)
    }

    fn removable(&self) -> bool {
        self.stored_bytes > 0 && self.downloading.is_none()
    }

    /// The correction rests: it is chosen, but the sound goes to another output.
    pub(crate) fn rests(&self) -> bool {
        self.elsewhere && self.active().is_some()
    }

    /// The correction can be heard now.
    pub(crate) fn plays(&self) -> bool {
        self.corrected && !self.elsewhere && self.active().is_some()
    }

    /// For the row in the side column.
    pub(crate) fn state(&self) -> &str {
        match (&self.downloading, self.active()) {
            (Some(_), _) => "Downloading",
            (None, Some(_)) if self.elsewhere => RESTS,
            (None, Some(one)) => &one.name,
            (None, None) => "No correction",
        }
    }
}

/// 8054 as "8,054".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut s = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            s.push(',');
        }
        s.push(digit);
    }
    s
}

fn measured_by(one: &Headphone) -> String {
    let form = one.form.name();
    format!("{form}, measured by {} on {}", one.measurer, one.device)
}

/// Why the correction rests.
fn rest(app: &App) -> String {
    let why = if app.only_with.is_some() && app.only_with_index.is_none() {
        "your headphones are unplugged. Other outputs play without a correction."
    } else {
        "the sound goes to another output, which plays without a correction."
    };
    format!("{RESTS}: {why}")
}

fn loudness(change_db: f32) -> String {
    let change = number(change_db.abs(), 1);
    if change == "0" {
        return "Both equally loud, and as loud as with no correction.".into();
    }
    let how = if change_db < 0.0 { "quieter" } else { "louder" };
    format!("Both equally loud. Everything is {change} dB {how} than with no correction.")
}

/// The texts whose height decides where the rest of the page stands.
struct Layout {
    width: f32,
    /// List and curve side by side.
    wide: bool,
    message: Option<Arc<Galley>>,
    /// Under the target: its warning, or why there is no choice.
    target: Option<Arc<Galley>>,
    /// The correction plays here, so there is a switch to compare it with the plain sound.
    compare: bool,
    /// Under the switch: how loud both are. Without a switch, above the curve: why it rests.
    loudness: Arc<Galley>,
    foot: Arc<Galley>,
    /// Height of the parts: above the list, the list with the curve, and below them.
    top: f32,
    middle: f32,
    bottom: f32,
}

impl Layout {
    fn total(&self) -> f32 {
        self.top + self.middle + self.bottom
    }

    /// Height of everything about the picked headphone but its curve.
    fn below_curve(&self) -> f32 {
        let target = self.target.as_ref().map_or(0.0, |g| g.size().y + GAP);
        let switch = if self.compare { TARGET + GAP } else { 0.0 };
        8.0 + ROW + target + 10.0 + switch + self.loudness.size().y
    }
}

/// Two columns with some air between them.
fn columns(rect: Rect) -> [Rect; 2] {
    let half = (rect.width() - 24.0) * 0.5;
    [
        rect.with_max_x(rect.left() + half),
        rect.with_min_x(rect.right() - half),
    ]
}

impl Kit<'_> {
    pub fn headphones(&mut self, rect: Rect, page: &mut Page) -> bool {
        let (inside, done) = self.page(rect, "Headphone correction");
        let m = self.m;
        let Some(h) = m.app.as_ref().and_then(|app| app.headphones.as_ref()) else {
            return true;
        };
        page.follow(h, self.hands);
        if page.part == Part::Licence {
            self.licence(inside, page, h);
            return done;
        }
        let mut plan = self.layout(inside.width(), inside.height(), page, h);
        let fits = plan.total() <= inside.height() + 0.5;
        if !fits {
            plan = self.layout(inside.width() - BAR, inside.height(), page, h);
        }
        let mut child = self.inner(inside);
        let (c, hands) = (self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt("headphones")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                let (_, at) = ui.allocate_space(vec2(plan.width, plan.total()));
                Kit { ui, m, c, hands }.all(at, page, h, &plan);
            });
        done
    }

    fn layout(&self, width: f32, height: f32, page: &Page, h: &Headphones) -> Layout {
        let c = self.c;
        // Without a curve the list has the whole width.
        let wide = width >= WIDE && (h.active().is_some() || h.import.is_some());
        let small = |s: &str, width: f32| self.lines(s, text(SMALL), c.muted, width);
        let mut says: Vec<String> = Vec::new();
        if let Some(name) = &h.downloading {
            says.push(format!(
                "Downloading the correction for {name}. The sound stays as it is until it is here."
            ));
        }
        says.extend(h.error.clone());
        let message = (!says.is_empty())
            .then(|| self.lines(&says.join("\n"), text(BODY), c.ink, width - 24.0));

        let half = if wide { (width - 24.0) * 0.5 } else { width };
        let chosen = h.target.and_then(|i| h.targets.get(i));
        let warning = chosen.and_then(|t| t.warning.as_ref());
        let under = h.no_targets.as_ref().or(warning);

        let mut foot = vec![CREDIT.to_owned()];
        if let Some(one) = h.active() {
            foot[0] += &format!(" Measured by {}.", one.measurer);
        }
        if let Some(target) = chosen {
            foot.push(format!("Target {}: {}", target.name, target.credit));
        }
        foot.push(NETWORK.into());

        let rest = self.m.app.as_ref().filter(|_| h.rests()).map(rest);
        let loudness = match &rest {
            Some(why) => self.lines(why, text(BODY), c.ink, half),
            None => small(&loudness(h.level_change_db), half),
        };
        let mut plan = Layout {
            width,
            wide,
            compare: rest.is_none(),
            target: under.map(|s| small(s, half)),
            loudness,
            foot: small(&foot.join("\n"), width),
            top: CHOICE + GAP + CHOICE + 12.0 + CHOICE + 8.0,
            middle: 0.0,
            bottom: 0.0,
            message,
        };
        plan.top += plan.message.as_ref().map_or(0.0, |g| g.size().y + 24.0);
        plan.bottom = 12.0 + plan.foot.size().y + 8.0 + TARGET;
        let detail = if h.import.is_some() {
            LOW_IMPORT
        } else if h.active().is_none() {
            0.0
        } else if page.part == Part::Targets {
            LOW_TARGETS
        } else {
            LOW_CURVE + plan.below_curve()
        };
        let hint = self.hint(page, h, half);
        let list = hint.map_or(LOW_LIST, |g| g.size().y + 8.0);
        let least = if wide {
            detail.max(list)
        } else if detail == 0.0 || self.only_list(page, h) {
            list
        } else {
            self.list_above(page, h) + detail
        };
        plan.middle = least.max(height - plan.top - plan.bottom);
        plan
    }

    /// In a narrow window the results get all the room while something is typed.
    fn only_list(&self, page: &Page, h: &Headphones) -> bool {
        !page.text.is_empty() && h.import.is_none()
    }

    /// Height of the list above the curve in a narrow window: only the picked headphone.
    fn list_above(&self, page: &Page, h: &Headphones) -> f32 {
        if h.picked.is_some() && page.text.is_empty() {
            FOUND + 10.0
        } else {
            0.0
        }
    }

    fn all(&mut self, rect: Rect, page: &mut Page, h: &Headphones, plan: &Layout) {
        let mut y = rect.top();
        let row = |y: f32| Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), CHOICE));
        let name = "None, my headphones or amp already correct this";
        let tip = "For headphones or amplifiers with their own correction, or when another program \
                   does it. Two corrections on top of each other sound wrong.";
        if self.pick(row(y), name, name, "", tip, !h.on) && h.on {
            self.hands.cans.push(HeadphoneAction::None);
        }
        y += CHOICE + GAP;
        let name = "Correct my headphones";
        let tip = "Makes the sound of your headphones even. Find them by name below.";
        let state = match (&h.downloading, &h.picked) {
            (Some(_), _) => "Downloading",
            (None, Some(one)) => &one.name,
            (None, None) => "",
        };
        if self.pick(row(y), name, name, state, tip, h.on) {
            if h.picked.is_none() {
                page.focus = true;
                self.ui.ctx().request_repaint();
            } else if !h.on {
                self.hands.cans.push(HeadphoneAction::Use);
            }
        }
        y += CHOICE + 12.0;
        self.search(row(y), page, h);
        y += CHOICE + 8.0;
        if let Some(g) = &plan.message {
            let high = g.size().y + 16.0;
            let around = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), high));
            let edge = Stroke::new(1.0, self.c.muted);
            let p = self.ui.painter();
            p.rect_stroke(around, 7.0, edge, StrokeKind::Inside);
            self.put(
                around.min + vec2(12.0, 8.0),
                Align2::LEFT_TOP,
                Arc::clone(g),
            );
        }

        let middle = Rect::from_min_size(
            pos2(rect.left(), rect.top() + plan.top),
            vec2(rect.width(), plan.middle),
        );
        let (list, detail) = if plan.wide {
            let [list, detail] = columns(middle);
            (list, Some(detail))
        } else if self.only_list(page, h) || (h.active().is_none() && h.import.is_none()) {
            (middle, None)
        } else {
            let (list, detail) = middle.split_top_bottom_at_y(
                // Without the air between the two.
                middle.top() + self.list_above(page, h),
            );
            (list.with_max_y(list.bottom() - 10.0), Some(detail))
        };
        if list.height() > 0.0 {
            self.found(list, page, h);
        }
        if let Some(detail) = detail {
            if let Some(import) = &h.import {
                self.import(detail, page, h, import);
            } else if h.active().is_some() {
                if page.part == Part::Targets {
                    self.targets(detail, page, h);
                } else {
                    self.effect(detail, page, h, plan);
                }
            }
        }
        self.foot(
            rect.with_min_y(rect.bottom() - plan.bottom + 12.0),
            page,
            h,
            plan,
        );
    }

    /// The search field, with the keys that also work on the list under it.
    fn search(&mut self, rect: Rect, page: &mut Page, h: &Headphones) {
        let c = self.c;
        let id = Id::new("headstage").with("search headphones");
        let ctx = self.ui.ctx().clone();
        let shown = if page.text.is_empty() {
            0
        } else {
            h.found.len()
        };
        if ctx.memory(|m| m.has_focus(id)) {
            let none = Modifiers::NONE;
            let (down, up, enter) = ctx.input_mut(|i| {
                (
                    i.count_and_consume_key(none, Key::ArrowDown),
                    i.count_and_consume_key(none, Key::ArrowUp),
                    i.consume_key(none, Key::Enter),
                )
            });
            if down + up > 0 && shown > 0 {
                page.mark = (page.mark + down).saturating_sub(up).min(shown - 1);
                page.moved = true;
            }
            page.enter |= enter && !page.text.trim().is_empty();
        }

        let field = if page.text.is_empty() {
            rect
        } else {
            rect.with_max_x(rect.right() - CHOICE)
        };
        #[cfg(test)]
        self.hands.spots.push(crate::widgets::Spot {
            rect: field.intersect(self.ui.clip_rect()),
            name: "Search".into(),
            tip: "Type a few letters.".into(),
            id,
            cut: !self.ui.clip_rect().contains_rect(field),
        });
        let mut child = self.inner(field);
        child.shrink_clip_rect(field);
        // A steady cursor, so that an open page costs nothing.
        child.visuals_mut().text_cursor.blink = false;
        let margin = Margin {
            left: 34,
            right: 8,
            top: 0,
            bottom: 0,
        };
        let mut out = TextEdit::singleline(&mut page.text)
            .id(id)
            .frame(false)
            .font(text(BODY))
            .text_color(c.ink)
            .margin(margin)
            .vertical_align(Align::Center)
            .min_size(vec2(0.0, field.height()))
            .desired_width(field.width())
            .char_limit(100)
            .show(&mut child);
        let label = "Search headphones by name";
        let r = &out.response;
        r.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, label));
        if std::mem::take(&mut page.focus) {
            let end = CCursorRange::one(CCursor::new(page.text.chars().count()));
            out.state.cursor.set_char_range(Some(end));
            out.state.store(&ctx, id);
            r.request_focus();
            r.scroll_to_me(None);
            ctx.request_repaint();
        }
        if r.gained_focus() {
            r.scroll_to_me(None);
        }
        let changed = r.changed();
        let edge = if r.has_focus() {
            Stroke::new(2.0, c.ink)
        } else {
            Stroke::new(1.0, if r.hovered() { c.muted } else { c.line })
        };
        let p = self.ui.painter();
        p.rect_stroke(rect, 7.0, edge, StrokeKind::Inside);
        let lens = rect.left_center() + vec2(17.0, -1.0);
        let thin = Stroke::new(1.5, c.muted);
        p.circle_stroke(lens, 5.0, thin);
        p.line_segment([lens + vec2(3.6, 3.6), lens + vec2(8.0, 8.0)], thin);
        if page.text.is_empty() {
            let s = format!("Search {} headphones", thousands(h.listed as u64));
            let at = rect.left_center() + vec2(34.0, 0.0);
            let g = self.line(&s, text(BODY), c.muted, rect.width() - 46.0);
            self.put(at, Align2::LEFT_CENTER, g);
        } else if field != rect {
            let cross = rect.with_min_x(field.right()).shrink(2.0);
            let tip = "Empties the search field.";
            let r = self
                .target(cross, "clear search", Sense::click(), "Clear", tip)
                .on_hover_cursor(CursorIcon::PointingHand);
            let p = self.ui.painter();
            p.rect_filled(cross, 5.0, self.wash(&r));
            let (at, ink) = (cross.center(), Stroke::new(1.5, c.muted));
            p.line_segment([at - vec2(4.0, 4.0), at + vec2(4.0, 4.0)], ink);
            p.line_segment([at - vec2(4.0, -4.0), at + vec2(4.0, -4.0)], ink);
            self.ring(&r, cross, 5.0);
            if r.clicked() {
                page.type_over("", self.hands);
                page.focus = true;
                ctx.request_repaint();
                return;
            }
        }
        if changed {
            page.typed(self.hands);
            ctx.request_repaint();
        }
        // The results may still belong to the words before.
        if page.enter && h.searched == page.text && !changed {
            page.enter = false;
            let mark = page.mark;
            if let Some(one) = h.found.get(mark) {
                self.choose(page, h, mark, one);
            }
        }
    }

    fn choose(&mut self, page: &mut Page, h: &Headphones, index: usize, one: &Headphone) {
        if h.uses(one) && h.downloading.is_none() {
            page.type_over("", self.hands);
        } else {
            page.waiting = Some((one.clone(), page.text.clone()));
            self.hands.cans.push(HeadphoneAction::Pick(index));
        }
        self.ui.ctx().request_repaint();
    }

    /// What to say where the list has nothing to show.
    fn hint(&self, page: &Page, h: &Headphones, width: f32) -> Option<Arc<Galley>> {
        let words = if page.text.trim().is_empty() {
            if h.picked.is_some() {
                return None;
            }
            "Type the name of your headphones, then pick them from the list. Part of the name is \
             enough."
                .to_owned()
        } else if h.searched == page.text && h.found.is_empty() {
            let typed = page.text.trim();
            format!("Nothing found for \"{typed}\". Try a shorter name, such as the model alone.")
        } else {
            return None;
        };
        Some(self.lines(&words, text(BODY), self.c.muted, width))
    }

    /// The results, or the picked headphone while nothing is typed.
    fn found(&mut self, rect: Rect, page: &mut Page, h: &Headphones) {
        if let Some(g) = self.hint(page, h, rect.width()) {
            self.put(rect.min + vec2(0.0, 4.0), Align2::LEFT_TOP, g);
            return;
        }
        if page.text.trim().is_empty() {
            let Some(one) = &h.picked else {
                return;
            };
            let at = Rect::from_min_size(rect.min, vec2(rect.width(), FOUND));
            if self.headphone(at, None, one, h.on, false) && !h.on {
                self.hands.cans.push(HeadphoneAction::Use);
            }
            return;
        }
        let id = Id::new("headstage").with("search headphones");
        let typing = self.ui.memory(|m| m.has_focus(id));
        let moved = std::mem::take(&mut page.moved);
        let rows = h.found.len();
        let fits = (FOUND + GAP) * rows as f32 - GAP <= rect.height();
        let width = rect.width() - if fits { 0.0 } else { BAR };
        let mut picked = None;
        self.scroll(rect, "found", |kit| {
            for (i, one) in h.found.iter().enumerate() {
                let (_, at) = kit.ui.allocate_space(vec2(width, FOUND));
                let marked = typing && i == page.mark;
                if marked && moved {
                    kit.ui.scroll_to_rect(at, None);
                }
                if kit.headphone(at, Some(i), one, h.uses(one), marked) {
                    picked = Some((i, one));
                }
            }
        });
        if let Some((i, one)) = picked {
            self.choose(page, h, i, one);
        }
    }

    /// Space for one of egui's own widgets, in the colours of the page. It is dark also in a light
    /// window.
    fn inner(&mut self, rect: Rect) -> Ui {
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(rect));
        let c = self.c;
        let v = child.visuals_mut();
        v.text_cursor.stroke.color = c.ink;
        v.selection.bg_fill = c.line;
        v.selection.stroke.color = c.ink;
        v.extreme_bg_color = c.line;
        let w = &mut v.widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            state.fg_stroke.color = c.ink;
        }
        child
    }

    /// A list that scrolls when it is too long.
    fn scroll(&mut self, rect: Rect, name: &str, draw: impl FnOnce(&mut Kit)) {
        let mut child = self.inner(rect);
        let (m, c, hands) = (self.m, self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt(name)
            .auto_shrink(false)
            .show(&mut child, |ui: &mut Ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                draw(&mut Kit { ui, m, c, hands });
            });
    }

    /// One measurement of a headphone. `marked` is the one that the Enter key picks.
    fn headphone(
        &mut self,
        rect: Rect,
        key: Option<usize>,
        one: &Headphone,
        in_use: bool,
        marked: bool,
    ) -> bool {
        let c = self.c;
        let who = measured_by(one);
        let get = if one.here {
            "It is on this computer already."
        } else {
            "Picking it downloads its correction from GitHub."
        };
        let tip = format!("{}\n{who}.\n\n{get}", one.name);
        let r = self
            .target(rect, ("headphone", key), Sense::click(), &one.name, &tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let edge = match (in_use, marked) {
            (true, _) => Stroke::new(2.0, c.ink),
            (_, true) => Stroke::new(1.0, c.ink),
            _ => Stroke::new(1.0, c.line),
        };
        let fill = if marked {
            c.ink.gamma_multiply(0.10)
        } else {
            self.wash(&r)
        };
        let p = self.ui.painter();
        p.rect(rect, 7.0, fill, edge, StrokeKind::Inside);
        let cans = self.m.app.as_ref().and_then(|app| app.headphones.as_ref());
        let elsewhere = cans.is_some_and(|h| h.elsewhere);
        let state = match (in_use, one.here) {
            (true, _) if elsewhere => RESTS,
            (true, _) => "In use",
            (_, true) => "On this computer",
            _ => "",
        };
        let g = self.line(state, text(SMALL), c.muted, 120.0);
        let room = rect.width() - 24.0;
        let name = room - g.size().x - if state.is_empty() { 0.0 } else { 10.0 };
        let y = rect.center().y;
        let base = y - 9.0;
        self.put(pos2(rect.right() - 12.0, base), Align2::RIGHT_CENTER, g);
        let left = rect.left() + 12.0;
        let g = self.line(&one.name, bold(BODY), c.ink, name);
        self.put(pos2(left, base), Align2::LEFT_CENTER, g);
        let g = self.line(&who, text(SMALL), c.muted, room);
        self.put(pos2(left, y + 11.0), Align2::LEFT_CENTER, g);
        self.ring(&r, rect, 7.0);
        r.clicked()
    }

    /// What the correction of the picked headphone does.
    fn effect(&mut self, rect: Rect, page: &mut Page, h: &Headphones, plan: &Layout) {
        let room = rect.height() - plan.below_curve();
        let high = room.clamp(LOW_CURVE, (rect.width() * 0.8).max(LOW_CURVE));
        let mut rect = rect;
        if !plan.compare {
            // Above the curve, where a low window shows it too.
            let why = Arc::clone(&plan.loudness);
            let why = self.put(rect.min, Align2::LEFT_TOP, why);
            rect.min.y = why.bottom() + 10.0;
        }
        self.plot(rect.with_max_y(rect.top() + high), &h.curve, h.plays());
        let mut y = rect.top() + high + 8.0;
        let row = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), ROW));
        let target = h.target.and_then(|i| h.targets.get(i));
        let state = target.map_or(AUTOEQ, |t| t.name.as_str());
        if h.no_targets.is_none() {
            let tip = "The sound that your headphones are corrected to. Click to choose another \
                       one.";
            if self.row(row, "Target", state, tip) {
                self.go(page, Part::Targets, ("button", "Back"));
            }
        } else {
            let c = self.c;
            let (name, value) = (row.left_center(), row.right_center());
            self.write(name, Align2::LEFT_CENTER, "Target", text(BODY), c.ink);
            self.write(value, Align2::RIGHT_CENTER, state, text(BODY), c.muted);
        }
        y += ROW;
        if let Some(g) = &plan.target {
            let at = pos2(rect.left(), y + GAP);
            y = self.put(at, Align2::LEFT_TOP, Arc::clone(g)).bottom();
        }
        if !plan.compare {
            return;
        }
        y += 10.0;
        let picked = self.segments(
            pos2(rect.left(), y),
            TARGET,
            usize::from(!h.corrected),
            &[
                ("Corrected", "The sound of your headphones, made even."),
                (
                    "Not corrected",
                    "The sound of your headphones as they are, as loud as the corrected one, to \
                     compare.",
                ),
            ],
        );
        if let Some(corrected) = picked.map(|i| i == 0).filter(|on| *on != h.corrected) {
            self.hands.cans.push(HeadphoneAction::Compare(corrected));
        }
        let at = pos2(rect.left(), y + TARGET + GAP);
        self.put(at, Align2::LEFT_TOP, Arc::clone(&plan.loudness));
    }

    /// Shows another part of the page. The keyboard goes on from the control that is named.
    fn go(&self, page: &mut Page, part: Part, next: (&str, &str)) {
        page.part = part;
        let ctx = self.ui.ctx();
        ctx.memory_mut(|m| m.request_focus(Id::new("headstage").with(next)));
        ctx.request_repaint();
    }

    /// Heading of a part with a way back. Returns whether the user took it.
    fn part(&mut self, rect: Rect, title: &str, tip: &str) -> (Rect, bool) {
        let g = self.line(title, bold(BODY), self.c.ink, rect.width() - 76.0);
        let line = rect.with_max_y(rect.top() + TARGET);
        self.put(line.left_center(), Align2::LEFT_CENTER, g);
        let button = line.with_min_x(line.right() - 64.0);
        let back = self.button(button, "Back", tip, false);
        (rect.with_min_y(line.bottom() + 8.0), back)
    }

    fn targets(&mut self, rect: Rect, page: &mut Page, h: &Headphones) {
        let c = self.c;
        let (rect, back) = self.part(rect, "Target", "Goes back to the curve.");
        let mut words = "The sound that your headphones are corrected to.".to_owned();
        if h.active().is_some_and(|one| one.form == Form::OverEar) {
            words += " No over-ear target comes with the app. AutoEq's own fits, or import one \
                      that does.";
        }
        let g = self.lines(&words, text(SMALL), c.muted, rect.width());
        let top = self.put(rect.min, Align2::LEFT_TOP, g).bottom() + 8.0;
        let import = rect.with_min_y(rect.bottom() - TARGET);
        let list = rect.with_min_y(top).with_max_y(import.top() - 8.0);
        let own = Target {
            name: AUTOEQ.into(),
            credit: "The one that AutoEq chose for this measurement.".into(),
            warning: None,
        };
        let mut chosen = None;
        self.scroll(list, "targets", |kit| {
            let all = std::iter::once(&own).chain(h.targets.iter());
            for (i, target) in all.enumerate() {
                let index = i.checked_sub(1);
                if kit.target_row(list.width() - BAR, i, target, h.target == index) {
                    chosen = Some(index);
                }
            }
        });
        if let Some(index) = chosen.filter(|index| *index != h.target) {
            self.hands.cans.push(HeadphoneAction::ChooseTarget(index));
        }
        let width = 156.0;
        let tip = "Reads a target curve from a CSV file with the columns frequency and raw.";
        let button = import.with_max_x(import.left() + width);
        if self.button(button, "Import from a file", tip, false) {
            self.hands.cans.push(HeadphoneAction::ImportTarget);
        }
        if back || chosen.is_some() {
            self.go(page, Part::Main, ("row", "Target"));
        }
    }

    /// A target with its credit and warning in full. It is as high as they need.
    fn target_row(&mut self, width: f32, key: usize, target: &Target, chosen: bool) -> bool {
        let c = self.c;
        let room = width - 46.0;
        let font = if chosen { bold(BODY) } else { text(BODY) };
        let name = self.lines(&target.name, font, c.ink, room);
        let credit = self.lines(&target.credit, text(SMALL), c.muted, room);
        let warning = target.warning.as_deref();
        let warning = warning.map(|s| self.lines(s, text(SMALL), c.ink, room));
        let parts = [Some(name), Some(credit), warning];
        let high: f32 = parts.iter().flatten().map(|g| g.size().y + 3.0).sum();
        let (_, rect) = self.ui.allocate_space(vec2(width, high + 13.0));
        let tip = "Corrects your headphones to this target.";
        let r = self
            .target(rect, ("target", key), Sense::click(), &target.name, tip)
            .on_hover_cursor(CursorIcon::PointingHand);
        let edge = Stroke::new(1.0, if chosen { c.ink } else { c.line });
        let p = self.ui.painter();
        p.rect(rect, 7.0, self.wash(&r), edge, StrokeKind::Inside);
        let dot = rect.min + vec2(18.0, 17.0);
        let ring = Stroke::new(1.5, if chosen { c.ink } else { c.muted });
        p.circle_stroke(dot, 7.0, ring);
        if chosen {
            p.circle_filled(dot, 3.5, c.ink);
        }
        let mut at = rect.min + vec2(34.0, 8.0);
        for g in parts.into_iter().flatten() {
            at.y = self.put(at, Align2::LEFT_TOP, g).bottom() + 3.0;
        }
        self.ring(&r, rect, 7.0);
        r.clicked()
    }

    /// What a target file does not say about itself.
    fn import(&mut self, rect: Rect, page: &mut Page, h: &Headphones, import: &Import) {
        let c = self.c;
        let title = format!("New target: {}", import.name);
        let g = self.line(&title, bold(BODY), c.ink, rect.width());
        self.put(rect.min + vec2(0.0, 2.0), Align2::LEFT_TOP, g);
        let ask = |kit: &Self, y: f32, s: &str| {
            let at = pos2(rect.left(), y);
            kit.write(at, Align2::LEFT_CENTER, s, text(BODY), c.ink);
        };
        ask(self, rect.top() + 36.0, "What was it measured on?");
        let end = rect.with_min_y(rect.bottom() - TARGET);
        let forms = end.top() - 12.0 - TARGET;
        let list = Rect::from_min_max(rect.min + vec2(0.0, 50.0), pos2(rect.right(), forms - 36.0));
        let high = (DEVICE + 4.0) * import.devices.len().div_ceil(2) as f32 - 4.0;
        let bar = if high <= list.height() { 0.0 } else { BAR };
        self.scroll(list, "devices", |kit| {
            kit.ui.spacing_mut().item_spacing.y = 4.0;
            for (row, pair) in import.devices.chunks(2).enumerate() {
                let (_, line) = kit.ui.allocate_space(vec2(list.width() - bar, DEVICE));
                let half = vec2((line.width() - 4.0) * 0.5, DEVICE);
                for (column, name) in pair.iter().enumerate() {
                    let left = line.min + vec2((half.x + 4.0) * column as f32, 0.0);
                    let at = Rect::from_min_size(left, half);
                    let i = row * 2 + column;
                    let tip = format!(
                        "{name}\n\nA target only fits headphones that were measured on the same \
                         device."
                    );
                    let chosen = page.device == Some(i);
                    if kit.pick(at, ("device", i), name, "", &tip, chosen) {
                        page.device = Some(i);
                        kit.ui.ctx().request_repaint();
                    }
                }
            }
        });
        ask(self, forms - 16.0, "Which headphones is it for?");
        let like = h.picked.as_ref().map_or(Form::OverEar, |one| one.form);
        let form = page.form.unwrap_or(like);
        let place = Form::ALL.iter().position(|f| *f == form).unwrap_or(0);
        let tips = [
            "Headphones that lie on or around the ears.",
            "Earphones with tips that close the ear canal.",
            "Earphones without tips, which lie in the ear.",
        ];
        let items: [_; 3] = std::array::from_fn(|i| (Form::ALL[i].name(), tips[i]));
        if let Some(i) = self.segments(pos2(rect.left(), forms), TARGET, place, &items) {
            page.form = Some(Form::ALL[i]);
            self.ui.ctx().request_repaint();
        }
        let device = page.device.filter(|i| *i < import.devices.len());
        if let Some(device) = device {
            let use_it = end.with_max_x(end.left() + 130.0);
            let tip = "Keeps the target with your corrections.";
            if self.button(use_it, "Use this target", tip, true) {
                let done = HeadphoneAction::FinishImport { device, form };
                self.hands.cans.push(done);
                page.part = Part::Main;
            }
        } else {
            let s = "Choose a device first.";
            self.write(
                end.left_center(),
                Align2::LEFT_CENTER,
                s,
                text(SMALL),
                c.muted,
            );
        }
        let cancel = end.with_min_x(end.right() - 76.0);
        if self.button(cancel, "Cancel", "Forgets the file you opened.", false) {
            self.hands.cans.push(HeadphoneAction::CancelImport);
        }
    }

    /// Whose work this is, and what is kept on the computer.
    fn foot(&mut self, rect: Rect, page: &mut Page, h: &Headphones, plan: &Layout) {
        let g = Arc::clone(&plan.foot);
        let c = self.c;
        self.put(rect.min, Align2::LEFT_TOP, g);
        let line = rect.with_min_y(rect.bottom() - TARGET);
        let mut x = line.left();
        let size = thousands(h.stored_bytes.div_ceil(1000));
        let name = format!("Remove downloads ({size} kB)");
        if page.part == Part::Remove {
            let g = self.line(REMOVE, bold(BODY), c.ink, line.width() - 180.0);
            self.put(line.left_center(), Align2::LEFT_CENTER, g);
            let keep = line.with_min_x(line.right() - 72.0);
            let tip = "Changes nothing.";
            let keeps = self.button(keep, "Keep", tip, false);
            let remove = keep
                .translate(vec2(-92.0, 0.0))
                .with_max_x(keep.left() - 8.0);
            let tip = "Removes them from this computer. Targets that you imported stay.";
            let removes = self.button(remove, "Remove", tip, true);
            if removes {
                self.hands.cans.push(HeadphoneAction::RemoveDownloads);
            }
            if keeps || removes {
                let next = if keeps { &name } else { "Licence" };
                self.go(page, Part::Main, ("button", next));
            }
            return;
        }
        let mut button = |kit: &mut Self, name: &str, tip: &str| {
            let wide = kit.line(name, bold(BODY), c.ink, 1e4).size().x.ceil() + 24.0;
            let at = Rect::from_min_size(pos2(x, line.top()), vec2(wide, TARGET));
            x += wide + 8.0;
            kit.button(at, name, tip, false)
        };
        if !h.licence.is_empty() && button(self, "Licence", "Shows the licence of AutoEq in full.")
        {
            self.go(page, Part::Licence, ("button", "Back"));
        }
        let tip = "Gets the correction of the picked headphone from GitHub once more.";
        let again = h.active().is_some() && h.downloading.is_none();
        if again && button(self, "Download again", tip) {
            self.hands.cans.push(HeadphoneAction::Refresh);
        }
        let tip = "Removes every downloaded correction from this computer. It asks once more.";
        if h.removable() && button(self, &name, tip) {
            // The harmless answer is the one that the Enter key gives.
            self.go(page, Part::Remove, ("button", "Keep"));
        }
    }

    fn licence(&mut self, rect: Rect, page: &mut Page, h: &Headphones) {
        let (rect, back) = self.part(rect, "Licence of AutoEq", "Goes back to the headphones.");
        self.scroll(rect, "licence", |kit| {
            let ink = kit.c.ink;
            let g = kit.lines(&h.licence, text(SMALL), ink, rect.width() - BAR);
            let (_, at) = kit.ui.allocate_space(g.size());
            kit.put(at.min, Align2::LEFT_TOP, g);
        });
        if back {
            self.go(page, Part::Main, ("button", "Licence"));
        }
    }
}
