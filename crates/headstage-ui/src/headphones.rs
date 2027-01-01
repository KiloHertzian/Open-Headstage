//! The headphone correction of an app: what the caller tells the window about it, and what the
//! user did on its page.

use std::sync::Arc;

/// What an app shows about the headphone correction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Headphones {
    /// How many headphones can be searched.
    pub listed: usize,
    /// The user wants a correction. `false` is "None, my headphones or amp already correct this".
    pub on: bool,
    /// The headphone that is corrected, or was before the user turned the correction off.
    pub picked: Option<Headphone>,
    /// Name of the headphone on its way. The old sound and the old choice stay until it is there.
    pub downloading: Option<String>,
    /// What went wrong last, in sentences for the user. It is shown as it is until it is `None`.
    pub error: Option<String>,
    /// The words that `found` belongs to, exactly as they came in [`HeadphoneAction::Search`].
    /// While they differ from what is typed, the page does not say that nothing was found.
    pub searched: String,
    /// Best first. More than fit on the page are fine, 50 are enough.
    pub found: Arc<[Headphone]>,
    /// `true` for corrected, `false` for the plain sound at the same loudness.
    pub corrected: bool,
    /// The sound goes to another output than these headphones and plays there without a
    /// correction, whatever `on` and `corrected` say.
    pub elsewhere: bool,
    /// What the correction does, in dB, at frequencies evenly spaced on a logarithmic scale: the
    /// first at 20 Hz and the last at 20 kHz. 200 are plenty. Empty while there is no correction.
    pub curve: Arc<[f32]>,
    /// How much louder everything is than with no correction, in dB. Usually negative.
    pub level_change_db: f32,
    /// The targets besides AutoEq's own.
    pub targets: Arc<[Target]>,
    /// Index into `targets`, or `None` for AutoEq's own correction.
    pub target: Option<usize>,
    /// Why there is no choice of a target for this headphone, if there is none.
    pub no_targets: Option<String>,
    /// A target file was opened and its questions are waiting for an answer.
    pub import: Option<Import>,
    /// Space that the downloads take. 0 turns the button for removing them off.
    pub stored_bytes: u64,
    /// The licence of the corrections in full.
    pub licence: Arc<str>,
}

impl Headphones {
    pub(crate) fn tidy(&mut self) {
        let level = &mut self.level_change_db;
        *level = if level.is_finite() {
            level.clamp(-60.0, 60.0)
        } else {
            0.0
        };
        if !self.curve.iter().all(|db| db.is_finite()) {
            let sane = |db: &f32| if db.is_finite() { *db } else { 0.0 };
            self.curve = self.curve.iter().map(sane).collect();
        }
        self.target = self.target.filter(|i| *i < self.targets.len());
    }
}

/// One measurement of a headphone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Headphone {
    pub name: String,
    pub form: Form,
    /// Who measured it.
    pub measurer: String,
    /// What it was measured on, such as "GRAS 45".
    pub device: String,
    /// It needs no download.
    pub here: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Form {
    #[default]
    OverEar,
    InEar,
    Earbud,
}

impl Form {
    pub const ALL: [Self; 3] = [Self::OverEar, Self::InEar, Self::Earbud];

    pub fn name(self) -> &'static str {
        match self {
            Self::OverEar => "Over-ear",
            Self::InEar => "In-ear",
            Self::Earbud => "Earbud",
        }
    }
}

/// A sound that a headphone can be corrected to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub name: String,
    /// Who made it and under which licence.
    pub credit: String,
    /// Why it does not fit the picked headphone, if it does not.
    pub warning: Option<String>,
}

/// The questions about a target file that the user opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Import {
    /// Name of the new target.
    pub name: String,
    /// Measuring devices to choose from. One for "I do not know" belongs at the end.
    pub devices: Arc<[String]>,
}

/// What the user did on the page of the headphone correction. The caller answers with a new
/// [`Headphones`]; the window changes nothing by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum HeadphoneAction {
    /// The search field holds other words now. Empty ones find nothing.
    Search(String),
    /// Index into [`Headphones::found`] of the model that was shown.
    Pick(usize),
    /// No correction. The picked headphone stays known.
    None,
    /// Correct the picked headphone again.
    Use,
    /// `true` for corrected, `false` for the plain sound at the same loudness.
    Compare(bool),
    /// Index into [`Headphones::targets`], or `None` for AutoEq's own correction.
    ChooseTarget(Option<usize>),
    /// Ask the user for a target file, then set [`Headphones::import`].
    ImportTarget,
    /// The answers about the opened target file. The device is an index into [`Import::devices`].
    FinishImport { device: usize, form: Form },
    /// Forget the opened target file.
    CancelImport,
    /// Download the picked headphone again.
    Refresh,
    /// Remove all downloads and the choice. The user has confirmed it.
    RemoveDownloads,
}
