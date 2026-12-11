use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::loudness::{SharedVolume, TrackLoudness, VOLUME_TICK, VolumeDriver};
use super::source::{BufferedYoutube, media_client};
use crate::env::FOOTER_URL;
use crate::{Context, Error, colors};
use poise::serenity_prelude as serenity;
use songbird::events::{
    Event, EventContext, EventData, EventHandler as VoiceEventHandler, TrackEvent,
};
use songbird::input::{AuxMetadata, Compose, YoutubeDl};
use songbird::tracks::{PlayMode, Track, TrackHandle, TrackState};
use tokio::sync::{Mutex, RwLock};
use url::Url;
use uuid::Uuid;

const SEARCH_TTL: Duration = Duration::from_secs(120);
const MAX_QUEUE_DISPLAY: usize = 10;
const PROGRESS_SEGMENTS: usize = 12;
const ALLOWED_MEDIA_HOSTS: &[&str] = &["youtube.com", "youtu.be", "youtube-nocookie.com"];
/// How long before the current track ends the next one starts loading.
/// Loading re-runs yt-dlp, which can take several seconds, then downloads and
/// measures the track, so 5 s (songbird's default) left gaps between tracks.
const PRELOAD_LEAD: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
pub struct MusicManager {
    players: RwLock<HashMap<serenity::GuildId, Arc<Mutex<GuildPlayer>>>>,
    searches: Mutex<HashMap<Uuid, PendingSearch>>,
}

#[derive(Debug)]
struct GuildPlayer {
    voice_channel_id: serenity::ChannelId,
    announcement_channel_id: serenity::ChannelId,
    current: Option<QueueItem>,
    upcoming: VecDeque<QueueItem>,
    active_track_id: Option<Uuid>,
    control_message: Option<ControlMessage>,
    /// Listener-chosen volume. Lives on the guild rather than the track so it
    /// carries over: a new track used to start back at 100%.
    volume: Arc<SharedVolume>,
}

#[derive(Clone, Debug)]
struct QueueItem {
    id: Uuid,
    title: String,
    source_url: Option<String>,
    duration: Option<Duration>,
    thumbnail: Option<String>,
    requester_id: serenity::UserId,
    requester_name: String,
    text_channel_id: serenity::ChannelId,
    handle: Option<TrackHandle>,
    loudness: Arc<TrackLoudness>,
}

#[derive(Clone, Copy, Debug)]
struct ControlMessage {
    channel_id: serenity::ChannelId,
    message_id: serenity::MessageId,
}

#[derive(Clone, Debug)]
struct PlayerSnapshot {
    voice_channel_id: serenity::ChannelId,
    current: QueueItem,
    upcoming: Vec<QueueItem>,
    active: bool,
    control_message: Option<ControlMessage>,
    volume: f32,
}

#[derive(Clone, Debug)]
struct SearchChoice {
    metadata: AuxMetadata,
}

#[derive(Debug)]
struct PendingSearch {
    created_at: Instant,
    guild_id: serenity::GuildId,
    text_channel_id: serenity::ChannelId,
    requester_id: serenity::UserId,
    requester_name: String,
    choices: Vec<SearchChoice>,
}

enum MediaRequest {
    Direct(String),
    Search(String),
}

#[derive(Clone, Copy)]
enum LifecycleEvent {
    Started,
    Ended,
    Failed,
}

struct TrackLifecycleNotifier {
    music: Arc<MusicManager>,
    http: Arc<serenity::Http>,
    guild_id: serenity::GuildId,
    track_id: Uuid,
    event: LifecycleEvent,
}

impl GuildPlayer {
    fn new(
        voice_channel_id: serenity::ChannelId,
        announcement_channel_id: serenity::ChannelId,
    ) -> Self {
        Self {
            voice_channel_id,
            announcement_channel_id,
            current: None,
            upcoming: VecDeque::new(),
            active_track_id: None,
            control_message: None,
            volume: Arc::default(),
        }
    }
}

impl QueueItem {
    fn from_metadata(
        metadata: AuxMetadata,
        fallback_url: Option<String>,
        requester_id: serenity::UserId,
        requester_name: String,
        text_channel_id: serenity::ChannelId,
    ) -> Self {
        let title = metadata
            .title
            .or(metadata.track)
            .unwrap_or_else(|| "Untitled".to_string());
        Self {
            id: Uuid::new_v4(),
            title,
            source_url: metadata.source_url.or(fallback_url),
            duration: metadata.duration,
            thumbnail: metadata.thumbnail,
            requester_id,
            requester_name,
            text_channel_id,
            handle: None,
            loudness: Arc::default(),
        }
    }
}

impl MusicManager {
    async fn player(&self, guild_id: serenity::GuildId) -> Option<Arc<Mutex<GuildPlayer>>> {
        self.players.read().await.get(&guild_id).cloned()
    }

    async fn ensure_player(
        &self,
        guild_id: serenity::GuildId,
        voice_channel_id: serenity::ChannelId,
        announcement_channel_id: serenity::ChannelId,
    ) -> Arc<Mutex<GuildPlayer>> {
        if let Some(player) = self.player(guild_id).await {
            let mut state = player.lock().await;
            state.voice_channel_id = voice_channel_id;
            state.announcement_channel_id = announcement_channel_id;
            drop(state);
            return player;
        }
        let mut players = self.players.write().await;
        players
            .entry(guild_id)
            .or_insert_with(|| {
                Arc::new(Mutex::new(GuildPlayer::new(
                    voice_channel_id,
                    announcement_channel_id,
                )))
            })
            .clone()
    }

    async fn remove_player(&self, guild_id: serenity::GuildId) -> Option<GuildPlayer> {
        let player = self.players.write().await.remove(&guild_id)?;
        let mut state = player.lock().await;
        Some(GuildPlayer {
            voice_channel_id: state.voice_channel_id,
            announcement_channel_id: state.announcement_channel_id,
            current: state.current.take(),
            upcoming: std::mem::take(&mut state.upcoming),
            active_track_id: state.active_track_id.take(),
            control_message: state.control_message.take(),
            volume: state.volume.clone(),
        })
    }

    async fn volume(&self, guild_id: serenity::GuildId) -> Option<Arc<SharedVolume>> {
        Some(self.player(guild_id).await?.lock().await.volume.clone())
    }

