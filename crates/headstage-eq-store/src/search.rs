//! Finds names in spite of typing mistakes. Names and query are cut into words and numbers, and
//! every part of the query looks for the part of a name that costs least.

use std::collections::HashMap;

/// What a part of the query costs that is nowhere in a name.
const MISSING: f32 = 1.5;
/// What each part of a name costs that was not asked for, so that shorter names win.
const UNASKED: f32 = 0.02;
/// Longer parts are cut: no name has any, and comparing takes time.
const LONGEST: usize = 24;

struct Part {
    letters: Vec<char>,
    number: bool,
}

pub struct Index {
    /// Every different part of all names.
    parts: Vec<Part>,
    /// For each name, its parts, and pairs of parts written as one ("audiotechnica").
    names: Vec<Name>,
}

struct Name {
    parts: Vec<u32>,
    /// How many of `parts` are single ones; the pairs come after them.
    single: usize,
}

impl Index {
    pub fn new<'a>(names: impl Iterator<Item = &'a str>) -> Self {
        let mut parts: Vec<Part> = Vec::new();
        let mut known: HashMap<String, u32> = HashMap::new();
        let names = names
            .map(|name| {
                let single = split(name);
                let pairs = single
                    .windows(2)
                    .filter(|pair| !is_number(&pair[0]) && !is_number(&pair[1]))
                    .map(|pair| pair.concat());
                let all: Vec<String> = single.iter().cloned().chain(pairs).collect();
                let ids = all.into_iter().map(|text| {
                    *known.entry(text).or_insert_with_key(|text| {
                        parts.push(part(text));
                        parts.len() as u32 - 1
                    })
                });
                Name {
                    parts: ids.collect(),
                    single: single.len(),
                }
            })
            .collect();
        Self { parts, names }
    }

    /// Positions of the names that fit best, best first; earlier names win a tie. Only positions
    /// that `keep` says yes to take part, so that the others do not use up `limit`.
    pub fn search(&self, query: &str, limit: usize, keep: impl Fn(usize) -> bool) -> Vec<usize> {
        // Nobody types more; it bounds the time.
        let query: Vec<Part> = split(query).iter().take(12).map(|t| part(t)).collect();
        if query.is_empty() {
            return Vec::new();
        }
        let costs: Vec<Vec<f32>> = query
            .iter()
            .map(|asked| self.parts.iter().map(|part| cost(asked, part)).collect())
            .collect();
        // Up to two parts of a query, all must be there. Of three or more, one may be missing.
        let needed = if query.len() < 3 {
            query.len()
        } else {
            query.len() - 1
        };
        let mut found: Vec<(f32, usize)> = Vec::new();
        for (i, name) in self.names.iter().enumerate().filter(|(i, _)| keep(*i)) {
            let (mut total, mut there) = (0.0, 0);
            for costs in &costs {
                let ids = name.parts.iter().map(|&id| costs[id as usize]);
                let best = ids.fold(MISSING, f32::min);
                total += best;
                there += usize::from(best < MISSING);
            }
            if there >= needed {
                let unasked = name.single.saturating_sub(there);
                found.push((total + UNASKED * unasked as f32, i));
            }
        }
        // The best ones cheaply, then only those in order.
        let by_cost = |a: &(f32, usize), b: &(f32, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
        if limit < found.len() {
            found.select_nth_unstable_by(limit, by_cost);
            found.truncate(limit);
        }
        found.sort_unstable_by(by_cost);
        found.into_iter().map(|(_, i)| i).collect()
    }
}

/// Lower case, without accents, cut wherever letters, digits and anything else meet.
fn split(text: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut last = None;
    for c in text.chars().flat_map(char::to_lowercase).map(plain) {
        let kind = if c.is_numeric() {
            Some(true)
        } else {
            c.is_alphabetic().then_some(false)
        };
        if kind.is_some() {
            match parts.last_mut() {
                Some(part) if last == Some(kind) => part.push(c),
                _ => parts.push(c.to_string()),
            }
        }
        last = Some(kind);
    }
    parts
}

fn plain(c: char) -> char {
    match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        _ => c,
    }
}

fn is_number(text: &str) -> bool {
    text.starts_with(char::is_numeric)
}

