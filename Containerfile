# Pinned Fedora 45 builder image for Party Player desktop release builds.
# Build once with Podman/Docker; scripts reuse cached layers and named volumes.
FROM docker.io/library/fedora:45@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c

ENV CARGO_HOME=/root/.cargo \
    RUSTUP_HOME=/root/.rustup \
    PNPM_HOME=/root/.local/share/pnpm \
    SCCACHE_DIR=/root/.cache/sccache \
    PATH=/root/.cargo/bin:/root/.local/share/pnpm:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

# OS build dependencies for Tauri 2 on Linux (GTK3/WebKit2GTK4.1/libsoup3/ALSA/etc.)
RUN dnf install -y --setopt=install_weak_deps=False \
      gcc gcc-c++ make cmake pkgconf-pkg-config \
      webkit2gtk4.1-devel gtk3-devel libsoup3-devel \
      javascriptcoregtk4.1-devel librsvg2-devel openssl-devel \
      alsa-lib-devel \
      curl tar xz file unzip which patchelf git \
      rpm-build dpkg \
      nodejs npm sccache \
    && dnf clean all

# Pinned Rust toolchain (matches rust-toolchain.toml).
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --no-modify-path --profile minimal --default-toolchain 1.101.0 \
    && rustup component add clippy rustfmt \
    && rustc --version \
    && cargo --version

# Pinned pnpm and persistent-cache mount points.
RUN npm install -g pnpm@12.31.0 \
    && pnpm --version \
    && mkdir -p /root/.cargo/registry /root/.cargo/git \
       /root/.local/share/pnpm/store /root/.cache/sccache /workspace

WORKDIR /workspace
CMD ["sleep", "infinity"]
