//! Drives the whole window without a screen: what it draws, where, and what it reports.

use crate::scene::pictures::support::Offscreen;
use crate::sheets::Sheet;
use crate::theme::Colors;
use crate::widgets::Spot;
use crate::*;
use Control::{Angle, BandFrequency, BandGain, BandOn, BandQ, HeadphonesOnly, Height, Level};
use egui::{
    Color32, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Shape,
    ViewportId, pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

mod app;
mod cans;
mod films;

const SIZES: [[f32; 2]; 6] = [
    LEAST_SIZE,
    [900.0, 1050.0],
    [1010.0, 600.0],
    DEFAULT_SIZE,
    [1700.0, 560.0],
    [1700.0, 1050.0],
];

struct Rig {
    ctx: egui::Context,
    window: Window,
    model: Model,
    size: [f32; 2],
    scale: f32,
    time: f64,
    shapes: Vec<egui::epaint::ClippedShape>,
    textures: egui::TexturesDelta,
    /// When egui wants to be called again.
    again: Duration,
    /// Does what a host does with an action.
    obeys: bool,
    /// Whether the window has the keyboard.
    focused: bool,
    /// What the page of the headphones reported.
    cans: Vec<HeadphoneAction>,
    /// What the page of the films reported.
    films: Vec<FilmAction>,
}

impl Rig {
    fn new(view: View, model: Model) -> Self {
        Self::sized(view, model, DEFAULT_SIZE, 1.0)
    }

    fn sized(view: View, model: Model, size: [f32; 2], scale: f32) -> Self {
        let ctx = egui::Context::default();
        setup(&ctx);
        let mut rig = Self {
            ctx,
            window: Window::new(view),
            model,
            size,
            scale,
            time: 0.0,
            shapes: Vec::new(),
            textures: Default::default(),
            again: Duration::MAX,
            obeys: true,
            focused: true,
            cans: Vec::new(),
            films: Vec::new(),
        };
        rig.frames(3);
        rig
    }

    fn frame_with(&mut self, events: Vec<Event>, modifiers: Modifiers) -> Vec<Action> {
        self.time += 1.0 / 60.0;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size.into())),
            time: Some(self.time),
            events,
            modifiers,
            focused: self.focused,
            ..RawInput::default()
        };
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.native_pixels_per_point = Some(self.scale);
        }
        let mut out = Vec::new();
        let (window, model) = (&mut self.window, &self.model);
        let full = self.ctx.run(input, |ctx| out = window.show(ctx, model));
        self.cans.extend(self.window.headphone_actions());
        self.films.extend(self.window.film_actions());
        self.shapes = full.shapes;
        self.textures.append(full.textures_delta);
        self.again = full.viewport_output[&ViewportId::ROOT].repaint_delay;
        if self.obeys {
            for action in &out {
                match *action {
                    Action::Set(control, v) => self.model.set(control, v),
                    Action::ChooseRoom(room) => self.model.room = room,
                    Action::ChooseLook(look) => self.model.look = look,
                    _ => {}
                }
            }
        }
        out
    }

    fn frame(&mut self, events: Vec<Event>) -> Vec<Action> {
        self.frame_with(events, Modifiers::NONE)
    }

    fn frames(&mut self, n: usize) -> Vec<Action> {
        (0..n).flat_map(|_| self.frame(vec![])).collect()
    }

    fn spots(&self) -> &[Spot] {
        &self.window.hands.spots
    }

    fn spot(&self, name: &str) -> Spot {
        let found = self.spots().iter().find(|s| s.name == name);
        found
            .unwrap_or_else(|| panic!("no {name:?} among {:#?}", self.spots()))
            .clone()
    }

    fn at(&self, name: &str) -> Pos2 {
        self.spot(name).rect.center()
    }

    /// One click, in two frames as in life.
    fn click_at(&mut self, at: Pos2) -> Vec<Action> {
        let mut out = self.frame(vec![Event::PointerMoved(at), button(at, true)]);
        out.extend(self.frame(vec![button(at, false)]));
        out
    }

    fn click(&mut self, name: &str) -> Vec<Action> {
        let mut out = self.click_at(self.at(name));
        out.extend(self.rest());
        out
    }

    /// Long enough for the next click to be a new one.
    fn rest(&mut self) -> Vec<Action> {
        self.frames(40)
    }

    fn drag(&mut self, from: Pos2, steps: &[(f32, f32)], modifiers: Modifiers) -> Vec<Action> {
        let mut out = self.frame_with(vec![Event::PointerMoved(from)], modifiers);
        out.extend(self.frame_with(vec![], modifiers));
        out.extend(self.frame_with(vec![button(from, true)], modifiers));
        let mut at = from;
        for step in steps {
            at += vec2(step.0, step.1);
            out.extend(self.frame_with(vec![Event::PointerMoved(at)], modifiers));
        }
        out.extend(self.frame_with(vec![], modifiers));
        assert!(
            !out.iter().any(|a| matches!(a, Action::End(_))),
            "ended while the button is down: {out:?}"
        );
        out.extend(self.frame_with(vec![button(at, false)], modifiers));
        out.extend(self.rest());
        out
    }

    fn press(&mut self, key: Key) -> Vec<Action> {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![event(true), event(false)])
    }

    fn typed(&mut self, s: &str) -> Vec<Action> {
        self.frame(vec![Event::Text(s.into())])
    }

    fn focus(&mut self, name: &str) {
        let id = self.spot(name).id;
        self.ctx.memory_mut(|m| m.request_focus(id));
        self.frame(vec![]);
    }

    /// Text on the window with its place and whether it was cut short.
    fn texts(&self) -> Vec<(String, Rect, bool)> {
        fn collect(shape: &Shape, clip: Rect, out: &mut Vec<(String, Rect, bool)>) {
            match shape {
                Shape::Vec(all) => all.iter().for_each(|s| collect(s, clip, out)),
                Shape::Text(t) if !t.galley.text().is_empty() => {
                    let r = t.galley.rect.translate(t.pos.to_vec2()).intersect(clip);
                    if r.is_positive() {
                        out.push((t.galley.text().into(), r, t.galley.elided));
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in &self.shapes {
            collect(&s.shape, s.clip_rect, &mut out);
        }
        out
    }

    /// Where a tip is, with the part that the edge of the window cuts off.
    fn tip(&self, tip: &str) -> Option<Rect> {
        self.shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == tip => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
    }

    fn says(&self, part: &str) -> bool {
        self.texts().iter().any(|t| t.0.contains(part))
    }

    /// Nothing overlaps, leaves the window, or is too small to click.
    fn check(&self, what: &str) {
        let window = Rect::from_min_size(Pos2::ZERO, self.size.into()).expand(0.1);
        let texts = self.texts();
        assert!(texts.len() > 8, "{what}: hardly any text");
        let apart = |a: Rect, b: Rect| !a.shrink(0.6).intersects(b.shrink(0.6));
        for (i, (s, r, _)) in texts.iter().enumerate() {
            assert!(window.contains_rect(*r), "{what}: {s:?} leaves at {r}");
            for (t, q, _) in &texts[..i] {
                assert!(apart(*r, *q), "{what}: {s:?} {r} lies on {t:?} {q}");
            }
            for spot in self.spots() {
                let inside = spot.rect.expand(0.6).contains_rect(*r);
                assert!(
                    spot.cut || inside || apart(*r, spot.rect),
                    "{what}: {s:?} {r} lies across {spot:?}"
                );
            }
        }
        for (i, a) in self.spots().iter().enumerate() {
            if self.model.app.is_some() && a.cut && !a.rect.is_positive() {
                continue; // The column of an app scrolls, and this is out of sight.
            }
            assert!(window.contains_rect(a.rect), "{what}: {a:?} leaves");
            assert!(!a.name.is_empty() && a.tip.len() > 10, "{what}: {a:?}");
            assert!(
                a.cut || a.rect.size().min_elem() > 27.9,
                "{what}: too small: {a:?}"
            );
            for b in &self.spots()[..i] {
                assert!(apart(a.rect, b.rect), "{what}: {a:?} lies on {b:?}");
                assert_ne!(a.id, b.id, "{what}");
            }
        }
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn wheel(lines: f32) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        modifiers: Modifiers::NONE,
    }
}

fn response() -> Arc<Response> {
    let mut paths: [Vec<f32>; 4] = std::array::from_fn(|_| vec![0.0; 16_800]);
    for (k, path) in paths.iter_mut().enumerate() {
        for (i, s) in path.iter_mut().enumerate().skip(40 + 11 * (k % 3)) {
            *s = 0.9998f32.powi(i as i32);
        }
    }
    Arc::new(Response {
        sample_rate: 48_000.0,
        paths,
    })
}

fn model() -> Model {
    let room = |name: &str| Room {
        name: name.into(),
        credit: Some(
            "Impulse responses captured by several people with long names (an institute of \
             communication systems, in cooperation with a broadcaster, 2012; an archive, CC BY \
             4.0). This line is as long as a real one."
                .into(),
        ),
        width_m: Some(5.57),
        depth_m: Some(6.85),
        height_m: Some(2.47),
        ear_height_m: Some(1.27),
        speaker_angle_deg: Some(30.0),
        rough_angle: true,
        note: Some("The room is not quite a rectangle. The speaker distance is not known.".into()),
        ..Room::default()
    };
    Model {
        rooms: Arc::new([
            room("WDR Control Room 1 (100 ms)"),
            room("WDR Control Room 1 (full, 0.35 s)"),
            room("WDR Control Room 7 (100 ms)"),
            room("WDR Control Room 7 (50 ms)"),
            room("WDR Control Room 7 (full, 0.4 s)"),
        ]),
        level_db: -12.0,
        response: Some(response()),
        correction: Correction {
            on: true,
            name: Some("Some Headphones 560 (with other pads)".into()),
            ..Correction::default()
        },
        ear_file: Some("a_rather_long_name_of_an_ear_file_48k.sofa".into()),
        ..Model::default()
    }
}

fn at(left: [f32; 2], right: [f32; 2]) -> Model {
    let place = |[azimuth_deg, height_deg]: [f32; 2]| Place {
        azimuth_deg,
        height_deg,
    };
    Model {
        left: place(left),
        right: place(right),
        ..model()
    }
}

/// States that change what stands where.
fn states() -> Vec<(&'static str, Model)> {
    let plain = model();
    let measured = Model {
        room: Some(1),
        ..plain.clone()
    };
    let mut known = measured.clone();
    let mut rooms = known.rooms.to_vec();
    rooms[1].speaker_distance_m = Some(2.4);
    rooms[1].speaker_height_deg = Some(-12.0);
    known.rooms = rooms.into();
    let mut bare = measured.clone();
    bare.rooms = Arc::new([
        Room {
            name: "A".into(),
            ..Room::default()
        },
        Room {
            name: "A room whose maker could not stop writing its name before the end".into(),
            ..Room::default()
        },
    ]);
    vec![
        ("plain", plain.clone()),
        ("measured", measured.clone()),
        ("measured, all known", known),
        ("measured, nothing known", bare),
        ("unequal", at([-24.5, -10.5], [41.5, 12.5])),
        ("narrow", at([0.0, 45.0], [0.0, 45.0])),
        ("wide and low", at([-90.0, -45.0], [90.0, -45.0])),
        ("crossed", at([20.0, 0.0], [-20.0, 0.0])),
        (
            "off with a notice",
            Model {
                headphones_only: true,
                busy: true,
                notice: Some(
                    "The ear file could not be read: it holds no measurement for the directions \
                     in front of the listener."
                        .into(),
                ),
                ..measured
            },
        ),
        (
            "nothing loaded",
            Model {
                rooms: Arc::new([]),
                ..Model::default()
            },
        ),
        (
            "room and ear file gone",
            Model {
                room_missing: true,
                response: None,
                ear_file_failed: true,
                notice: Some(
                    "Could not play room gone.wav: the file is not there. Could not load \
                     ears.sofa: the file is not there."
                        .into(),
                ),
                ..plain
            },
        ),
    ]
}

#[test]
fn nothing_overlaps_or_leaves_the_window() {
    for (state, model) in states() {
        for size in SIZES {
            for scale in [1.0, 1.5, 2.0] {
                for view in View::ALL {
                    for simple in [false, true] {
                        if simple && view != View::Seat {
                            continue;
                        }
                        let what = format!("{state}, {view:?}, {size:?} x {scale}, {simple}");
                        let mut rig = Rig::sized(view, model.clone(), size, scale);
                        if simple {
                            rig.window.use_simple_picture("test");
                            rig.frames(2);
                        }
                        rig.check(&what);
                    }
                }
                for sheet in [Sheet::Rooms, Sheet::Correction] {
                    let mut rig = Rig::sized(View::Seat, model.clone(), size, scale);
                    rig.window.sheet = Some(sheet);
                    rig.frames(3);
                    rig.check(&format!("{state}, {sheet:?}, {size:?} x {scale}"));
                }
            }
        }
    }
}

/// The check above has to be able to fail.
#[test]
fn the_overlap_check_sees_a_window_that_is_too_small() {
    for (model, size) in [(model(), [700.0, 400.0]), (app::model(), [500.0, 300.0])] {
        let rig = Rig::sized(View::Seat, model, size, 1.0);
        let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.check("small")));
        assert!(seen.is_err());
    }
}

#[test]
fn a_list_too_long_for_the_page_scrolls() {
    let mut many = model();
    let one = many.rooms[0].clone();
    many.rooms = (0..30)
        .map(|i| Room {
            name: format!("Room {i}"),
            ..one.clone()
        })
        .collect();
    let mut rig = Rig::sized(View::Seat, many, LEAST_SIZE, 1.0);
    rig.window.sheet = Some(Sheet::Rooms);
    rig.frames(3);
    rig.focus("Room 25");
    assert!(rig.spot("Room 25").cut);
    rig.press(Key::Tab);
    rig.frames(60);
    assert!(!rig.spot("Room 26").cut);
    assert_eq!(rig.click("Room 26"), [Action::ChooseRoom(Some(26))]);
}

#[test]
fn names_are_complete_at_the_usual_size() {
    let mut rig = Rig::new(View::Seat, model());
    rig.model.correction.name = Some("Example headphones".into());
    rig.model.ear_file = Some("example.sofa".into());
    for room in 0..5 {
        rig.model.room = Some(room);
        rig.frames(2);
        let name = rig.model.rooms[room].name.clone();
        assert!(rig.says(&name), "{name}");
        assert!(rig.texts().iter().all(|t| !t.2), "{:?}", rig.texts());
    }
}

/// The changes of one control: whole gestures only, with at least `sets` values. Returns the last.
#[track_caller]
fn whole(actions: &[Action], control: Control, sets: usize) -> f32 {
    let (lo, hi, _) = control.range();
    let (mut held, mut n, mut last) = (false, 0, f32::NAN);
    for a in actions {
        match *a {
            Action::Begin(c) if c == control => {
                assert!(!held, "begins twice: {actions:?}");
                held = true;
            }
            Action::Set(c, v) if c == control => {
                assert!(held, "set outside a gesture: {actions:?}");
                assert!((lo..=hi).contains(&v) && v != last, "{actions:?}");
                (n, last) = (n + 1, v);
            }
            Action::End(c) if c == control => {
                assert!(held, "ends without a beginning: {actions:?}");
                held = false;
            }
            _ => {}
        }
    }
    assert!(!held && n >= sets, "{control:?}: {actions:?}");
    last
}

fn begins(actions: &[Action]) -> usize {
    let is = |a: &&Action| matches!(a, Action::Begin(_));
    actions.iter().filter(is).count()
}

/// Name on the window, control, and a value to type.
fn numbers() -> Vec<(String, Control, &'static str, f32)> {
    let mut all = vec![
        ("Angle".into(), Angle, "42.5", 42.5),
        ("Height".into(), Height, "-7", -7.0),
        ("Level".into(), Level, "-6,5 dB", -6.5),
    ];
    for i in 0..10 {
        let n = i + 1;
        all.extend([
            (
                format!("Band {n} frequency"),
                BandFrequency(i),
                "2.5 k",
                2500.0,
            ),
            (format!("Band {n} gain"), BandGain(i), "+3.4", 3.4),
            (format!("Band {n} Q"), BandQ(i), "99", 10.0),
        ]);
    }
    all
}

fn rig_for(control: Control, view: View) -> Rig {
    let mut rig = Rig::new(view, model());
    if !matches!(control, Angle | Height | Level) {
        rig.window.sheet = Some(Sheet::Correction);
        rig.frames(2);
    }
    rig
}

#[test]
fn begin_set_and_end_come_in_order_from_every_number() {
    for (name, control, typed, value) in numbers() {
        let home = control.range().2;
        let main = matches!(control, Angle | Height | Level);
        for (view, handle) in [
            (View::Seat, format!("{name} value")),
            (View::Knobs, format!("{name} value")),
            (View::Seat, name.clone()),
            (View::Knobs, name.clone()),
        ] {
            if !main && (view == View::Knobs || handle == name) {
                continue;
            }
            let rig = || rig_for(control, view);
            let what = format!("{view:?} {handle}");

            let mut r = rig();
            let out = r.drag(r.at(&handle), &[(6.0, -9.0); 5], Modifiers::NONE);
            let v = whole(&out, control, 2);
            assert_eq!(begins(&out), 1, "{what}: {out:?}");
            assert_eq!(r.model.value(control), v, "{what}");

            let mut r = rig();
            let mut out = r.frame(vec![Event::PointerMoved(r.at(&handle))]);
            out.extend(r.frame(vec![wheel(1.0)]));
            out.extend(r.rest());
            let before = model().value(control);
            assert!(whole(&out, control, 1) > before, "{what}");
            assert_eq!(out.len(), 3, "{what}: {out:?}");

            let mut r = rig();
            r.model.set(control, value);
            r.frames(2);
            let at = r.at(&handle);
            let mut out = r.click_at(at);
            out.extend(r.click_at(at));
            out.extend(r.rest());
            assert_eq!(whole(&out, control, 1), home, "{what}: {out:?}");
            assert_eq!(r.model.value(control), home, "{what}");

            let mut r = rig();
            r.focus(&handle);
            let mut out = r.press(Key::ArrowUp);
            out.extend(r.rest());
            assert!(whole(&out, control, 1) > before, "{what}");
            let mut out = r.press(Key::Delete);
            out.extend(r.rest());
            assert_eq!(whole(&out, control, 1), home, "{what}");
            let mut out = r.typed(&typed.trim_start_matches('+')[..1]);
            out.extend(r.frame(vec![]));
            out.extend(r.typed(&typed.trim_start_matches('+')[1..]));
            assert!(out.is_empty(), "{what}: {out:?}");
            out.extend(r.press(Key::Enter));
            out.extend(r.rest());
            assert_eq!(whole(&out, control, 1), value, "{what}");
        }

        // A click on the number itself opens it too, and Escape changes nothing.
        let mut r = rig_for(control, View::Seat);
        let box_name = format!("{name} value");
        for (key, changes) in [(Key::Escape, false), (Key::Enter, true)] {
            assert!(r.click(&box_name).is_empty(), "{name}");
            assert!(r.window.hands.editing(), "{name}");
            r.check(&name);
            let mut out = r.typed(typed);
            out.extend(r.press(key));
            out.extend(r.rest());
            assert!(!r.window.hands.editing());
            if changes {
                assert_eq!(whole(&out, control, 1), value, "{name}");
            } else {
                assert!(out.is_empty(), "{name}: {out:?}");
            }
        }
    }
}

#[test]
fn speakers_can_be_dragged_in_the_pictures() {
    for (view, name, outward) in [
        (View::Seat, "Left speaker", -1.0),
        (View::Seat, "Right speaker", 1.0),
        (View::Plan, "Left speaker", -1.0),
        (View::Plan, "Right speaker", 1.0),
        (View::Knobs, "Right speaker", 1.0),
    ] {
        let mut r = Rig::new(view, model());
        let out = r.drag(r.at(name), &[(outward * 5.0, 0.0); 8], Modifiers::NONE);
        assert!(whole(&out, Angle, 3) > 30.0, "{view:?} {name}");
        assert!(!out.contains(&Action::Begin(Height)), "{out:?}");

        let mut r = Rig::new(view, at([-50.0, 9.0], [50.0, 9.0]));
        let at = r.at(name);
        let mut out = r.click_at(at);
        out.extend(r.click_at(at));
        out.extend(r.rest());
        assert_eq!(whole(&out, Angle, 1), 30.0);
        assert_eq!(whole(&out, Height, 1), 0.0);

        let mut r = Rig::new(view, model());
        r.focus(name);
        let key = [Key::ArrowLeft, Key::ArrowRight][usize::from(outward > 0.0)];
        assert_eq!(whole(&r.press(key), Angle, 1), 31.0);
    }
    for (step, up) in [(-6.0, true), (6.0, false)] {
        let mut r = Rig::new(View::Seat, model());
        let out = r.drag(r.at("Right speaker"), &[(0.0, step); 8], Modifiers::NONE);
        assert_eq!(whole(&out, Height, 2) > 0.0, up);
        assert!(!out.contains(&Action::Begin(Angle)), "{out:?}");
        let both = [(9.0, -step), (9.0, -step), (9.0, -step)];
        let out = r.drag(r.at("Right speaker"), &both, Modifiers::NONE);
        whole(&out, Height, 1);
        whole(&out, Angle, 1);
    }
}

/// The speaker has to stay under the pointer.
#[test]
fn a_dragged_speaker_follows_the_pointer() {
    let mut r = Rig::new(View::Seat, model());
    let from = r.at("Right speaker");
    let step = vec2(-9.0, -4.0);
    r.drag(from, &[(step.x, step.y); 5], Modifiers::SHIFT);
    let off = r.at("Right speaker") - from - step * 5.0;
    assert!(off.length() < 5.0, "{off:?}");
}

#[test]
fn switches_and_choices_report_whole_changes() {
    let mut r = Rig::new(View::Seat, model());
    assert_eq!(whole(&r.click("Headphones only"), HeadphonesOnly, 1), 1.0);
    assert!(r.says("The speakers are off"));
    assert!(r.click("Headphones only").is_empty(), "it is already on");
    assert_eq!(whole(&r.click("Speakers"), HeadphonesOnly, 1), 0.0);

    r.click("Headphones");
    assert_eq!(r.window.sheet, Some(Sheet::Correction));
    let none = "None, my headphones already correct themselves";
    assert_eq!(whole(&r.click(none), Control::Correction, 1), 0.0);
    assert_eq!(
        whole(&r.click("Correct my headphones"), Control::Correction, 1),
        1.0
    );
    assert_eq!(r.click("Import curve"), [Action::ImportCorrection]);
    for i in 0..10u8 {
        let on = format!("Band {} on", i + 1);
        assert_eq!(whole(&r.click(&on), BandOn(i), 1), 1.0);
        assert_eq!(whole(&r.click(&on), BandOn(i), 1), 0.0);
        let kind = format!("Band {} type", i + 1);
        assert!(r.click(&kind).is_empty());
        for (k, one) in BandKind::ALL.into_iter().enumerate() {
            let s = r.spot(one.name());
            assert!(s.rect.height() > 27.9);
            assert!(Rect::from_min_size(Pos2::ZERO, r.size.into()).contains_rect(s.rect));
            if k == 7 {
                assert_eq!(whole(&r.click(one.name()), Control::BandKind(i), 1), 7.0);
            }
        }
        r.focus(&kind);
        let mut out = r.press(Key::ArrowDown);
        out.extend(r.rest());
        assert_eq!(whole(&out, Control::BandKind(i), 1), 6.0);
    }
    r.click("Done");
    assert_eq!(r.window.sheet, None);
    // "Ears" is also the name of a view.
    let id = egui::Id::new("headstage").with(("row", "Ears"));
    let at = r.spots().iter().find(|s| s.id == id).unwrap().rect.center();
    assert_eq!(r.click_at(at), [Action::OpenEarFile]);
}

#[test]
fn type_menus_fit_into_the_smallest_window() {
    for i in [1, 5, 6, 10] {
        let mut r = Rig::sized(View::Seat, model(), LEAST_SIZE, 1.0);
        r.click("Headphones");
        r.click(&format!("Band {i} type"));
        let window = Rect::from_min_size(Pos2::ZERO, r.size.into());
        for one in BandKind::ALL {
            let s = r.spot(one.name());
            assert!(!s.cut && window.contains_rect(s.rect), "{i}: {s:?}");
        }
    }
}

#[test]
fn rooms_looks_and_views_are_reported() {
    let mut r = Rig::new(View::Seat, model());
    r.click("Room");
    assert!(r.says("CC BY"), "the credit can be read");
    let name = "WDR Control Room 7 (50 ms)";
    assert_eq!(r.click(name), [Action::ChooseRoom(Some(3))]);
    assert!(r.click(name).is_empty(), "it already plays");
    r.press(Key::Escape);
    r.frame(vec![]);
    assert_eq!(r.window.sheet, None);
    for part in [
        "About 30°",
        "Not recorded",
        "Fixed:",
        "not a photo of this studio",
        "Not used here",
    ] {
        assert!(r.says(part), "{part}");
    }
    assert!(r.spots().iter().all(|s| s.name != "Angle"));
    r.click("Room");
    assert_eq!(r.click("No room"), [Action::ChooseRoom(None)]);

    assert_eq!(r.click("Paper"), [Action::ChooseLook(Look::Paper)]);
    for view in [View::Plan, View::Ears, View::Knobs, View::Seat] {
        let id = egui::Id::new("headstage").with(("segment", view.name()));
        let spot = r.spots().iter().find(|s| s.id == id).unwrap();
        let mut out = r.click_at(spot.rect.center());
        out.extend(r.rest());
        assert_eq!(out, [Action::ChooseView(view)]);
        assert_eq!(r.window.view(), view);
    }
}

/// The picture must not claim speakers that nobody hears.
#[test]
fn the_seat_only_speaks_of_speakers_that_are_heard() {
    let claim = "You hear the speakers' angle";
    assert!(Rig::new(View::Seat, model()).says(claim));
    let off = Model {
        headphones_only: true,
        ..model()
    };
    let nothing = Model {
        response: None,
        ear_file: None,
        ..model()
    };
    let failed = Model {
        response: None,
        ear_file_failed: true,
        ..model()
    };
    for (what, model) in [("off", off), ("no file", nothing), ("failed", failed)] {
        for angle in [30.0, 5.0] {
            let mut r = Rig::new(View::Seat, model.clone());
            r.model.set(Angle, angle);
            r.frames(2);
            assert!(r.says("Illustration."), "{what}");
            assert!(!r.says(claim) && !r.says("the sound does not"), "{what}");
        }
    }
}

#[test]
fn a_missing_room_can_be_let_go() {
    let mut r = Rig::new(View::Seat, model());
    r.click("Room");
    assert!(r.says("In use"));
    assert!(r.click("No room").is_empty(), "nothing to let go");
    r.model.room_missing = true;
    r.frames(2);
    assert!(!r.says("In use"));
    assert_eq!(r.click("No room"), [Action::ChooseRoom(None)]);
}

#[test]
fn a_failed_ear_file_is_not_named_as_if_it_played() {
    let mut r = Rig::new(View::Seat, model());
    r.model.ear_file = Some("ears.sofa".into());
    r.frames(2);
    assert!(r.says("ears.sofa") && !r.says("Not loaded"));
    r.model.ear_file_failed = true;
    r.model.response = None;
    r.frames(2);
    assert!(!r.says("ears.sofa") && r.says("Not loaded"));
}

/// In the smallest window the names are shorter, but still say which room it is.
#[test]
fn short_names_of_rooms_keep_what_tells_them_apart() {
    let mut r = Rig::sized(View::Seat, model(), LEAST_SIZE, 1.0);
    let mut seen: Vec<String> = Vec::new();
    for (room, wanted) in [
        "Room 1 (100 ms)",
        "Room 1 (full, 0.35 s)",
        "Room 7 (100 ms)",
        "Room 7 (50 ms)",
        "Room 7 (full, 0.4 s)",
    ]
    .into_iter()
    .enumerate()
    {
        r.model.room = Some(room);
        r.frames(2);
        let at = r.spot("Room").rect;
        let texts = r.texts();
        let shown = texts.iter().find(|t| at.contains_rect(t.1)).unwrap();
        assert!(shown.0.ends_with(wanted) && !shown.2, "{shown:?}");
        assert!(!shown.0.contains('…') && !seen.contains(&shown.0));
        seen.push(shown.0.clone());
    }
}

/// Without space for it, the page says where the curve went.
#[test]
fn the_correction_curve_is_there_or_missed_aloud() {
    for (size, curve) in [
        (LEAST_SIZE, false),
        ([1010.0, 600.0], false),
        ([900.0, 700.0], true),
        ([900.0, 1050.0], true),
        (DEFAULT_SIZE, true),
    ] {
        let mut r = Rig::sized(View::Seat, model(), size, 1.0);
        r.window.sheet = Some(Sheet::Correction);
        r.frames(3);
        r.check(&format!("{size:?}"));
        assert_eq!(r.says("10 kHz"), curve, "{size:?}");
        assert_eq!(r.says("to see the curve"), !curve, "{size:?}");
        assert!(!r.spot("Band 10 Q value").cut, "{size:?}: all bands fit");
    }
}

#[test]
fn unequal_speakers_show_both_numbers() {
    let mut r = Rig::new(View::Seat, at([-24.0, 0.0], [41.0, 12.0]));
    assert!(r.says("24° | 41°") && r.says("0° | +12°"));
    assert!(r.says("Left 24°") && r.says("Right 41°, 12° up"));
    // Their mean is 32.5. Typing exactly that still makes them equal.
    r.focus("Angle value");
    r.typed("32.5");
    r.frame(vec![]);
    whole(&r.press(Key::Enter), Angle, 1);
}

#[test]
fn closing_the_window_ends_a_change() {
    let mut r = Rig::new(View::Seat, model());
    let at = r.at("Level");
    r.frame(vec![Event::PointerMoved(at)]);
    let mut out = r.frame(vec![button(at, true)]);
    out.extend(r.frame(vec![Event::PointerMoved(at + vec2(30.0, 0.0))]));
    assert!(!out.contains(&Action::End(Level)));
    out.extend(r.window.finish());
    whole(&out, Level, 1);
    assert!(r.window.finish().is_empty());
}

#[test]
fn a_change_ends_when_its_control_goes_away() {
    let mut r = Rig::new(View::Seat, model());
    let at = r.at("Angle");
    r.frame(vec![Event::PointerMoved(at)]);
    let mut out = r.frame(vec![button(at, true)]);
    out.extend(r.frame(vec![Event::PointerMoved(at + vec2(30.0, 0.0))]));
    r.model.room = Some(0);
    out.extend(r.frames(2));
    whole(&out, Angle, 1);
}

/// A slow host must not make the thumb jump back, and one that says no must win.
#[test]
fn the_window_waits_a_moment_for_the_host() {
    let mut r = Rig::new(View::Seat, model());
    r.obeys = false;
    r.frame(vec![Event::PointerMoved(r.at("Level"))]);
    r.frame(vec![wheel(2.0)]);
    r.frame(vec![]);
    assert!(r.says("−11.0 dB"));
    r.frames(20);
    assert!(r.says("−12.0 dB"));
}

#[test]
fn the_window_rests_when_nothing_changes() {
    for view in View::ALL {
        for (state, model) in states() {
            let mut r = Rig::new(view, model);
            r.frames(5);
            assert_eq!(r.again, Duration::MAX, "{view:?} {state}");
            r.model.level_db = -20.0;
            r.frame(vec![]);
            assert_eq!(r.again, Duration::ZERO, "{view:?} {state}: a change");
            r.frames(5);
            assert_eq!(r.again, Duration::MAX, "{view:?} {state}: after it");
        }
    }
}

#[test]
fn meters_keep_the_window_awake_until_they_lie_still() {
    let mut r = Rig::new(View::Seat, model());
    r.model.peaks = [1.2, 0.5];
    r.frame(vec![]);
    assert_eq!(r.again, Duration::ZERO);
    r.model.peaks = [0.0; 2];
    r.frames(10);
    assert_eq!(r.again, Duration::ZERO, "still falling");
    r.frames(60 * 5);
    assert_eq!(r.again, Duration::MAX);
}

#[test]
fn odd_values_do_no_harm() {
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30];
    for v in odd {
        for view in View::ALL {
            let mut m = at([v, v], [v, v]);
            m.level_db = v;
            let mut odd = m.rooms[0].clone();
            odd.width_m = Some(v);
            odd.height_m = Some(-v);
            odd.ear_height_m = Some(v);
            odd.speaker_angle_deg = Some(v);
            odd.speaker_distance_m = Some(v);
            m.rooms = Arc::new([odd]);
            m.peaks = [v; 2];
            m.correction.bands[0].frequency_hz = v;
            m.correction.bands[1].q = v;
            m.correction.bands[2].gain_db = v;
            let mut r = Rig::new(view, m);
            r.window.sheet = Some(Sheet::Correction);
            r.frames(3);
            r.window.sheet = None;
            for room in [Some(0), Some(99)] {
                r.model.room = room;
                r.frames(5);
                r.model.peaks = [0.0; 2];
                assert!(r.says("Not recorded") == (room == Some(0)));
            }
        }
    }
}

