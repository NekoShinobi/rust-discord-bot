# rust-discord-bot
Just a random discordbot to learn rust with.

## Development workflows

Install [Just](https://just.systems/) and run `just` to list the available workflows.

Common commands:

- `just bootstrap` installs the locked Rust and UI dependencies.
- `just ci` runs type checks, linting, tests, and builds.
- `just fmt-check` separately checks the Rust and UI formatting baseline.
- `just run` starts the bot, while `just ui-dev` starts the UI development server.
- `just docker-build` builds the production image.
- `just compose-up` starts `COMPOSE_FILE` (defaults to `compose.yml`).
- `just deps-preview` shows dependency updates currently eligible under Renovate policy.
- `just deps-update` is an explicit operator override that refreshes Cargo and npm lockfiles and
  verifies the result; unlike Renovate PRs, it does not enforce the release-age cooldown.

Automated dependency updates are managed by Renovate. New releases must be published for at
least three days before Renovate creates an update branch or pull request. Cargo and npm minor and
patch updates remain grouped separately, and lockfile maintenance runs weekly.


## Notes

This bot isn't really meant to be ran by anyone else. It's simply a for-fun bot for myself and my friends.

View compose.example.yml for the variables this project needs. The container keeps its state in /config:
config.toml (start from config.example.toml), storage.db, logs/ and the anime-list caches. Locally,
the justfile uses ./config.

Logs rotate at midnight UTC into one file per day (`logs/bot-YYYY-MM-DD.log`), which the Logs page can
browse. Past days are kept for `LOG_RETENTION_DAYS` (default 14) and up to `LOG_RETENTION_MB` in total
(default 500); 0 turns a limit off.

The underlying filesystem is setup in a certain way for STATIC to work correctly with other docker containers.

Several commands related to AI won't run correctly out of the box.

Feature set is mostly what I find useful with a few for fun commands here and there. There's a lot of bloat with some of the open source bots, and I wanted to craft something efficient and not too overwhelming with the amount of commands there are.


## Features


### AI

- Conversational AI using local Ollama instance when @mentioning the bot
- Replies see the channel's recent messages and Rin's saved memories
- Persona and memories are editable live from the web UI (Rin page)
- Currently optimized for 4, but expandable to other models
- Stable Diffusion integration with self-hosted instance (Currently not available)

### Anime
- Guess the OP game
- Integrations with [ShokoServer](https://github.com/ShokoAnime/ShokoServer/) for anime library management
- Sonarr integration for anime series tracking

### EmbedFix
- Fixes broken embeds for Instagram, Reddit (vxreddit), and Twitter (fxtwitter) links

### Language
- Kanji and Chinese character search and information
- Detailed character breakdowns and meanings

### Music
- YouTube audio clip extraction (download and edit clips from YouTube videos)
- Voice channel music playback with queue system
- Tracks are buffered into memory ahead of playback, measured (EBU R128) and normalized to `MUSIC_TARGET_LUFS` (default `-16`), and faded in so a loud master doesn't jump out

### Permission System
- Role-based permission system (admin/mod/trusted)
- Prevents unauthorized users from using destructive or restricted commands

### Random
- Basic utility commands: ping/bing, avatar, uptime, userinfo, guildinfo
- Random fox images
- Weather information lookup
- Deadge command
- Custom response system based on triggers

### AYDY (Are you dead yet?)
- Inspired by the Chinese "报平安" concept
- Daily check-in system with 24-hour reminder messages
- Tracks enrollment and marks users inactive after 48 hours of no response
- Awards a three-reel roulette roll for each completed 7-day alive streak
- Supports death reversals, automatic extra-life saves, and `/aydy me` player stats

### Response System
- Configurable trigger-based bot reactions via TOML config file (/config/config.toml)
- Supports custom automated responses to specific messages or patterns

### Stream Following
- Automated notifications when followed users go live
- Currently supports Kick streaming platform

### Ticketing System
- User support ticket creation and management (Work in Progress)

### TMDB (The Movie Database)
- Movie search with detailed information
- TV show search and information lookup

### Utility

#### Papers
- Persistent embed message system for role assignment
- Generic modifiable embedded messages for server information

#### Bot Profile
- Commands for modifying bot profile (avatar, status, etc.)

#### Tags
- Server-specific key-value storage system
- Create, retrieve, and manage custom text snippets

### Website
- Web interface hosted on port 8080
- Administrative tools including:
  - Emoji list viewer
  - Tag management
  - Command documentation
  - Server configuration
