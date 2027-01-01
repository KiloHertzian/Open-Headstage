//! How rigs and forms are written in files.

use headstage_eq::{Form, Rig};

const RIGS: [(&str, Rig); 9] = [
    ("gras-45", Rig::Gras45),
    ("gras-43ag-7", Rig::Gras43ag7),
    ("iec-711", Rig::Iec711),
    ("gras-ra0045", Rig::GrasRa0045),
    ("bk-5128", Rig::Bk5128),
    ("bk-4620", Rig::Bk4620),
    ("hms-ii3", Rig::HmsII3),
    ("ears-711", Rig::Ears711),
    ("unknown", Rig::Unknown),
];

const FORMS: [(&str, Form); 3] = [
    ("over-ear", Form::OverEar),
    ("in-ear", Form::InEar),
    ("earbud", Form::Earbud),
];

pub fn rig(name: &str) -> Option<Rig> {
    RIGS.iter().find(|(n, _)| *n == name).map(|&(_, rig)| rig)
}

pub fn form(name: &str) -> Option<Form> {
    FORMS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|&(_, form)| form)
}

pub fn of_rig(rig: Rig) -> &'static str {
    let name = RIGS.iter().find(|(_, r)| *r == rig);
    name.map_or("unknown", |(name, _)| name)
}

pub fn of_form(form: Form) -> &'static str {
    let name = FORMS.iter().find(|(_, f)| *f == form);
    name.map_or("over-ear", |(name, _)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back() {
        for (name, value) in RIGS {
            assert_eq!((rig(name), of_rig(value)), (Some(value), name));
        }
        for (name, value) in FORMS {
            assert_eq!((form(name), of_form(value)), (Some(value), name));
        }
    }
}
