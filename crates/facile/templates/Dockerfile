# A small image with Facile and the application, run by a user that is not
# root. Rythme is installed by its installer, then Facile by Rythme: ready-to-
# use programs, no Rust. (HTTP/3 or MongoDB need Facile built from its source,
# in a `rust:1-bookworm` stage: see the deployment guide.)
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /app app
RUN curl -fsSL https://raw.githubusercontent.com/maxlestage/Rythme/master/install.sh | sh -s -- --dir /usr/local/bin \
    && rythme install facile --dir /usr/local/bin
WORKDIR /app
COPY . .
# Without NUAGE_URL or DATABASE_URL the database is kept in /app/data, on the
# container's disk: mount it as a volume (`-v my-app-data:/app/data`), or set
# NUAGE_URL and NUAGE_TOKEN (a Nuage DB server) or DATABASE_URL. The folder
# is the application's: the only one it may write in.
RUN mkdir -p data && chown app data
USER app
ENV PORT=3000
EXPOSE 3000
CMD ["facile", "serve", "."]
