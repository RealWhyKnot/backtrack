pub(crate) mod aac;
pub(crate) mod apps;
pub(crate) mod devices;
pub(crate) mod format;
pub(crate) mod media_buffer;
pub(crate) mod process;
pub(crate) mod sessions;
pub(crate) mod wasapi;

use std::sync::Arc;

use bt_core::win::Event;

use crate::encoder::AacEncode;
use crate::engine::{EncoderFactory, SourceFactory, StopSignal};
use crate::source::Source;
use wasapi::{Endpoint, WasapiSource};

pub(crate) fn source_factory(endpoint: Endpoint, fallback: Option<Endpoint>) -> SourceFactory {
    Box::new(move |stop: Arc<StopSignal>| {
        let first = WasapiSource::open(endpoint, Arc::clone(&stop));
        let source = match (first, fallback) {
            (Ok(source), _) => source,
            (Err(error), Some(fallback)) => {
                tracing::warn!("game audio capture unavailable, using all system audio: {error}");
                WasapiSource::open(fallback, stop)?
            }
            (Err(error), None) => return Err(error),
        };
        Ok::<Box<dyn Source>, _>(Box::new(source))
    })
}

pub(crate) fn encoder_factory(bitrate_kbps: u32) -> EncoderFactory {
    Box::new(move || Ok::<Box<dyn AacEncode>, _>(Box::new(aac::MfAacEncoder::new(bitrate_kbps)?)))
}

pub(crate) fn auto_event() -> Result<Event, String> {
    Event::auto().map_err(|error| format!("Couldn't create an event: {error}"))
}
