# The final package as an image for Linux. The context is the directory of the project (or an
# instance alone), the checkout comes as additional context:
#
#   docker build -t my-site -f crates/server/Dockerfile --build-context typo3-rust=. <project>

FROM rust:1-bookworm AS build
WORKDIR /typo3-rust
COPY --from=typo3-rust Cargo.toml Cargo.lock LICENSE.txt ./
COPY --from=typo3-rust .cargo .cargo
COPY --from=typo3-rust crates crates
COPY --from=typo3-rust typo3 typo3
# "--debug" builds faster
ARG PACKAGE_OPTIONS=""
COPY . /project
RUN if [ -f /project/typo3conf/system/extensions.yaml ] || [ -f /project/instance.json ]; then source=--instance; else source=--project; fi; \
    cargo run -p typo3-server -- package $source /project --output /package $PACKAGE_OPTIONS

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends graphicsmagick \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --system typo3
COPY --from=build --chown=typo3 /package /typo3
USER typo3
EXPOSE 8080
# The database and the files of the site
VOLUME /typo3/instance
CMD ["/typo3/typo3-rust", "--listen", "0.0.0.0:8080"]
