# Rust and the project's check tools, for scripts/cargo. Not used to build the published image.
FROM rust:1.101.0-slim-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends curl git \
  && rm -rf /var/lib/apt/lists/* \
  && rustup component add rustfmt clippy
ARG DENY=0.22.3
RUN curl -fsSL -o /tmp/deny.tgz "https://github.com/EmbarkStudios/cargo-deny/releases/download/${DENY}/cargo-deny-${DENY}-x86_64-unknown-linux-musl.tar.gz" \
  && echo "f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c  /tmp/deny.tgz" | sha256sum -c - \
  && tar -xzf /tmp/deny.tgz -C /usr/local/bin --strip-components=1 "cargo-deny-${DENY}-x86_64-unknown-linux-musl/cargo-deny" \
  && rm /tmp/deny.tgz
RUN cargo install sqlx-cli --version 0.9.1 --locked --no-default-features --features postgres,rustls \
  && rm -rf /usr/local/cargo/registry
# Any user of the host can run cargo: its caches are in the project's folder.
ENV CARGO_HOME=/cache/cargo PATH=/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin
