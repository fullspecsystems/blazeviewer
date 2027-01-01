# Reproducible Linux AppImage builder for Blaze Viewer.
#
# Base = Ubuntu 22.04, because the build distro's glibc is the AppImage's runtime floor: 2.35 here,
# so it runs on Ubuntu 22.04 and later and on other systems of that age. Until 0.9.0 the base was
# 26.04 (glibc 2.43), and the AppImage couldn't start on Ubuntu 24.04 (task #235).
# This base's FFmpeg and libheif are too old for us, so scripts/build-linux-libs.sh builds the
# versions we ship on the other platforms.
#
# Built/run by scripts/release-linux-docker.sh. Build context is the repo root (so the pinned
# rust-toolchain.toml can pre-warm the toolchain into the image).
FROM ubuntu:22.04

ENV DEBIAN_FRONTEND=noninteractive

# Build toolchain + the -dev packages for the winit/rfd/muda GTK chain, and what the library
# build needs. The distro's own FFmpeg and libheif must stay out: they'd win over ours.
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential curl ca-certificates pkg-config git file \
      clang libclang-dev cmake meson ninja-build nasm xz-utils \
      libgtk-3-dev libxdo-dev \
      libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
      zlib1g-dev libbz2-dev liblzma-dev \
    && rm -rf /var/lib/apt/lists/*

# FFmpeg, libheif, libde265 and dav1d. The pins come from the files the other platforms use.
COPY scripts/build-linux-libs.sh scripts/decode-libs-windows.psd1 scripts/build-ffmpeg-macos.sh /opt/blaze-build/
COPY scripts/patches /opt/blaze-build/patches
RUN /opt/blaze-build/build-linux-libs.sh /opt/blaze-libs \
    && echo /opt/blaze-libs/lib > /etc/ld.so.conf.d/blaze-libs.conf && ldconfig
ENV PKG_CONFIG_PATH=/opt/blaze-libs/lib/pkgconfig

# Rust via rustup, into a system prefix. The exact toolchain + components come from
# rust-toolchain.toml — the ONE source of truth shared with dev + CI (task #71): install rustup
# with NO default toolchain, COPY just the pin file, then `rustup show` installs the exact
# channel + components it names, pre-warmed into the image. Changing the pin invalidates this
# layer and reinstalls; the runtime bind-mount of the repo carries the same file, so the
# container never re-downloads the toolchain on `docker run`.
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:$PATH
WORKDIR /src
COPY rust-toolchain.toml ./rust-toolchain.toml
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --no-modify-path --profile minimal --default-toolchain none \
    && rustup show \
    && rustc --version \
    && chmod -R a+w "$RUSTUP_HOME" "$CARGO_HOME"
