FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 python3-gi gir1.2-gtk-3.0 gir1.2-webkit2-4.1 \
    libgl1-mesa-dri libegl1 xvfb ca-certificates \
 && rm -rf /var/lib/apt/lists/*
USER 1000:1000
WORKDIR /work
