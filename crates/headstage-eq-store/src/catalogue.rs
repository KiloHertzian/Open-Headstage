//! The list of headphones that comes with the app.

use crate::{names, search::Index};
use headstage_eq::{Form, Rig};

/// Written by `tools/eq_catalogue.py`.
const BUNDLED: &[u8] = include_bytes!("../data/catalogue.z");
const HEADER: &str = "headstage-eq-catalogue 1";
/// Far more than the list takes.
const MAX_SIZE: usize = 8 << 20;
/// Measurers that search and listing leave out. The terms Rtings publishes under have not been
/// read yet, so their measurements are not offered until someone has. The list file still holds
/// them: taking a name out of here brings them back.
const HIDDEN_MEASURERS: &[&str] = &["Rtings"];

/// One measurement of a headphone. The same model can be there several times, measured by
/// different people.
#[derive(Clone, Debug, PartialEq)]
pub struct Headphone {
    pub name: String,
    /// Who measured it.
    pub measurer: String,
    pub rig: Rig,
    pub form: Form,
    /// The folder below `results/` in the AutoEq repository.
    pub path: String,
}

pub struct Catalogue {
    /// The state of the AutoEq repository that the list was made from.
    pub commit: String,
    entries: Vec<Headphone>,
    index: Index,
    /// Folders ("crinacle/711 in-ear") where AutoEq has corrections and no measurements.
    correction_only: Vec<String>,
}

impl Catalogue {
    pub fn bundled() -> Catalogue {
        let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(BUNDLED, MAX_SIZE);
        let text = bytes.ok().and_then(|bytes| String::from_utf8(bytes).ok());
        // A test reads the same bytes, so a build with a bad list does not get out.
        text.and_then(|text| Self::parse(&text))
            .expect("the bundled list of headphones is valid")
    }

    fn parse(text: &str) -> Option<Catalogue> {
        Self::parse_without(text, HIDDEN_MEASURERS)
    }

