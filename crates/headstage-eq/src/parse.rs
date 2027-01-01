//! Reads AutoEq's files. They come from the network, so every value is checked.

use crate::filter::{MAX_CUT_DB, MAX_GAIN_DB};
use crate::{Band, Curve, EqProfile, FilterKind, MAX_BANDS};
use std::fmt;

/// More points than any measurement has.
const MAX_POINTS: usize = 100_000;

/// Why a file could not be read, in a sentence for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError(String);

impl ParseError {
    fn at(line: usize, problem: &str) -> Self {
        Self(format!("line {}: {problem}", line + 1))
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

/// Reads an equaliser file as AutoEq writes it ("ParametricEQ.txt"):
///
/// ```text
/// Preamp: -2.7 dB
/// Filter 1: ON LSC Fc 105 Hz Gain 2.5 dB Q 0.70
/// ```
///
/// Filters marked OFF are left out. A filter of another kind is an error: leaving it out would
/// give a wrong sound without a word.
pub fn parse_parametric_eq(text: &str) -> Result<EqProfile, ParseError> {
    let mut preamp = None;
    let mut bands = Vec::new();
    let mut filters = 0;
    for (number, line) in lines(text) {
        let bad = |problem: &str| ParseError::at(number, problem);
        let Some((label, rest)) = line.split_once(':') else {
            return Err(bad("this is not an equaliser setting"));
        };
        let words: Vec<_> = rest.split_whitespace().collect();
        let label = label.trim().to_ascii_lowercase();
        if label == "preamp" {
            let gain = match words[..] {
                [gain] => gain,
                [gain, unit] if unit.eq_ignore_ascii_case("db") => gain,
                _ => return Err(bad("the preamp should read like \"-2.7 dB\"")),
            };
            let gain = in_range(gain, -MAX_CUT_DB, MAX_GAIN_DB)
                .ok_or_else(|| bad("the preamp is not a usable number"))?;
            if preamp.replace(gain).is_some() {
                return Err(bad("there is a second preamp"));
            }
        } else if label.split_whitespace().next() == Some("filter") {
            filters += 1;
            let on = match words.first().map(|word| word.to_ascii_uppercase()) {
                Some(state) if state == "ON" => true,
                Some(state) if state == "OFF" => false,
                _ => return Err(bad("the filter is marked neither ON nor OFF")),
            };
            if on {
                bands.push(band(&words[1..]).map_err(|problem| bad(&problem))?);
            }
        } else {
            return Err(bad("this is not an equaliser setting"));
        }
    }
    if preamp.is_none() && filters == 0 {
        return Err(ParseError("there are no equaliser settings in it".into()));
    }
    if bands.len() > MAX_BANDS {
        return Err(ParseError(format!(
            "it has {} filters, and at most {MAX_BANDS} are supported",
            bands.len()
        )));
    }
    Ok(EqProfile {
        preamp_db: preamp.unwrap_or(0.0),
        bands,
    })
}

fn band(words: &[&str]) -> Result<Band, String> {
    let kind = words.first().copied().unwrap_or("");
    let kind = match kind.to_ascii_uppercase().as_str() {
        "PK" | "PEQ" => FilterKind::Peak,
        "LSC" | "LS" => FilterKind::LowShelf,
        "HSC" | "HS" => FilterKind::HighShelf,
        _ => return Err(format!("the filter type \"{kind}\" is not supported")),
    };
    let number = |name: &str, low: f32, high: f32| {
        let at = words.iter().position(|w| w.eq_ignore_ascii_case(name));
        at.and_then(|at| in_range(words.get(at + 1)?, low, high))
            .ok_or_else(|| format!("the filter has no usable {name} value"))
    };
    Ok(Band {
        kind,
        freq_hz: number("Fc", 1.0, 100_000.0)?,
        q: number("Q", 0.01, 100.0)?,
        gain_db: number("Gain", -MAX_GAIN_DB, MAX_GAIN_DB)?,
    })
}

/// Reads a measurement as a table with commas, tabs or semicolons. The first line names the
/// columns and one of them is "frequency". The level is in the column "raw" if there is one, and
/// in the second column if not.
pub fn parse_measurement_csv(text: &str) -> Result<Curve, ParseError> {
    table(text, "raw", true)
}

/// Reads the column `name` of a table like those [`parse_measurement_csv`] reads. AutoEq's result
/// files hold the target it used in the column "target".
pub fn parse_csv_column(text: &str, name: &str) -> Result<Curve, ParseError> {
    table(text, name, false)
}

fn table(text: &str, name: &str, or_second: bool) -> Result<Curve, ParseError> {
    let mut lines = lines(text);
    let Some((_, header)) = lines.next() else {
        return Err(ParseError("the file is empty".into()));
    };
    let separator = [',', '\t', ';'].into_iter().find(|&c| header.contains(c));
    let Some(separator) = separator else {
        return Err(ParseError(
            "it is not a table with a \"frequency\" column and a level column".into(),
        ));
    };
    let cells = |line: &str| -> Vec<String> {
        line.split(separator)
            .map(|cell| cell.trim().trim_matches('"').trim().to_ascii_lowercase())
            .collect()
    };
    let columns = cells(header);
    let Some(frequency) = columns.iter().position(|c| c == "frequency") else {
        return Err(ParseError(
            "the first line does not name a \"frequency\" column".into(),
        ));
    };
    let level = match columns.iter().position(|c| c == name) {
        Some(column) => column,
        None if or_second && columns.len() > 1 && frequency != 1 => 1,
        // The frequencies are in the second column, so the level is in the first.
        None if or_second && columns.len() > 1 => 0,
        None => return Err(ParseError(format!("there is no \"{name}\" column"))),
    };

    let mut points = Vec::new();
    for (number, line) in lines {
        let cells = cells(line);
        let cell = |column: usize| cells.get(column).map(String::as_str).unwrap_or("");
        let hz = in_range(cell(frequency), f32::MIN_POSITIVE, 1_000_000.0);
        let db = in_range(cell(level), -1000.0, 1000.0);
        let (Some(hz), Some(db)) = (hz, db) else {
            return Err(ParseError::at(
                number,
                "the frequency or the level is not a usable number",
            ));
        };
        points.push((hz, db));
        if points.len() > MAX_POINTS {
            return Err(ParseError("it has too many lines".into()));
        }
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points.dedup_by_key(|point| point.0);
    if points.len() < 2 {
        return Err(ParseError(
            "it needs levels at two frequencies or more".into(),
        ));
    }
    Ok(Curve { points })
}

/// Lines with something on them, and their position in the file.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
}

fn in_range(text: &str, low: f32, high: f32) -> Option<f32> {
    let number: f32 = text.parse().ok()?;
    (low..=high).contains(&number).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EQ: &str = "Preamp: -2.7 dB\r\n\
        Filter 1: ON LSC Fc 105 Hz Gain 2.5 dB Q 0.70\r\n\
        Filter 2: OFF PK Fc 200 Hz Gain -1.0 dB Q 1.00\r\n\
        Filter 3: ON PK Fc 2468 Hz Gain -1.5 dB Q 3.25\r\n\
        Filter 4: ON HSC Fc 10000 Hz Gain -0.9 dB Q 0.70\r\n";

    #[test]
    fn autoeq_settings_are_read_and_filters_marked_off_are_left_out() {
        let profile = parse_parametric_eq(EQ).unwrap();
        assert_eq!(profile.preamp_db, -2.7);
        let kinds: Vec<_> = profile.bands.iter().map(|b| b.kind).collect();
        use FilterKind::*;
        assert_eq!(kinds, [LowShelf, Peak, HighShelf]);
        assert_eq!(
            profile.bands[1],
            Band {
                kind: Peak,
                freq_hz: 2468.0,
                q: 3.25,
                gain_db: -1.5
            }
        );
    }

    #[test]
    fn broken_settings_are_errors_that_name_the_line() {
        for (text, says) in [
            ("", "no equaliser settings"),
            ("404: Not Found", "line 1"),
            ("<html>", "line 1"),
            ("Preamp: loud", "preamp"),
            ("Preamp: NaN dB", "preamp"),
            ("Preamp: 31 dB", "preamp"),
            ("Preamp: -1 dB\nPreamp: -2 dB", "second"),
            ("Preamp: -1 dB\nFilter 1: ON PK Fc 105 Hz Ga", "line 2"),
            ("Filter 1: ON PK Fc 0 Hz Gain 1 dB Q 1", "Fc"),
            ("Filter 1: ON PK Fc 100 Hz Gain inf dB Q 1", "Gain"),
            ("Filter 1: ON PK Fc 100 Hz Gain 1 dB Q -1", "Q"),
            (
                "Filter 1: ON NO Fc 100 Hz Gain 1 dB Q 1",
                "\"NO\" is not supported",
            ),
            ("Filter 1: PK Fc 100 Hz Gain 1 dB Q 1", "neither ON nor OFF"),
        ] {
            let error = parse_parametric_eq(text).unwrap_err().to_string();
            assert!(error.contains(says), "{text:?}: {error}");
        }
        let many = "Filter 1: ON PK Fc 100 Hz Gain 1 dB Q 1\n".repeat(MAX_BANDS + 1);
        assert!(parse_parametric_eq(&many).is_err());
    }

    #[test]
    fn the_level_is_the_raw_column_or_else_the_second() {
        let raw = parse_measurement_csv("frequency,error,raw\n20,1,2\n30,3,4\n").unwrap();
        assert_eq!(raw.points, [(20.0, 2.0), (30.0, 4.0)]);
        let second = parse_measurement_csv("\u{feff}\"Frequency\"\tSPL\n20\t1\n30\t3").unwrap();
        assert_eq!(second.points, [(20.0, 1.0), (30.0, 3.0)]);
        let target = parse_csv_column("frequency,raw,target\n20,1,2\n30,3,4\n", "target").unwrap();
        assert_eq!(target.points, [(20.0, 2.0), (30.0, 4.0)]);
        assert!(parse_csv_column("frequency,raw\n20,1\n30,3\n", "target").is_err());
    }

    #[test]
    fn points_come_out_in_order_and_once() {
        let curve = parse_measurement_csv("frequency,raw\n30,3\n20,1\n30,3\n").unwrap();
        assert_eq!(curve.points, [(20.0, 1.0), (30.0, 3.0)]);
    }

    #[test]
    fn broken_tables_are_errors() {
        for text in [
            "",
            "404: Not Found",
            "20,1\n30,2",
            "frequency\n20\n30",
            "frequency,raw\n",
            "frequency,raw\n20,1\n",
            "frequency,raw\n20,1\n30",
            "frequency,raw\n20,1\n30,NaN",
            "frequency,raw\n0,1\n30,2",
            "frequency,raw\n-5,1\n30,2",
            "frequency,raw\n20,1\nthirty,2",
        ] {
            assert!(parse_measurement_csv(text).is_err(), "{text:?}");
        }
    }
}
