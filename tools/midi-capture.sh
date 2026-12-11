#!/usr/bin/env bash
# Shows what a MIDI controller's buttons, knobs and pads send, so Fader can
# be taught to answer to them. Fader can run at the same time.
#
#   tools/midi-capture.sh              list the MIDI ports
#   tools/midi-capture.sh FLkey        capture every port of the FLkey for 30 s
#   tools/midi-capture.sh FLkey 60     ... for 60 s
#
# Each line shows the port, the kind of message, the MIDI channel (counted
# from 0, so channel 1 is shown as 0) and its numbers, e.g.
#   28:1   Control change   0, controller 104, value 127
# Needs aseqdump (sudo apt install alsa-utils).
set -euo pipefail

if ! command -v aseqdump >/dev/null; then
    echo "aseqdump not found: sudo apt install alsa-utils" >&2
    exit 1
fi

if [[ $# -eq 0 ]]; then
    aseqdump -l
    exit 0
fi

name="$1"
seconds="${2:-30}"
if ! [[ "$seconds" =~ ^[0-9]+$ ]] || (( seconds < 1 )); then
    echo "Seconds must be a whole number, e.g. 30" >&2
    exit 1
fi

# Every port whose client name matches, as client:port.
ports="$(aseqdump -l | awk -v name="$name" 'NR > 1 && index(tolower($0), tolower(name)) { print $1 }' | paste -sd, -)"
if [[ -z "$ports" ]]; then
    echo "No MIDI port matches \"$name\". These are connected:" >&2
    aseqdump -l >&2
    exit 1
fi

echo "Listening to $ports for $seconds s. Press the controls now." >&2
# Clock and active-sensing messages arrive constantly and say nothing.
timeout "$seconds" aseqdump -p "$ports" | grep -v -i -E "clock|active sensing" || true