#[test]
fn tips_appear_when_the_pointer_rests() {
    for size in [LEAST_SIZE, [1700.0, 1050.0]] {
        for view in View::ALL {
            let names: Vec<_> = Rig::sized(view, model(), size, 1.0)
                .spots()
                .iter()
                .map(|s| (s.rect.center(), s.tip.clone()))
                .collect();
            for (at, tip) in names {
                let mut r = Rig::sized(view, model(), size, 1.0);
                r.frame(vec![Event::PointerMoved(pos2(1.0, 1.0))]);
                r.frame(vec![Event::PointerMoved(at)]);
                r.frames(5);
                assert!(r.again > Duration::ZERO && r.again < Duration::from_secs(1));
                assert!(!r.says(&tip));
                r.frames(40);
                let window = Rect::from_min_size(Pos2::ZERO, r.size.into());
                assert!(window.contains_rect(r.tip(&tip).expect(&tip)));
                assert_eq!(r.again, Duration::MAX, "{tip}");
                r.click_at(at);
                r.frames(2);
                assert!(!r.says(&tip), "{tip}");
            }
        }
    }
}

/// The window on a real OpenGL context without a screen.
struct Live {
    screen: Offscreen,
    painter: egui_glow::Painter,
}

impl Live {
    /// None if the machine has no OpenGL and says so, as for the pictures of the scene.
    fn open(size: [f32; 2]) -> Option<Self> {
        if std::env::var_os("SEAT_NO_GL").is_some() {
            return None;
        }
        let size = size.map(|v| v as i32);
        // SAFETY: the context stays current on this thread for as long as it is used.
        let screen = unsafe { Offscreen::new(size) }.expect("no OpenGL here; see SEAT_NO_GL");
        let gl = Arc::clone(&screen.gl);
        let painter = egui_glow::Painter::new(gl, "", None, false).unwrap();
        Some(Self { screen, painter })
    }

