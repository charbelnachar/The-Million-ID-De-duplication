FROM rust:alpine AS builder

RUN apk add --no-cache musl-dev

WORKDIR /app

COPY Cargo.toml .
RUN mkdir src && echo 'fn main(){}' > src/main.rs
RUN cargo build --release --target x86_64-unknown-linux-musl || true

COPY src ./src
RUN touch src/main.rs && \
    cargo build --release --target x86_64-unknown-linux-musl

FROM alpine:latest AS runtime

COPY --from=builder \
    /app/target/x86_64-unknown-linux-musl/release/million-id \
    /usr/local/bin/million-id

ENTRYPOINT ["million-id"]
