#!/bin/sh
# Starts the virtual screen, a small desktop, then the agent.
set -e
rm -f /tmp/.X1-lock /tmp/.X11-unix/X1
# Left over if the container stopped while the browser was open.
rm -f "$HOME"/.config/chromium/Singleton* "$HOME"/.config/pokko-burrow/browser/Singleton*
# A new container is a new "computer" for Chromium: an old lock would make it refuse to start.

Xvfb :1 -screen 0 1280x800x24 -nolisten tcp -noreset >/tmp/xvfb.log 2>&1 &
for _ in $(seq 100); do
  xdpyinfo >/dev/null 2>&1 && break
  sleep 0.1
done

eval "$(dbus-launch --sh-syntax)"
xsetroot -solid '#26332A'
xrdb -merge /etc/burrow.Xresources
openbox >/tmp/openbox.log 2>&1 &
tint2 -c /etc/xdg/tint2/tint2rc >/tmp/tint2.log 2>&1 &

exec pokko-burrow run
