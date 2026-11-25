# 在 Linux 上交叉编译 Windows x64 安装包用的环境。微软的库由 cargo-xwin 下载，使用即表示接受它的许可
FROM debian:13
ARG RUST=stable
ARG TAURI_CLI
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends \
    ca-certificates curl build-essential pkg-config file rsync cmake ninja-build nasm clang clang-tools lld llvm nsis xz-utils \
 && rm -rf /var/lib/apt/lists/*
# 打包工具在 Linux 上启动时要找托盘库，和打出来的包没关系
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends libayatana-appindicator3-dev && rm -rf /var/lib/apt/lists/*
RUN arch=$(dpkg --print-architecture | sed 's/amd64/x64/') \
 && curl -fsSL https://nodejs.org/dist/v22.21.1/node-v22.21.1-linux-${arch}.tar.xz | tar xJ -C /usr/local --strip-components=1 \
 && npm install -g --silent @tauri-apps/cli@${TAURI_CLI}
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal --component clippy --target x86_64-pc-windows-msvc --default-toolchain ${RUST} \
 && cargo install --quiet --locked cargo-xwin
ENV XWIN_ACCEPT_LICENSE=1 XWIN_CACHE_DIR=/cache/xwin
