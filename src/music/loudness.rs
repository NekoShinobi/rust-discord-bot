//! Loudness normalization for music playback.
//!
//! YouTube serves the original master; its own player turns loud tracks down
//! on the client, which a bot never benefits from. Each buffered track is
//! decoded on a blocking thread and measured with EBU R128 while it preloads.
//! A per-track [`VolumeDriver`] then sets the track's volume every mixer
//! frame to: listener volume × normalization gain × fade-in.

use std::error::Error as StdError;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use ebur128::{EbuR128, Mode};
use poise::serenity_prelude as serenity;
use songbird::events::{Event, EventContext, EventHandler as VoiceEventHandler};
use songbird::input::cached::Memory;
use songbird::input::codecs::{get_codec_registry, get_probe};
use songbird::input::core::audio::SampleBuffer;
use songbird::input::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use songbird::input::core::errors::Error as SymphoniaError;
use songbird::input::core::formats::FormatOptions;
use songbird::input::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use songbird::input::core::meta::MetadataOptions;
use songbird::input::core::probe::Hint;
use tokio::sync::watch;

use crate::env::MUSIC_TARGET_LUFS;

/// How often the volume driver re-evaluates a playing track: one mixer frame.
pub(super) const VOLUME_TICK: Duration = Duration::from_millis(20);
/// Every track ramps up from silence over this long.
const FADE_IN: Duration = Duration::from_secs(1);
/// The deepest cut and largest boost normalization will apply.
const MIN_GAIN_DB: f64 = -20.0;
const MAX_GAIN_DB: f64 = 6.0;
/// A boost never pushes the loudest sample above this level.
const PEAK_CEILING_DBFS: f64 = -1.0;
/// Until a track is measured, assume a typical modern master. Music on
/// YouTube mostly lands between -7 and -10 LUFS.
const ASSUMED_UNMEASURED_LUFS: f64 = -10.0;
/// How fast the applied gain follows a changing estimate. Cuts are quick so a
/// loud section is caught; boosts are slow so nobody notices them.
const GAIN_FALL_DB_PER_SEC: f64 = 12.0;
const GAIN_RISE_DB_PER_SEC: f64 = 3.0;
/// The first track starts once this much of it has been measured.
const INITIAL_ANALYSIS: Duration = Duration::from_secs(10);
/// Integrated loudness over this much audio is representative; stop there.
const MAX_ANALYSIS: Duration = Duration::from_secs(20 * 60);
/// Publish a refined estimate after each chunk of this much audio.
const PUBLISH_EVERY: Duration = Duration::from_secs(5);