    async fn enqueue_metadata(&self, guild_id: serenity::GuildId, item: QueueItem) -> usize {
        let Some(player) = self.player(guild_id).await else {
            return 0;
        };
        let mut state = player.lock().await;
        state.announcement_channel_id = item.text_channel_id;
        if state.current.is_none() {
            state.current = Some(item);
            1
        } else {
            state.upcoming.push_back(item);
            state.upcoming.len() + 1
        }
    }

    async fn attach_handle(
        &self,
        guild_id: serenity::GuildId,
        track_id: Uuid,
        handle: TrackHandle,
    ) {
        let Some(player) = self.player(guild_id).await else {
            return;
        };
        let mut state = player.lock().await;
        if let Some(current) = state.current.as_mut()
            && current.id == track_id
        {
            current.handle = Some(handle);
            return;
        }
        if let Some(item) = state.upcoming.iter_mut().find(|item| item.id == track_id) {
            item.handle = Some(handle);
        }
    }

    async fn snapshot(&self, guild_id: serenity::GuildId) -> Option<PlayerSnapshot> {
        let player = self.player(guild_id).await?;
        let state = player.lock().await;
        let current = state.current.clone()?;
        Some(PlayerSnapshot {
            voice_channel_id: state.voice_channel_id,
            active: state.active_track_id == Some(current.id),
            current,
            upcoming: state.upcoming.iter().cloned().collect(),
            control_message: state.control_message,
            volume: state.volume.get(),
        })
    }

    async fn track_started(
        &self,
        guild_id: serenity::GuildId,
        track_id: Uuid,
    ) -> Option<PlayerSnapshot> {
        let player = self.player(guild_id).await?;
        let mut state = player.lock().await;
        if state.active_track_id == Some(track_id) {
            return None;
        }
        if state.current.as_ref().map(|item| item.id) != Some(track_id) {
            let index = state.upcoming.iter().position(|item| item.id == track_id)?;
            let item = state.upcoming.remove(index)?;
            state.current = Some(item);
        }
        state.active_track_id = Some(track_id);
        let current = state.current.clone()?;
        Some(PlayerSnapshot {
            voice_channel_id: state.voice_channel_id,
            current,
            upcoming: state.upcoming.iter().cloned().collect(),
            active: true,
            control_message: state.control_message,
            volume: state.volume.get(),
        })
    }

    async fn track_finished(
        &self,
        guild_id: serenity::GuildId,
        track_id: Uuid,
    ) -> Option<(QueueItem, Option<ControlMessage>)> {
        let player = self.player(guild_id).await?;
        let mut state = player.lock().await;
        if state.current.as_ref().map(|item| item.id) != Some(track_id) {
            return None;
        }
        state.active_track_id = None;
        Some((state.current.take()?, state.control_message))
    }

    async fn set_control_message(
        &self,
        guild_id: serenity::GuildId,
        track_id: Uuid,
        control_message: ControlMessage,
    ) {
        let Some(player) = self.player(guild_id).await else {
            return;
        };
        let mut state = player.lock().await;
        if state.current.as_ref().map(|item| item.id) == Some(track_id) {
            state.control_message = Some(control_message);
        }
    }

    async fn current_for_control(
        &self,
        guild_id: serenity::GuildId,
        track_id: Uuid,
        message_id: serenity::MessageId,
    ) -> Option<PlayerSnapshot> {
        let snapshot = self.snapshot(guild_id).await?;
        if snapshot.current.id != track_id
            || snapshot.control_message.map(|message| message.message_id) != Some(message_id)
        {
            return None;
        }
        Some(snapshot)
    }

    async fn remove_upcoming(
        &self,
        guild_id: serenity::GuildId,
        position: usize,
    ) -> Option<QueueItem> {
        let player = self.player(guild_id).await?;
        player
            .lock()
            .await
            .upcoming
            .remove(position.checked_sub(1)?)
    }

    async fn clear_upcoming(&self, guild_id: serenity::GuildId) -> usize {
        let Some(player) = self.player(guild_id).await else {
            return 0;
        };
        let mut state = player.lock().await;
        let count = state.upcoming.len();
        state.upcoming.clear();
        count
    }

    async fn stop_playback(
        &self,
        guild_id: serenity::GuildId,
    ) -> Option<(QueueItem, Option<ControlMessage>)> {
        let player = self.player(guild_id).await?;
        let mut state = player.lock().await;
        state.upcoming.clear();
        state.active_track_id = None;
        Some((state.current.take()?, state.control_message))
    }

    async fn add_search(&self, search: PendingSearch) -> Uuid {
        let mut searches = self.searches.lock().await;
        searches.retain(|_, pending| pending.created_at.elapsed() <= SEARCH_TTL);
        let id = Uuid::new_v4();
        searches.insert(id, search);
        id
    }

    async fn take_search(
        &self,
        id: Uuid,
        requester_id: serenity::UserId,
        guild_id: Option<serenity::GuildId>,
        channel_id: serenity::ChannelId,
    ) -> Option<PendingSearch> {
        let mut searches = self.searches.lock().await;
        searches.retain(|_, pending| pending.created_at.elapsed() <= SEARCH_TTL);
        let pending = searches.get(&id)?;
        if pending.requester_id != requester_id
            || guild_id != Some(pending.guild_id)
            || channel_id != pending.text_channel_id
        {
            return None;
        }
        searches.remove(&id)
    }
}

#[serenity::async_trait]
impl VoiceEventHandler for TrackLifecycleNotifier {
    async fn act(&self, ctx: &EventContext<'_>) -> Option<Event> {
        match self.event {
            LifecycleEvent::Started => {
                let is_playing = matches!(
                    ctx,
                    EventContext::Track([(state, _)]) if state.playing == PlayMode::Play
                );
                if is_playing
                    && let Some(snapshot) =
                        self.music.track_started(self.guild_id, self.track_id).await
                    && let Err(error) =
                        upsert_control_message(&self.music, &self.http, self.guild_id, snapshot)
                            .await
                {
                    log::error!(
                        "Failed to publish music controls for guild {} track {}: {:?}",
                        self.guild_id,
                        self.track_id,
                        error
                    );
                }
            }
            LifecycleEvent::Ended | LifecycleEvent::Failed => {
                let status = if matches!(self.event, LifecycleEvent::Failed) {
                    "Playback failed"
                } else {
                    "Finished"
                };
                if let Some((item, control)) = self
                    .music
                    .track_finished(self.guild_id, self.track_id)
                    .await
                    && let Some(control) = control
                    && let Err(error) =
                        edit_terminal_control(&self.http, control, &item, status).await
                {
                    log::warn!(
                        "Failed to retire music controls for guild {} track {}: {:?}",
                        self.guild_id,
                        self.track_id,
                        error
                    );
                }
            }
        }
        Some(Event::Cancel)
    }
}

