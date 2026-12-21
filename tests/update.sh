#!/usr/bin/env bash
# `./burrow update` keeps everything a burrow had. With the real Docker, but a tiny image and other
# names: your own burrows are never touched.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=burrow-test-$$
dir=$(mktemp -d)
clean() {
  docker rm -f "$tag-a" "$tag-b" "$tag-c" "$tag-a.old" "$tag-b.old" "$tag-c.old" >/dev/null 2>&1 || true
  docker volume rm "$tag-a" "$tag-b" "$tag-c" >/dev/null 2>&1 || true
  docker rmi "$tag" >/dev/null 2>&1 || true
  rm -r "$dir"
}
trap clean EXIT
fail() { echo "FAIL: $1" >&2; exit 1; }
is() { [[ "$2" == "$3" ]] || fail "$1: \"$2\" instead of \"$3\""; }

# The same script, under other names.
sed -e "s/pokko-burrow/$tag/g" -e "s/pokko\.burrow/$tag.burrow/g" burrow >"$dir/burrow"
chmod +x "$dir/burrow"
printf 'FROM alpine\nENTRYPOINT ["sleep"]\nSTOPSIGNAL SIGKILL\nCMD ["600"]\n' >"$dir/Dockerfile"
docker build -q -t "$tag" "$dir" >/dev/null

token=$(printf 'ab%.0s' {1..32})
make() { # name, other docker options
  docker run -d --name "$tag-$1" --label "$tag.burrow=$1" --label pokko.mode=ask --label pokko.memory=64m --label pokko.network=bridge \
    -v "$tag-$1:/home/pok" "${@:2}" "$tag" >/dev/null
}
make a --label pokko.made-by=open-pokko -e BURROW_URL=http://pokko:3000 -e "BURROW_TOKEN=$token" # made by Open-Pokko
make b # made by hand
docker stop "$tag-b" >/dev/null
docker exec "$tag-a" sh -c 'echo kept > /home/pok/note'
before=$(docker inspect -f '{{.Id}}' "$tag-a")

output=$("$dir/burrow" update 2>&1) || fail "update: $output"
env_of() { docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$tag-$1"; }
label() { docker inspect -f "{{index .Config.Labels \"$2\"}}" "$tag-$1"; }
[[ "$(docker inspect -f '{{.Id}}' "$tag-a")" != "$before" ]] || fail "a was not replaced"
is "address" "$(env_of a | grep ^BURROW_URL=)" "BURROW_URL=http://pokko:3000"
is "token" "$(env_of a | grep ^BURROW_TOKEN=)" "BURROW_TOKEN=$token"
is "made by" "$(label a pokko.made-by)" open-pokko
is "mode" "$(label a pokko.mode)" ask
is "files" "$(docker exec "$tag-a" cat /home/pok/note)" kept
is "a runs" "$(docker inspect -f '{{.State.Running}}' "$tag-a")" true
is "b sleeps" "$(docker inspect -f '{{.State.Running}}' "$tag-b")" false
is "b has no token" "$(env_of b | grep -c ^BURROW_TOKEN= || true)" 0
is "b was made by hand" "$(label b pokko.made-by)" ""
[[ "$output" != *"$token"* ]] || fail "the token was printed"

# A new version that can't start: the old burrow comes back, and the others are still updated.
docker rm -f "$tag-b" >/dev/null
make c --label pokko.network=no-such-network-$$
old=$(docker inspect -f '{{.Id}}' "$tag-c")
if "$dir/burrow" update >/dev/null 2>&1; then fail "a failed update must say so"; fi
is "c is the old one" "$(docker inspect -f '{{.Id}}' "$tag-c")" "$old"
is "c runs again" "$(docker inspect -f '{{.State.Running}}' "$tag-c")" true
is "a runs" "$(docker inspect -f '{{.State.Running}}' "$tag-a")" true
# The old name is already taken: the burrow must survive that too.
docker rm -f "$tag-c" >/dev/null
docker create --name "$tag-a.old" "$tag" >/dev/null
old=$(docker inspect -f '{{.Id}}' "$tag-a")
if "$dir/burrow" update >/dev/null 2>&1; then fail "a failed update must say so"; fi
is "a is the old one" "$(docker inspect -f '{{.Id}}' "$tag-a")" "$old"
is "a runs again" "$(docker inspect -f '{{.State.Running}}' "$tag-a")" true
docker rm "$tag-a.old" >/dev/null
[[ -z "$(docker ps -aq --filter "name=$tag-.*\.old")" ]] || fail "an old container was left behind"
echo "ok"
