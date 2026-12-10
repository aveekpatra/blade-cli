#!/bin/zsh
# Times Blade against the speed targets in docs/spec/07-media.md.
#
#   scripts/bench.zsh <video> [blade binary] [--export]
#
# Runs its own engine in a scratch home, so it touches no real project,
# cache or running engine. The video should be a few minutes or more of
# screen recording. Every number is wall time as an agent sees it: the
# CLI starting, asking the engine, and printing the answer.

set -e
zmodload zsh/datetime

video=${1:?usage: scripts/bench.zsh <video> [blade binary] [--export]}
bin=${2:-$PWD/target/release/blade}
export_too=${3:-}
[[ -f $video ]] || { print "no video at $video"; exit 1 }
[[ -x $bin ]] || { print "no blade binary at $bin"; exit 1 }

work=$(mktemp -d "${TMPDIR:-/tmp}/blade-bench.XXXXXX")
export HOME=$work BLADE_SOCKET=$work/e.sock
b() { "$bin" --as bench "$@" }

# Milliseconds one command takes.
ms() {
  local t0=$EPOCHREALTIME
  "$@" >/dev/null 2>&1 || { print -u2 "failed: $*"; return 1 }
  printf '%.1f\n' $(( (EPOCHREALTIME - t0) * 1000 ))
}

# Median and worst of numbers.
summary() {
  local -a v=(${(on)@})
  printf 'median %7.1f ms   worst %7.1f ms   (%d runs)' $v[$(( (${#v} + 1) / 2 ))] $v[-1] ${#v}
}

row() { printf '%-34s %s\n' "$1" "$2" }

# Times a command n times.
times() {
  local n=$1; shift
  local -a out
  repeat $n { out+=($(ms "$@")) }
  summary $out
}

print "blade  $("$bin" --version 2>/dev/null || "$bin" version 2>/dev/null | head -1)"
print "video  $video"
print

first=$(ms b new bench)
row "first call (starts the engine)" "$(printf '%7.1f ms' $first)"
t_add=$EPOCHREALTIME
b add "$video" >/dev/null
length=$(b timeline | tail -1)

# About 50 clips, like an edited screen recording.
seconds=$(b status | awk '/^length/ {print $2}' | awk -F: '{ print ($1 * 60) + $2 }')
points=()
for i in {1..49}; do points+=($(( seconds * i / 50.0 ))); done
b split $points >/dev/null

# Background reading starts when footage is added. `still` waits for the
# motion pass and `text` for the screen reading.
b still >/dev/null
motion=$(( EPOCHREALTIME - t_add ))
b text 0:00..0:01 >/dev/null
reading=$(( EPOCHREALTIME - t_add ))
row "motion pass, from add" "$(printf '%7.1f s' $motion)"
row "motion and screen text, from add" "$(printf '%7.1f s' $reading)"

# Let filmstrips and other jobs finish, so the rest runs on a quiet engine.
while b jobs 2>/dev/null | grep -q running; do sleep 0.5; done

print
row "status" "$(times 20 b status)"
row "timeline" "$(times 20 b timeline)"
row "delete --dry-run" "$(times 20 b delete 0:30..0:31 --dry-run)"
edit=()
repeat 10 {
  edit+=($(ms b delete 0:30..0:31))
  edit+=($(ms b undo))
}
row "delete or undo (journal fsync)" "$(summary $edit)"
row "still" "$(times 10 b still)"
row "scenes" "$(times 10 b scenes)"
row "text" "$(times 10 b text)"
row "find" "$(times 10 b find the)"

uncached=()
for t in 11.137 23.271 37.413 49.559 61.683 77.821 91.967 103.113 117.251 131.397; do
  uncached+=($(ms b frame $t))
done
row "frame, not cached" "$(summary $uncached)"
cached=()
for t in 11.137 23.271 37.413 49.559 61.683 77.821 91.967 103.113 117.251 131.397; do
  cached+=($(ms b frame $t))
done
row "frame, cached" "$(summary $cached)"
sheets=()
for r in 0:10..0:40 0:50..1:20 1:30..2:00 2:10..2:40 2:50..3:20; do
  sheets+=($(ms b sheet $r))
done
row "sheet, 12 tiles, not cached" "$(summary $sheets)"

if [[ $export_too == --export ]]; then
  out=$work/out.mp4
  t0=$EPOCHREALTIME
  b export $out --range 0:00..4:00 --codec h264 --wait >/dev/null
  took=$(( EPOCHREALTIME - t0 ))
  row "H.264 export, 4:00" "$(printf '%.1f s, %.1fx real time, %d MB' $took $(( 240 / took )) $(( $(stat -f %z $out) / 1000000 )))"
fi

pid=$(lsof -t "$BLADE_SOCKET" 2>/dev/null | head -1)
if [[ -n $pid ]]; then
  row "engine memory" "$(( $(ps -o rss= -p $pid) / 1024 )) MB"
  kill $pid 2>/dev/null || true
fi
rm -rf $work