#[poise::command(
    prefix_command,
    slash_command,
    subcommands(
        "join", "leave", "play", "queue", "now", "pause", "resume", "skip", "stop", "remove",
        "clear"
    ),
    subcommand_required,
    category = "Music"
)]
pub async fn music(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Join your current voice channel.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn join(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let Some((guild_id, voice_channel_id)) = guild_and_author_voice(&ctx).await? else {
        return Ok(());
    };
    match join_voice(
        ctx.serenity_context(),
        &ctx.data().music,
        guild_id,
        voice_channel_id,
        ctx.channel_id(),
        true,
    )
    .await
    {
        Ok(()) => {
            send_status(
                &ctx,
                format!("Joined <#{}>", voice_channel_id.get()),
                colors::GREEN,
            )
            .await?;
        }
        Err(message) => send_status(&ctx, message, colors::ERROR).await?,
    }
    Ok(())
}

/// Leave voice and discard the queue.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn leave(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    let Some(manager) = songbird::get(ctx.serenity_context()).await else {
        send_status(&ctx, "Voice playback is unavailable.", colors::ERROR).await?;
        return Ok(());
    };
    let result = if manager.get(guild_id).is_some() {
        match manager.remove(guild_id).await {
            Ok(()) => {
                let player = ctx.data().music.remove_player(guild_id).await;
                if let Some(player) = player
                    && let (Some(item), Some(control)) = (player.current, player.control_message)
                {
                    let _ = edit_terminal_control(
                        &ctx.serenity_context().http,
                        control,
                        &item,
                        "Disconnected",
                    )
                    .await;
                }
                (
                    "Left voice and cleared the queue.".to_string(),
                    colors::GREEN,
                )
            }
            Err(error) => {
                log::error!("Failed to leave voice in guild {}: {:?}", guild_id, error);
                (
                    "I couldn't leave the voice channel.".to_string(),
                    colors::ERROR,
                )
            }
        }
    } else {
        ctx.data().music.remove_player(guild_id).await;
        ("I'm not connected to voice.".to_string(), colors::CRUST)
    };
    send_status(&ctx, result.0, result.1).await?;
    Ok(())
}

/// Play a URL or search YouTube.
#[poise::command(prefix_command, slash_command, category = "Music", aliases("add"))]
pub async fn play(
    ctx: Context<'_>,
    #[description = "HTTPS YouTube URL or search terms"] query: String,
) -> Result<(), Error> {
    ctx.defer().await?;
    play_request(&ctx, query).await
}

/// Show the queue. Supplying a query remains supported for backwards compatibility.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn queue(
    ctx: Context<'_>,
    #[description = "Optional URL/search to enqueue (legacy behavior)"] query: Option<String>,
) -> Result<(), Error> {
    ctx.defer().await?;
    if let Some(query) = query {
        return play_request(&ctx, query).await;
    }
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    let Some(snapshot) = ctx.data().music.snapshot(guild_id).await else {
        send_status(&ctx, "The queue is empty.", colors::CRUST).await?;
        return Ok(());
    };
    let state = track_state(&snapshot.current).await;
    let mut eta = snapshot
        .current
        .duration
        .map(|duration| {
            duration.saturating_sub(state.as_ref().map_or(Duration::ZERO, |s| s.position))
        })
        .unwrap_or_default();
    let mut lines = Vec::new();
    for (index, item) in snapshot.upcoming.iter().take(MAX_QUEUE_DISPLAY).enumerate() {
        lines.push(format!(
            "`{}` {} — starts in `{}`",
            index + 1,
            linked_title(item),
            format_duration(eta)
        ));
        eta += item.duration.unwrap_or_default();
    }
    if snapshot.upcoming.len() > MAX_QUEUE_DISPLAY {
        lines.push(format!(
            "…and {} more",
            snapshot.upcoming.len() - MAX_QUEUE_DISPLAY
        ));
    }
    let description = if lines.is_empty() {
        "Nothing is queued after the current track.".to_string()
    } else {
        lines.join("\n")
    };
    let embed = serenity::CreateEmbed::new()
        .title("Music queue")
        .description(description)
        .field("Now playing", linked_title(&snapshot.current), false)
        .field("Upcoming", snapshot.upcoming.len().to_string(), true)
        .color(colors::PEACH)
        .footer(footer())
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Show the current track.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn now(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    let Some(snapshot) = ctx.data().music.snapshot(guild_id).await else {
        send_status(&ctx, "Nothing is playing.", colors::CRUST).await?;
        return Ok(());
    };
    let state = track_state(&snapshot.current).await;
    let embed = now_playing_embed(&snapshot, state.as_ref(), None);
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Pause the current track.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn pause(ctx: Context<'_>) -> Result<(), Error> {
    control_command(ctx, ControlCommand::Pause).await
}

/// Resume the current track.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn resume(ctx: Context<'_>) -> Result<(), Error> {
    control_command(ctx, ControlCommand::Resume).await
}

/// Skip the current track.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn skip(ctx: Context<'_>) -> Result<(), Error> {
    control_command(ctx, ControlCommand::Skip).await
}

/// Stop playback and clear the queue without disconnecting.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn stop(ctx: Context<'_>) -> Result<(), Error> {
    control_command(ctx, ControlCommand::Stop).await
}

/// Remove an upcoming track by its displayed queue position.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn remove(
    ctx: Context<'_>,
    #[description = "Upcoming queue position, starting at 1"] position: u32,
) -> Result<(), Error> {
    let position = position as usize;
    ctx.defer().await?;
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    if position == 0 {
        send_status(&ctx, "Queue positions start at 1.", colors::ERROR).await?;
        return Ok(());
    }
    let Some(item) = ctx.data().music.remove_upcoming(guild_id, position).await else {
        send_status(&ctx, "That queue position does not exist.", colors::ERROR).await?;
        return Ok(());
    };
    if let Some(manager) = songbird::get(ctx.serenity_context()).await
        && let Some(handler) = manager.get(guild_id)
    {
        let handler = handler.lock().await;
        if let Some(queued) = handler.queue().dequeue(position) {
            let _ = queued.stop();
        }
    }
    send_status(
        &ctx,
        format!("Removed **{}** from the queue.", item.title),
        colors::GREEN,
    )
    .await?;
    refresh_control_message(&ctx.data().music, &ctx.serenity_context().http, guild_id).await;
    Ok(())
}

