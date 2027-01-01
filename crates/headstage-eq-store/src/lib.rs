//! Headphone corrections from the AutoEq repository, kept on the device.
//!
//! The list of headphones comes with the app, so searching needs no network. Choosing a headphone
//! downloads its correction and measurement once; from then on it works offline. The app gives
//! the folder and, through [`Fetch`], the network. With the feature `http` there is a small client
//! for that, [`HttpFetch`].

#![forbid(unsafe_code)]

mod catalogue;
#[cfg(feature = "http")]
mod http;
mod names;
mod record;
mod search;
mod store;

pub use catalogue::{Catalogue, Headphone};
#[cfg(feature = "http")]
pub use http::HttpFetch;
pub use store::{Choice, DEFAULT_SIZE_CAP, Entry, Store, StoreError};

use std::fmt;

/// What requests call themselves. It says nothing about the user or the device.
pub const CLIENT_NAME: &str = "open-headstage";

/// Why a download failed, in words that can follow a colon.
#[derive(Clone, Debug)]
pub struct FetchError(pub String);

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FetchError {}

/// Downloads a file. Each app brings its own network.
pub trait Fetch {
    /// The whole file at `url`. It must be an error if the server answers with anything but
    /// success, or if the connection ends early. Send nothing about the user or the device; as a
    /// client name use [`CLIENT_NAME`].
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError>;
}
