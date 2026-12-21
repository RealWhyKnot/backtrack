mod apps;
mod dsp;
mod encoder;
mod engine;
mod lane;
mod layout;
mod source;
mod tap;
mod timeline;
#[cfg(windows)]
mod win;

use bt_core::clock::Hns;
use bt_core::limits::MICROPHONE_VOLUME_MAX;
use bt_core::media::MediaEvent;
use crossbeam_channel::Sender;

pub use tap::{MicTap, MonoDown, TAP_RATE, TapRead, TapStop};

#[derive(Clone, Debug, PartialEq)]
pub struct AudioOptions {
    pub system: bool,
    pub game_pid: Option<u32>,
    pub game_only: bool,
    pub extra_apps: Vec<String>,
    pub microphone: Option<String>,
    pub microphone_volume: f32,
    pub separate_tracks: bool,
    pub bitrate_kbps: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStats {
    pub tracks: u32,
    pub silence_filled_ms: u64,
    pub game_only_active: bool,
}

pub struct AudioSession {
    engine: engine::Engine,
}

impl AudioSession {
    pub fn start(
        options: &AudioOptions,
        zero: Hns,
        first_track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<AudioSession, String> {
        let setup = engine::EngineSetup {
            zero,
            origin: timeline::index_at(zero, bt_core::clock::now()).max(0),
            first_track_id,
            separate_tracks: options.separate_tracks,
            microphone_gain: options.microphone_volume.clamp(0.0, MICROPHONE_VOLUME_MAX),
        };
        let sources = platform::sources(options);
        let engine = engine::Engine::start(
            &setup,
            sources,
            platform::encoder(options.bitrate_kbps),
            sink,
        )?;
        Ok(AudioSession { engine })
    }

    #[must_use]
    pub fn stats(&self) -> AudioStats {
        self.engine.stats()
    }

    pub fn set_microphone_volume(&self, volume: f32) {
        self.engine
            .set_microphone_gain(volume.clamp(0.0, MICROPHONE_VOLUME_MAX));
    }

    pub fn stop(self) {
        self.engine.stop();
    }
}

#[must_use]
pub fn microphones() -> Vec<Device> {
    platform::microphones()
}

#[must_use]
pub fn process_loopback_supported() -> bool {
    platform::process_loopback_supported()
}

#[cfg(windows)]
mod platform {
    use crate::AudioOptions;
    use crate::engine::{EncoderFactory, SourceFactory};
    use crate::win::wasapi::Endpoint;
    use crate::win::{encoder_factory, process, source_factory};

    pub(crate) fn sources(options: &AudioOptions) -> Vec<SourceFactory> {
        let mut sources = Vec::new();
        let game_pid = options.game_pid.filter(|_| options.game_only);
        if let Some(pid) = game_pid {
            if process::supported() {
                sources.push(source_factory(
                    Endpoint::Process(pid),
                    Some(Endpoint::SystemLoopback),
                ));
            } else {
                sources.push(source_factory(Endpoint::SystemLoopback, None));
            }
        } else if options.system || options.game_only {
            sources.push(source_factory(Endpoint::SystemLoopback, None));
        }
        let system_active =
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(!sources.is_empty()));
        if let Some(factory) = sources.pop() {
            let active = std::sync::Arc::clone(&system_active);
            sources.push(Box::new(move |stop| {
                let source = factory(stop)?;
                active.store(
                    source.kind() == crate::source::SourceKind::System,
                    std::sync::atomic::Ordering::Release,
                );
                Ok(source)
            }));
        }
        if !options.extra_apps.is_empty() && process::supported() {
            sources.push(crate::win::apps::source_factory(
                options.clone(),
                system_active,
            ));
        }
        if let Some(id) = &options.microphone {
            let id = Some(id.clone()).filter(|id| !id.is_empty());
            sources.push(source_factory(Endpoint::Microphone(id), None));
        }
        sources
    }

    pub(crate) fn encoder(bitrate_kbps: u32) -> EncoderFactory {
        encoder_factory(bitrate_kbps)
    }

    pub(crate) fn microphones() -> Vec<crate::Device> {
        let list = || {
            let _com = bt_core::win::Apartment::mta();
            crate::win::devices::list_microphones()
        };
        let result = std::thread::scope(|scope| scope.spawn(list).join());
        match result {
            Ok(Ok(devices)) => devices,
            Ok(Err(error)) => {
                tracing::warn!("couldn't list microphones: {error}");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    }

    pub(crate) fn process_loopback_supported() -> bool {
        process::supported()
    }
}

#[cfg(not(windows))]
mod platform {
    use crate::AudioOptions;
    use crate::engine::{EncoderFactory, SourceFactory};

    pub fn sources(options: &AudioOptions) -> Vec<SourceFactory> {
        let wanted = options.system || options.game_only || options.microphone.is_some();
        if wanted {
            vec![Box::new(
                |_| Err("Audio capture needs Windows.".to_string()),
            )]
        } else {
            Vec::new()
        }
    }

    pub fn encoder(_bitrate_kbps: u32) -> EncoderFactory {
        Box::new(|| Err("Audio encoding needs Windows.".to_string()))
    }

    pub fn microphones() -> Vec<crate::Device> {
        Vec::new()
    }

    pub fn process_loopback_supported() -> bool {
        false
    }
}

pub fn playing_apps() -> Vec<String> {
    #[cfg(windows)]
    {
        std::thread::spawn(crate::win::sessions::playing_apps)
            .join()
            .unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}
