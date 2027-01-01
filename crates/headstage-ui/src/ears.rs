//! The responses that play now: what one speaker sends to each ear.

use crate::Response;
use crate::seat::SIDES;
use crate::theme::{BODY, HEADING, SMALL, bold, text};
use crate::widgets::{Kit, TARGET, number, paint_tip};
use egui::{Align2, Rect, Sense, Stroke, pos2, vec2};
use std::sync::Arc;

/// From the loudest sample down to the middle line, dB.
const RANGE: f32 = 48.0;
/// Points from one stick to the next.
const STEP: f32 = 3.0;
/// The sound arrives where a path first comes this near to its loudest sample: -20 dB.
const ARRIVES: f32 = 0.1;

/// The samples sorted into sticks for one width of the drawing.
pub(crate) struct Sticks {
    of: Arc<Response>,
    speaker: usize,
    count: usize,
    /// For the left and right ear, how long each stick is, 0 to 1. `None` where a stick would
    /// lie between two samples.
    heights: [Vec<Option<f32>>; 2],
    /// When the sound reaches each ear, seconds.
    arrival: [Option<f32>; 2],
    seconds: f32,
}

fn share(sample: f32, loudest: f32) -> f32 {
    (1.0 + 20.0 * (sample / loudest).max(1e-9).log10() / RANGE).clamp(0.0, 1.0)
}

impl Sticks {
    fn new(of: &Arc<Response>, speaker: usize, count: usize) -> Option<Self> {
        let paths = &of.paths[speaker * 2..speaker * 2 + 2];
        let peak = |path: &[f32]| path.iter().fold(0f32, |m, s| m.max(s.abs()));
        let loudest = of.paths.iter().map(|p| peak(p)).fold(0.0, f32::max);
        let length = of.paths.iter().map(Vec::len).max().unwrap_or(0);
        if !(loudest > 0.0 && loudest.is_finite()) || of.sample_rate <= 0.0 || count == 0 {
            return None;
        }
        let ear = |path: &Vec<f32>| {
            let mut out = vec![None; count];
            for (i, s) in path.iter().enumerate() {
                let at = ((i as f32 / length as f32).sqrt() * count as f32) as usize;
                let stick = &mut out[at.min(count - 1)];
                *stick = Some(stick.unwrap_or(0f32).max(share(s.abs(), loudest)));
            }
            out
        };
        let arrival = |path: &Vec<f32>| {
            let enough = peak(path) * ARRIVES;
            let first = path.iter().position(|s| enough > 0.0 && s.abs() >= enough);
            first.map(|i| i as f32 / of.sample_rate)
        };
        Some(Self {
            of: Arc::clone(of),
            speaker,
            count,
            heights: [ear(&paths[0]), ear(&paths[1])],
            arrival: [arrival(&paths[0]), arrival(&paths[1])],
            seconds: length as f32 / of.sample_rate,
        })
    }
}

fn time(seconds: f32) -> String {
    if seconds >= 1.0 {
        format!("{} s", number(seconds, 2))
    } else if seconds >= 0.1 {
        format!("{} ms", number(seconds * 1000.0, 0))
    } else {
        format!("{} ms", number(seconds * 1000.0, 1))
    }
}

/// "First sound after 5 ms. ..."
fn facts(s: &Sticks) -> String {
    let [Some(l), Some(r)] = s.arrival else {
        return format!("Length {}", time(s.seconds));
    };
    let apart = (r - l).abs() * 1000.0;
    let later = if apart < 0.005 {
        "both ears together".into()
    } else {
        let ear = if r > l { "right" } else { "left" };
        format!("{ear} ear {} ms later", number(apart, 2))
    };
    format!(
        "First sound after {}, {later}. Length {}.",
        time(l.min(r)),
        time(s.seconds)
    )
}

