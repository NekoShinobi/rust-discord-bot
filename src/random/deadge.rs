use crate::colors;
use crate::{AYDY, Context, Error, KV_DATABASE};
use chrono::Timelike;
use poise::serenity_prelude as serenity;
use redb::{ReadableDatabase, ReadableTable};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;
use tokio::time::{Duration, interval};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const DEAD_AFTER_SECONDS: i64 = 48 * 60 * 60;
const DEATH_INCREMENT_SECONDS: i64 = 24 * 60 * 60;
const ROULETTE_INTERVAL_SECONDS: i64 = 7 * 24 * 60 * 60;
const ROULETTE_ICONS: [&str; 3] = ["❤️", "💀", "🍀"];
const DAILY_DESCRIPTION_LIMIT: usize = 4096;
const STOP_DESCRIPTION_LIMIT: usize = 4096;
const LEADERBOARD_NAME_WIDTH: usize = 13;
const LEADERBOARD_TABLE_WIDTH: usize = 46;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AydyState {
    pub channel_id: u64,
    pub guild_id: Option<u64>,
    pub message_id: Option<u64>,
    pub last_sent: i64, // Unix timestamp
    #[serde(default)]
    pub last_scheduled_sent: i64, // Unix timestamp of last *scheduled* send (not force)
    pub enrolled_users: HashMap<u64, UserStatus>, // user_id -> UserStatus
    #[serde(default = "default_send_hour")]
    pub send_hour: u32, // UTC hour to send the daily check (0-23)
    #[serde(default)]
    pub send_minute: u32, // UTC minute to send the daily check (0-59)
}

fn default_send_hour() -> u32 {
    12
} // Default: 12:00 UTC

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RouletteOutcome {
    DeathReverted,
    ExtraLifeFromPair,
    ExtraLifeFromJackpot,
    Loser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RouletteResult {
    symbols: [usize; 3],
    outcome: RouletteOutcome,
}

#[derive(Debug, Default)]
struct CheckInResult {
    was_dead: bool,
    roulette: Option<RouletteResult>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UserStatus {
    pub user_name: String,
    pub last_response: i64, // Unix timestamp
    pub enrolled_at: i64,   // Unix timestamp
    #[serde(default)]
    pub death_count: u32, // How many times this user has died
    #[serde(default)]
    pub last_alive_start: i64, // When the current alive streak started
    #[serde(default)]
    pub is_currently_dead: bool, // Whether the user is currently in a "dead" state
    #[serde(default)]
    pub last_death_increment: i64, // Dead-period boundary counted most recently
    #[serde(default)]
    pub death_timer_reset_at: i64, // Internal deadline anchor; last_response remains the real check-in
    #[serde(default)]
    pub extra_lives: u32,
    #[serde(default)]
    pub extra_lives_won: u32,
    #[serde(default)]
    pub extra_lives_used: u32,
    #[serde(default)]
    pub roulette_spins: u32,
    #[serde(default)]
    pub roulette_jackpots: u32,
    #[serde(default)]
    pub roulette_pairs: u32,
    #[serde(default)]
    pub roulette_losses: u32,
    #[serde(default)]
    pub deaths_reverted: u32,
    #[serde(default)]
    pub roulette_streak_weeks: u32,
}

impl UserStatus {
    /// Get the current alive streak in seconds
    pub fn current_alive_streak(&self) -> i64 {
        let alive_start = if self.last_alive_start == 0 {
            // For legacy users without last_alive_start, use Feb 1, 2026 as migration date
            // This prevents showing streaks from Unix epoch (1970)
            1769904000 // Feb 1, 2026 00:00:00 UTC
        } else {
            self.last_alive_start
        };
        self.last_response - alive_start
    }

    /// Check if the user is considered "dead" (no response in 48 hours)
    pub fn is_dead(&self, hours: i64) -> bool {
        self.is_dead_at(chrono::Utc::now().timestamp(), hours)
    }

    /// Get the current alive streak in days
    pub fn alive_days(&self) -> f64 {
        self.current_alive_streak() as f64 / 86400.0
    }

    fn death_timer_anchor(&self) -> i64 {
        if self.death_timer_reset_at == 0 {
            self.last_response
        } else {
            self.death_timer_reset_at
        }
    }

    fn is_dead_at(&self, now: i64, hours: i64) -> bool {
        let protected_periods = i64::from(self.extra_lives).saturating_add(1);
        let protected_seconds = hours.saturating_mul(3600).saturating_mul(protected_periods);
        now.saturating_sub(self.death_timer_anchor()) >= protected_seconds
    }

    fn play_roulette(&mut self, symbols: [usize; 3]) -> RouletteResult {
        self.roulette_spins = self.roulette_spins.saturating_add(1);
        let all_same = symbols[0] == symbols[1] && symbols[1] == symbols[2];
        let has_pair =
            symbols[0] == symbols[1] || symbols[0] == symbols[2] || symbols[1] == symbols[2];

        let outcome = if all_same {
            self.roulette_jackpots = self.roulette_jackpots.saturating_add(1);
            if self.death_count > 0 {
                self.death_count -= 1;
                self.deaths_reverted = self.deaths_reverted.saturating_add(1);
                RouletteOutcome::DeathReverted
            } else {
                self.extra_lives = self.extra_lives.saturating_add(1);
                self.extra_lives_won = self.extra_lives_won.saturating_add(1);
                RouletteOutcome::ExtraLifeFromJackpot
            }
        } else if has_pair {
            self.roulette_pairs = self.roulette_pairs.saturating_add(1);
            self.extra_lives = self.extra_lives.saturating_add(1);
            self.extra_lives_won = self.extra_lives_won.saturating_add(1);
            RouletteOutcome::ExtraLifeFromPair
        } else {
            self.roulette_losses = self.roulette_losses.saturating_add(1);
            RouletteOutcome::Loser
        };

        RouletteResult { symbols, outcome }
    }

    /// Count every completed 24-hour period from the 48-hour death threshold.
    ///
    /// Persisting the last counted boundary keeps hourly checks idempotent and lets
    /// the bot catch up if it was offline for one or more days.
    fn update_death_state(&mut self, now: i64) -> bool {
        let mut state_changed = false;
        let timer_anchor = self.death_timer_anchor();
        let expired_periods = now.saturating_sub(timer_anchor) / DEAD_AFTER_SECONDS;
        if expired_periods > 0 && self.extra_lives > 0 {
            let lives_used = u32::try_from(expired_periods)
                .unwrap_or(u32::MAX)
                .min(self.extra_lives);
            self.extra_lives -= lives_used;
            self.extra_lives_used = self.extra_lives_used.saturating_add(lives_used);
            self.death_timer_reset_at = timer_anchor
                .saturating_add(i64::from(lives_used).saturating_mul(DEAD_AFTER_SECONDS));
            self.last_death_increment = 0;
            state_changed = true;
        }

        let first_increment_at = self.death_timer_anchor().saturating_add(DEAD_AFTER_SECONDS);
        if now < first_increment_at {
            return state_changed;
        }

        let last_counted_at = if self.last_death_increment != 0 {
            self.last_death_increment
        } else if self.is_currently_dead {
            // Legacy dead records already counted the initial death, but predate
            // last_death_increment. Start them at the first boundary to avoid
            // counting that initial death twice.
            self.last_death_increment = first_increment_at;
            state_changed = true;
            first_increment_at
        } else {
            first_increment_at.saturating_sub(DEATH_INCREMENT_SECONDS)
        };

        let increments = now.saturating_sub(last_counted_at) / DEATH_INCREMENT_SECONDS;
        if increments > 0 {
            let increment = u32::try_from(increments).unwrap_or(u32::MAX);
            self.death_count = self.death_count.saturating_add(increment);
            self.last_death_increment =
                last_counted_at.saturating_add(increments.saturating_mul(DEATH_INCREMENT_SECONDS));
            state_changed = true;
        }

        if !self.is_currently_dead {
            self.is_currently_dead = true;
            self.roulette_streak_weeks = 0;
            state_changed = true;
        }

        state_changed
    }
}

impl AydyState {
    pub fn new(channel_id: u64, guild_id: Option<u64>) -> Self {
        let now = chrono::Utc::now();
        Self {
            channel_id,
            guild_id,
            message_id: None,
            last_sent: now.timestamp(),
            last_scheduled_sent: 0,
            enrolled_users: HashMap::new(),
            send_hour: now.hour(),
            send_minute: now.minute(),
        }
    }

    pub fn get_non_responders(&self, hours: i64) -> Vec<(u64, &UserStatus)> {
        let cutoff = chrono::Utc::now().timestamp() - (hours * 3600);
        self.enrolled_users
            .iter()
            .filter(|(_, status)| status.last_response < cutoff)
            .map(|(id, status)| (*id, status))
            .collect()
    }

    fn update_user_response(&mut self, user_id: u64, user_name: String) -> CheckInResult {
        let now = chrono::Utc::now().timestamp();
        self.update_user_response_at(user_id, user_name, now, None)
    }

    fn update_user_response_at(
        &mut self,
        user_id: u64,
        user_name: String,
        now: i64,
        forced_symbols: Option<[usize; 3]>,
    ) -> CheckInResult {
        let mut result = CheckInResult::default();

        if let Some(status) = self.enrolled_users.get_mut(&user_id) {
            // Accrue any deaths that became due since the last hourly checker before
            // resurrecting the user, so a check-in cannot skip a pending increment.
            status.update_death_state(now);
            result.was_dead = status.is_currently_dead;
            if result.was_dead {
                // User is coming back from the dead, reset their alive streak
                status.last_alive_start = now;
                status.is_currently_dead = false;
                status.roulette_streak_weeks = 0;
            }
            status.last_response = now;
            status.death_timer_reset_at = now;
            status.user_name = user_name; // Update name in case it changed
            status.last_death_increment = 0;

            if !result.was_dead {
                let completed_weeks =
                    u32::try_from(status.current_alive_streak().max(0) / ROULETTE_INTERVAL_SECONDS)
                        .unwrap_or(u32::MAX);
                if completed_weeks > status.roulette_streak_weeks {
                    status.roulette_streak_weeks = completed_weeks;
                    let symbols = forced_symbols.unwrap_or_else(|| {
                        [
                            fastrand::usize(0..ROULETTE_ICONS.len()),
                            fastrand::usize(0..ROULETTE_ICONS.len()),
                            fastrand::usize(0..ROULETTE_ICONS.len()),
                        ]
                    });
                    result.roulette = Some(status.play_roulette(symbols));
                }
            }
        } else {
            // First time user is responding
            self.enrolled_users.insert(
                user_id,
                UserStatus {
                    user_name,
                    last_response: now,
                    enrolled_at: now,
                    death_count: 0,
                    last_alive_start: now,
                    is_currently_dead: false,
                    last_death_increment: 0,
                    death_timer_reset_at: now,
                    extra_lives: 0,
                    extra_lives_won: 0,
                    extra_lives_used: 0,
                    roulette_spins: 0,
                    roulette_jackpots: 0,
                    roulette_pairs: 0,
                    roulette_losses: 0,
                    deaths_reverted: 0,
                    roulette_streak_weeks: 0,
                },
            );
        }
        result
    }

    /// Enroll a user if they are not already in the list (does not update existing users)
    pub fn enroll_user(&mut self, user_id: u64, user_name: String) {
        if !self.enrolled_users.contains_key(&user_id) {
            let now = chrono::Utc::now().timestamp();
            self.enrolled_users.insert(
                user_id,
                UserStatus {
                    user_name,
                    last_response: now,
                    enrolled_at: now,
                    death_count: 0,
                    last_alive_start: now,
                    is_currently_dead: false,
                    last_death_increment: 0,
                    death_timer_reset_at: now,
                    extra_lives: 0,
                    extra_lives_won: 0,
                    extra_lives_used: 0,
                    roulette_spins: 0,
                    roulette_jackpots: 0,
                    roulette_pairs: 0,
                    roulette_losses: 0,
                    deaths_reverted: 0,
                    roulette_streak_weeks: 0,
                },
            );
        }
    }

    /// Update death totals at the current time.
    pub fn update_death_states(&mut self) -> bool {
        self.update_death_states_at(chrono::Utc::now().timestamp())
    }

    fn update_death_states_at(&mut self, now: i64) -> bool {
        let mut state_changed = false;

        for status in self.enrolled_users.values_mut() {
            if status.update_death_state(now) {
                state_changed = true;
            }
        }

        state_changed
    }
}

/// Start the "Are you dead yet?" check
#[poise::command(
    prefix_command,
    slash_command,
    subcommands("start", "stop", "status", "me", "leaderboard", "schedule", "force"),
    category = "AYDY"
)]
pub async fn aydy(_ctx: Context<'_>) -> Result<(), Error> {
    Ok(())
}

