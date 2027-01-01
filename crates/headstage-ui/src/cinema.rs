//! The page of an app for films in 5.1 and 7.1: the seven speakers from above, what plays, the
//! film rooms and how to set up a player.

use crate::films::FILM_SPEAKERS;
use crate::sheets::size;
use crate::side::QUIETEST;
use crate::theme::{BODY, HEADING, SMALL, bold, text};
use crate::widgets::{Kit, number, show_tip};
use crate::window::FALL;
use crate::{App, FilmAction, Films, RoomState};
use egui::epaint::EllipseShape;
use egui::{
    Align2, Galley, Pos2, Rect, ScrollArea, Sense, Shape, Stroke, StrokeKind, UiBuilder, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};
use std::sync::Arc;
use std::time::Duration;

const TITLE: &str = "Films in 5.1 and 7.1";
const SENTENCE: &str = "Pick \"Open Headstage films (7.1)\" as the sound output in your player. \
     The film then plays from seven speakers around you.";
const OFF: &str = "The room is off: you hear a plain stereo mix.";
const NO_ROOMS: &str = "No film rooms: films play as a plain stereo mix until there is one.";
const MAKE: &str = "To make them, run this in the folder of the source code: python3 \
     tools/make_rooms.py --film";
const NOT_LOADED: &str = "No film room is loaded: you hear a plain stereo mix.";
const NOTHING: &str = "Nothing is playing here yet";
const SET_UP: &str = "How to set your player";
const FOOT: &str = "Height channels are not decoded. The bass channel plays through both front \
     speakers.";

/// In the order of [`FILM_SPEAKERS`].
const NAMES: [&str; FILM_SPEAKERS] = [
    "Front left",
    "Front right",
    "Centre",
    "Side left",
    "Side right",
    "Back left",
    "Back right",
];
/// The meters of the speakers and, after them, of the bass channel.
const METERS: usize = FILM_SPEAKERS + 1;

/// The picture stands beside the rooms from this width on.
const WIDE: f32 = 600.0;
/// Next to a scroll bar.
const BAR: f32 = 14.0;
/// Height of a film room in the list.
const CARD: f32 = 52.0;
/// Between two pictures of moving speakers: at most 30 a second.
const FRAME: Duration = Duration::from_millis(34);
/// The picture is this high in a narrow window, and at least this high beside the rooms.
const PICTURE: f32 = 270.0;

/// The meters of the page, which are kept between frames.
pub(crate) struct FilmPage {
    /// Level shown per speaker and for the bass channel, dB.
    pub db: [f32; METERS],
    time: f64,
}

impl Default for FilmPage {
    fn default() -> Self {
        Self {
            db: [QUIETEST; METERS],
            time: 0.0,
        }
    }
}

impl FilmPage {
    /// Takes in the levels. While the page is shut its meters rest and ask for nothing.
    pub fn listen(&mut self, ctx: &egui::Context, films: Option<&Films>, now: f64, away: Duration) {
        let pace = if away.is_zero() { FRAME } else { away };
        let dt = (now - self.time).clamp(0.0, pace.as_secs_f64().max(0.25)) as f32;
        self.time = now;
        let Some(films) = films else {
            self.db = [QUIETEST; METERS];
            return;
        };
        let peaks = films.levels.iter().chain([&films.bass]);
        for (old, peak) in self.db.iter_mut().zip(peaks) {
            let new = if *peak > 0.0 {
                20.0 * peak.log10()
            } else {
                QUIETEST
            };
            let db = new.max(*old - FALL * dt).clamp(QUIETEST, 0.0);
            // A falling meter has to be drawn again until it lies still.
            if db != *old {
                ctx.request_repaint_after(pace);
            }
            *old = db;
        }
    }
}

impl Films {
    /// For the row in the side column.
    pub(crate) fn state(&self) -> &'static str {
        match (&self.playing, self.rooms.is_empty()) {
            (_, true) => "No film rooms",
            (None, _) => "Ready",
            (Some(player), _) => match player.channels {
                Some(6) => "Playing 5.1",
                Some(8) => "Playing 7.1",
                _ => "Playing",
            },
        }
    }

    fn who(&self) -> String {
        let Some(player) = &self.playing else {
            return NOTHING.into();
        };
        match player.channels {
            None => format!("{} is playing", player.name),
            Some(1) => format!("{} is playing, 1 channel", player.name),
            Some(n) => format!("{} is playing, {n} channels", player.name),
        }
    }
}

/// Where a speaker stands, in words.
fn place(angle: f32) -> String {
    let number = number(angle.abs(), 0);
    match () {
        () if number == "0" => "straight ahead".into(),
        () if angle < 0.0 => format!("{number}° to the left"),
        () => format!("{number}° to the right"),
    }
}

