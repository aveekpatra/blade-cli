//! Blade's model and editing logic. No media and no platform code, so all of
//! it can be tested on any machine. The spec lives in `docs/spec`.

pub mod analysis;
pub mod edit;
pub mod effects;
pub mod error;
pub mod journal;
pub mod lock;
pub mod model;
pub mod protocol;
pub mod subtitles;
pub mod time;
pub mod timeline;

pub use error::{Error, Result};
pub use time::{Fps, Frame, Span};