    fn frames(&mut self, rig: &mut Rig, n: usize) {
        for _ in 0..n {
            rig.frame(vec![]);
            let shapes = rig
                .ctx
                .tessellate(std::mem::take(&mut rig.shapes), rig.scale);
            let size = rig.size.map(|v| (v * rig.scale) as u32);
            let textures = std::mem::take(&mut rig.textures);
            self.painter
                .paint_and_update_textures(size, rig.scale, &shapes, &textures);
        }
    }

    /// How many textures, buffers and programs there are, among the first few hundred names.
    fn objects(&self) -> usize {
        use glow::HasContext;
        let names = (1..400).filter_map(std::num::NonZeroU32::new);
        // SAFETY: as in `open`. Asking for a name that is not in use is allowed.
        let there = |n: std::num::NonZeroU32| unsafe {
            let gl = &self.screen.gl;
            [
                gl.is_texture(glow::NativeTexture(n)),
                gl.is_buffer(glow::NativeBuffer(n)),
                gl.is_program(glow::NativeProgram(n)),
            ]
        };
        names.flat_map(there).filter(|there| *there).count()
    }

    /// Mean brightness of a square in the middle of the stage, 0 to 255.
    fn light(&self) -> f32 {
        use glow::HasContext;
        let mut px = [0u8; 64 * 64 * 4];
        // SAFETY: as in `open`.
        unsafe {
            self.screen.gl.read_pixels(
                200,
                300,
                64,
                64,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut px)),
            );
            assert_eq!(self.screen.gl.get_error(), 0);
        }
        px.iter().map(|v| f32::from(*v)).sum::<f32>() / px.len() as f32
    }
}