fn part(text: &str) -> Part {
    Part {
        letters: text.chars().take(LONGEST).collect(),
        number: is_number(text),
    }
}

/// From 0 for the same text to [`MISSING`] for something else.
fn cost(asked: &Part, part: &Part) -> f32 {
    let (a, p) = (&asked.letters[..], &part.letters[..]);
    if asked.number != part.number {
        return MISSING;
    }
    if a == p {
        return 0.0;
    }
    if p.starts_with(a) {
        return 0.1 + 0.2 * (1.0 - a.len() as f32 / p.len() as f32);
    }
    if a.len() >= 3 && p.windows(a.len()).any(|w| w == a) {
        return 0.35;
    }
    // A wrong digit is mostly another model, so it costs nearly as much as a missing part.
    let (allowed, each) = match (asked.number, a.len()) {
        (true, 3..) => (1, 0.7),
        (false, 4..=6) => (1, 0.3),
        (false, 7..) => (2, 0.3),
        _ => return MISSING,
    };
    match mistakes(a, p, allowed) {
        Some(count) => 0.4 + each * count as f32,
        None => MISSING,
    }
}

/// How many letters are wrong, missing, extra or swapped in `a` against `b` or against the start
/// of `b`; `None` if more than `allowed`.
fn mistakes(a: &[char], b: &[char], allowed: usize) -> Option<usize> {
    if a.len() > b.len() + allowed {
        return None;
    }
    let b = &b[..b.len().min(a.len() + allowed)];
    const SIZE: usize = LONGEST + 1;
    let mut rows = [[0usize; SIZE]; 3];
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        let [two_up, up, row] = &mut rows;
        // `rows[0]` is the row above in the first round, `rows[1]` from then on.
        let up = if i == 1 { &*two_up } else { &*up };
        row[0] = i;
        let mut least = i;
        for j in 1..=b.len() {
            let mut cell = (up[j] + 1)
                .min(row[j - 1] + 1)
                .min(up[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cell = cell.min(two_up[j - 2] + 1);
            }
            row[j] = cell;
            least = least.min(cell);
        }
        if least > allowed {
            return None;
        }
        if i == 1 {
            rows[1] = rows[2];
        } else {
            rows.rotate_left(1);
        }
    }
    let last = if a.is_empty() { &rows[0] } else { &rows[1] };
    let count = last[..=b.len()].iter().copied().min()?;
    (count <= allowed).then_some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cut_where_letters_digits_and_signs_meet() {
        assert_eq!(split("WH-1000XM4"), ["wh", "1000", "xm", "4"]);
        assert_eq!(split(" Café  (2021)"), ["cafe", "2021"]);
        assert!(split(" -+ ").is_empty());
    }

    #[test]
    fn mistakes_are_counted() {
        let count = |a: &str, b: &str| {
            let letters = |t: &str| t.chars().collect::<Vec<_>>();
            mistakes(&letters(a), &letters(b), 2)
        };
        assert_eq!(count("sennheiser", "sennheiser"), Some(0));
        assert_eq!(count("senheiser", "sennheiser"), Some(1));
        assert_eq!(count("sennhieser", "sennheiser"), Some(1));
        assert_eq!(count("sennhaisar", "sennheiser"), Some(2));
        assert_eq!(count("sannhaisar", "sennheiser"), None);
        assert_eq!(count("bayerdyn", "beyerdynamic"), Some(1));
        assert_eq!(count("sony", "akg"), None);
        assert_eq!(count("ab", "ba"), Some(1));
    }

    #[test]
    fn closer_names_come_first_and_ties_keep_their_order() {
        let index = Index::new(["B One Two", "One", "One Two", "One", "Uno"].into_iter());
        let all = |_| true;
        assert_eq!(index.search("one", 10, all), [1, 3, 2, 0]);
        assert_eq!(index.search("one", 2, all), [1, 3]);
        assert_eq!(index.search("one", 0, all), [0; 0]);
        assert_eq!(index.search("one two", 10, all), [2, 0]);
        // What is left out leaves its place to the next one.
        assert_eq!(index.search("one", 2, |i| i != 1), [3, 2]);
    }
}