/// Start the AYDY check in this channel
#[poise::command(prefix_command, slash_command)]
async fn start(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let guild_id = ctx.guild_id().map(|g| g.get());

    // Check if AYDY is already running in this channel
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    {
        let tx = db.begin_read()?;
        let table = tx.open_table(AYDY)?;
        if table.get(key.as_str())?.is_some() {
            let embed = serenity::CreateEmbed::new()
                .title("❌ Already Running")
                .description(
                    "AYDY is already running in this channel. Use `/aydy stop` to stop it first.",
                )
                .color(colors::ERROR)
                .timestamp(serenity::Timestamp::now());
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            return Ok(());
        }
    }

    // Create new AYDY state
    let mut state = AydyState::new(channel_id, guild_id);

    // Auto-enroll all non-bot members who can see this channel
    sync_channel_members(&ctx.serenity_context().http, &mut state).await;

    // Send initial message
    let message = send_aydy_message(&ctx.serenity_context().http, &state).await?;

    // Update state with message ID and mark the scheduled send so the checker
    // doesn't immediately fire again — use the canonical scheduled time, not now,
    // so the next send lands at H:M tomorrow.
    state.message_id = Some(message.id.get());
    state.last_scheduled_sent =
        most_recent_scheduled_occurrence(state.send_hour, state.send_minute).timestamp();

    // Save to database
    {
        let tx = db.begin_write()?;
        {
            let mut table = tx.open_table(AYDY)?;
            let value = serde_json::to_string(&state)?;
            table.insert(key.as_str(), value.as_str())?;
        }
        tx.commit()?;
    }

    let embed = serenity::CreateEmbed::new()
        .title("✅ AYDY Check Started")
        .description("I'll send a message every 24 hours. Users can click the button to check in!")
        .color(colors::SUCCESS)
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed)).await?;

    Ok(())
}

fn report_timestamp(timestamp: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(timestamp, 0)
        .map(|value| value.to_rfc3339())
        .unwrap_or_else(|| timestamp.to_string())
}

