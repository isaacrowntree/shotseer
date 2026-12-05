# The Linux route of the UI test (`cargo xtask e2e --linux`): Shotseer on WebKitGTK under Xvfb, driven
# through tauri-driver + WebKitWebDriver (real WebDriver input). The repository is mounted at /src; the
# build goes to a container-local target dir (a Docker volume), never the host's target/.
FROM debian:trixie

# Three layers, so a slow or dropped download only repeats its own part.
ARG APT="apt-get -o Acquire::Retries=10 install -y --no-install-recommends"
RUN apt-get update && $APT build-essential pkg-config curl ca-certificates git file \
        libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
        libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
RUN apt-get update && $APT webkit2gtk-driver xvfb xauth dbus dbus-x11 at-spi2-core fonts-dejavu-core
# Video: ffmpeg (live preview stream, storyboard thumbnails) and GStreamer's decoders, which WebKitGTK plays through.
RUN apt-get update && $APT ffmpeg gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-gl \
    && rm -rf /var/lib/apt/lists/*

# The same toolchain the workspace builds with on the host.
ARG RUST=1.100.0
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain $RUST \
    && cargo install tauri-driver --locked \
    && rm -rf $CARGO_HOME/registry $CARGO_HOME/git

# Cargo's download cache and the build live in volumes (see xtask `e2e_linux`), the source in /src.
ENV CARGO_TARGET_DIR=/target SHOTSEER_E2E_IN_CONTAINER=1
WORKDIR /src