/// What has to be said before anything else: why this is not seven speakers, and since when.
fn trouble(app: &App, films: &Films) -> Option<String> {
    if films.rooms.is_empty() {
        Some(if films.folder.is_empty() {
            format!("{NO_ROOMS}\n{MAKE}")
        } else {
            format!(
                "{NO_ROOMS}\n{MAKE}\nFilm rooms belong in this folder: {}",
                films.folder
            )
        })
    } else if app.room != RoomState::On {
        Some(format!("{OFF}\n{}", app.room.words()))
    } else if films.room.is_none() {
        Some(NOT_LOADED.into())
    } else {
        None
    }
}

/// The texts, and where the parts stand.
struct Plan {
    width: f32,
    wide: bool,
    sentence: Arc<Galley>,
    trouble: Option<Arc<Galley>>,
    who: Arc<Galley>,
    /// Name and words of each player.
    help: Vec<[Arc<Galley>; 2]>,
    foot: Arc<Galley>,
    picture: f32,
    /// Height of what stands above the two columns.
    top: f32,
    /// Height of the picture with the line under it, and of the rooms with the players.
    left: f32,
    right: f32,
}

impl Plan {
    fn column(&self) -> f32 {
        if self.wide {
            (self.width - 24.0) * 0.5
        } else {
            self.width
        }
    }

    fn middle(&self) -> f32 {
        if self.wide {
            self.left.max(self.right)
        } else {
            self.left + 14.0 + self.right
        }
    }

    fn total(&self) -> f32 {
        self.top + self.middle() + 12.0 + self.foot.size().y
    }
}

/// Height of one entry about a player, without the space after it.
fn entry([name, words]: &[Arc<Galley>; 2]) -> f32 {
    name.size().y + 2.0 + words.size().y
}