#[test]
fn the_live_studio_settles_and_failure_brings_the_simple_picture() {
    let Some(mut live) = Live::open(LEAST_SIZE) else {
        return;
    };
    let mut r = Rig::sized(View::Seat, model(), LEAST_SIZE, 1.0);
    live.frames(&mut r, 60);
    assert_eq!(
        r.again,
        Duration::MAX,
        "the finished picture is still drawn again"
    );
    assert!(live.light() > 80.0, "too dark: {}", live.light());
    r.model.set(Angle, 45.0);
    live.frames(&mut r, 1);
    live.frames(&mut r, 1);
    assert_eq!(r.again, Duration::ZERO);
    live.frames(&mut r, 60);
    assert_eq!(r.again, Duration::MAX);

    // No graphics card makes a picture this wide.
    r.size = [90_000.0, 560.0];
    live.frames(&mut r, 5);
    r.frame(vec![]);
    assert!(r.says("cannot draw the studio"));
    r.size = LEAST_SIZE;
    r.frames(3);
    r.check("after a failure");
    assert_eq!(r.again, Duration::MAX);
    drop(live);
    r.window.finish();

    // Opened again, with new contexts, it gets another chance.
    let mut live = Live::open(LEAST_SIZE).unwrap();
    r.ctx = egui::Context::default();
    r.textures = Default::default();
    setup(&r.ctx);
    live.frames(&mut r, 60);
    r.frame(vec![]);
    assert!(!r.says("cannot draw the studio"));
    assert!(live.light() > 80.0);
}