fn target_lufs() -> f64 {
    let target = *MUSIC_TARGET_LUFS;
    if target.is_finite() {
        target.clamp(-30.0, -5.0)
    } else {
        -16.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Progress {
    /// songbird hasn't loaded the track yet.
    #[default]
    Pending,
    /// Analysis is running; the estimate covers part of the track.
    Measuring,
    /// The estimate covers the whole track, or its first `MAX_ANALYSIS`.
    Complete,
    /// The track can't be (fully) measured: it streams unbuffered, or the
    /// analysis stopped early. Any partial estimate is kept.
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct LoudnessEstimate {
    /// Gated integrated loudness of the audio measured so far.
    integrated_lufs: Option<f64>,
    /// Largest sample magnitude seen so far, linear (1.0 = full scale).
    peak: f64,
    /// How much audio the estimate covers.
    analysed: Duration,
    progress: Progress,
}

impl LoudnessEstimate {
    /// Gain, in dB, that brings this track to the configured target.
    pub(super) fn gain_db(&self) -> f64 {
        self.gain_db_for(target_lufs())
    }

    fn gain_db_for(&self, target: f64) -> f64 {
        let Some(lufs) = self.integrated_lufs else {
            return (target - ASSUMED_UNMEASURED_LUFS).clamp(MIN_GAIN_DB, 0.0);
        };
        let gain = (target - lufs).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        if gain <= 0.0 {
            return gain;
        }
        // On a partial measurement a quiet intro would set a boost that the
        // chorus then arrives with, so only a complete one may boost.
        if self.progress != Progress::Complete {
            return 0.0;
        }
        let headroom = if self.peak > 0.0 {
            PEAK_CEILING_DBFS - 20.0 * self.peak.log10()
        } else {
            0.0
        };
        gain.min(headroom.max(0.0))
    }

    fn ready_to_start(&self) -> bool {
        self.analysed >= INITIAL_ANALYSIS
            || matches!(self.progress, Progress::Complete | Progress::Unavailable)
    }

    /// Short summary for the now-playing embed.
    pub(super) fn describe(&self) -> String {
        let gain = self.gain_db();
        match (self.progress, self.integrated_lufs) {
            (Progress::Complete, Some(lufs)) => format!("{lufs:.1} LUFS · {gain:+.1} dB"),
            _ => format!("{gain:+.1} dB (est.)"),
        }
    }
}

/// A track's loudness estimate, written by the analysis thread and read by
/// the volume driver and the now-playing embed.
pub(super) struct TrackLoudness {
    estimate: watch::Sender<LoudnessEstimate>,
}

impl Default for TrackLoudness {
    fn default() -> Self {
        Self {
            estimate: watch::channel(LoudnessEstimate::default()).0,
        }
    }
}

impl std::fmt::Debug for TrackLoudness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TrackLoudness")
            .field(&self.estimate())
            .finish()
    }
}

impl TrackLoudness {
    pub(super) fn estimate(&self) -> LoudnessEstimate {
        *self.estimate.borrow()
    }

    fn publish(&self, estimate: LoudnessEstimate) {
        self.estimate.send_replace(estimate);
    }

    fn set_progress(&self, progress: Progress) {
        self.estimate
            .send_modify(|estimate| estimate.progress = progress);
    }

    pub(super) fn mark_unavailable(&self) {
        self.set_progress(Progress::Unavailable);
    }

    /// Waits until enough of the track is measured to start it safely, or
    /// until `timeout`, whichever comes first.
    pub(super) async fn wait_for_initial(&self, timeout: Duration) {
        let mut estimate = self.estimate.subscribe();
        let wait = async move {
            loop {
                if estimate.borrow_and_update().ready_to_start() {
                    break;
                }
                if estimate.changed().await.is_err() {
                    break;
                }
            }
        };
        if tokio::time::timeout(timeout, wait).await.is_err() {
            log::debug!("Starting track before its initial loudness estimate");
        }
    }
}

/// Measures `source` on a blocking thread, publishing refined estimates as it
/// goes. Stops early once the track is dropped (skipped or stopped).
pub(super) fn spawn_analysis(source: Memory, loudness: Weak<TrackLoudness>) {
    if let Some(track) = loudness.upgrade() {
        track.set_progress(Progress::Measuring);
    }
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        let result = analyse(source, &loudness);
        let Some(track) = loudness.upgrade() else {
            return;
        };
        let estimate = track.estimate();
        match result {
            Ok(()) => log::info!(
                "Measured track loudness {:?} LUFS, peak {:.1} dBFS over {:.0?} in {:.1?}; applying {:+.1} dB",
                estimate
                    .integrated_lufs
                    .map(|lufs| (lufs * 10.0).round() / 10.0),
                20.0 * estimate.peak.max(f64::MIN_POSITIVE).log10(),
                estimate.analysed,
                started.elapsed(),
                estimate.gain_db()
            ),
            Err(error) => {
                log::warn!(
                    "Loudness analysis stopped after {:.0?} of audio: {error}",
                    estimate.analysed
                );
                track.mark_unavailable();
            }
        }
    });
}