impl Kit<'_> {
    pub fn ears(
        &mut self,
        rect: Rect,
        small: bool,
        speaker: &mut usize,
        cache: &mut Option<Sticks>,
    ) {
        let c = self.c;
        self.ui.painter().rect_filled(rect, 8.0, c.stage);
        let head = if small { 40.0 } else { 56.0 };
        let foot = if small { 34.0 } else { 58.0 };
        let plot = Rect::from_min_max(rect.min + vec2(20.0, head), rect.max - vec2(20.0, foot));
        let sticks = match &self.m.response {
            Some(of) => {
                let count = (plot.width() / STEP) as usize;
                let same = cache.as_ref().is_some_and(|s| {
                    Arc::ptr_eq(&s.of, of) && s.speaker == *speaker && s.count == count
                });
                if !same {
                    *cache = Sticks::new(of, *speaker, count);
                }
                cache.as_ref()
            }
            None => None,
        };
        let Some(s) = sticks else {
            self.write(
                rect.center() - vec2(0.0, 12.0),
                Align2::CENTER_CENTER,
                "Nothing to draw yet",
                bold(HEADING),
                c.ink,
            );
            let g = self.lines(
                "This view shows how the sound of a speaker arrives at each ear.",
                text(BODY),
                c.muted,
                rect.width() - 48.0,
            );
            self.put(rect.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, g);
            return;
        };

        self.sticks(plot, s);
        if self.m.headphones_only {
            self.dim(rect);
        }
        let y = rect.top() + if small { 22.0 } else { 30.0 };
        for (name, color, y) in [
            ("Left ear", c.left, y),
            ("Right ear", c.right, plot.bottom() - 8.0),
        ] {
            let g = self.line(name, bold(BODY), color, 200.0);
            let at = Align2::RIGHT_CENTER.anchor_size(pos2(plot.right(), y), g.size());
            self.ui.painter().rect_filled(
                at.expand2(vec2(6.0, 3.0)),
                4.0,
                c.stage.gamma_multiply(0.86),
            );
            self.put(pos2(plot.right(), y), Align2::RIGHT_CENTER, g);
        }
        self.hover(plot, s);
        if small {
            self.write(
                pos2(plot.left(), y),
                Align2::LEFT_CENTER,
                &format!("{} speaker", SIDES[*speaker]),
                bold(BODY),
                c.ink,
            );
            return;
        }
        let note = facts(s);
        let g = self.lines(&note, text(SMALL), c.muted, plot.width());
        self.put(
            pos2(plot.left(), rect.bottom() - 20.0),
            Align2::LEFT_CENTER,
            g,
        );
        let tip = "Shows what this speaker sends to both ears.";
        let picked = self.segments(
            pos2(plot.left(), y - TARGET * 0.5),
            TARGET,
            *speaker,
            &[("Left speaker", tip), ("Right speaker", tip)],
        );
        if let Some(i) = picked {
            *speaker = i;
            self.ui.ctx().request_repaint();
        }
    }

    fn sticks(&self, plot: Rect, s: &Sticks) {
        let c = self.c;
        let p = self.ui.painter();
        let mid = plot.center().y;
        let half = plot.height() * 0.5;
        let mut last = plot.left() - 20.0;
        for ms in [
            1.0f32, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0,
        ] {
            let t = ms * 1e-3 / s.seconds;
            let x = plot.left() + plot.width() * t.sqrt();
            if x - last < 58.0 || x > plot.right() - 18.0 {
                continue;
            }
            last = x;
            p.vline(
                x,
                plot.y_range(),
                Stroke::new(1.0, c.line.gamma_multiply(0.45)),
            );
            let label = if ms >= 1000.0 {
                format!("{} s", ms / 1000.0)
            } else {
                format!("{ms} ms")
            };
            self.write(
                pos2(x, plot.bottom() + 14.0),
                Align2::CENTER_CENTER,
                &label,
                text(SMALL),
                c.muted,
            );
        }
        for (ear, color, way) in [(0, c.left, -1.0), (1, c.right, 1.0)] {
            for (i, h) in s.heights[ear].iter().enumerate() {
                let Some(h) = h.filter(|h| *h > 0.0) else {
                    continue;
                };
                let x = plot.left() + STEP * i as f32;
                let end = mid + way * half * h;
                p.rect_filled(
                    Rect::from_x_y_ranges(x..=x + 2.0, mid.min(end)..=mid.max(end)),
                    0.0,
                    color,
                );
            }
        }
        p.hline(plot.x_range(), mid, Stroke::new(1.0, c.muted));
    }

    /// Reads time and level off the drawing.
    fn hover(&mut self, plot: Rect, s: &Sticks) {
        let id = self.ui.id().with("ears plot");
        let r = self.ui.interact(plot, id, Sense::hover());
        let Some(p) = r.hover_pos() else { return };
        let at = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let i = ((at * s.count as f32) as usize).min(s.count - 1);
        let level = |ear: usize| match s.heights[ear][i] {
            Some(h) if h > 0.0 => format!("{} dB", number((h - 1.0) * RANGE, 0)),
            _ => format!("below {} dB", number(-RANGE, 0)),
        };
        let tip = format!(
            "{} ms\nLeft ear {}\nRight ear {}\n0 dB is the loudest moment.",
            number(at * at * s.seconds * 1000.0, 1),
            level(0),
            level(1)
        );
        let pointer = Rect::from_center_size(p + vec2(14.0, 0.0), vec2(0.0, 24.0));
        paint_tip(self.ui, pointer, &tip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticks_show_the_samples() {
        let mut paths: [Vec<f32>; 4] = std::array::from_fn(|_| vec![0.0; 480]);
        paths[0][48] = 1.0;
        paths[1][60] = -0.5;
        paths[1][59] = 0.01;
        let of = Arc::new(Response {
            sample_rate: 48_000.0,
            paths,
        });
        let s = Sticks::new(&of, 0, 100).unwrap();
        assert_eq!(s.arrival, [Some(0.001), Some(0.00125)]);
        let column = |i: usize| ((i as f32 / 480.0).sqrt() * 100.0) as usize;
        assert_eq!(s.heights[0][column(48)], Some(1.0));
        let half = s.heights[1][column(60)].unwrap();
        assert!((half - (1.0 - 6.02 / RANGE)).abs() < 1e-3);
        assert!(s.heights[0][column(200)].is_some_and(|h| h == 0.0));
        assert_eq!(
            facts(&s),
            "First sound after 1 ms, right ear 0.25 ms later. Length 10 ms."
        );
        assert!(Sticks::new(&of, 1, 100).is_some_and(|s| s.arrival == [None, None]));
    }

    #[test]
    fn silence_and_odd_responses_draw_nothing() {
        for (value, sample_rate) in [(0.0, 48_000.0), (f32::NAN, 48_000.0), (1.0, 0.0)] {
            let of = Arc::new(Response {
                sample_rate,
                paths: std::array::from_fn(|_| vec![value; 8]),
            });
            assert!(Sticks::new(&of, 0, 50).is_none(), "{value} {sample_rate}");
        }
        let of = Arc::new(Response {
            sample_rate: 48_000.0,
            paths: Default::default(),
        });
        assert!(Sticks::new(&of, 0, 50).is_none());
    }
}
