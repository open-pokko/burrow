# The agent
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

# The desktop
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
      xvfb x11-utils x11-xserver-utils openbox tint2 xdotool wmctrl maim tesseract-ocr tesseract-ocr-fra tesseract-ocr-eng imagemagick xterm xdg-utils dbus-x11 \
      chromium thunderbird fonts-dejavu fonts-liberation fonts-noto-color-emoji \
      ca-certificates tzdata curl git jq nano unzip zip file procps python3 python3-pip python3-venv \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --shell /bin/bash --uid 1000 pok

COPY --from=build /src/target/release/pokko-burrow /usr/local/bin/pokko-burrow
COPY docker/entrypoint.sh /usr/local/bin/burrow-desktop
COPY docker/chromium-flags /etc/chromium.d/burrow
COPY docker/chromium-policy.json /etc/chromium/policies/managed/burrow.json
COPY docker/tint2rc /etc/xdg/tint2/tint2rc
COPY docker/menu.xml /etc/xdg/openbox/menu.xml
COPY docker/Xresources /etc/burrow.Xresources
COPY docker/terminal.desktop /usr/share/applications/burrow-terminal.desktop
# Links opened by other programs (Thunderbird's sign-in to Microsoft or Google) go to the burrow's browser.
COPY docker/burrow-browser.desktop /usr/share/applications/burrow-browser.desktop
COPY docker/mimeapps.list /etc/xdg/mimeapps.list
RUN chmod 755 /usr/local/bin/burrow-desktop

USER pok
WORKDIR /home/pok
ENV DISPLAY=:1 LANG=C.UTF-8
CMD ["burrow-desktop"]