fn analyse(
    source: Memory,
    loudness: &Weak<TrackLoudness>,
) -> Result<(), Box<dyn StdError + Send + Sync>> {
    let stream = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
    let probed = get_probe().format(
        &Hint::new(),
        stream,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let track_id = track.id;
    let mut decoder = get_codec_registry().make(&track.codec_params, &DecoderOptions::default())?;

    let mut meter: Option<EbuR128> = None;
    let mut samples: Option<SampleBuffer<f32>> = None;
    let mut analysed = Duration::ZERO;
    let mut next_publish = PUBLISH_EVERY;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                break;
            }
            Err(error) => return Err(error.into()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // A single corrupt packet; playback skips it too.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) => return Err(error.into()),
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        let frames = decoded.frames();
        if frames == 0 || channels == 0 {
            continue;
        }
        if meter.is_none() {
            meter = Some(EbuR128::new(
                channels as u32,
                spec.rate,
                Mode::I | Mode::SAMPLE_PEAK | Mode::HISTOGRAM,
            )?);
        }
        // The format never changes mid-track in practice; skip if it does
        // rather than mixing two layouts into one measurement.
        let Some(meter) = meter
            .as_mut()
            .filter(|meter| meter.rate() == spec.rate && meter.channels() as usize == channels)
        else {
            continue;
        };
        let needed = decoded.capacity() * channels;
        if samples
            .as_ref()
            .is_none_or(|buffer| buffer.capacity() < needed)
        {
            samples = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let Some(buffer) = samples.as_mut() else {
            continue;
        };
        buffer.copy_interleaved_ref(decoded);
        meter.add_frames_f32(buffer.samples())?;
        analysed += Duration::from_secs_f64(frames as f64 / f64::from(spec.rate));

        let done = analysed >= MAX_ANALYSIS;
        if analysed >= next_publish || done {
            next_publish = analysed + PUBLISH_EVERY;
            let Some(track) = loudness.upgrade() else {
                return Ok(());
            };
            let progress = if done {
                Progress::Complete
            } else {
                Progress::Measuring
            };
            track.publish(read_meter(meter, analysed, progress));
            if done {
                return Ok(());
            }
        }
    }

    if let Some(track) = loudness.upgrade() {
        match &meter {
            Some(meter) => track.publish(read_meter(meter, analysed, Progress::Complete)),
            None => return Err("no audio decoded".into()),
        }
    }
    Ok(())
}

fn read_meter(meter: &EbuR128, analysed: Duration, progress: Progress) -> LoudnessEstimate {
    LoudnessEstimate {
        // Silence measures as -inf; treat it as unmeasured.
        integrated_lufs: meter.loudness_global().ok().filter(|lufs| lufs.is_finite()),
        peak: (0..meter.channels())
            .filter_map(|channel| meter.sample_peak(channel).ok())
            .fold(0.0, f64::max),
        analysed,
        progress,
    }
}

/// The volume listeners picked for a guild, shared by every track's driver so
/// it carries over from one track to the next.
#[derive(Debug)]
pub(super) struct SharedVolume(AtomicU32);

impl Default for SharedVolume {
    fn default() -> Self {
        Self(AtomicU32::new(1.0_f32.to_bits()))
    }
}

impl SharedVolume {
    pub(super) fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub(super) fn set(&self, volume: f32) {
        self.0.store(volume.to_bits(), Ordering::Relaxed);
    }
}

/// Periodic track event that keeps the track's volume at
/// listener volume × normalization gain × fade-in.
///
/// songbird applies volume as a flat multiplier per 20 ms frame with no
/// ramping, so the driver runs every frame and moves in small steps.
pub(super) struct VolumeDriver {
    loudness: Arc<TrackLoudness>,
    volume: Arc<SharedVolume>,
    state: Mutex<DriverState>,
}

#[derive(Default)]
struct DriverState {
    gain_db: Option<f64>,
    last_sent: Option<f32>,
}

impl VolumeDriver {
    pub(super) fn new(loudness: Arc<TrackLoudness>, volume: Arc<SharedVolume>) -> Self {
        Self {
            loudness,
            volume,
            state: Mutex::default(),
        }
    }

    /// The volume to apply now, or `None` if it hasn't changed.
    fn next_volume(&self, position: Duration) -> Option<f32> {
        let target = self.loudness.estimate().gain_db();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let gain = state
            .gain_db
            .map_or(target, |current| glide(current, target));
        state.gain_db = Some(gain);
        let volume = self.volume.get() * db_to_linear(gain) * fade_in(position);
        if state
            .last_sent
            .is_some_and(|last| (last - volume).abs() < 1e-4)
        {
            return None;
        }
        state.last_sent = Some(volume);
        Some(volume)
    }
}

#[serenity::async_trait]
impl VoiceEventHandler for VolumeDriver {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        if let EventContext::Track([(state, handle)]) = ctx
            && let Some(volume) = self.next_volume(state.position)
            && let Err(error) = handle.set_volume(volume)
        {
            log::debug!("Unable to set track volume: {:?}", error);
        }
        None
    }
}

/// Moves `current` one tick toward `target`: quickly down, slowly up.
fn glide(current: f64, target: f64) -> f64 {
    let tick = VOLUME_TICK.as_secs_f64();
    if target < current {
        (current - GAIN_FALL_DB_PER_SEC * tick).max(target)
    } else {
        (current + GAIN_RISE_DB_PER_SEC * tick).min(target)
    }
}

/// Quadratic ramp from silence; gentler at the start than a linear one.
fn fade_in(position: Duration) -> f32 {
    let t = (position.as_secs_f64() / FADE_IN.as_secs_f64()).clamp(0.0, 1.0);
    (t * t) as f32
}

