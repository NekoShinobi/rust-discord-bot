# rust-discord-bot — common repo workflows.
#
#   just dev        bot + Vite dev server on the host
#   just up-dev     the same stack fully containerized (parity path)
#   just ci         everything that should pass before a commit
#
# NOTE: the component splits were renamed. `rust-*` and `ui-*` are now
# `*-api` and `*-ui`, so the aggregate sorts next to its halves in `just --list`
# and the suffix names the role rather than the language. Aliases below keep the
# old names working through the transition.

set dotenv-load := true
set shell := ["bash", "-euo", "pipefail", "-c"]

compose_file := env_var_or_default("COMPOSE_FILE", "compose.yml")
image := env_var_or_default("IMAGE", "rust-discord-bot:local")

# Host identity, so files the dev containers write into the bind mount stay
# owned by you instead of root. Only `up-dev` needs these.
export DEV_UID := env_var_or_default("DEV_UID", `id -u`)
export DEV_GID := env_var_or_default("DEV_GID", `id -g`)

# Where the bot keeps config.toml, storage.db and its logs: ./config, the folder
# compose.yml mounts at /config. Run the binary directly to use the working
# directory instead.
export CONFIG_DIR := env_var_or_default("CONFIG_DIR", "config")

# Supply-chain cooldown: never adopt a release younger than this. Most malicious
# package releases are found and yanked within a few days, so waiting costs
# nothing and skips the window where you would be the one to find it.
# renovate.json's `minimumReleaseAge` already carries the same number.
DEPS_MIN_AGE_DAYS := "3"

# List available recipes.
[private]
default:
    @just --list

# ── Development ───────────────────────────────────────────────────────────────

# Install Rust and frontend dependencies exactly as locked.
[group('dev')]
setup:
    cargo fetch --locked
    cd ui && bun install --frozen-lockfile

# bun install, but only when ui/node_modules is missing. Without this a fresh
# clone silently falls back to a registry-fetched prettier that cannot resolve
# the locally declared plugins, and `fmt-check` fails claiming a plugin is
# missing when it is really the whole dependency tree.
[private]
node-modules:
    @[ -d ui/node_modules ] || (cd ui && bun install --frozen-lockfile)

# Run the bot and the Vite dev server together.
[group('dev')]
dev:
    #!/usr/bin/env bash
    set -euo pipefail
    # kill 0 signals the whole process group, so Vite's and bacon's own
    # children die too. `kill $(jobs -p)` leaves grandchildren behind.
    trap 'kill 0' EXIT
    just dev-api &
    just dev-ui &
    wait

# Run the bot with live reload.
[group('dev')]
dev-api:
    bacon --headless run

# Start the Vite development server.
[group('dev')]
dev-ui *args: node-modules
    cd ui && bun run dev -- {{ args }}

# Run the bot once, without a watcher.
[group('dev')]
run *args:
    cargo run -- {{ args }}

# ── Build ─────────────────────────────────────────────────────────────────────

# Build debug Rust and production UI artifacts.
[group('build')]
build: build-ui build-api

# Build the Rust bot.
[group('build')]
build-api:
    cargo build

# Build the production UI.
[group('build')]
build-ui: node-modules
    cd ui && bun run build

# ── Quality ───────────────────────────────────────────────────────────────────

# Fast type-check — no formatting, no linting, no tests.
[group('checks')]
check: check-api check-ui

# Run Cargo's type and borrow checker across all targets.
[group('checks')]
check-api:
    cargo check --all-targets

# Run Svelte and TypeScript checks.
[group('checks')]
check-ui: node-modules
    cd ui && bun run check

# Run the complete Rust test suite.
[group('checks')]
test *args:
    cargo test --all-targets -- {{ args }}

# Run Rust and UI linters.
[group('checks')]
lint: lint-api lint-ui

# Run Clippy across all targets.
[group('checks')]
lint-api:
    cargo clippy --all-targets

# Run Prettier and ESLint checks.
[group('checks')]
lint-ui: node-modules
    cd ui && bun run lint

# Format Rust and UI sources.
[group('checks')]
fmt: node-modules
    cargo fmt --all
    cd ui && bun run format