/// Clear all upcoming tracks while leaving the current track playing.
#[poise::command(prefix_command, slash_command, category = "Music")]
pub async fn clear(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    let removed = ctx.data().music.clear_upcoming(guild_id).await;
    if let Some(manager) = songbird::get(ctx.serenity_context()).await
        && let Some(handler) = manager.get(guild_id)
    {
        let handler = handler.lock().await;
        while handler.queue().len() > 1 {
            if let Some(queued) = handler.queue().dequeue(1) {
                let _ = queued.stop();
            } else {
                break;
            }
        }
    }
    send_status(
        &ctx,
        format!("Cleared {removed} upcoming track(s)."),
        colors::GREEN,
    )
    .await?;
    refresh_control_message(&ctx.data().music, &ctx.serenity_context().http, guild_id).await;
    Ok(())
}

#[derive(Clone, Copy)]
enum ControlCommand {
    Pause,
    Resume,
    Skip,
    Stop,
}

async fn control_command(ctx: Context<'_>, command: ControlCommand) -> Result<(), Error> {
    ctx.defer().await?;
    let Some(guild_id) = require_guild(&ctx).await? else {
        return Ok(());
    };
    let Some(snapshot) = ctx.data().music.snapshot(guild_id).await else {
        send_status(&ctx, "Nothing is playing.", colors::CRUST).await?;
        return Ok(());
    };
    if !author_is_in_player_channel(&ctx, snapshot.voice_channel_id) {
        send_status(
            &ctx,
            "Join my voice channel before controlling playback.",
            colors::ERROR,
        )
        .await?;
        return Ok(());
    }
    let Some(handle) = snapshot.current.handle.clone() else {
        send_status(&ctx, "The current track is still loading.", colors::WARNING).await?;
        return Ok(());
    };
    let (message, color) = match command {
        ControlCommand::Pause => match handle.pause() {
            Ok(()) => ("Paused playback.", colors::GREEN),
            Err(error) => {
                log::warn!("Unable to pause track {}: {:?}", snapshot.current.id, error);
                ("I couldn't pause the current track.", colors::ERROR)
            }
        },
        ControlCommand::Resume => match handle.play() {
            Ok(()) => ("Resumed playback.", colors::GREEN),
            Err(error) => {
                log::warn!(
                    "Unable to resume track {}: {:?}",
                    snapshot.current.id,
                    error
                );
                ("I couldn't resume the current track.", colors::ERROR)
            }
        },
        ControlCommand::Skip => match handle.stop() {
            Ok(()) => ("Skipped the current track.", colors::GREEN),
            Err(error) => {
                log::warn!("Unable to skip track {}: {:?}", snapshot.current.id, error);
                ("I couldn't skip the current track.", colors::ERROR)
            }
        },
        ControlCommand::Stop => {
            if let Some(manager) = songbird::get(ctx.serenity_context()).await
                && let Some(handler) = manager.get(guild_id)
            {
                handler.lock().await.queue().stop();
            }
            if let Some((item, Some(control))) = ctx.data().music.stop_playback(guild_id).await {
                let _ =
                    edit_terminal_control(&ctx.serenity_context().http, control, &item, "Stopped")
                        .await;
            }
            ("Stopped playback and cleared the queue.", colors::GREEN)
        }
    };
    send_status(&ctx, message, color).await?;
    if matches!(command, ControlCommand::Pause | ControlCommand::Resume) {
        refresh_control_message(&ctx.data().music, &ctx.serenity_context().http, guild_id).await;
    }
    Ok(())
}