fn db_to_linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estimate(lufs: f64, peak_dbfs: f64, progress: Progress) -> LoudnessEstimate {
        LoudnessEstimate {
            integrated_lufs: Some(lufs),
            peak: 10f64.powf(peak_dbfs / 20.0),
            analysed: Duration::from_secs(60),
            progress,
        }
    }

    #[test]
    fn loud_master_is_cut_to_target() {
        let gain = estimate(-8.0, 0.0, Progress::Complete).gain_db_for(-16.0);
        assert!((gain + 8.0).abs() < 1e-9, "{gain}");
    }

    #[test]
    fn cut_is_capped() {
        let gain = estimate(10.0, 0.0, Progress::Complete).gain_db_for(-16.0);
        assert_eq!(gain, MIN_GAIN_DB);
    }

    #[test]
    fn partial_estimate_never_boosts() {
        let partial = estimate(-30.0, -20.0, Progress::Measuring);
        assert_eq!(partial.gain_db_for(-16.0), 0.0);
        let unavailable = estimate(-30.0, -20.0, Progress::Unavailable);
        assert_eq!(unavailable.gain_db_for(-16.0), 0.0);
    }

    #[test]
    fn partial_estimate_still_cuts() {
        let gain = estimate(-6.0, 0.0, Progress::Measuring).gain_db_for(-16.0);
        assert!((gain + 10.0).abs() < 1e-9, "{gain}");
    }

    #[test]
    fn boost_is_limited_by_peak_headroom() {
        // Wants +6 dB, but the peak at -3 dBFS leaves only 2 dB below -1 dBFS.
        let gain = estimate(-22.0, -3.0, Progress::Complete).gain_db_for(-16.0);
        assert!((gain - 2.0).abs() < 1e-9, "{gain}");
    }

    #[test]
    fn unmeasured_track_assumes_a_loud_master() {
        let gain = LoudnessEstimate::default().gain_db_for(-16.0);
        assert!(
            (gain - (-16.0 - ASSUMED_UNMEASURED_LUFS)).abs() < 1e-9,
            "{gain}"
        );
    }

    #[test]
    fn glide_falls_fast_and_rises_slowly() {
        let tick = VOLUME_TICK.as_secs_f64();
        assert!((glide(0.0, -10.0) + GAIN_FALL_DB_PER_SEC * tick).abs() < 1e-9);
        assert!((glide(-10.0, 0.0) - (-10.0 + GAIN_RISE_DB_PER_SEC * tick)).abs() < 1e-9);
        assert_eq!(glide(-1.0, -1.1), -1.1);
    }

    #[test]
    fn fade_starts_silent_and_reaches_full() {
        assert_eq!(fade_in(Duration::ZERO), 0.0);
        assert!(fade_in(FADE_IN / 2) < 0.5);
        assert_eq!(fade_in(FADE_IN), 1.0);
        assert_eq!(fade_in(FADE_IN * 3), 1.0);
    }

    /// 16-bit stereo PCM WAV of an in-phase sine on both channels.
    fn sine_wav(amplitude: f64, frequency: f64, secs: u32, rate: u32) -> Vec<u8> {
        let frames = rate * secs;
        let data_len = frames * 2 * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // channels
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes()); // byte rate
        wav.extend_from_slice(&4u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for frame in 0..frames {
            let phase = 2.0 * std::f64::consts::PI * frequency * f64::from(frame) / f64::from(rate);
            let sample = ((amplitude * phase.sin()) * f64::from(i16::MAX)).round() as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        wav
    }

    /// EBU Tech 3341 reference: a 1 kHz stereo sine at -23 dBFS reads -23 LUFS.
    #[tokio::test]
    async fn analysis_measures_reference_sine() {
        use songbird::input::core::io::MediaSource;
        use songbird::input::{AudioStream, Input, LiveInput};

        let wav = sine_wav(10f64.powf(-23.0 / 20.0), 1000.0, 20, 48_000);
        let stream = AudioStream {
            input: Box::new(std::io::Cursor::new(wav)) as Box<dyn MediaSource>,
        };
        let memory = Memory::new(Input::Live(LiveInput::Raw(stream), None))
            .await
            .expect("cache the test signal");
        let loudness = Arc::new(TrackLoudness::default());
        analyse(memory, &Arc::downgrade(&loudness)).expect("analyse the test signal");

        let estimate = loudness.estimate();
        assert_eq!(estimate.progress, Progress::Complete);
        let lufs = estimate.integrated_lufs.expect("a finite loudness");
        assert!((lufs + 23.0).abs() < 0.2, "{lufs} LUFS");
        let peak_dbfs = 20.0 * estimate.peak.log10();
        assert!((peak_dbfs + 23.0).abs() < 0.1, "{peak_dbfs} dBFS");
        assert!((estimate.analysed.as_secs_f64() - 20.0).abs() < 0.1);
        // Quieter than a -16 target by 7 dB; the boost caps at MAX_GAIN_DB.
        assert_eq!(estimate.gain_db_for(-16.0), MAX_GAIN_DB);
    }
}
