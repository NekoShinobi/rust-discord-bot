//! Track source that downloads the whole track into memory ahead of playback.
//!
//! songbird's own `YoutubeDl` streams through a 64 KiB buffer (about 3–5 s of
//! YouTube audio), and the mixer thread reads from it synchronously every
//! 20 ms. Any network stall longer than that buffer stops the audio. Pulling
//! the full track into memory at network speed keeps jitter away from the
//! mixer, and gives the loudness analysis a second reader over the same bytes.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use poise::serenity_prelude as serenity;
use songbird::input::cached::Memory;
use songbird::input::core::io::MediaSource;
use songbird::input::metadata::YoutubeDlOutput;
use songbird::input::{
    AudioStream, AudioStreamError, AuxMetadata, Compose, Input, LiveInput, YoutubeDl,
};

use super::loudness::{self, TrackLoudness};

/// Tracks larger than this stream directly instead of being held in memory.
/// A typical song is 3–6 MB; this covers roughly an hour of YouTube Opus.
const MAX_BUFFERED_BYTES: u64 = 64 * 1024 * 1024;
/// Fallback bound when yt-dlp reports a duration but no file size.
const MAX_BUFFERED_SECS: f64 = 45.0 * 60.0;
/// How long the first track may wait for an initial loudness estimate before
/// it starts anyway. Preloaded tracks are measured long before they play.
const INITIAL_ESTIMATE_WAIT: Duration = Duration::from_secs(3);

/// The bot's shared client carries a total request timeout sized for Ollama,
/// and reqwest applies that to reading the body too. A stream is read at
/// playback speed, so that timeout cut every song off mid-play. This client
/// only times out connecting or when the server goes quiet.
pub(super) fn media_client() -> reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(30))
                .tcp_keepalive(Duration::from_secs(30))
                .build()
                .expect("failed to build media HTTP client")
        })
        .clone()
}

/// A lazily resolved YouTube track that buffers into memory and starts a
/// loudness measurement once songbird asks for it (at preload time).
pub(super) struct BufferedYoutube {
    ytdl: YoutubeDl<'static>,
    loudness: Arc<TrackLoudness>,
}

impl BufferedYoutube {
    pub(super) fn new(ytdl: YoutubeDl<'static>, loudness: Arc<TrackLoudness>) -> Self {
        Self { ytdl, loudness }
    }
}

impl From<BufferedYoutube> for Input {
    fn from(source: BufferedYoutube) -> Self {
        Input::Lazy(Box::new(source))
    }
}

#[serenity::async_trait]
impl Compose for BufferedYoutube {
    fn create(&mut self) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        Err(AudioStreamError::Unsupported)
    }

    async fn create_async(
        &mut self,
    ) -> Result<AudioStream<Box<dyn MediaSource>>, AudioStreamError> {
        // `query` re-resolves the stream URL, so a track queued hours ago still
        // gets a fresh googlevideo link. It only returns Ok with a result.
        let output = self.ytdl.query(1).await?.swap_remove(0);
        let stream = self.ytdl.get_stream(&output).await?;
        if !should_buffer(&output) {
            log::info!(
                "Streaming {} without buffering (size {:?}, duration {:?}, protocol {:?})",
                output.title.as_deref().unwrap_or("track"),
                output.filesize,
                output.duration,
                output.protocol
            );
            self.loudness.mark_unavailable();
            return Ok(stream);
        }

        let memory = Memory::new(Input::Live(LiveInput::Raw(stream), None))
            .await
            .map_err(|error| AudioStreamError::Fail(Box::new(error)))?;
        // A cache only pulls bytes when a reader asks for them. The loader reads
        // the whole source on its own thread so the download runs ahead of
        // playback at network speed.
        drop(memory.raw.spawn_loader());
        loudness::spawn_analysis(memory.new_handle(), Arc::downgrade(&self.loudness));
        self.loudness.wait_for_initial(INITIAL_ESTIMATE_WAIT).await;

        Ok(AudioStream {
            input: Box::new(memory) as Box<dyn MediaSource>,
        })
    }

    fn should_create_async(&self) -> bool {
        true
    }

    async fn aux_metadata(&mut self) -> Result<AuxMetadata, AudioStreamError> {
        self.ytdl.aux_metadata().await
    }
}

/// Live streams (HLS) never end, and very long uploads would hold too much
/// memory, so only bounded tracks are buffered.
fn should_buffer(output: &YoutubeDlOutput) -> bool {
    if output
        .protocol
        .as_deref()
        .is_some_and(|protocol| protocol.starts_with("m3u8"))
    {
        return false;
    }
    match (output.filesize, output.duration) {
        (Some(bytes), _) => bytes <= MAX_BUFFERED_BYTES,
        (None, Some(secs)) => secs <= MAX_BUFFERED_SECS,
        (None, None) => false,
    }
}
