# The server of God's Eye Atlas with its web application.
# Build from the root of the repository: docker build -f deploy/Dockerfile -t gods-eye-atlas .

FROM node:22-slim@sha256:c88745c2d38bc82ba20d2bdfdb18423b1d2b8968dbcfc6dbae140044ed14b31e AS web
WORKDIR /src
RUN npm install --global pnpm@10.28.0
COPY pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/web/package.json apps/web/
COPY tests/package.json tests/
RUN pnpm install --frozen-lockfile --filter atlas-web
COPY apps/web apps/web
RUN pnpm --filter atlas-web build

FROM rust:1.97.0-slim-trixie@sha256:686a437ead83701e8f871e66e838c3ec55f46b5fc235b025756396ac823bdc51 AS programs
# Writes the list of crates into the programs, so that scanners of images can see them.
RUN cargo install --locked --version 0.7.8 cargo-auditable
WORKDIR /src
COPY Cargo.toml Cargo.lock LICENSE ./
COPY crates crates
COPY connectors connectors
COPY examples examples
COPY data data
COPY tests/lab tests/lab
COPY apps/atlas apps/atlas
COPY apps/mcp apps/mcp
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo auditable build --release --locked -p atlas -p atlas-mcp \
    && mkdir -p /out/data \
    && cp target/release/atlas target/release/atlas-mcp LICENSE /out/

# Has a C library, certificates and time zones, but no shell and no package manager.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
COPY --from=programs /out/atlas /out/atlas-mcp /out/LICENSE /app/
COPY --from=web /src/apps/web/dist /app/web
# A new volume takes over the owner of this folder.
COPY --from=programs --chown=65532:65532 /out/data /data
ENV ATLAS_DATA_DIR=/data ATLAS_ADDR=0.0.0.0:8787
VOLUME /data
EXPOSE 8787
USER 65532:65532
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s CMD ["/app/atlas", "health"]
ENTRYPOINT ["/app/atlas"]
CMD ["serve"]
