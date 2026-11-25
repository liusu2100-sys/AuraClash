# 在本机跑 Windows 程序的单元测试。过滤平台、服务这些要在真的 Windows 上跑
FROM debian:13
RUN apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends wine64 wine && rm -rf /var/lib/apt/lists/*
ENV WINEDEBUG=-all WINEPREFIX=/wine
