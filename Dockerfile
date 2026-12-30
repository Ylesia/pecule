# The published image: one program, no shell, no root.
FROM rust:1.101.0-slim-bookworm AS build
WORKDIR /src
# The crates first, alone: they are compiled again only when Cargo.lock changes.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
  && cargo build --release --locked \
  && cargo clean --release -p pecule && rm -r src
COPY . .
RUN SQLX_OFFLINE=true cargo build --release --locked

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/pecule /usr/local/bin/pecule
USER nonroot
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=6s --start-period=20s --retries=3 CMD ["/usr/local/bin/pecule", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/pecule"]
CMD ["serve"]
