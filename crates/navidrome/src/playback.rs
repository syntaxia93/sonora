//! Playback for a navidrome server: what [`engine`] needs that navidrome's own routes
//! provide.
//!
//! Almost nothing, as it turns out. The server hands over an ordinary audio file, so the stream
//! takes the bytes as they come and rodio decodes them. The threads, the queue, the preload and
//! the gapless join are the engine's.
//!
//! A seek beyond a progressive FLAC, Ogg or MP3 download uses the shared ranged reader when
//! the server supplies the file length and accepts byte ranges.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use engine::{Fetch, Loudness};
use music::{Ask, PlaybackConfig, PlaybackEvents, PlaybackFactory, Player, TrackId};
use sound::aac::Aac;
use sound::decode::{Decoded, Media};
use sound::mp4::{Input, Prepared, Remote};
use sound::ranged;
use sound::stream::{Plain, Stream};

use crate::client::{Details, NavidromeClient};

/// A track downloading, and what the server says about its length and loudness.
#[derive(Clone)]
pub struct Loaded {
    stream: Stream,
    details: Details,
    prepared: Prepared,
    /// A file a seek can enter before the sequential download reaches the target.
    file: Option<Arc<ranged::File>>,
}

pub struct Factory {
    client: NavidromeClient,
}

impl Factory {
    pub fn new(client: NavidromeClient) -> Self {
        Self { client }
    }
}

impl PlaybackFactory for Factory {
    fn start(&self, config: PlaybackConfig) -> (Box<dyn Player>, Box<dyn PlaybackEvents>) {
        engine::start(
            Navidrome {
                client: self.client.clone(),
                media: ranged::media("navidrome", || self.client.http().clone()),
            },
            config,
        )
    }
}

struct Navidrome {
    client: NavidromeClient,
    /// Bounds stalled media requests without changing the native api's connection pool.
    media: reqwest::Client,
}

#[async_trait]
impl Fetch for Navidrome {
    type Loaded = Loaded;

    fn name(&self) -> &'static str {
        "navidrome"
    }

    /// Opens the stream and asks for the length and loudness at the same time, so neither round
    /// trip waits on the other. The preroll usually covers the lookup entirely.
    async fn load(&self, track: &TrackId, _ask: Ask) -> Result<Loaded> {
        let id = track.require_provider()?;
        let (stream, details) = tokio::join!(
            async {
                let response = self.client.open_stream(&self.media, id).await?;
                let remote = Remote::new(&response);
                let seekable = ranged::ranges(&response);
                let mut stream = Stream::open(response, Plain).await?;
                let prepared = Prepared::load(
                    &mut stream,
                    remote.as_ref().map(|remote| (self.client.http(), remote)),
                )
                .await?;
                let file = remote
                    .filter(|_| seekable)
                    .and_then(|remote| remote.file("navidrome", id, self.media.clone(), &stream));
                anyhow::Ok((stream, prepared, file))
            },
            self.client.details(id),
        );
        let (stream, prepared, file) = stream?;
        Ok(Loaded {
            stream,
            details,
            prepared,
            file,
        })
    }

    fn length(&self, loaded: &Loaded) -> Option<Duration> {
        loaded.details.duration
    }

    fn loudness(&self, loaded: &Loaded) -> Option<Loudness> {
        loaded.details.loudness
    }

    async fn downloaded(&self, loaded: &Loaded) {
        loaded.stream.finished().await;
    }

    /// Opens a track whose metadata was prepared on the cancellable load task.
    fn open(&self, track: &TrackId, loaded: &Loaded, at: Duration) -> Option<Decoded> {
        let id = track.provider()?;
        let total = loaded.stream.total();
        let mut builder = rodio::Decoder::builder()
            .with_symphonia_decoder::<Aac>()
            .with_data(Media::new(loaded.prepared.reader(&loaded.stream)));
        if let Some(total) = total {
            builder = builder.with_byte_len(total);
        }
        let mut decoder = match builder
            .with_seekable(loaded.prepared.seekable(total, &loaded.stream))
            .build()
        {
            Ok(decoder) => decoder,
            Err(error) => {
                log::warn!("playback: cannot decode the navidrome track {id}: {error}");
                return None;
            }
        };
        if !at.is_zero()
            && let Err(error) = rodio::Source::try_seek(&mut decoder, at)
        {
            log::warn!(
                "playback: cannot start the navidrome track {id} at {}s: {error}",
                at.as_secs()
            );
        }
        Some(Decoded::new(decoder))
    }

    /// Starts a ranged download near `at` when the main download is still far away. A format
    /// or server that cannot do that keeps the ordinary progressive decoder.
    fn open_near(
        &self,
        track: &TrackId,
        loaded: &Loaded,
        at: Duration,
    ) -> Option<(Decoded, Duration)> {
        let id = track.provider()?;
        let file = loaded.file.as_ref().zip(loaded.details.duration);
        let entered = file.and_then(|(file, length)| {
            file.enter(&loaded.stream, length, at, |reader| {
                ranged::forward("navidrome", id, Input::spliced(reader))
            })
        });
        entered
            .map(|(decoder, start)| (Decoded::new(decoder), start))
            .or_else(|| self.open(track, loaded, at).map(|source| (source, at)))
    }

    /// A progressive file opens without seeking, so later seeks reopen it with its current length.
    fn reopen_to_seek(&self) -> bool {
        true
    }
}
