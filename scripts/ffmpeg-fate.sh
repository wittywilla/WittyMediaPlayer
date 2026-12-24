#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Runs FFmpeg's own public test samples (FATE) through a server build of scripts/build-ffmpeg.sh: every file is
# probed and its first seconds converted to what a browser plays (H.264 and AAC in MP4, or WebVTT for text
# subtitles). For the build machine only: the samples are never committed, packaged or published.
#
#   bash scripts/ffmpeg-fate.sh <FFmpeg prefix> <samples folder> <results folder>
#
# The samples come from FFmpeg (rsync -a rsync://fate-suite.ffmpeg.org/fate-suite/ <samples folder>/).
# The results folder gets results.tsv (result, container, codecs, file, first error) and summary.md.
set -euo pipefail
[ $# -eq 3 ] || { echo "usage: ffmpeg-fate.sh <FFmpeg prefix> <samples folder> <results folder>" >&2; exit 64; }
export FF="$(cd "$1" && pwd)/bin" SAMPLES="$(cd "$2" && pwd)"
mkdir -p "$3"
OUT="$(cd "$3" && pwd)"
export OUT
[ -x "$FF/ffmpeg" ] && [ -x "$FF/ffprobe" ] || { echo "no ffmpeg and ffprobe in $FF" >&2; exit 1; }

cat >"$OUT/one.sh" <<'ONE'
#!/usr/bin/env bash
# One sample: probed, then converted. Each gets a time and memory limit, and only local files.
f="$1"; rel="${f#"$SAMPLES"/}"
ulimit -v 4000000 2>/dev/null
limit=(timeout -k 5 60)
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
probe="$("${limit[@]}" "$FF/ffprobe" -v error -protocol_whitelist file,pipe -show_entries stream=codec_type,codec_name:format=format_name -of compact=nk=0 "$f" 2>"$tmp/err")"
container="$(sed -n 's/^format|format_name=//p' <<<"$probe" | head -1)"
codecs="$(sed -n 's/^stream|codec_name=\([^|]*\)|codec_type=.*/\1/p' <<<"$probe" | sort -u | tr '\n' ',' | sed 's/,$//')"
line() { printf '%s\t%s\t%s\t%s\t%s\n' "$1" "${container:--}" "${codecs:--}" "$rel" "$(printf '%s' "$2" | tr '\t\n' '  ' | cut -c1-200)"; }
if ! grep -q '^stream|' <<<"$probe"; then line not-opened "$(head -1 "$tmp/err")"; exit 0; fi
has() { grep -q "codec_type=$1\$" <<<"$probe"; }
run=("${limit[@]}" "$FF/ffmpeg" -nostdin -v error -y -protocol_whitelist file,pipe -i "$f")
if has video || has audio; then
  "${run[@]}" -map '0:v:0?' -map '0:a:0?' -t 5 -vf 'scale=trunc(iw/2)*2:trunc(ih/2)*2,format=yuv420p' \
    -c:v libx264 -preset ultrafast -c:a aac -ac 2 -ar 48000 -f mp4 "$tmp/o.mp4" >"$tmp/err" 2>&1
  status=$?
elif has subtitle; then
  "${run[@]}" -map 0:s:0 -c:s webvtt -f webvtt "$tmp/o.vtt" >"$tmp/err" 2>&1
  status=$?
else
  line no-picture-or-sound ""; exit 0
fi
case $status in
  0) if [ -s "$tmp/o.mp4" ] || [ -s "$tmp/o.vtt" ]; then line ok ""; else line empty "$(head -1 "$tmp/err")"; fi ;;
  124|137) line timeout "" ;;
  *) line failed "$(head -1 "$tmp/err")" ;;
esac
ONE

# The samples folder also holds the expected output of FFmpeg's tests and notes: not media.
find "$SAMPLES" -type f ! -name '*.md5' ! -name '*.txt' ! -name 'README*' ! -name '*.sha1' -print0 \
  | xargs -0 -n 1 -P "${WMP_JOBS:-4}" bash "$OUT/one.sh" >"$OUT/results.tsv"
rm "$OUT/one.sh"
LC_ALL=C sort -t "$(printf '\t')" -k1,1 -k4,4 -o "$OUT/results.tsv" "$OUT/results.tsv"
{
  echo "# FFmpeg's test samples through this build"
  echo
  "$FF/ffmpeg" -hide_banner -version | head -1
  echo
  echo "| Result | Files |"
  echo "|---|---|"
  cut -f1 "$OUT/results.tsv" | sort | uniq -c | sort -rn | awk '{ print "| " $2 " | " $1 " |" }'
  echo
  echo "## Why files failed, by first error"
  echo
  awk -F'\t' '$1 != "ok" { e = $5; gsub(/^\[[^]]*\] */, "", e); gsub(/0x[0-9a-f]+/, "", e); n[$1 ": " e]++ } END { for (k in n) print n[k] "\t" k }' "$OUT/results.tsv" \
    | sort -rn | head -40 | awk -F'\t' '{ print "- " $1 " × " $2 }'
} >"$OUT/summary.md"
cat "$OUT/summary.md"