    fn parse_without(text: &str, hidden: &[&str]) -> Option<Catalogue> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let commit = lines.next()?.to_owned();
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut entries = Vec::new();
        let mut correction_only = Vec::new();
        let mut group = None;
        for line in lines {
            if let Some(head) = line.strip_prefix('@') {
                let fields: Vec<_> = head.split('\t').collect();
                let [measurer, folder, rig, form, has] = fields[..] else {
                    return None;
                };
                let folder = format!("{measurer}/{folder}");
                if has == "correction-only" {
                    correction_only.push(folder.clone());
                }
                group = Some((measurer, folder, names::rig(rig)?, names::form(form)?));
                continue;
            }
            let (measurer, folder, rig, form) = group.as_ref()?;
            if hidden.contains(measurer) {
                continue;
            }
            entries.push(Headphone {
                name: line.to_owned(),
                measurer: (*measurer).to_owned(),
                rig: *rig,
                form: *form,
                path: format!("{folder}/{line}"),
            });
        }
        let index = Index::new(entries.iter().map(|h| h.name.as_str()));
        Some(Catalogue {
            commit,
            entries,
            index,
            correction_only,
        })
    }

    /// All headphones on offer, those from the sources AutoEq trusts most first.
    pub fn entries(&self) -> &[Headphone] {
        &self.entries
    }

    /// The headphones that fit `query` best, best first. Case, spaces, dashes and small typing
    /// mistakes do not matter. An empty query finds nothing.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Headphone> {
        self.search_where(query, limit, |_| true)
    }

    /// Like [`search`](Self::search), among the headphones that `keep` says yes to.
    pub fn search_where(
        &self,
        query: &str,
        limit: usize,
        keep: impl Fn(&Headphone) -> bool,
    ) -> Vec<&Headphone> {
        let found = self.index.search(query, limit, |i| keep(&self.entries[i]));
        found.into_iter().map(|i| &self.entries[i]).collect()
    }

    /// Whether AutoEq has the measurement too. Without it there is AutoEq's own correction, and no
    /// choice of target curve.
    pub fn has_measurement(&self, headphone: &Headphone) -> bool {
        let folder = headphone.path.rsplit_once('/').map(|(folder, _)| folder);
        !folder.is_some_and(|folder| self.correction_only.iter().any(|f| f == folder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn the_bundled_list_is_whole() {
        let catalogue = Catalogue::bundled();
        assert_eq!(catalogue.entries().len(), 8054);
        assert_eq!(catalogue.commit.len(), 40);
        let hd650 = Headphone {
            name: "Sennheiser HD 650".into(),
            measurer: "oratory1990".into(),
            rig: Rig::Gras45,
            form: Form::OverEar,
            path: "oratory1990/over-ear/Sennheiser HD 650".into(),
        };
        assert!(catalogue.entries().contains(&hd650));
        assert!(catalogue.has_measurement(&hd650));
        for headphone in catalogue.entries() {
            assert_eq!(headphone.path.split('/').count(), 3, "{headphone:?}");
            assert!(headphone.path.ends_with(&headphone.name));
            assert_ne!(headphone.rig, Rig::Unknown, "{headphone:?}");
            assert_eq!(
                catalogue.has_measurement(headphone),
                headphone.measurer != "crinacle"
            );
        }
    }

    #[test]
    fn measurements_by_rtings_are_not_offered() {
        let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(BUNDLED, MAX_SIZE);
        let text = String::from_utf8(bytes.unwrap()).unwrap();
        let whole = Catalogue::parse_without(&text, &[]).unwrap();
        let shown = Catalogue::bundled();
        assert_eq!(whole.entries().len(), 8849);
        assert_eq!(whole.entries().len() - shown.entries().len(), 795);
        for (path, rig) in [
            ("Rtings/HMS II.3 over-ear/Sennheiser HD 650", Rig::HmsII3),
            (
                "Rtings/Bruel & Kjaer 5128 over-ear/Sennheiser HD 600",
                Rig::Bk5128,
            ),
        ] {
            let hidden = whole.entries().iter().find(|h| h.path == path);
            assert_eq!(hidden.map(|h| (h.rig, h.form)), Some((rig, Form::OverEar)));
        }
        assert!(shown.entries().iter().all(|h| h.measurer != "Rtings"));
        for query in ["sennheiser hd 650", "sennheiser hd 600", "sony wh-1000xm4"] {
            let has_rtings =
                |c: &Catalogue| c.search(query, 100).iter().any(|h| h.measurer == "Rtings");
            assert!(has_rtings(&whole), "{query}");
            assert!(!has_rtings(&shown), "{query}");
        }
    }

    #[test]
    fn a_list_that_is_not_one_is_refused() {
        let commit = "0".repeat(40);
        for text in [
            "",
            "something",
            HEADER,
            &format!("{HEADER}\nabc"),
            &format!("{HEADER}\n{commit}\nA name without a group"),
            &format!("{HEADER}\n{commit}\n@too\tfew"),
            &format!("{HEADER}\n{commit}\n@a\tb\tno-such-rig\tin-ear\tmeasured"),
        ] {
            assert!(Catalogue::parse(text).is_none(), "{text:?}");
        }
        assert!(Catalogue::parse(&format!("{HEADER}\n{commit}\n")).is_some());
    }

    fn first(catalogue: &Catalogue, query: &str) -> String {
        let found = catalogue.search(query, 1);
        found.first().map(|h| h.name.clone()).unwrap_or_default()
    }

    #[test]
    fn headphones_are_found_however_they_are_typed() {
        let catalogue = Catalogue::bundled();
        for (query, name) in [
            ("Sennheiser HD 650", "Sennheiser HD 650"),
            ("hd650", "Sennheiser HD 650"),
            ("HD-650", "Sennheiser HD 650"),
            ("650 hd senn", "Sennheiser HD 650"),
            ("senheiser hd650", "Sennheiser HD 650"),
            ("sennhieser hd 650", "Sennheiser HD 650"),
            ("sony wh1000xm4", "Sony WH-1000XM4"),
            ("wh 1000 xm4", "Sony WH-1000XM4"),
            ("sonywh1000xm4", "Sony WH-1000XM4"),
            ("audiotechnica m50x", "Audio-Technica ATH-M50x"),
            ("audio tehcnica ath m50x", "Audio-Technica ATH-M50x"),
            ("akg k371", "AKG K371"),
            ("mdr 7506", "Sony MDR-7506"),
            ("moondrop aria 2021", "Moondrop Aria (2021)"),
        ] {
            assert_eq!(first(&catalogue, query), name, "{query:?}");
        }
        for query in ["", "   ", "-", "zzzzqqqq", "\u{0}\u{1F600}"] {
            assert!(catalogue.search(query, 5).is_empty(), "{query:?}");
        }
    }

    #[test]
    fn the_better_measurement_comes_first() {
        let catalogue = Catalogue::bundled();
        let found = catalogue.search("sennheiser hd 650", 10);
        assert_eq!(found[0].measurer, "oratory1990");
        assert!(found.len() > 3 && found[1].name == "Sennheiser HD 650");
        assert_eq!(catalogue.search("hd", 7).len(), 7);
    }

    #[test]
    fn a_search_is_over_before_anyone_notices() {
        let catalogue = Catalogue::bundled();
        let queries = ["s", "senheiser hd 650", "sony wh 1000 xm4 noise cancelling"];
        let start = Instant::now();
        for _ in 0..10 {
            for query in queries {
                catalogue.search(query, 50);
            }
        }
        // Mean of 30 searches, in a debug build on a busy machine.
        assert!(start.elapsed() / 30 < Duration::from_millis(100));
    }
}
