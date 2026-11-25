# 打 Linux 安装包用的环境。系统选得旧一些，打出来的包新系统都能装
FROM ubuntu:22.04
ARG RUST=stable
ARG TAURI_CLI
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
    ca-certificates curl build-essential pkg-config file rsync cmake clang xz-utils \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
 && rm -rf /var/lib/apt/lists/*
RUN arch=$(dpkg --print-architecture | sed 's/amd64/x64/') \
 && curl -fsSL https://nodejs.org/dist/v22.21.1/node-v22.21.1-linux-${arch}.tar.xz | tar xJ -C /usr/local --strip-components=1 \
 && npm install -g --silent @tauri-apps/cli@${TAURI_CLI}
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal --component clippy --default-toolchain ${RUST}