/// Closing has to give the memory of the studio back while its context still is there.
#[test]
fn closing_frees_the_studio_in_every_view() {
    for (view, sheet) in [
        (View::Seat, None),
        (View::Seat, Some(Sheet::Rooms)),
        (View::Knobs, None),
    ] {
        let Some(mut live) = Live::open(LEAST_SIZE) else {
            return;
        };
        let mut r = Rig::sized(View::Seat, model(), LEAST_SIZE, 1.0);
        assert!(r.window.is_free(), "nothing was drawn yet");
        live.frames(&mut r, 3);
        assert!(!r.window.is_free());
        let kept = live.objects();
        r.window.set_view(view);
        r.window.sheet = sheet;
        live.frames(&mut r, 2);
        assert!(!r.window.is_free(), "a look at another view keeps it");

        r.window.close();
        live.frames(&mut r, 1);
        assert!(r.window.is_free(), "{view:?}, {sheet:?}");
        assert!(live.objects() < kept, "{kept} objects are still there");
        r.window.set_view(View::Seat);
        live.frames(&mut r, 3);
        assert!(r.window.is_free(), "made again while it closes");

        // The next window has it again.
        r.window.finish();
        live.frames(&mut r, 3);
        assert!(!r.window.is_free());
    }
}

/// Contrast after WCAG 2.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    a.max(b) / a.min(b)
}

