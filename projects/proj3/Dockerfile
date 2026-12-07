FROM rust:1-bookworm AS build
WORKDIR /build
COPY src/ .
RUN cargo build --release

FROM debian:bookworm-slim
COPY --from=build /build/target/release/isbd /usr/local/bin/isbd
ENV DB_DIR=/var/lib/isbd PORT=8080
VOLUME /var/lib/isbd
EXPOSE 8080
CMD ["isbd"]
