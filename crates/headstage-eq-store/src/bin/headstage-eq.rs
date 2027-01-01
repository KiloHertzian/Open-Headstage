//! A small tool to try the store out: search, download, look at a correction, list the targets.
//! It plays nothing and changes nothing outside its folder.

use headstage_eq::{EqProfile, FilterKind, loudness_db, response_db};
use headstage_eq_store::{Fetch, FetchError, Headphone, HttpFetch, Store};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "Usage: headstage-eq --cache FOLDER [--offline] COMMAND

  search WORDS                      headphones that fit, best first
  get WORDS                         the correction of the first one, downloaded if needed
  response WORDS [--target NAME]    its level over frequency, fitted to a target if one is named
  targets                           the target curves";

const RATE: f32 = 48_000.0;

/// Counts what goes over the network, and with `--offline` lets nothing through.
struct Network {
    http: Option<HttpFetch>,
}

impl Fetch for Network {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        let Some(http) = &self.http else {
            return Err(FetchError("--offline was given".into()));
        };
        let bytes = http.fetch(url)?;
        eprintln!("downloaded {} bytes: {url}", bytes.len());
        Ok(bytes)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (mut cache, mut target, mut offline) = (None, None, false);
    let mut words = Vec::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--cache" => cache = arguments.next(),
            "--target" => target = Some(arguments.next().ok_or(USAGE)?),
            "--offline" => offline = true,
            _ => words.push(argument),
        }
    }
    let (Some(cache), Some((command, words))) = (cache, words.split_first()) else {
        return Err(USAGE.into());
    };
    let words = words.join(" ");
    let http = (!offline).then(HttpFetch::new);
    let store = Store::open(cache, Network { http })?;

    match command.as_str() {
        "search" => {
            let start = Instant::now();
            let found = store.catalogue().search(&words, 10);
            let took = start.elapsed();
            for headphone in &found {
                let own = if store.catalogue().has_measurement(headphone) {
                    ""
                } else {
                    "  (AutoEq's own target only)"
                };
                println!("{}{own}", line(headphone));
            }
            let all = store.catalogue().entries().len();
            println!("{} shown, of {all}, in {took:.1?}", found.len());
        }
        "get" => {
            let headphone = first(&store, &words)?;
            let start = Instant::now();
            let entry = store.get(headphone)?;
            println!("{}", line(headphone));
            println!(
                "{} measured points, AutoEq {}, in {:.1?}",
                entry.measurement.points.len(),
                entry.source_commit,
                start.elapsed()
            );
            show(&entry.profile);
            println!("{} bytes stored", store.size_bytes());
        }
        "response" => {
            let headphone = first(&store, &words)?;
            println!("{}", line(headphone));
            let chosen = target.as_deref();
            let warning = store
                .targets()
                .into_iter()
                .find(|t| Some(t.name.as_str()) == chosen)
                .and_then(|t| t.mismatch(headphone.rig, headphone.form));
            if let Some(warning) = warning {
                println!("Warning: {warning}");
            }
            let profile = store.correction(headphone, chosen)?;
            show(&profile);
            // Thirds of an octave from 20 Hz to 20 kHz.
            let freqs: Vec<f32> = (0..=30)
                .map(|i| 1000.0 * 2f32.powf((i as f32 - 17.0) / 3.0))
                .collect();
            for (hz, db) in freqs.iter().zip(response_db(&profile, RATE, &freqs)) {
                println!("{hz:8.0} Hz {db:+6.1} dB");
            }
        }
        "targets" => {
            for target in store.targets() {
                println!("{} ({}, {})", target.name, target.rig, target.form);
                println!("    {}. {}.", target.credit, target.licence);
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn first<'a>(store: &'a Store<Network>, words: &str) -> Result<&'a Headphone, String> {
    let found = store.catalogue().search(words, 1);
    let first = found.first().copied();
    first.ok_or_else(|| format!("There is no headphone like \"{words}\" in the list."))
}

fn line(headphone: &Headphone) -> String {
    let Headphone {
        name,
        measurer,
        rig,
        form,
        ..
    } = headphone;
    format!("{name}, {form}, measured by {measurer} on {rig}")
}

fn show(profile: &EqProfile) {
    println!(
        "Preamp {:.1} dB, changes the loudness by {:+.1} dB",
        profile.preamp_db,
        loudness_db(profile, RATE)
    );
    for band in &profile.bands {
        let kind = match band.kind {
            FilterKind::Peak => "peak",
            FilterKind::LowShelf => "low shelf",
            FilterKind::HighShelf => "high shelf",
        };
        println!(
            "{kind:>10} {:7.0} Hz {:+5.1} dB  Q {:.2}",
            band.freq_hz, band.gain_db, band.q
        );
    }
}