fn report_user_name(user_name: &str) -> String {
    user_name
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn build_stop_stats_report(state: &AydyState, now: i64) -> (String, String) {
    let users = sorted_leaderboard_users(state, now);
    let alive_count = users
        .iter()
        .filter(|status| !is_dead_at(status, now))
        .count();
    let dead_count = users.len() - alive_count;
    let total_deaths: u64 = users
        .iter()
        .map(|status| u64::from(status.death_count))
        .sum();
    let held_lives: u64 = users
        .iter()
        .map(|status| u64::from(status.extra_lives))
        .sum();
    let lives_won: u64 = users
        .iter()
        .map(|status| u64::from(status.extra_lives_won))
        .sum();
    let lives_used: u64 = users
        .iter()
        .map(|status| u64::from(status.extra_lives_used))
        .sum();
    let spins: u64 = users
        .iter()
        .map(|status| u64::from(status.roulette_spins))
        .sum();
    let jackpots: u64 = users
        .iter()
        .map(|status| u64::from(status.roulette_jackpots))
        .sum();
    let pairs: u64 = users
        .iter()
        .map(|status| u64::from(status.roulette_pairs))
        .sum();
    let losses: u64 = users
        .iter()
        .map(|status| u64::from(status.roulette_losses))
        .sum();
    let reverted: u64 = users
        .iter()
        .map(|status| u64::from(status.deaths_reverted))
        .sum();

    let mut description = format!(
        "AYDY has been stopped. This is the final channel snapshot.\n\n**Survival**\n`{} enrolled · {} alive · {} dead · {} deaths`\n\n**Extra lives**\n`{} held · {} won · {} consumed`\n\n**Roulette**\n`{} spins · {} jackpots · {} pairs · {} losses · {} deaths reverted`\n\n**Final roster**\n```text\nUSER          S  DTH LIFE SPIN\n",
        users.len(),
        alive_count,
        dead_count,
        total_deaths,
        held_lives,
        lives_won,
        lives_used,
        spins,
        jackpots,
        pairs,
        losses,
        reverted,
    );

    let mut omitted = 0;
    for (index, status) in users.iter().enumerate() {
        let state_label = if is_dead_at(status, now) { "D" } else { "A" };
        let line = format!(
            "{} {} {} {} {}\n",
            table_cell(&status.user_name, LEADERBOARD_NAME_WIDTH),
            state_label,
            right_aligned_cell(&compact_death_count(status.death_count), 4),
            right_aligned_cell(&compact_death_count(status.extra_lives), 4),
            right_aligned_cell(&compact_death_count(status.roulette_spins), 4),
        );
        if description.len() + line.len() + 256 > STOP_DESCRIPTION_LIMIT {
            omitted = users.len() - index;
            break;
        }
        description.push_str(&line);
    }
    description.push_str("```");
    if omitted > 0 {
        let _ = write!(
            description,
            "\n_{} more roster entries are included in the attached report._",
            omitted
        );
    }
    description
        .push_str("\nThe attachment contains every stored statistic for every enrolled user.");

    let mut full_report = String::new();
    let _ = writeln!(full_report, "AYDY FINAL CHANNEL REPORT");
    let _ = writeln!(full_report, "Channel ID: {}", state.channel_id);
    let _ = writeln!(full_report, "Stopped at: {}", report_timestamp(now));
    let _ = writeln!(full_report, "Enrolled: {}", users.len());
    let _ = writeln!(full_report, "Alive: {}", alive_count);
    let _ = writeln!(full_report, "Dead: {}", dead_count);
    let _ = writeln!(full_report, "Deaths: {}", total_deaths);
    let _ = writeln!(full_report, "Extra lives held: {}", held_lives);
    let _ = writeln!(full_report, "Extra lives won: {}", lives_won);
    let _ = writeln!(full_report, "Extra lives consumed: {}", lives_used);
    let _ = writeln!(full_report, "Roulette spins: {}", spins);
    let _ = writeln!(full_report, "Jackpots: {}", jackpots);
    let _ = writeln!(full_report, "Pairs: {}", pairs);
    let _ = writeln!(full_report, "Losses: {}", losses);
    let _ = writeln!(full_report, "Deaths reverted: {}", reverted);
    full_report.push_str("\nPLAYER BREAKDOWN\n");

    let mut full_users: Vec<(u64, &UserStatus)> = state
        .enrolled_users
        .iter()
        .map(|(user_id, status)| (*user_id, status))
        .collect();
    full_users.sort_by(|a, b| {
        a.1.user_name
            .to_lowercase()
            .cmp(&b.1.user_name.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });

    for (user_id, status) in full_users {
        let dead = is_dead_at(status, now);
        let streak_days = if dead {
            0.0
        } else {
            status.current_alive_streak().max(0) as f64 / DEATH_INCREMENT_SECONDS as f64
        };
        let protected_deadline = status.death_timer_anchor().saturating_add(
            DEAD_AFTER_SECONDS.saturating_mul(i64::from(status.extra_lives).saturating_add(1)),
        );
        let _ = writeln!(
            full_report,
            "\n{} (user ID {})\n  Status: {}\n  Enrolled: {}\n  Last real response: {}\n  Protected-until deadline: {}\n  Current alive streak: {:.1} days\n  Deaths: {}\n  Extra lives held: {}\n  Extra lives won: {}\n  Extra lives consumed: {}\n  Roulette spins: {}\n  Jackpots: {}\n  Pairs: {}\n  Losses: {}\n  Deaths reverted: {}\n  Completed streak weeks: {}",
            report_user_name(&status.user_name),
            user_id,
            if dead { "Dead" } else { "Alive" },
            report_timestamp(status.enrolled_at),
            report_timestamp(status.last_response),
            report_timestamp(protected_deadline),
            streak_days,
            status.death_count,
            status.extra_lives,
            status.extra_lives_won,
            status.extra_lives_used,
            status.roulette_spins,
            status.roulette_jackpots,
            status.roulette_pairs,
            status.roulette_losses,
            status.deaths_reverted,
            status.roulette_streak_weeks,
        );
    }

    (description, full_report)
}

/// Stop the AYDY check in this channel and publish its final statistics
#[poise::command(prefix_command, slash_command)]
async fn stop(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);
    let stopped_at = chrono::Utc::now().timestamp();

    let tx = db.begin_write()?;
    let state = {
        let mut table = tx.open_table(AYDY)?;
        let state_json = table
            .get(key.as_str())?
            .map(|value| value.value().to_string());
        if let Some(state_json) = state_json {
            let mut state: AydyState = serde_json::from_str(&state_json)?;
            state.update_death_states_at(stopped_at);
            table.remove(key.as_str())?;
            Some(state)
        } else {
            None
        }
    };

    let Some(state) = state else {
        drop(tx);
        let embed = serenity::CreateEmbed::new()
            .title("❌ Not Running")
            .description("AYDY is not running in this channel.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
        return Ok(());
    };
    tx.commit()?;

    let (description, full_report) = build_stop_stats_report(&state, stopped_at);
    let embed = serenity::CreateEmbed::new()
        .title("AYDY stopped · Final report")
        .description(description)
        .color(colors::SUCCESS)
        .timestamp(serenity::Timestamp::now());
    let attachment = serenity::CreateAttachment::bytes(
        full_report.into_bytes(),
        format!("aydy-final-stats-{}.txt", state.channel_id),
    );
    ctx.send(
        poise::CreateReply::default()
            .embed(embed)
            .attachment(attachment),
    )
    .await?;
    Ok(())
}

/// Check the current AYDY status
#[poise::command(prefix_command, slash_command)]
async fn status(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let tx = db.begin_read()?;
    let table = tx.open_table(AYDY)?;

    if let Some(state_str) = table.get(key.as_str())? {
        let state_json: &str = state_str.value();
        let state: AydyState = serde_json::from_str(state_json)?;

        let mut description = String::new();
        description.push_str(&format!(
            "**Enrolled users:** {}\n",
            state.enrolled_users.len()
        ));

        let non_responders = state.get_non_responders(48);
        description.push_str(&format!(
            "**Non-responders (48h):** {}\n\n",
            non_responders.len()
        ));

        if !state.enrolled_users.is_empty() {
            description.push_str("**Enrolled Users:**\n");
            for user_status in state.enrolled_users.values() {
                description.push_str(&format!(
                    "• {} - Last response: <t:{}:R>\n",
                    user_status.user_name, user_status.last_response
                ));
            }
        }

        let embed = serenity::CreateEmbed::new()
            .title("📊 AYDY Status")
            .description(description)
            .color(colors::INFO)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
    } else {
        let embed = serenity::CreateEmbed::new()
            .title("❌ Not Running")
            .description("AYDY is not running in this channel.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
    }

    Ok(())
}

/// Show your AYDY survival and roulette stats
#[poise::command(prefix_command, slash_command)]
async fn me(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let user_id = ctx.author().id.get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let status = {
        let tx = db.begin_read()?;
        let table = tx.open_table(AYDY)?;
        table
            .get(key.as_str())?
            .and_then(|state_json| serde_json::from_str::<AydyState>(state_json.value()).ok())
            .and_then(|state| state.enrolled_users.get(&user_id).cloned())
    };

    let Some(status) = status else {
        let embed = serenity::CreateEmbed::new()
            .title("AYDY stats unavailable")
            .description("You are not enrolled in AYDY in this channel.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
            .await?;
        return Ok(());
    };

    let now = chrono::Utc::now().timestamp();
    let dead = is_dead_at(&status, now);
    let streak_days = if dead {
        0.0
    } else {
        status.current_alive_streak().max(0) as f64 / DEATH_INCREMENT_SECONDS as f64
    };
    let completed_weeks =
        u32::try_from(status.current_alive_streak().max(0) / ROULETTE_INTERVAL_SECONDS)
            .unwrap_or(u32::MAX);
    let roulette_progress = if dead {
        "Resets when you check in again".to_string()
    } else if completed_weeks > status.roulette_streak_weeks {
        "Ready on your next check-in".to_string()
    } else {
        let seconds_into_week = status
            .current_alive_streak()
            .max(0)
            .saturating_sub(i64::from(status.roulette_streak_weeks) * ROULETTE_INTERVAL_SECONDS);
        format!(
            "{:.1} / 7.0 days",
            seconds_into_week as f64 / DEATH_INCREMENT_SECONDS as f64
        )
    };

    let embed = serenity::CreateEmbed::new()
        .title(format!("🎰 {} · AYDY stats", status.user_name))
        .description(format!(
            "Last real check-in: <t:{}:R>",
            status.last_response
        ))
        .field("Status", if dead { "💀 Dead" } else { "🟢 Alive" }, true)
        .field("Alive streak", format!("{streak_days:.1} days"), true)
        .field("Deaths", status.death_count.to_string(), true)
        .field("Extra lives", status.extra_lives.to_string(), true)
        .field("Roulette plays", status.roulette_spins.to_string(), true)
        .field("Next roulette", roulette_progress, true)
        .field(
            "Play record",
            format!(
                "{} jackpots · {} pairs · {} losses",
                status.roulette_jackpots, status.roulette_pairs, status.roulette_losses
            ),
            false,
        )
        .field(
            "Rewards",
            format!(
                "{} deaths reverted · {} extra lives won · {} consumed",
                status.deaths_reverted, status.extra_lives_won, status.extra_lives_used
            ),
            false,
        )
        .color(colors::INFO)
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed).ephemeral(true))
        .await?;
    Ok(())
}

/// Set the daily time (UTC) at which the AYDY check message is sent
#[poise::command(prefix_command, slash_command)]
async fn schedule(
    ctx: Context<'_>,
    #[description = "Hour to send the daily check (UTC, 0-23)"] hour: u32,
    #[description = "Minute to send the daily check (0-59, default 0)"] minute: Option<u32>,
) -> Result<(), Error> {
    let minute = minute.unwrap_or(0);
    if hour > 23 || minute > 59 {
        let embed = serenity::CreateEmbed::new()
            .title("❌ Invalid Time")
            .description("Hour must be 0–23 and minute must be 0–59.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
        return Ok(());
    }

    let channel_id = ctx.channel_id().get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let tx = db.begin_write()?;
    let committed = {
        let mut table = tx.open_table(AYDY)?;
        let existing = table.get(key.as_str())?.map(|v| v.value().to_string());
        if let Some(state_str) = existing {
            let mut state: AydyState = serde_json::from_str(&state_str)?;
            state.send_hour = hour;
            state.send_minute = minute;
            let value = serde_json::to_string(&state)?;
            table.insert(key.as_str(), value.as_str())?;
            true
        } else {
            false
        }
    };
    tx.commit()?;

    if !committed {
        let embed = serenity::CreateEmbed::new()
            .title("❌ Not Running")
            .description("AYDY is not running in this channel.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
        return Ok(());
    }

    let embed = serenity::CreateEmbed::new()
        .title("✅ Schedule Updated")
        .description(format!(
            "AYDY check will now be sent daily at **{:02}:{:02} UTC**.",
            hour, minute
        ))
        .color(colors::SUCCESS)
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

/// Immediately send the AYDY check message regardless of schedule
#[poise::command(prefix_command, slash_command)]
async fn force(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let state: AydyState = {
        let tx = db.begin_read()?;
        let table = tx.open_table(AYDY)?;
        if let Some(state_str) = table.get(key.as_str())? {
            serde_json::from_str(state_str.value())?
        } else {
            let embed = serenity::CreateEmbed::new()
                .title("❌ Not Running")
                .description("AYDY is not running in this channel.")
                .color(colors::ERROR)
                .timestamp(serenity::Timestamp::now());
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            return Ok(());
        }
    };

    let message = send_aydy_message(&ctx.serenity_context().http, &state).await?;

    {
        let tx = db.begin_write()?;
        {
            let mut table = tx.open_table(AYDY)?;
            let latest_json = table
                .get(key.as_str())?
                .map(|value| value.value().to_string());
            if let Some(latest_json) = latest_json {
                let mut latest_state: AydyState = serde_json::from_str(&latest_json)?;
                latest_state.message_id = Some(message.id.get());
                latest_state.last_sent = chrono::Utc::now().timestamp();
                let value = serde_json::to_string(&latest_state)?;
                table.insert(key.as_str(), value.as_str())?;
            }
        }
        tx.commit()?;
    }

    let embed = serenity::CreateEmbed::new()
        .title("✅ AYDY Sent")
        .description("AYDY check message sent immediately.")
        .color(colors::SUCCESS)
        .timestamp(serenity::Timestamp::now());
    ctx.send(poise::CreateReply::default().embed(embed)).await?;
    Ok(())
}

fn is_dead_at(status: &UserStatus, now: i64) -> bool {
    status.is_currently_dead || status.is_dead_at(now, 48)
}

fn sorted_leaderboard_users(state: &AydyState, now: i64) -> Vec<&UserStatus> {
    let mut users: Vec<&UserStatus> = state.enrolled_users.values().collect();
    users.sort_by(|a, b| {
        let a_dead = is_dead_at(a, now);
        let b_dead = is_dead_at(b, now);
        a_dead
            .cmp(&b_dead)
            .then_with(|| {
                if a_dead && b_dead {
                    a.death_count.cmp(&b.death_count)
                } else {
                    b.current_alive_streak().cmp(&a.current_alive_streak())
                }
            })
            .then_with(|| a.user_name.to_lowercase().cmp(&b.user_name.to_lowercase()))
    });
    users
}

fn alive_streak_label(status: &UserStatus) -> String {
    let seconds = status.current_alive_streak().max(0);
    if seconds < DEATH_INCREMENT_SECONDS {
        format!("{}h", seconds / 3600)
    } else {
        format!("{:.1}d", seconds as f64 / DEATH_INCREMENT_SECONDS as f64)
    }
}

fn table_cell(value: &str, width: usize) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| match character {
            '`' => '\'',
            character if character.is_control() => ' ',
            character => character,
        })
        .collect();
    let display_width = UnicodeWidthStr::width(cleaned.as_str());
    let (mut cell, used_width) = if display_width > width {
        let available = width.saturating_sub(1);
        let mut truncated = String::new();
        let mut truncated_width = 0;
        for character in cleaned.chars() {
            let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
            if truncated_width + character_width > available {
                break;
            }
            truncated.push(character);
            truncated_width += character_width;
        }
        truncated.push('~');
        (truncated, truncated_width + 1)
    } else {
        (cleaned, display_width)
    };
    let padding = width.saturating_sub(used_width);
    cell.push_str(&" ".repeat(padding));
    cell
}

fn left_pad(value: &str, width: usize) -> String {
    let length = UnicodeWidthStr::width(value);
    format!("{}{}", " ".repeat(width.saturating_sub(length)), value)
}

fn right_aligned_cell(value: &str, width: usize) -> String {
    let bounded = table_cell(value, width);
    left_pad(bounded.trim_end(), width)
}

fn compact_death_count(count: u32) -> String {
    match count {
        0..=9_999 => count.to_string(),
        10_000..=999_999 => format!("{}k", count / 1_000),
        1_000_000..=999_999_999 => format!("{}m", count / 1_000_000),
        _ => format!("{}b", count / 1_000_000_000),
    }
}

fn build_leaderboard_description(users: &[&UserStatus], now: i64) -> String {
    const BORDER: &str = "+----+---------------+-------+--------+------+\n";

    let mut table = String::from(BORDER);
    table.push_str("| #  | USER          | STATE | STREAK |  DTH |\n");
    table.push_str(BORDER);

    for (index, status) in users.iter().take(10).enumerate() {
        let dead = is_dead_at(status, now);
        let state_label = if dead { "DEAD" } else { "ALIVE" };
        let streak = if dead {
            "--".to_string()
        } else {
            alive_streak_label(status)
        };
        table.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            left_pad(&(index + 1).to_string(), 2),
            table_cell(&status.user_name, LEADERBOARD_NAME_WIDTH),
            table_cell(state_label, 5),
            right_aligned_cell(&streak, 6),
            right_aligned_cell(&compact_death_count(status.death_count), 4),
        ));
    }
    table.push_str(BORDER);

    format!(
        "Alive members rank by their current streak. Dead members remain visible below.\n\n```text\n{table}```"
    )
}

fn escape_discord_markdown(value: &str) -> String {
    let mut escaped = String::new();
    for character in value.chars() {
        if character.is_control() {
            escaped.push(' ');
            continue;
        }
        if matches!(character, '\\' | '*' | '_' | '~' | '`' | '|' | '>') {
            escaped.push('\\');
        }
        escaped.push(character);
        if character == '@' {
            escaped.push('\u{200b}');
        }
    }
    escaped
}

fn build_daily_check_description(state: &AydyState, now: i64) -> String {
    let mut users: Vec<&UserStatus> = state.enrolled_users.values().collect();
    users.sort_by(|a, b| {
        is_dead_at(b, now)
            .cmp(&is_dead_at(a, now))
            .then_with(|| a.last_response.cmp(&b.last_response))
            .then_with(|| a.user_name.to_lowercase().cmp(&b.user_name.to_lowercase()))
    });

    let dead_count = users
        .iter()
        .filter(|status| is_dead_at(status, now))
        .count();
    let alive_count = users.len() - dead_count;
    let mut description = format!(
        "Use **I'm alive** below to check in. At 48 hours, an extra life saves you first; otherwise you're marked dead.\n\n**🟢 {alive_count} alive · 💀 {dead_count} dead**\n\n**Last response · all members**\n"
    );

    if users.is_empty() {
        description.push_str("_No members are enrolled yet._");
        return description;
    }

    let mut omitted = 0;
    for (index, status) in users.iter().enumerate() {
        let icon = if is_dead_at(status, now) {
            "💀"
        } else {
            "🟢"
        };
        let line = format!(
            "{icon} **{}** · <t:{}:R>\n",
            escape_discord_markdown(&status.user_name),
            status.last_response
        );
        if description.len() + line.len() + 96 > DAILY_DESCRIPTION_LIMIT {
            omitted = users.len() - index;
            break;
        }
        description.push_str(&line);
    }

    if omitted > 0 {
        description.push_str(&format!(
            "\n_… and {omitted} more members (Discord's embed limit was reached)._"
        ));
    }

    description
}

/// Show the AYDY leaderboard
#[poise::command(prefix_command, slash_command, aliases("lb"))]
async fn leaderboard(ctx: Context<'_>) -> Result<(), Error> {
    let channel_id = ctx.channel_id().get();
    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let tx = db.begin_read()?;
    let table = tx.open_table(AYDY)?;

    if let Some(state_str) = table.get(key.as_str())? {
        let state_json: &str = state_str.value();
        let state: AydyState = serde_json::from_str(state_json)?;

        if state.enrolled_users.is_empty() {
            let embed = serenity::CreateEmbed::new()
                .title("🏆 AYDY · Survival board")
                .description(
                    "No one is enrolled yet. The board will appear after AYDY syncs this channel.",
                )
                .color(colors::INFO)
                .timestamp(serenity::Timestamp::now());
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            return Ok(());
        }

        let now = chrono::Utc::now().timestamp();
        let sorted_users = sorted_leaderboard_users(&state, now);
        let alive_count = sorted_users
            .iter()
            .filter(|status| !is_dead_at(status, now))
            .count();
        let dead_count = sorted_users.len() - alive_count;
        let description = build_leaderboard_description(&sorted_users, now);

        let embed = serenity::CreateEmbed::new()
            .title("🏆 AYDY · Survival board")
            .description(description)
            .color(colors::INFO)
            .footer(serenity::CreateEmbedFooter::new(format!(
                "Top {} · {} alive · {} dead · {} enrolled",
                sorted_users.len().min(10),
                alive_count,
                dead_count,
                state.enrolled_users.len()
            )))
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
    } else {
        let embed = serenity::CreateEmbed::new()
            .title("❌ Not Running")
            .description("AYDY is not running in this channel.")
            .color(colors::ERROR)
            .timestamp(serenity::Timestamp::now());
        ctx.send(poise::CreateReply::default().embed(embed)).await?;
    }

    Ok(())
}

async fn send_aydy_message(
    http: &Arc<serenity::Http>,
    state: &AydyState,
) -> Result<serenity::Message, Error> {
    let channel_id = serenity::ChannelId::new(state.channel_id);

    let embed = create_aydy_embed(state);

    let button = serenity::CreateButton::new("aydy_check")
        .label("I'm alive")
        .style(serenity::ButtonStyle::Primary);

    let components = vec![serenity::CreateActionRow::Buttons(vec![button])];

    let builder = serenity::CreateMessage::new()
        .embed(embed)
        .components(components);

    let message = channel_id.send_message(http, builder).await?;

    Ok(message)
}

async fn update_aydy_message(http: &Arc<serenity::Http>, state: &AydyState) -> Result<(), Error> {
    if let Some(message_id) = state.message_id {
        let channel_id = serenity::ChannelId::new(state.channel_id);
        let message_id = serenity::MessageId::new(message_id);

        let embed = create_aydy_embed(state);

        let button = serenity::CreateButton::new("aydy_check")
            .label("I'm alive")
            .style(serenity::ButtonStyle::Primary);

        let components = vec![serenity::CreateActionRow::Buttons(vec![button])];

        let builder = serenity::EditMessage::new()
            .embed(embed)
            .components(components);

        channel_id.edit_message(http, message_id, builder).await?;
    }

    Ok(())
}

fn create_aydy_embed(state: &AydyState) -> serenity::CreateEmbed {
    let now = chrono::Utc::now().timestamp();
    let description = build_daily_check_description(state, now);

    serenity::CreateEmbed::new()
        .title("🩺 AYDY · Daily check-in")
        .description(description)
        .color(colors::INFO)
        .footer(serenity::CreateEmbedFooter::new(format!(
            "Daily at {:02}:{:02} UTC · 48h timer · Extra lives auto-save",
            state.send_hour, state.send_minute
        )))
        .timestamp(serenity::Timestamp::now())
}

fn create_roulette_result_embed(
    user_id: u64,
    result: RouletteResult,
    status: &UserStatus,
) -> serenity::CreateEmbed {
    let reels = format!(
        "{}  │  {}  │  {}",
        ROULETTE_ICONS[result.symbols[0]],
        ROULETTE_ICONS[result.symbols[1]],
        ROULETTE_ICONS[result.symbols[2]],
    );
    let (title, result_text, color) = match result.outcome {
        RouletteOutcome::DeathReverted => (
            "🎰 AYDY jackpot",
            "All three matched. One death has been reverted.",
            colors::SUCCESS,
        ),
        RouletteOutcome::ExtraLifeFromPair => (
            "🎰 Extra life won",
            "Two icons matched. One extra life has been added.",
            colors::SUCCESS,
        ),
        RouletteOutcome::ExtraLifeFromJackpot => (
            "🎰 Flawless jackpot",
            "All three matched, but there were no deaths to revert. One extra life has been added.",
            colors::SUCCESS,
        ),
        RouletteOutcome::Loser => (
            "🎰 No match",
            "All three icons were different. You're a loser.",
            colors::ERROR,
        ),
    };

    serenity::CreateEmbed::new()
        .title(title)
        .description(format!(
            "<@{user_id}> completed a **7-day alive streak**.\n\n## {reels}\n\n{result_text}"
        ))
        .footer(serenity::CreateEmbedFooter::new(format!(
            "{} deaths · {} extra lives",
            status.death_count, status.extra_lives
        )))
        .color(color)
        .timestamp(serenity::Timestamp::now())
}

pub async fn handle_aydy_button(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
) -> Result<(), Error> {
    let channel_id = interaction.channel_id.get();
    let user_id = interaction.user.id.get();
    let user_name = interaction.user.name.clone();

    let db = KV_DATABASE.get().unwrap();
    let key = format!("aydy_{}", channel_id);

    let (state, is_new, check_in) = {
        let tx = db.begin_write()?;
        let result = {
            let mut table = tx.open_table(AYDY)?;
            let Some(state_str) = table.get(key.as_str())? else {
                drop(table);
                drop(tx);
                respond_aydy_not_running(ctx, interaction).await?;
                return Ok(());
            };

            let state_json = state_str.value().to_string();
            drop(state_str);
            let mut state: AydyState = serde_json::from_str(&state_json)?;
            let is_new = !state.enrolled_users.contains_key(&user_id);
            let check_in = state.update_user_response(user_id, user_name.clone());
            let value = serde_json::to_string(&state)?;
            table.insert(key.as_str(), value.as_str())?;
            (state, is_new, check_in)
        };
        tx.commit()?;
        result
    };

    let response_msg = if is_new {
        format!(
            "✅ Welcome {}! You've been enrolled in the AYDY check.",
            user_name
        )
    } else if check_in.was_dead {
        format!(
            "💀 Welcome back from the dead, {}! Your death count is now {}.",
            user_name,
            state
                .enrolled_users
                .get(&user_id)
                .map(|s| s.death_count)
                .unwrap_or(0)
        )
    } else if check_in.roulette.is_some() {
        format!(
            "✅ Seven days alive, {}. Your roulette result is below.",
            user_name
        )
    } else {
        format!("✅ Thanks for checking in, {}!", user_name)
    };

    interaction
        .create_response(
            ctx,
            serenity::CreateInteractionResponse::Message(
                serenity::CreateInteractionResponseMessage::new()
                    .content(response_msg)
                    .ephemeral(true),
            ),
        )
        .await?;

    if let Some(roulette) = check_in.roulette {
        if let Some(status) = state.enrolled_users.get(&user_id) {
            interaction
                .channel_id
                .send_message(
                    &ctx.http,
                    serenity::CreateMessage::new()
                        .embed(create_roulette_result_embed(user_id, roulette, status)),
                )
                .await?;
        }
    }

    // The click and any roulette reward are durable before Discord-side presentation updates.
    update_aydy_message(&ctx.http, &state).await?;

    Ok(())
}

fn user_changed_since_snapshot(
    current: Option<&UserStatus>,
    snapshot: Option<&UserStatus>,
) -> bool {
    match (current, snapshot) {
        (Some(current), Some(snapshot)) => {
            current.user_name != snapshot.user_name
                || current.last_response != snapshot.last_response
                || current.enrolled_at != snapshot.enrolled_at
                || current.death_count != snapshot.death_count
                || current.last_alive_start != snapshot.last_alive_start
                || current.is_currently_dead != snapshot.is_currently_dead
                || current.last_death_increment != snapshot.last_death_increment
                || current.death_timer_reset_at != snapshot.death_timer_reset_at
                || current.extra_lives != snapshot.extra_lives
                || current.extra_lives_won != snapshot.extra_lives_won
                || current.extra_lives_used != snapshot.extra_lives_used
                || current.roulette_spins != snapshot.roulette_spins
                || current.roulette_jackpots != snapshot.roulette_jackpots
                || current.roulette_pairs != snapshot.roulette_pairs
                || current.roulette_losses != snapshot.roulette_losses
                || current.deaths_reverted != snapshot.deaths_reverted
                || current.roulette_streak_weeks != snapshot.roulette_streak_weeks
        }
        (None, None) => false,
        _ => true,
    }
}

fn merge_checker_update(
    mut latest: AydyState,
    snapshot: &AydyState,
    checker_state: AydyState,
) -> AydyState {
    let latest_last_sent = latest.last_sent;
    if checker_state.last_sent > latest_last_sent {
        latest.last_sent = checker_state.last_sent;
        latest.message_id = checker_state.message_id;
    }
    latest.last_scheduled_sent = latest
        .last_scheduled_sent
        .max(checker_state.last_scheduled_sent);

    for (user_id, checker_status) in checker_state.enrolled_users {
        let latest_status = latest.enrolled_users.get(&user_id);
        let snapshot_status = snapshot.enrolled_users.get(&user_id);

        if user_changed_since_snapshot(latest_status, snapshot_status) {
            if latest_status.is_none() && snapshot_status.is_none() {
                latest.enrolled_users.insert(user_id, checker_status);
            }
            continue;
        }

        latest.enrolled_users.insert(user_id, checker_status);
    }

    latest
}

async fn respond_aydy_not_running(
    ctx: &serenity::Context,
    interaction: &serenity::ComponentInteraction,
) -> Result<(), Error> {
    interaction
        .create_response(
            ctx,
            serenity::CreateInteractionResponse::Message(
                serenity::CreateInteractionResponseMessage::new()
                    .content("❌ AYDY is not running in this channel anymore.")
                    .ephemeral(true),
            ),
        )
        .await?;
    Ok(())
}

/// Returns the most recent past wall-clock occurrence of H:M UTC.
/// If today's H:M hasn't arrived yet, returns yesterday's H:M.
fn most_recent_scheduled_occurrence(hour: u32, minute: u32) -> chrono::DateTime<chrono::Utc> {
    let now = chrono::Utc::now();
    let today = now
        .date_naive()
        .and_hms_opt(hour, minute, 0)
        .unwrap()
        .and_utc();
    if now >= today {
        today
    } else {
        today - chrono::Duration::hours(24)
    }
}

pub async fn start_aydy_checker(http: Arc<serenity::Http>) {
    let mut minute_interval = interval(Duration::from_secs(60));
    let mut hour_interval = interval(Duration::from_secs(3600));

    log::info!("AYDY checker started");

    loop {
        tokio::select! {
            _ = minute_interval.tick() => {
                if let Err(e) = check_and_send_aydy_messages(&http, false).await {
                    log::error!("Error in AYDY checker: {:?}", e);
                }
            }
            _ = hour_interval.tick() => {
                if let Err(e) = check_and_send_aydy_messages(&http, true).await {
                    log::error!("Error in AYDY hourly sync: {:?}", e);
                }
            }
        }
    }
}

async fn check_and_send_aydy_messages(
    http: &Arc<serenity::Http>,
    sync_members: bool,
) -> Result<(), Error> {
    let db = KV_DATABASE.get().unwrap();
    let snapshots = {
        let tx = db.begin_read()?;
        let table = tx.open_table(AYDY)?;
        let mut snapshots = Vec::new();

        for entry in table.iter()? {
            let (key, value): (redb::AccessGuard<&str>, redb::AccessGuard<&str>) = entry?;
            let state_json: &str = value.value();
            let state: AydyState = serde_json::from_str(state_json)?;
            snapshots.push((key.value().to_string(), state));
        }

        snapshots
    };

    let mut updates = Vec::new();

    // Build updates from snapshots without holding a database transaction across awaits.
    for (key, snapshot) in snapshots {
        let mut state = snapshot.clone();
        let now = chrono::Utc::now();
        let now_ts = now.timestamp();
        let mut needs_update = false;

        // Sync members and death states hourly only (avoids hammering Discord API every minute)
        if sync_members {
            if sync_channel_members(http, &mut state).await {
                needs_update = true;
            }
            if state.update_death_states() {
                needs_update = true;
            }
        }

        // Send if the most recent scheduled occurrence has not been sent yet.
        // Uses last_scheduled_sent (not last_sent) so force-sends don't suppress the schedule.
        // If the bot was offline during the scheduled window, this will fire immediately on
        // the next checker tick (catch-up). last_scheduled_sent is set to the *scheduled* time,
        // not the actual send time, so subsequent messages still land at the original H:M.
        let due = most_recent_scheduled_occurrence(state.send_hour, state.send_minute);
        if state.last_scheduled_sent < due.timestamp() {
            if let Ok(message) = send_aydy_message(http, &state).await {
                state.message_id = Some(message.id.get());
                state.last_sent = now_ts;
                state.last_scheduled_sent = due.timestamp();
                needs_update = true;
            }
        }

        if needs_update {
            updates.push((key, snapshot, state));
        }
    }

    // Save updates by merging checker-owned changes into the latest state. This prevents
    // a slow member sync or scheduled send from overwriting button clicks that happened after
    // the checker took its snapshot.
    if !updates.is_empty() {
        let tx = db.begin_write()?;
        {
            let mut table = tx.open_table(AYDY)?;
            for (key, snapshot, state) in updates {
                let Some(latest_json) = table
                    .get(key.as_str())?
                    .map(|value| value.value().to_string())
                else {
                    continue;
                };
                let latest: AydyState = serde_json::from_str(&latest_json)?;
                let merged = merge_checker_update(latest, &snapshot, state);
                let value = serde_json::to_string(&merged)?;
                table.insert(key.as_str(), value.as_str())?;
            }
        }
        tx.commit()?;
    }

    Ok(())
}

/// Fetches all non-bot members who have access to the AYDY channel and enrolls any that
/// are not yet in the state. Returns true if any new members were added.
async fn sync_channel_members(http: &Arc<serenity::Http>, state: &mut AydyState) -> bool {
    let guild_id = match state.guild_id {
        Some(id) => serenity::GuildId::new(id),
        None => return false,
    };
    let channel_id = serenity::ChannelId::new(state.channel_id);

    // Fetch the channel to get its permission overwrites
    let channel = match http.get_channel(channel_id).await {
        Ok(c) => c,
        Err(e) => {
            log::warn!("Failed to fetch channel for AYDY sync: {:?}", e);
            return false;
        }
    };
    let guild_channel = match channel.guild() {
        Some(gc) => gc,
        None => return false,
    };

    // Fetch the guild to get its roles (needed for permission calculation)
    let guild = match http.get_guild(guild_id).await {
        Ok(g) => g,
        Err(e) => {
            log::warn!("Failed to fetch guild for AYDY sync: {:?}", e);
            return false;
        }
    };

    // Fetch all guild members
    let members = match http.get_guild_members(guild_id, Some(1000), None).await {
        Ok(m) => m,
        Err(e) => {
            log::warn!("Failed to fetch guild members for AYDY sync: {:?}", e);
            return false;
        }
    };

    let before = state.enrolled_users.len();
    for member in members {
        if member.user.bot {
            continue;
        }
        // Calculate the member's effective permissions in the channel
        let perms = guild.user_permissions_in(&guild_channel, &member);
        if perms.view_channel() {
            state.enroll_user(member.user.id.get(), member.user.name.clone());
        }
    }
    state.enrolled_users.len() > before
}

/// Helper function to truncate a string to a specified length
fn truncate_string(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}…", &s[..max_len - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_status(
        user_name: &str,
        last_response: i64,
        death_count: u32,
        last_alive_start: i64,
        is_currently_dead: bool,
    ) -> UserStatus {
        UserStatus {
            user_name: user_name.to_string(),
            last_response,
            enrolled_at: 50,
            death_count,
            last_alive_start,
            is_currently_dead,
            last_death_increment: 0,
            death_timer_reset_at: last_response,
            extra_lives: 0,
            extra_lives_won: 0,
            extra_lives_used: 0,
            roulette_spins: 0,
            roulette_jackpots: 0,
            roulette_pairs: 0,
            roulette_losses: 0,
            deaths_reverted: 0,
            roulette_streak_weeks: 0,
        }
    }

    fn aydy_state(user_status: UserStatus) -> AydyState {
        let mut enrolled_users = HashMap::new();
        enrolled_users.insert(42, user_status);

        AydyState {
            channel_id: 1,
            guild_id: Some(2),
            message_id: Some(10),
            last_sent: 100,
            last_scheduled_sent: 90,
            enrolled_users,
            send_hour: 12,
            send_minute: 0,
        }
    }

    #[test]
    fn checker_merge_preserves_click_recorded_after_snapshot() {
        let snapshot = aydy_state(user_status("old-name", 100, 0, 100, false));

        let mut latest = snapshot.clone();
        latest
            .enrolled_users
            .insert(42, user_status("new-name", 200, 0, 200, false));

        let mut checker_state = snapshot.clone();
        checker_state.message_id = Some(99);
        checker_state.last_sent = 150;
        checker_state.last_scheduled_sent = 120;
        checker_state
            .enrolled_users
            .insert(42, user_status("old-name", 100, 1, 100, true));

        let merged = merge_checker_update(latest, &snapshot, checker_state);
        let merged_user = merged.enrolled_users.get(&42).unwrap();

        assert_eq!(merged.message_id, Some(99));
        assert_eq!(merged.last_sent, 150);
        assert_eq!(merged.last_scheduled_sent, 120);
        assert_eq!(merged_user.user_name, "new-name");
        assert_eq!(merged_user.last_response, 200);
        assert_eq!(merged_user.last_alive_start, 200);
        assert_eq!(merged_user.death_count, 0);
        assert!(!merged_user.is_currently_dead);
    }

    #[test]
    fn death_count_increments_once_per_completed_dead_day() {
        let last_response = 1_000_000;
        let first_death = last_response + DEAD_AFTER_SECONDS;
        let mut state = aydy_state(user_status("user", last_response, 0, last_response, false));

        assert!(!state.update_death_states_at(first_death - 1));
        assert_eq!(state.enrolled_users[&42].death_count, 0);

        assert!(state.update_death_states_at(first_death));
        let status = &state.enrolled_users[&42];
        assert_eq!(status.death_count, 1);
        assert!(status.is_currently_dead);
        assert_eq!(status.last_death_increment, first_death);

        assert!(!state.update_death_states_at(first_death + DEATH_INCREMENT_SECONDS - 1));
        assert!(state.update_death_states_at(first_death + DEATH_INCREMENT_SECONDS));
        assert_eq!(state.enrolled_users[&42].death_count, 2);

        assert!(!state.update_death_states_at(first_death + DEATH_INCREMENT_SECONDS));
        assert_eq!(state.enrolled_users[&42].death_count, 2);
    }

    #[test]
    fn death_count_catches_up_after_multiple_missed_days() {
        let last_response = 1_000_000;
        let mut state = aydy_state(user_status("user", last_response, 0, last_response, false));
        let now = last_response + DEAD_AFTER_SECONDS + (3 * DEATH_INCREMENT_SECONDS);

        assert!(state.update_death_states_at(now));
        let status = &state.enrolled_users[&42];
        assert_eq!(status.death_count, 4);
        assert_eq!(status.last_death_increment, now);
    }

    #[test]
    fn legacy_dead_user_does_not_repeat_initial_death() {
        let last_response = 1_000_000;
        let mut state = aydy_state(user_status("user", last_response, 1, last_response, true));
        let now = last_response + DEAD_AFTER_SECONDS + (2 * DEATH_INCREMENT_SECONDS);

        assert!(state.update_death_states_at(now));
        let status = &state.enrolled_users[&42];
        assert_eq!(status.death_count, 3);
        assert_eq!(status.last_death_increment, now);
    }

    #[test]
    fn check_in_accrues_pending_deaths_before_resurrection() {
        let last_response = 1_000_000;
        let mut state = aydy_state(user_status("user", last_response, 0, last_response, false));
        let now = last_response + DEAD_AFTER_SECONDS + (2 * DEATH_INCREMENT_SECONDS);

        let check_in = state.update_user_response_at(42, "user".to_string(), now, None);
        assert!(check_in.was_dead);
        let status = &state.enrolled_users[&42];
        assert_eq!(status.death_count, 3);
        assert_eq!(status.last_response, now);
        assert_eq!(status.last_alive_start, now);
        assert_eq!(status.last_death_increment, 0);
        assert!(!status.is_currently_dead);
    }

    #[test]
    fn roulette_applies_each_reward_rule() {
        let mut jackpot = user_status("jackpot", 100, 2, 100, false);
        let result = jackpot.play_roulette([0, 0, 0]);
        assert_eq!(result.outcome, RouletteOutcome::DeathReverted);
        assert_eq!(jackpot.death_count, 1);
        assert_eq!(jackpot.deaths_reverted, 1);
        assert_eq!(jackpot.roulette_jackpots, 1);

        let mut flawless = user_status("flawless", 100, 0, 100, false);
        let result = flawless.play_roulette([1, 1, 1]);
        assert_eq!(result.outcome, RouletteOutcome::ExtraLifeFromJackpot);
        assert_eq!(flawless.extra_lives, 1);
        assert_eq!(flawless.extra_lives_won, 1);

        let mut pair = user_status("pair", 100, 3, 100, false);
        let result = pair.play_roulette([0, 2, 0]);
        assert_eq!(result.outcome, RouletteOutcome::ExtraLifeFromPair);
        assert_eq!(pair.extra_lives, 1);
        assert_eq!(pair.death_count, 3);
        assert_eq!(pair.roulette_pairs, 1);

        let mut loser = user_status("loser", 100, 0, 100, false);
        let result = loser.play_roulette([0, 1, 2]);
        assert_eq!(result.outcome, RouletteOutcome::Loser);
        assert_eq!(loser.roulette_losses, 1);
        assert_eq!(loser.extra_lives, 0);
    }

    #[test]
    fn seven_day_streak_rolls_once_per_completed_week() {
        let alive_start = 1_000_000;
        let first_roll_at = alive_start + ROULETTE_INTERVAL_SECONDS;
        let mut status = user_status(
            "user",
            first_roll_at - DEATH_INCREMENT_SECONDS,
            0,
            alive_start,
            false,
        );
        status.death_timer_reset_at = status.last_response;
        let mut state = aydy_state(status);

        let first =
            state.update_user_response_at(42, "user".to_string(), first_roll_at, Some([0, 1, 2]));
        assert_eq!(first.roulette.unwrap().outcome, RouletteOutcome::Loser);
        assert_eq!(state.enrolled_users[&42].roulette_streak_weeks, 1);

        let duplicate = state.update_user_response_at(
            42,
            "user".to_string(),
            first_roll_at + 60,
            Some([0, 0, 0]),
        );
        assert!(duplicate.roulette.is_none());

        let second_roll_at = alive_start + (2 * ROULETTE_INTERVAL_SECONDS);
        {
            let status = state.enrolled_users.get_mut(&42).unwrap();
            status.last_response = second_roll_at - DEATH_INCREMENT_SECONDS;
            status.death_timer_reset_at = status.last_response;
        }
        let second =
            state.update_user_response_at(42, "user".to_string(), second_roll_at, Some([2, 2, 1]));
        assert_eq!(
            second.roulette.unwrap().outcome,
            RouletteOutcome::ExtraLifeFromPair
        );
        assert_eq!(state.enrolled_users[&42].roulette_streak_weeks, 2);
        assert_eq!(state.enrolled_users[&42].roulette_spins, 2);
    }

    #[test]
    fn extra_life_resets_only_the_death_timer_at_48_hours() {
        let last_response = 1_000_000;
        let mut status = user_status("user", last_response, 0, last_response, false);
        status.extra_lives = 1;
        let mut state = aydy_state(status);

        assert!(!is_dead_at(
            &state.enrolled_users[&42],
            last_response + DEAD_AFTER_SECONDS
        ));

        assert!(state.update_death_states_at(last_response + DEAD_AFTER_SECONDS));
        let status = &state.enrolled_users[&42];
        assert_eq!(status.extra_lives, 0);
        assert_eq!(status.extra_lives_used, 1);
        assert_eq!(status.last_response, last_response);
        assert_eq!(
            status.death_timer_reset_at,
            last_response + DEAD_AFTER_SECONDS
        );
        assert_eq!(status.death_count, 0);
        assert!(!status.is_currently_dead);

        assert!(state.update_death_states_at(last_response + (2 * DEAD_AFTER_SECONDS)));
        let status = &state.enrolled_users[&42];
        assert_eq!(status.death_count, 1);
        assert!(status.is_currently_dead);
    }

    #[test]
    fn daily_check_lists_every_users_last_response() {
        let now = 1_000_000;
        let alive_response = now - 3600;
        let dead_response = now - DEAD_AFTER_SECONDS;
        let mut state = aydy_state(user_status(
            "alive_*user",
            alive_response,
            0,
            alive_response,
            false,
        ));
        state.enrolled_users.insert(
            7,
            user_status("@dead-user", dead_response, 2, dead_response, true),
        );

        let description = build_daily_check_description(&state, now);

        assert!(description.contains("🟢 1 alive · 💀 1 dead"));
        assert!(description.contains(&format!("<t:{alive_response}:R>")));
        assert!(description.contains(&format!("<t:{dead_response}:R>")));
        assert!(description.contains("alive\\_\\*user"));
        assert!(description.contains("@\u{200b}dead-user"));
        assert!(
            description.find("@\u{200b}dead-user").unwrap()
                < description.find("alive\\_\\*user").unwrap()
        );
    }

    #[test]
    fn daily_check_stays_within_discords_description_limit() {
        let now = 1_000_000;
        let mut state = aydy_state(user_status("first-user", now, 0, now, false));
        for user_id in 100..300 {
            state.enrolled_users.insert(
                user_id,
                user_status(
                    &format!("member-with-a-long-name-{user_id}"),
                    now,
                    0,
                    now,
                    false,
                ),
            );
        }

        let description = build_daily_check_description(&state, now);

        assert!(description.len() <= DAILY_DESCRIPTION_LIMIT);
        assert!(description.contains("Discord's embed limit was reached"));
    }

    #[test]
    fn leaderboard_uses_an_ascii_table_and_sanitizes_names() {
        let now = 1_000_000;
        let mut state = aydy_state(user_status("alice", now, 1, now - 172_800, false));
        state.enrolled_users.insert(
            7,
            user_status("bob```", now - DEAD_AFTER_SECONDS, 4, now - 200_000, true),
        );
        state.enrolled_users.insert(
            8,
            user_status(
                "charlie🤖",
                now - DEAD_AFTER_SECONDS,
                7,
                now - 100_000,
                true,
            ),
        );

        let users = sorted_leaderboard_users(&state, now);
        let description = build_leaderboard_description(&users, now);

        assert!(description.contains("```text"));
        assert!(description.contains("| #  | USER"));
        assert!(description.contains("| ALIVE |"));
        assert!(description.contains("| DEAD  |"));
        assert!(description.contains("bob'''"));
        assert_eq!(description.matches("```").count(), 2);
        assert!(description.find("alice").unwrap() < description.find("bob'''").unwrap());
        assert!(description.find("bob'''").unwrap() < description.find("charlie🤖").unwrap());

        let table = description
            .split("```text\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        assert!(
            table
                .lines()
                .all(|line| UnicodeWidthStr::width(line) == LEADERBOARD_TABLE_WIDTH)
        );
    }

    #[test]
    fn stop_report_contains_aggregate_and_complete_player_stats() {
        let now = 1_000_000;
        let mut alive = user_status("alice", now, 2, now - 172_800, false);
        alive.extra_lives = 1;
        alive.extra_lives_won = 3;
        alive.extra_lives_used = 2;
        alive.roulette_spins = 5;
        alive.roulette_jackpots = 1;
        alive.roulette_pairs = 3;
        alive.roulette_losses = 1;
        alive.deaths_reverted = 1;
        let mut state = aydy_state(alive);

        let mut dead = user_status("bob", now - DEAD_AFTER_SECONDS, 4, now - 300_000, true);
        dead.roulette_spins = 2;
        dead.roulette_losses = 2;
        state.enrolled_users.insert(7, dead);

        let (description, attachment) = build_stop_stats_report(&state, now);

        assert!(description.len() <= STOP_DESCRIPTION_LIMIT);
        assert!(description.contains("2 enrolled · 1 alive · 1 dead · 6 deaths"));
        assert!(description.contains("7 spins · 1 jackpots · 3 pairs · 3 losses"));
        assert!(description.contains("alice"));
        assert!(description.contains("bob"));
        assert!(attachment.contains("AYDY FINAL CHANNEL REPORT"));
        assert!(attachment.contains("alice (user ID 42)"));
        assert!(attachment.contains("bob (user ID 7)"));
        assert!(attachment.contains("Extra lives won: 3"));
        assert!(attachment.contains("Deaths reverted: 1"));
    }

    #[test]
    fn stop_report_truncates_embed_but_keeps_attachment_complete() {
        let now = 1_000_000;
        let mut state = aydy_state(user_status("member-42", now, 0, now, false));
        for user_id in 100..400 {
            state.enrolled_users.insert(
                user_id,
                user_status(
                    &format!("member-with-a-long-name-{user_id}"),
                    now,
                    user_id as u32,
                    now,
                    false,
                ),
            );
        }

        let (description, attachment) = build_stop_stats_report(&state, now);

        assert!(description.len() <= STOP_DESCRIPTION_LIMIT);
        assert!(description.contains("more roster entries are included"));
        assert!(attachment.contains("member-with-a-long-name-100 (user ID 100)"));
        assert!(attachment.contains("member-with-a-long-name-399 (user ID 399)"));
    }
}