#[test]
fn all_text_can_be_read_in_every_look() {
    assert!((contrast(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 0.01);
    for look in [Look::Graphite, Look::Green, Look::Paper] {
        let page = Colors::of(look);
        let stage = page.on_stage();
        // Labels in the studio lie on a plate that lets 14% of the picture through.
        let mix = |v: u8| (f32::from(v) * 0.86 + 255.0 * 0.14) as u8;
        let s = stage.bg;
        let plate = Color32::from_rgb(mix(s.r()), mix(s.g()), mix(s.b()));
        for (what, ink, behind) in [
            ("text", page.ink, page.bg),
            ("quiet text", page.muted, page.bg),
            ("chosen", page.bg, page.ink),
            ("selected digits", page.ink, page.line),
            ("stage text", stage.ink, stage.bg),
            ("quiet stage text", stage.muted, stage.bg),
            ("strong button", stage.bg, stage.ink),
            ("left ear", stage.left, stage.bg),
            ("right ear", stage.right, stage.bg),
            ("label over white", stage.ink, plate),
            ("note over white", stage.muted, plate),
        ] {
            let c = contrast(ink, behind);
            assert!(c >= 4.5, "{look:?} {what}: {c:.2}");
        }
    }
}

#[test]
fn the_meters_can_be_seen_in_every_look() {
    for look in [Look::Graphite, Look::Green, Look::Paper] {
        let c = Colors::of(look);
        let mut r = Rig::new(View::Seat, model());
        r.model.look = look;
        r.model.peaks = [0.5, 0.5];
        r.frames(2);
        // What lies under each bar, as drawn.
        let mut behind = None;
        let mut bars = 0;
        for shape in &r.shapes {
            let Shape::Rect(rect) = &shape.shape else {
                continue;
            };
            if rect.rect.height() != 6.0 {
                continue;
            }
            if [c.left, c.right].contains(&rect.fill) {
                let seen = contrast(rect.fill, behind.unwrap());
                assert!(seen >= 3.0, "{look:?}: {seen:.2}");
                bars += 1;
            }
            behind = Some(rect.fill);
        }
        assert_eq!(bars, 2, "{look:?}");
        assert!(contrast(c.stage_ink, c.meter) >= 3.0, "the mark at the end");
    }
}

#[test]
fn a_window_without_fonts_does_not_fail() {
    let ctx = egui::Context::default();
    let mut window = Window::default();
    for _ in 0..3 {
        let _ = ctx.run(RawInput::default(), |ctx| {
            window.show(ctx, &Model::default());
        });
    }
}