async fn play_request(ctx: &Context<'_>, query: String) -> Result<(), Error> {
    let Some((guild_id, voice_channel_id)) = guild_and_author_voice(ctx).await? else {
        return Ok(());
    };
    match classify_media_request(&query) {
        Ok(MediaRequest::Direct(url)) => {
            let mut source = YoutubeDl::new(media_client(), url.clone());
            let metadata = match source.aux_metadata().await {
                Ok(metadata) => metadata,
                Err(error) => {
                    log::warn!("Failed to resolve media URL: {:?}", error);
                    send_status(ctx, "I couldn't resolve that media URL.", colors::ERROR).await?;
                    return Ok(());
                }
            };
            match enqueue_source(
                ctx.serenity_context(),
                &ctx.data().music,
                guild_id,
                voice_channel_id,
                ctx.channel_id(),
                ctx.author().id,
                ctx.author().name.clone(),
                source,
                metadata,
                Some(url),
            )
            .await
            {
                Ok((item, position)) => send_queued(ctx, &item, position).await?,
                Err(message) => send_status(ctx, message, colors::ERROR).await?,
            }
        }
        Ok(MediaRequest::Search(query)) => {
            let mut search = YoutubeDl::new_search(media_client(), query);
            let choices = match search.search(Some(5)).await {
                Ok(results) => results
                    .filter(|metadata| metadata.source_url.is_some())
                    .map(|metadata| SearchChoice { metadata })
                    .collect::<Vec<_>>(),
                Err(error) => {
                    log::warn!("YouTube search failed: {:?}", error);
                    send_status(ctx, "I couldn't search YouTube right now.", colors::ERROR).await?;
                    return Ok(());
                }
            };
            if choices.is_empty() {
                send_status(ctx, "No matching tracks were found.", colors::CRUST).await?;
                return Ok(());
            }
            let options = choices
                .iter()
                .enumerate()
                .map(|(index, choice)| {
                    let title = choice
                        .metadata
                        .title
                        .as_deref()
                        .unwrap_or("Untitled result");
                    let details = format!(
                        "{} • {}",
                        choice.metadata.channel.as_deref().unwrap_or("YouTube"),
                        choice
                            .metadata
                            .duration
                            .map(format_duration)
                            .unwrap_or_else(|| "unknown duration".to_string())
                    );
                    serenity::CreateSelectMenuOption::new(truncate(title, 100), index.to_string())
                        .description(truncate(&details, 100))
                })
                .collect();
            let search_id = ctx
                .data()
                .music
                .add_search(PendingSearch {
                    created_at: Instant::now(),
                    guild_id,
                    text_channel_id: ctx.channel_id(),
                    requester_id: ctx.author().id,
                    requester_name: ctx.author().name.clone(),
                    choices,
                })
                .await;
            let select = serenity::CreateSelectMenu::new(
                format!("music_search:{search_id}"),
                serenity::CreateSelectMenuKind::String { options },
            )
            .placeholder("Choose a track")
            .min_values(1)
            .max_values(1);
            ctx.send(
                poise::CreateReply::default()
                    .content(
                        "Choose one of the search results below. This menu expires in 2 minutes.",
                    )
                    .components(vec![serenity::CreateActionRow::SelectMenu(select)]),
            )
            .await?;
        }
        Err(message) => send_status(ctx, message, colors::ERROR).await?,
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn enqueue_source(
    serenity_ctx: &serenity::Context,
    music: &Arc<MusicManager>,
    guild_id: serenity::GuildId,
    voice_channel_id: serenity::ChannelId,
    text_channel_id: serenity::ChannelId,
    requester_id: serenity::UserId,
    requester_name: String,
    source: YoutubeDl<'static>,
    metadata: AuxMetadata,
    fallback_url: Option<String>,
) -> Result<(QueueItem, usize), String> {
    join_voice(
        serenity_ctx,
        music,
        guild_id,
        voice_channel_id,
        text_channel_id,
        false,
    )
    .await?;
    let item = QueueItem::from_metadata(
        metadata,
        fallback_url,
        requester_id,
        requester_name,
        text_channel_id,
    );
    let preload_time = item
        .duration
        .map(|duration| duration.saturating_sub(PRELOAD_LEAD));
    let volume = music.volume(guild_id).await.unwrap_or_default();
    let position = music.enqueue_metadata(guild_id, item.clone()).await;
    // Starts silent; the volume driver fades it in at its normalized level
    // from the first mixer frame on.
    let mut track = Track::new_with_uuid(
        BufferedYoutube::new(source, item.loudness.clone()).into(),
        item.id,
    )
    .volume(0.0);
    track.events.add_event(
        EventData::new(
            Event::Periodic(VOLUME_TICK, None),
            VolumeDriver::new(item.loudness.clone(), volume),
        ),
        Duration::ZERO,
    );
    for event in [TrackEvent::Playable, TrackEvent::Play] {
        track.events.add_event(
            EventData::new(
                Event::Track(event),
                TrackLifecycleNotifier {
                    music: music.clone(),
                    http: serenity_ctx.http.clone(),
                    guild_id,
                    track_id: item.id,
                    event: LifecycleEvent::Started,
                },
            ),
            Duration::ZERO,
        );
    }
    for (event, lifecycle) in [
        (TrackEvent::End, LifecycleEvent::Ended),
        (TrackEvent::Error, LifecycleEvent::Failed),
    ] {
        track.events.add_event(
            EventData::new(
                Event::Track(event),
                TrackLifecycleNotifier {
                    music: music.clone(),
                    http: serenity_ctx.http.clone(),
                    guild_id,
                    track_id: item.id,
                    event: lifecycle,
                },
            ),
            Duration::ZERO,
        );
    }
    let manager = songbird::get(serenity_ctx)
        .await
        .ok_or_else(|| "Voice playback is unavailable.".to_string())?;
    let handler = manager.get(guild_id).ok_or_else(|| {
        "I lost the voice connection before the track could be queued.".to_string()
    })?;
    let handle = handler
        .lock()
        .await
        .enqueue_with_preload(track, preload_time);
    music.attach_handle(guild_id, item.id, handle).await;
    Ok((item, position.max(1)))
}

async fn join_voice(
    serenity_ctx: &serenity::Context,
    music: &Arc<MusicManager>,
    guild_id: serenity::GuildId,
    voice_channel_id: serenity::ChannelId,
    announcement_channel_id: serenity::ChannelId,
    allow_move: bool,
) -> Result<(), String> {
    let manager = songbird::get(serenity_ctx)
        .await
        .ok_or_else(|| "Voice playback is unavailable.".to_string())?;
    if let Some(handler) = manager.get(guild_id) {
        let current_channel = handler.lock().await.current_channel().map(|id| id.0.get());
        if current_channel == Some(voice_channel_id.get()) {
            music
                .ensure_player(guild_id, voice_channel_id, announcement_channel_id)
                .await;
            return Ok(());
        }
        if !allow_move {
            return Err("I'm already playing in another voice channel.".to_string());
        }
    }
    match manager.join(guild_id, voice_channel_id).await {
        Ok(_) => {
            music
                .ensure_player(guild_id, voice_channel_id, announcement_channel_id)
                .await;
            Ok(())
        }
        Err(error) => {
            log::error!(
                "Failed to join voice channel {} in guild {}: {:?}",
                voice_channel_id,
                guild_id,
                error
            );
            Err(
                "I couldn't join that voice channel. Check my Connect and Speak permissions."
                    .to_string(),
            )
        }
    }
}

pub async fn handle_music_component(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
    music: &Arc<MusicManager>,
) -> Result<(), Error> {
    if let Some(raw_id) = interaction.data.custom_id.strip_prefix("music_search:") {
        return handle_search_selection(ctx, interaction, music, raw_id).await;
    }
    if !interaction.data.custom_id.starts_with("music:") {
        return Ok(());
    }
    let parts: Vec<&str> = interaction.data.custom_id.split(':').collect();
    if parts.len() != 4 {
        respond_ephemeral(ctx, interaction, "Those music controls are invalid.").await?;
        return Ok(());
    }
    let Ok(guild_raw) = parts[1].parse::<u64>() else {
        respond_ephemeral(ctx, interaction, "Those music controls are invalid.").await?;
        return Ok(());
    };
    let Ok(track_id) = Uuid::parse_str(parts[2]) else {
        respond_ephemeral(ctx, interaction, "Those music controls are invalid.").await?;
        return Ok(());
    };
    let guild_id = serenity::GuildId::new(guild_raw);
    if interaction.guild_id != Some(guild_id) {
        respond_ephemeral(ctx, interaction, "Those controls belong to another server.").await?;
        return Ok(());
    }
    let Some(snapshot) = music
        .current_for_control(guild_id, track_id, interaction.message.id)
        .await
    else {
        respond_ephemeral(ctx, interaction, "Those controls are no longer active.").await?;
        return Ok(());
    };
    if member_voice_channel(ctx, guild_id, interaction.user.id) != Some(snapshot.voice_channel_id) {
        respond_ephemeral(
            ctx,
            interaction,
            "Join my voice channel to use these controls.",
        )
        .await?;
        return Ok(());
    }
    let Some(handle) = snapshot.current.handle.clone() else {
        respond_ephemeral(ctx, interaction, "This track is still loading.").await?;
        return Ok(());
    };
    match parts[3] {
        "toggle" => {
            let state = match handle.get_info().await {
                Ok(state) => state,
                Err(_) => {
                    respond_ephemeral(ctx, interaction, "I couldn't read the track state.").await?;
                    return Ok(());
                }
            };
            let result = if state.playing == PlayMode::Play {
                handle.pause()
            } else {
                handle.play()
            };
            if result.is_err() {
                respond_ephemeral(ctx, interaction, "I couldn't update playback.").await?;
                return Ok(());
            }
            update_control_response(ctx, interaction, music, guild_id).await?;
        }
        "voldown" | "volup" => {
            let Some(volume) = music.volume(guild_id).await else {
                respond_ephemeral(ctx, interaction, "I couldn't change the volume.").await?;
                return Ok(());
            };
            let step = if parts[3] == "voldown" { -0.1 } else { 0.1 };
            // Rounded to whole steps so repeated presses don't drift.
            let next = ((volume.get() + step) * 10.0).round() / 10.0;
            // The track's volume driver applies it on the next mixer frame.
            volume.set(next.clamp(0.0, 2.0));
            update_control_response(ctx, interaction, music, guild_id).await?;
        }
        "skip" => {
            interaction
                .create_response(ctx, serenity::CreateInteractionResponse::Acknowledge)
                .await?;
            if let Err(error) = handle.stop() {
                log::warn!("Unable to skip track {}: {:?}", track_id, error);
            }
        }
        "stop" => {
            if let Some(manager) = songbird::get(ctx).await
                && let Some(handler) = manager.get(guild_id)
            {
                handler.lock().await.queue().stop();
            }
            music.stop_playback(guild_id).await;
            let response = serenity::CreateInteractionResponseMessage::new()
                .embed(terminal_embed(&snapshot.current, "Stopped"))
                .components(Vec::new());
            interaction
                .create_response(
                    ctx,
                    serenity::CreateInteractionResponse::UpdateMessage(response),
                )
                .await?;
        }
        _ => respond_ephemeral(ctx, interaction, "That music action is not supported.").await?,
    }
    Ok(())
}

async fn handle_search_selection(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
    music: &Arc<MusicManager>,
    raw_id: &str,
) -> Result<(), Error> {
    let Ok(search_id) = Uuid::parse_str(raw_id) else {
        respond_ephemeral(ctx, interaction, "That search menu is invalid.").await?;
        return Ok(());
    };
    let Some(pending) = music
        .take_search(
            search_id,
            interaction.user.id,
            interaction.guild_id,
            interaction.channel_id,
        )
        .await
    else {
        respond_ephemeral(
            ctx,
            interaction,
            "That search has expired or belongs to another user.",
        )
        .await?;
        return Ok(());
    };
    let serenity::ComponentInteractionDataKind::StringSelect { values } = &interaction.data.kind
    else {
        respond_ephemeral(ctx, interaction, "That search selection is invalid.").await?;
        return Ok(());
    };
    let Some(index) = values.first().and_then(|value| value.parse::<usize>().ok()) else {
        respond_ephemeral(ctx, interaction, "That search selection is invalid.").await?;
        return Ok(());
    };
    let Some(choice) = pending.choices.get(index).cloned() else {
        respond_ephemeral(ctx, interaction, "That search selection is invalid.").await?;
        return Ok(());
    };
    let Some(url) = choice.metadata.source_url.clone() else {
        respond_ephemeral(
            ctx,
            interaction,
            "That result does not have a playable URL.",
        )
        .await?;
        return Ok(());
    };
    if let Err(message) = validate_media_url(&url) {
        respond_ephemeral(ctx, interaction, &message).await?;
        return Ok(());
    }
    let Some(voice_channel_id) = member_voice_channel(ctx, pending.guild_id, interaction.user.id)
    else {
        respond_ephemeral(
            ctx,
            interaction,
            "Join a voice channel before choosing a track.",
        )
        .await?;
        return Ok(());
    };
    let title = choice
        .metadata
        .title
        .clone()
        .unwrap_or_else(|| "selected track".to_string());
    interaction
        .create_response(
            ctx,
            serenity::CreateInteractionResponse::UpdateMessage(
                serenity::CreateInteractionResponseMessage::new()
                    .content(format!("Adding **{title}**…"))
                    .components(Vec::new()),
            ),
        )
        .await?;
    let source = YoutubeDl::new(media_client(), url.clone());
    match enqueue_source(
        ctx,
        music,
        pending.guild_id,
        voice_channel_id,
        pending.text_channel_id,
        pending.requester_id,
        pending.requester_name,
        source,
        choice.metadata,
        Some(url),
    )
    .await
    {
        Ok((item, position)) => {
            send_component_followup(
                ctx,
                interaction,
                &format!("Queued **{}** at position {}.", item.title, position),
                false,
            )
            .await;
        }
        Err(message) => send_component_followup(ctx, interaction, &message, true).await,
    }
    Ok(())
}

async fn update_control_response(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
    music: &Arc<MusicManager>,
    guild_id: serenity::GuildId,
) -> Result<(), serenity::Error> {
    let Some(snapshot) = music.snapshot(guild_id).await else {
        return interaction
            .create_response(
                ctx,
                serenity::CreateInteractionResponse::UpdateMessage(
                    serenity::CreateInteractionResponseMessage::new()
                        .content("Nothing is playing.")
                        .embeds(Vec::new())
                        .components(Vec::new()),
                ),
            )
            .await;
    };
    let state = track_state(&snapshot.current).await;
    interaction
        .create_response(
            ctx,
            serenity::CreateInteractionResponse::UpdateMessage(
                serenity::CreateInteractionResponseMessage::new()
                    .embed(now_playing_embed(&snapshot, state.as_ref(), None))
                    .components(control_components(
                        guild_id,
                        &snapshot.current,
                        state.as_ref(),
                    )),
            ),
        )
        .await
}

async fn upsert_control_message(
    music: &Arc<MusicManager>,
    http: &Arc<serenity::Http>,
    guild_id: serenity::GuildId,
    snapshot: PlayerSnapshot,
) -> Result<(), serenity::Error> {
    let state = track_state(&snapshot.current).await;
    let embed = now_playing_embed(&snapshot, state.as_ref(), None);
    let components = control_components(guild_id, &snapshot.current, state.as_ref());
    let destination = snapshot.current.text_channel_id;
    let message = if let Some(control) = snapshot.control_message
        && control.channel_id == destination
    {
        match destination
            .edit_message(
                http,
                control.message_id,
                serenity::EditMessage::new()
                    .content("")
                    .embed(embed.clone())
                    .components(components.clone()),
            )
            .await
        {
            Ok(message) => message,
            Err(error) => {
                log::warn!("Unable to reuse music control message: {:?}", error);
                destination
                    .send_message(
                        http,
                        serenity::CreateMessage::new()
                            .embed(embed)
                            .components(components),
                    )
                    .await?
            }
        }
    } else {
        if let Some(old) = snapshot.control_message {
            let _ = old
                .channel_id
                .edit_message(
                    http,
                    old.message_id,
                    serenity::EditMessage::new().components(Vec::new()),
                )
                .await;
        }
        destination
            .send_message(
                http,
                serenity::CreateMessage::new()
                    .embed(embed)
                    .components(components),
            )
            .await?
    };
    music
        .set_control_message(
            guild_id,
            snapshot.current.id,
            ControlMessage {
                channel_id: message.channel_id,
                message_id: message.id,
            },
        )
        .await;
    Ok(())
}

async fn refresh_control_message(
    music: &Arc<MusicManager>,
    http: &Arc<serenity::Http>,
    guild_id: serenity::GuildId,
) {
    if let Some(snapshot) = music.snapshot(guild_id).await
        && snapshot.active
        && let Err(error) = upsert_control_message(music, http, guild_id, snapshot).await
    {
        log::warn!("Failed to refresh music controls: {:?}", error);
    }
}

async fn edit_terminal_control(
    http: &Arc<serenity::Http>,
    control: ControlMessage,
    item: &QueueItem,
    status: &str,
) -> Result<(), serenity::Error> {
    control
        .channel_id
        .edit_message(
            http,
            control.message_id,
            serenity::EditMessage::new()
                .content("")
                .embed(terminal_embed(item, status))
                .components(Vec::new()),
        )
        .await?;
    Ok(())
}

fn now_playing_embed(
    snapshot: &PlayerSnapshot,
    state: Option<&TrackState>,
    status_override: Option<&str>,
) -> serenity::CreateEmbed {
    let item = &snapshot.current;
    let position = state.map_or(Duration::ZERO, |state| state.position);
    let status =
        status_override.unwrap_or_else(|| match state.map(|state| state.playing.clone()) {
            Some(PlayMode::Pause) => "Paused",
            Some(PlayMode::Play) => "Playing now",
            _ if snapshot.active => "Playing now",
            _ => "Loading",
        });
    // The track's own volume includes normalization and the fade-in, so show
    // the listener-chosen level instead.
    let volume = (snapshot.volume * 100.0).round() as u32;
    let progress = progress_bar(position, item.duration);
    let mut embed = serenity::CreateEmbed::new()
        .title(item.title.clone())
        .description(format!(
            "**{status}**\n`{progress}` `{}` / `{}`",
            format_duration(position),
            item.duration
                .map(format_duration)
                .unwrap_or_else(|| "?:??".to_string())
        ))
        .field("Requested by", format!("<@{}>", item.requester_id), true)
        .field("Volume", format!("{volume}%"), true)
        .field("Up next", snapshot.upcoming.len().to_string(), true)
        .field("Loudness", item.loudness.estimate().describe(), true)
        .color(
            if matches!(
                state.map(|state| state.playing.clone()),
                Some(PlayMode::Pause)
            ) {
                colors::YELLOW
            } else {
                colors::GREEN
            },
        )
        .footer(footer())
        .timestamp(serenity::Timestamp::now());
    if let Some(url) = &item.source_url {
        embed = embed.url(url);
    }
    if let Some(thumbnail) = &item.thumbnail {
        embed = embed.thumbnail(thumbnail);
    }
    embed
}

fn terminal_embed(item: &QueueItem, status: &str) -> serenity::CreateEmbed {
    let mut embed = serenity::CreateEmbed::new()
        .title(item.title.clone())
        .description(status)
        .field("Requested by", format!("<@{}>", item.requester_id), true)
        .color(if status == "Playback failed" {
            colors::ERROR
        } else {
            colors::CRUST
        })
        .footer(footer())
        .timestamp(serenity::Timestamp::now());
    if let Some(url) = &item.source_url {
        embed = embed.url(url);
    }
    if let Some(thumbnail) = &item.thumbnail {
        embed = embed.thumbnail(thumbnail);
    }
    embed
}

fn control_components(
    guild_id: serenity::GuildId,
    item: &QueueItem,
    state: Option<&TrackState>,
) -> Vec<serenity::CreateActionRow> {
    let prefix = format!("music:{}:{}", guild_id.get(), item.id);
    let paused = matches!(
        state.map(|state| state.playing.clone()),
        Some(PlayMode::Pause)
    );
    vec![serenity::CreateActionRow::Buttons(vec![
        serenity::CreateButton::new(format!("{prefix}:toggle"))
            .label(if paused { "Resume" } else { "Pause" })
            .emoji(if paused { '▶' } else { '⏸' })
            .style(serenity::ButtonStyle::Primary),
        serenity::CreateButton::new(format!("{prefix}:skip"))
            .label("Skip")
            .emoji('⏭')
            .style(serenity::ButtonStyle::Secondary),
        serenity::CreateButton::new(format!("{prefix}:stop"))
            .label("Stop")
            .emoji('⏹')
            .style(serenity::ButtonStyle::Danger),
        serenity::CreateButton::new(format!("{prefix}:voldown"))
            .emoji('🔉')
            .style(serenity::ButtonStyle::Secondary),
        serenity::CreateButton::new(format!("{prefix}:volup"))
            .emoji('🔊')
            .style(serenity::ButtonStyle::Secondary),
    ])]
}

fn progress_bar(position: Duration, duration: Option<Duration>) -> String {
    let filled = duration
        .filter(|duration| !duration.is_zero())
        .map(|duration| {
            ((position.as_secs_f64() / duration.as_secs_f64()) * PROGRESS_SEGMENTS as f64)
                .round()
                .clamp(0.0, PROGRESS_SEGMENTS as f64) as usize
        })
        .unwrap_or(0);
    format!(
        "{}{}",
        "━".repeat(filled),
        "─".repeat(PROGRESS_SEGMENTS - filled)
    )
}

fn linked_title(item: &QueueItem) -> String {
    item.source_url
        .as_ref()
        .map(|url| format!("[{}]({url})", item.title))
        .unwrap_or_else(|| item.title.clone())
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn truncate(value: &str, max_chars: usize) -> String {
    let mut chars = value.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() && max_chars > 1 {
        format!(
            "{}…",
            truncated.chars().take(max_chars - 1).collect::<String>()
        )
    } else {
        truncated
    }
}

fn footer() -> serenity::CreateEmbedFooter {
    serenity::CreateEmbedFooter::new(format!("Powered by {}", &*FOOTER_URL))
}

async fn track_state(item: &QueueItem) -> Option<TrackState> {
    item.handle.as_ref()?.get_info().await.ok()
}

async fn require_guild(ctx: &Context<'_>) -> Result<Option<serenity::GuildId>, Error> {
    if let Some(guild_id) = ctx.guild_id() {
        Ok(Some(guild_id))
    } else {
        send_status(
            ctx,
            "Music commands can only be used in a server.",
            colors::ERROR,
        )
        .await?;
        Ok(None)
    }
}

async fn guild_and_author_voice(
    ctx: &Context<'_>,
) -> Result<Option<(serenity::GuildId, serenity::ChannelId)>, Error> {
    let Some(guild_id) = require_guild(ctx).await? else {
        return Ok(None);
    };
    let voice_channel = ctx.guild().and_then(|guild| {
        guild
            .voice_states
            .get(&ctx.author().id)
            .and_then(|state| state.channel_id)
    });
    if let Some(channel_id) = voice_channel {
        Ok(Some((guild_id, channel_id)))
    } else {
        send_status(ctx, "Join a voice channel first.", colors::ERROR).await?;
        Ok(None)
    }
}

fn author_is_in_player_channel(ctx: &Context<'_>, channel_id: serenity::ChannelId) -> bool {
    ctx.guild()
        .and_then(|guild| guild.voice_states.get(&ctx.author().id)?.channel_id)
        == Some(channel_id)
}

fn member_voice_channel(
    ctx: &serenity::Context,
    guild_id: serenity::GuildId,
    user_id: serenity::UserId,
) -> Option<serenity::ChannelId> {
    ctx.cache
        .guild(guild_id)?
        .voice_states
        .get(&user_id)?
        .channel_id
}

async fn send_status(
    ctx: &Context<'_>,
    description: impl Into<String>,
    color: u32,
) -> Result<(), Error> {
    let embed = serenity::CreateEmbed::new()
        .description(description)
        .footer(footer())
        .color(color)
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

async fn send_queued(ctx: &Context<'_>, item: &QueueItem, position: usize) -> Result<(), Error> {
    let mut embed = serenity::CreateEmbed::new()
        .title(item.title.clone())
        .description(if position == 1 {
            "Starting playback".to_string()
        } else {
            format!("Queued at position {position}")
        })
        .field(
            "Duration",
            item.duration
                .map(format_duration)
                .unwrap_or_else(|| "Unknown".to_string()),
            true,
        )
        .field("Requested by", item.requester_name.clone(), true)
        .footer(footer())
        .color(colors::PEACH)
        .timestamp(serenity::Timestamp::now());
    if let Some(url) = &item.source_url {
        embed = embed.url(url);
    }
    if let Some(thumbnail) = &item.thumbnail {
        embed = embed.thumbnail(thumbnail);
    }
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

async fn respond_ephemeral(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
    message: &str,
) -> Result<(), serenity::Error> {
    interaction
        .create_response(
            ctx,
            serenity::CreateInteractionResponse::Message(
                serenity::CreateInteractionResponseMessage::new()
                    .content(message)
                    .ephemeral(true),
            ),
        )
        .await
}

async fn send_component_followup(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
    message: &str,
    ephemeral: bool,
) {
    let result = interaction
        .create_followup(
            ctx,
            serenity::CreateInteractionResponseFollowup::new()
                .content(message)
                .ephemeral(ephemeral),
        )
        .await;
    if let Err(error) = result {
        log::warn!("Failed to send music interaction follow-up: {:?}", error);
    }
}

fn classify_media_request(input: &str) -> Result<MediaRequest, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Provide an HTTPS YouTube URL or some search terms.".to_string());
    }
    match Url::parse(input) {
        Ok(url) => {
            validate_parsed_media_url(&url)?;
            Ok(MediaRequest::Direct(url.to_string()))
        }
        Err(_) if input.contains("://") => Err("That is not a valid media URL.".to_string()),
        Err(_) => Ok(MediaRequest::Search(input.to_string())),
    }
}

pub(crate) fn validate_media_url(input: &str) -> Result<(), String> {
    let url = Url::parse(input).map_err(|_| "That is not a valid media URL.".to_string())?;
    validate_parsed_media_url(&url)
}

fn validate_parsed_media_url(url: &Url) -> Result<(), String> {
    if url.scheme() != "https" {
        return Err("Only HTTPS media URLs are accepted.".to_string());
    }
    let Some(host) = url.host_str() else {
        return Err("That media URL does not contain a host.".to_string());
    };
    let allowed = ALLOWED_MEDIA_HOSTS
        .iter()
        .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")));
    if !allowed {
        return Err(format!(
            "Media from `{host}` is not allowed. Supported sites: YouTube and youtu.be."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_youtube_https_variants() {
        for url in [
            "https://youtube.com/watch?v=abc",
            "https://www.youtube.com/watch?v=abc",
            "https://music.youtube.com/watch?v=abc",
            "https://m.youtube.com/watch?v=abc",
            "https://youtu.be/abc",
            "https://www.youtube-nocookie.com/embed/abc",
        ] {
            assert!(validate_media_url(url).is_ok(), "{url}");
        }
    }

    #[test]
    fn rejects_non_https_and_unlisted_hosts() {
        assert!(validate_media_url("http://youtube.com/watch?v=abc").is_err());
        assert!(validate_media_url("https://example.com/audio").is_err());
        assert!(validate_media_url("https://youtube.com.example.com/watch?v=abc").is_err());
    }

    #[test]
    fn plain_text_remains_a_search() {
        assert!(matches!(
            classify_media_request("artist song title"),
            Ok(MediaRequest::Search(_))
        ));
    }

    #[test]
    fn duration_formatting_is_zero_padded() {
        assert_eq!(format_duration(Duration::from_secs(65)), "1:05");
        assert_eq!(format_duration(Duration::from_secs(3665)), "1:01:05");
    }
}