# Verify formatting without changing files.
[group('checks')]
fmt-check: node-modules
    cargo fmt --all -- --check
    cd ui && bun run format:check

# Everything that should pass before opening a PR.
[group('checks')]
ci: fmt-check check lint test

# ── Dependencies ──────────────────────────────────────────────────────────────

# Show available dependency updates without changing anything.
[group('deps')]
deps-outdated:
    cargo update --dry-run
    cd ui && bun outdated

# Refresh lockfiles within the declared semver ranges, honouring the cooldown.
[group('deps')]
deps-update:
    #!/usr/bin/env bash
    set -euo pipefail
    days="{{ DEPS_MIN_AGE_DAYS }}"
    seconds="$(( days * 24 * 60 * 60 ))"

    echo "Note: automated Renovate PRs are the path that normally enforces this."

    # -Zmin-publish-age is nightly-only, but the crate builds on stable and
    # rust-toolchain.toml pins stable — so nightly is requested for this one
    # command rather than pinned project-wide. This previously ran a bare
    # `cargo update`, which enforced no cooldown at all.
    if ! cargo +nightly -Z help 2>&1 | grep -q 'min-publish-age'; then
      echo "error: nightly cargo has no -Zmin-publish-age, so the ${days}-day cooldown cannot be enforced." >&2
      echo "Install it with: rustup toolchain install nightly" >&2
      exit 1
    fi

    # Deliberately NOT `bun update --latest`: that ignores the semver ranges in
    # package.json and walks every dependency to its newest major. Use
    # `deps-update-major` when major bumps are the actual intent.
    cargo +nightly update -Z min-publish-age --config "registry.global-min-publish-age = \"${days} days\""
    cd ui && bun update --minimum-release-age "$seconds"

# Bump frontend dependencies across major versions (review, then run `just ci`).
[group('deps')]
deps-update-major:
    #!/usr/bin/env bash
    set -euo pipefail
    # This ignores the semver ranges in package.json, so majors land in one go.
    seconds="$(( {{ DEPS_MIN_AGE_DAYS }} * 24 * 60 * 60 ))"
    cd ui && bun update --latest --minimum-release-age "$seconds"

# Scan dependencies for known vulnerabilities.
[group('deps')]
deps-audit:
    cargo audit
    cd ui && bun audit

# Validate the Renovate dependency-update policy.
[group('deps')]
deps-validate:
    bunx --package renovate renovate-config-validator --strict

# Preview dependency updates eligible under the release-age policy.
[group('deps')]
deps-preview: deps-validate
    bunx --package renovate renovate --platform=local

# ── Docker ────────────────────────────────────────────────────────────────────

# Build the production container image (override with IMAGE=...).
[group('docker')]
docker-build:
    docker build --tag {{ image }} .

# Start the Compose stack in the foreground (override with COMPOSE_FILE=...).
[group('docker')]
up:
    docker compose --file {{ compose_file }} up --build

# Start the Compose stack in the background.
[group('docker')]
up-detach:
    docker compose --file {{ compose_file }} up --build --detach

# Start the full containerized dev stack (parity path — `just dev` is faster).
[group('docker')]
up-dev:
    docker compose -f compose.dev.yml up --build

# Stop every stack; neither failing should prevent the other from stopping.
[group('docker')]
down:
    -docker compose -f compose.dev.yml down
    -docker compose --file {{ compose_file }} down

# Follow application logs from the Compose stack.
[group('docker')]
logs:
    docker compose --file {{ compose_file }} logs --follow rin

# Follow dev container logs.
[group('docker')]
logs-dev:
    docker compose -f compose.dev.yml logs -f

# Validate the Compose files without starting anything.
[group('docker')]
compose-check:
    docker compose --file {{ compose_file }} config --quiet
    docker compose -f compose.dev.yml config --quiet

# ── Transitional aliases (remove once the new names are habit) ────────────────

alias bootstrap := setup
alias rust-check := check-api
alias ui-check := check-ui
alias rust-lint := lint-api
alias ui-lint := lint-ui
alias rust-build := build-api
alias ui-build := build-ui
alias ui-dev := dev-ui
alias compose-up := up-detach
alias compose-down := down
alias compose-logs := logs
