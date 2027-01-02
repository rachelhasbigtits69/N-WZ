# The one command runner for local work and CI. Every recipe line is one plain command, so it runs the same under
# PowerShell and sh; the line above a recipe is its help text in `just --list`. `setup` needs cargo-binstall; just,
# gitleaks and actionlint are installed by hand.

set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

default:
    @just --list

# Everything pull request CI runs. The license check stays off until architecture §19.2 is settled.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo hack check --workspace --each-feature
    cargo nextest run --workspace
    cargo nextest run -p rmlx --features test-mode
    cargo deny check advisories bans sources
    cargo shear
    typos

# Tests only
test:
    cargo nextest run --workspace
    cargo nextest run -p rmlx --features test-mode

# The archive, media and binary tests; fails without ffmpeg, ffprobe and 7z (or 7zz) on PATH
test-tools $RMLX_REQUIRE_TOOLS="1":
    cargo test --locked --no-fail-fast -p rmlx-provider-archive -p rmlx-provider-media -p rmlx

# The store against a real MongoDB; fails without RMLX_TEST_MONGO_URL
test-mongo:
    cargo nextest run -p rmlx-store --features mongo
    cargo nextest run -p rmlx-migrate --features mongo

# Format and apply clippy's suggestions
fix:
    cargo fmt --all
    cargo clippy --fix --workspace --all-targets --allow-dirty --allow-staged

# Install the tools `just check` needs, as prebuilt binaries
setup:
    cargo binstall -y cargo-nextest cargo-deny cargo-shear cargo-hack typos-cli zizmor bacon

# Checks and builds the web pages into crates/frontend-web/assets/app, which is committed; needs Node
web:
    npm --prefix crates/frontend-web/site ci
    npm --prefix crates/frontend-web/site run check
    npm --prefix crates/frontend-web/site run build

# Clippy on every save
watch:
    bacon clippy

# System tests in Docker: a test-mode binary in the published image, checked by hash. Linux only
system:
    cargo build --locked --release --target x86_64-unknown-linux-musl -p rmlx --features mongo,test-mode
    docker compose -f tests/system/compose.yml run --rm --no-TTY --interactive=false check
    docker compose -f tests/system/steps.yml run --rm --no-TTY --interactive=false check
    docker compose -f tests/system/steps.yml down --volumes
    docker compose -f tests/system/compose.yml down --volumes

# The two Windows release zips into dist/ (plan phase 10, RL3); `packaging/release-windows.ps1 -Test` is a test build
release-windows version:
    ./packaging/release-windows.ps1 {{version}}

# Both Linux archives into dist/ (RL2), compiled in the builder image; on a Linux machine with Docker
release-linux version:
    sh packaging/release-linux.sh {{version}}

# Signs dist/SHA256SUMS with the secret key file you name (RL4); the owner's machine only
sign version key:
    sh packaging/sign.sh {{version}} {{key}}
