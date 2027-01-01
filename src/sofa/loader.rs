// Copyright 2025 SignalVerse
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::ffi::NulError;
use std::fmt;

#[cfg(has_mysofa)]
#[allow(warnings)]
mod bindings {
    include!(concat!(env!("OUT_DIR"), "/mysofa_bindings.rs"));
}

#[cfg(has_mysofa)]
const MYSOFA_OK: ::std::os::raw::c_int = 0;

#[cfg(has_mysofa)]
const MAX_DELAY_SECONDS: f32 = 1.0;

#[allow(dead_code)]
#[derive(Debug)]
pub enum SofaError {
    ZeroByteInPath,
    /// libmysofa's error code.
    FileOpen(i32),
    /// The filter for one direction cannot be used.
    Filter(&'static str),
}

impl fmt::Display for SofaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SofaError::ZeroByteInPath => write!(f, "the path contains a zero byte"),
            SofaError::FileOpen(code) => {
                write!(f, "not a readable SOFA file (error {code})")
            }
            SofaError::Filter(what) => write!(f, "{what}"),
        }
    }
}

impl From<NulError> for SofaError {
    fn from(_: NulError) -> Self {
        SofaError::ZeroByteInPath
    }
}

/// The two ear responses for one direction, at the rate the file was opened with.
pub struct Hrir {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// Delays stored apart from the responses, in seconds. They are not in the responses yet.
    pub delay_left: f32,
    pub delay_right: f32,
}

#[cfg(has_mysofa)]
pub struct MySofa {
    handle: *mut bindings::MYSOFA_EASY,
    filter_length: usize,
    sample_rate: f32,
}

#[cfg(has_mysofa)]
unsafe impl Send for MySofa {}

#[cfg(has_mysofa)]
impl Drop for MySofa {
    fn drop(&mut self) {
        unsafe {
            bindings::mysofa_close(self.handle);
        }
    }
}

#[cfg(has_mysofa)]
impl MySofa {
    pub fn open(filepath: &str, sample_rate: f32) -> Result<Self, SofaError> {
        let c_filepath = std::ffi::CString::new(filepath)?;
        let mut filter_length = 0;
        let mut error = MYSOFA_OK;
        let handle = unsafe {
            bindings::mysofa_open(
                c_filepath.as_ptr(),
                sample_rate,
                &mut filter_length,
                &mut error,
            )
        };
        if handle.is_null() {
            return Err(SofaError::FileOpen(error));
        }
        let sofa = Self {
            handle,
            filter_length: usize::try_from(filter_length).unwrap_or(0),
            sample_rate,
        };
        if error != MYSOFA_OK || sofa.filter_length == 0 {
            return Err(SofaError::FileOpen(error));
        }
        Ok(sofa)
    }

    pub fn get_hrtf_irs(
        &self,
        azimuth_deg: f32,
        elevation_deg: f32,
        radius_m: f32,
    ) -> Result<Hrir, SofaError> {
        let mut position = [azimuth_deg, elevation_deg, radius_m];
        unsafe {
            bindings::mysofa_s2c(position.as_mut_ptr());
        }
        let [x, y, z] = position;

        let mut left = vec![0.0f32; self.filter_length];
        let mut right = vec![0.0f32; self.filter_length];
        let (mut delay_left, mut delay_right) = (0.0f32, 0.0f32);
        unsafe {
            bindings::mysofa_getfilter_float(
                self.handle,
                x,
                y,
                z,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                &mut delay_left,
                &mut delay_right,
            );
        }
        delay_left /= self.sample_rate;
        delay_right /= self.sample_rate;

        if left.iter().chain(&right).any(|s| !s.is_finite()) {
            return Err(SofaError::Filter("a filter contains non-finite samples"));
        }
        for delay in [delay_left, delay_right] {
            if !(0.0..=MAX_DELAY_SECONDS).contains(&delay) {
                return Err(SofaError::Filter("a filter delay is out of range"));
            }
        }
        Ok(Hrir {
            left,
            right,
            delay_left,
            delay_right,
        })
    }
}

/// Pure-Rust Apache-2.0 fallback on platforms without system `libmysofa` (macOS, Windows).
#[cfg(not(has_mysofa))]
pub struct MySofa {
    sample_rate: u32,
}

#[cfg(not(has_mysofa))]
impl MySofa {
    pub fn open(filepath: &str, sample_rate: f32) -> Result<Self, SofaError> {
        if filepath.as_bytes().contains(&0) {
            return Err(SofaError::ZeroByteInPath);
        }
        if !filepath.starts_with("sadie:") && !std::path::Path::new(filepath).is_file() {
            return Err(SofaError::FileOpen(-1));
        }
        let rate = (sample_rate.round() as u32).clamp(8_000, 384_000);
        Ok(Self { sample_rate: rate })
    }

    pub fn get_hrtf_irs(
        &self,
        azimuth_deg: f32,
        elevation_deg: f32,
        _radius_m: f32,
    ) -> Result<Hrir, SofaError> {
        use headstage_dsp::{EarSet, SadieComputedEars};
        use headstage_dsp::resample::convert;
        let ears = SadieComputedEars::new(None);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        // SadieComputedEars uses right-positive azimuth; SOFA uses left-positive azimuth.
        ears.response(azimuth_deg, elevation_deg, &mut left, &mut right);
        let base_rate = ears.sample_rate();
        Ok(Hrir {
            left: convert(&left, base_rate, self.sample_rate),
            right: convert(&right, base_rate, self.sample_rate),
            delay_left: 0.0,
            delay_right: 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SOFA_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/hrtf/subject_003.sofa");

    #[test]
    fn test_open_non_existent_file() {
        match MySofa::open(
            "/tmp/some_hopefully_non_existent_sofa_file_for_test.sofa",
            48000.0,
        ) {
            Err(SofaError::FileOpen(_)) => {}
            Ok(_) => panic!("Should not succeed in opening a non-existent file."),
            Err(e) => panic!("Unexpected error type: {:?}", e),
        }
    }

    fn level_difference_db(azimuth_deg: f32) -> f32 {
        let sofa = MySofa::open(TEST_SOFA_PATH, 48000.0).expect("bundled SOFA file opens");
        let hrir = sofa.get_hrtf_irs(azimuth_deg, 0.0, 1.0).unwrap();
        let energy = |ir: &[f32]| ir.iter().map(|s| s * s).sum::<f32>();
        10.0 * (energy(&hrir.left) / energy(&hrir.right)).log10()
    }

    #[test]
    fn test_azimuth_reaches_the_filters() {
        assert!(level_difference_db(30.0) > 2.5);
        assert!(level_difference_db(-30.0) < -2.5);
        assert!(level_difference_db(0.0).abs() < 2.0);
    }
}