impl Kit<'_> {
    pub fn films(&mut self, rect: Rect, page: &FilmPage) -> bool {
        let (inside, done) = self.page(rect, TITLE);
        let m = self.m;
        let Some((app, films)) = m
            .app
            .as_ref()
            .and_then(|app| Some((app, app.films.as_ref()?)))
        else {
            return true;
        };
        let mut plan = self.film_plan(inside.width(), inside.height(), app, films);
        if plan.total() > inside.height() + 0.5 {
            plan = self.film_plan(inside.width() - BAR, inside.height(), app, films);
        }
        let mut child = self.ui.new_child(UiBuilder::new().max_rect(inside));
        let (c, hands) = (self.c, &mut *self.hands);
        ScrollArea::vertical()
            .id_salt("films")
            .auto_shrink(false)
            .show(&mut child, |ui| {
                let (_, at) = ui.allocate_space(vec2(plan.width, plan.total()));
                Kit { ui, m, c, hands }.film_parts(at, page, films, &plan);
            });
        done
    }

    fn film_plan(&self, width: f32, height: f32, app: &App, films: &Films) -> Plan {
        let c = self.c;
        let wide = width >= WIDE;
        let column = if wide { (width - 24.0) * 0.5 } else { width };
        let sentence = self.lines(SENTENCE, text(BODY), c.ink, width);
        let trouble = trouble(app, films).map(|s| self.lines(&s, text(BODY), c.ink, width - 24.0));
        let who = self.lines(&films.who(), text(BODY), c.ink, column);
        let help: Vec<[Arc<Galley>; 2]> = films
            .help
            .iter()
            .map(|h| {
                [
                    self.line(&h.player, bold(BODY), c.ink, column),
                    self.lines(&h.text, text(SMALL), c.muted, column),
                ]
            })
            .collect();
        let mut foot = vec![FOOT];
        let chosen = films.room.and_then(|i| films.rooms.get(i));
        foot.extend(chosen.and_then(|r| r.note.as_deref()));
        for credit in films.rooms.iter().filter_map(|r| r.credit.as_deref()) {
            if !foot.contains(&credit) {
                foot.push(credit);
            }
        }
        let foot = self.lines(&foot.join("\n"), text(SMALL), c.muted, width);

        let mut top = sentence.size().y + 12.0;
        top += trouble.as_ref().map_or(0.0, |g| g.size().y + 16.0 + 12.0);
        let below = who.size().y + 8.0;
        let picture = if wide {
            // All the height there is, as long as it does not get much higher than wide.
            let rest = height - top - below - 12.0 - foot.size().y;
            rest.clamp(PICTURE, (column * 0.95).max(PICTURE))
        } else {
            PICTURE
        };
        let rooms = match films.rooms.len() {
            0 => 0.0,
            n => 24.0 + n as f32 * (CARD + 6.0) + 8.0,
        };
        let players = match help.len() {
            0 => 0.0,
            _ => 24.0 + help.iter().map(|h| entry(h) + 10.0).sum::<f32>() - 10.0,
        };
        Plan {
            width,
            wide,
            sentence,
            trouble,
            who,
            help,
            foot,
            picture,
            top,
            left: picture + below,
            right: rooms + players,
        }
    }

    fn film_parts(&mut self, rect: Rect, page: &FilmPage, films: &Films, plan: &Plan) {
        let c = self.c;
        let left = rect.left();
        self.put(rect.min, Align2::LEFT_TOP, Arc::clone(&plan.sentence));
        if let Some(g) = &plan.trouble {
            let y = rect.top() + plan.sentence.size().y + 12.0;
            let around = Rect::from_min_size(pos2(left, y), vec2(rect.width(), g.size().y + 16.0));
            let edge = Stroke::new(1.0, c.muted);
            self.ui
                .painter()
                .rect_stroke(around, 7.0, edge, StrokeKind::Inside);
            self.put(
                around.min + vec2(12.0, 8.0),
                Align2::LEFT_TOP,
                Arc::clone(g),
            );
        }

        let column = plan.column();
        let y = rect.top() + plan.top;
        let picture = Rect::from_min_size(pos2(left, y), vec2(column, plan.picture));
        self.speakers_around(picture, page, films);
        self.put(
            pos2(picture.center().x, picture.bottom() + 8.0),
            Align2::CENTER_TOP,
            Arc::clone(&plan.who),
        );

        let (x, mut y) = if plan.wide {
            (rect.right() - column, y)
        } else {
            (left, y + plan.left + 14.0)
        };
        if !films.rooms.is_empty() {
            self.heading(pos2(x, y), "Film room");
            y += 24.0;
            for (i, room) in films.rooms.iter().enumerate() {
                let at = Rect::from_min_size(pos2(x, y), vec2(column, CARD));
                let chosen = films.room == Some(i);
                let tip = "Plays films through this measured studio.";
                let words = [room.name.as_str(), &size(room), tip];
                if self.room_card(at, ("film room", i), Some(room), words, chosen) && !chosen {
                    self.hands.films.push(FilmAction::ChooseRoom(i));
                }
                y += CARD + 6.0;
            }
            y += 8.0;
        }
        if !plan.help.is_empty() {
            self.heading(pos2(x, y), SET_UP);
            y += HEADING + 9.0;
            for (i, (parts, help)) in plan.help.iter().zip(films.help.iter()).enumerate() {
                let at = Rect::from_min_size(pos2(x, y), vec2(column, entry(parts)));
                let words = format!("{}: {}", help.player, help.text);
                self.reading(at, ("player", i), &words);
                let [name, words] = parts;
                let name = self.put(at.min, Align2::LEFT_TOP, Arc::clone(name));
                let under = pos2(x, name.bottom() + 2.0);
                self.put(under, Align2::LEFT_TOP, Arc::clone(words));
                y += at.height() + 10.0;
            }
        }

        let y = rect.top() + plan.top + plan.middle() + 12.0;
        self.put(pos2(left, y), Align2::LEFT_TOP, Arc::clone(&plan.foot));
    }

    /// The listener, the room and the seven speakers from above. A speaker that plays is filled
    /// and has arcs before it, the more the louder it is.
    fn speakers_around(&mut self, rect: Rect, page: &FilmPage, films: &Films) {
        let c = self.c;
        let angles = films.angles_deg.map(f32::to_radians);
        let unit = |a: f32| vec2(a.sin(), -a.cos());
        // A cabinet, and the room that the words and the arcs need around the circle.
        let wide = 20.0;
        let (above, aside) = (wide + 26.0, wide + 44.0);
        let (mut low, mut high, mut out) = (0f32, 0f32, 0.1f32);
        for a in angles {
            let d = unit(a);
            (low, high, out) = (low.min(d.y), high.max(d.y), out.max(d.x.abs()));
        }
        let walls = Rect::from_center_size(
            rect.center(),
            vec2(rect.width().min(rect.height() * 1.35), rect.height()),
        );
        let radius = ((walls.height() - 2.0 * above) / (high - low).max(0.5))
            .min((walls.width() * 0.5 - aside) / out)
            .max(30.0);
        let spare = walls.height() - 2.0 * above - (high - low) * radius;
        let head = pos2(
            walls.center().x,
            walls.top() + above + spare * 0.5 - low * radius,
        );

        let p = self.ui.painter();
        p.rect(
            walls,
            4.0,
            c.ink.gamma_multiply(0.03),
            Stroke::new(1.5, c.line),
            StrokeKind::Inside,
        );
        p.add(Shape::dashed_line(
            &[head + vec2(0.0, -24.0), head + vec2(0.0, -radius * 0.78)],
            Stroke::new(1.0, c.muted),
            4.0,
            4.0,
        ));
        p.add(Shape::convex_polygon(
            [(-4.5, -11.0), (0.0, -19.5), (4.5, -11.0)]
                .map(|(x, y)| head + vec2(x, y))
                .to_vec(),
            c.ink,
            Stroke::NONE,
        ));
        p.add(EllipseShape::filled(head, vec2(11.0, 14.0), c.ink));

        let lit: [bool; METERS] = page.db.map(|db| db > QUIETEST);
        // How loud, 0 to 1.
        let share = page
            .db
            .map(|db| ((db - QUIETEST) / -QUIETEST).clamp(0.0, 1.0));
        for (i, a) in angles.into_iter().enumerate() {
            self.speaker(head + unit(a) * radius, a, wide, lit[i], share[i]);
        }
        let bass = head + vec2(0.0, -radius * 0.5);
        let side = if lit[METERS - 1] { 14.0 } else { 10.0 };
        let mark = Rect::from_center_size(bass, Vec2::splat(side));
        let p = self.ui.painter();
        p.rect(
            mark,
            3.0,
            if lit[METERS - 1] {
                c.ink.gamma_multiply(0.45 + 0.55 * share[METERS - 1])
            } else {
                c.stage
            },
            Stroke::new(1.5, c.muted),
            StrokeKind::Inside,
        );
        let on = self.m.app.as_ref().is_some_and(|a| a.room == RoomState::On);
        if !on || films.room.is_none() {
            // Nobody hears these speakers now.
            self.dim(walls);
        }
        self.write(
            bass + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            "Bass",
            text(SMALL),
            c.muted,
        );

        let mut labels: Vec<Rect> = Vec::with_capacity(FILM_SPEAKERS);
        for (i, a) in angles.into_iter().enumerate() {
            let font = if lit[i] { bold(SMALL) } else { text(SMALL) };
            let color = if lit[i] { c.ink } else { c.muted };
            let g = self.line(NAMES[i], font, color, f32::INFINITY);
            let d = unit(a);
            let cabinet = head + d * (radius + wide * 0.5);
            // The front ones have their name above, the others below.
            let way = if d.y < -0.5 { -1.0 } else { 1.0 };
            let mut at = Rect::from_center_size(
                cabinet + vec2(0.0, way * (wide * 0.7 + 3.0 + g.size().y * 0.5)),
                g.size(),
            );
            let inside = walls.shrink(4.0);
            at = at.translate(vec2(
                (inside.left() - at.left()).max(0.0) + (inside.right() - at.right()).min(0.0),
                0.0,
            ));
            // Speakers that a room puts close together keep their names apart.
            while let Some(other) = labels.iter().find(|l| l.expand(1.0).intersects(at)) {
                let down = if way < 0.0 {
                    other.top() - 2.0 - at.bottom()
                } else {
                    other.bottom() + 2.0 - at.top()
                };
                at = at.translate(vec2(0.0, down));
            }
            labels.push(at);
            self.put(at.min, Align2::LEFT_TOP, g);

            let area = Rect::from_center_size(cabinet, Vec2::splat(wide + 10.0));
            let playing = if lit[i] { ", playing" } else { "" };
            let words = format!(
                "{} speaker, {}{playing}",
                NAMES[i],
                place(films.angles_deg[i])
            );
            let id = self.ui.id().with(("film speaker", i));
            let r = self.ui.interact(area, id, Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &words));
            show_tip(self.ui, &r, &words);
        }
    }

    /// One cabinet at `at`, turned to the listener, who is in the direction `-a` of it.
    fn speaker(&self, at: Pos2, a: f32, w: f32, lit: bool, share: f32) {
        let c = self.c;
        let right = vec2(a.cos(), a.sin());
        let back = vec2(a.sin(), -a.cos());
        let q = |x: f32, y: f32| at + right * x * w + back * y * w;
        let p = self.ui.painter();
        let corners = vec![q(-0.5, 0.0), q(0.5, 0.0), q(0.5, 0.9), q(-0.5, 0.9)];
        if !lit {
            p.add(Shape::convex_polygon(
                corners,
                c.stage,
                Stroke::new(1.5, c.muted),
            ));
            return;
        }
        p.add(Shape::convex_polygon(
            corners,
            c.ink.gamma_multiply(0.45 + 0.55 * share),
            Stroke::new(1.5, c.ink),
        ));
        let arcs = 1 + usize::from(share > 0.4) + usize::from(share > 0.7);
        for k in 0..arcs {
            let reach = 6.0 + 5.0 * k as f32;
            let points = (-4..=4).map(|i| {
                let turn = a + i as f32 * 0.16;
                at + back * 9.0 - vec2(turn.sin(), -turn.cos()) * (reach + 9.0)
            });
            p.add(Shape::line(points.collect(), Stroke::new(1.5, c.ink)));
        }
    }
}
