#!/usr/bin/env bash
#
# Throws random clicks, keys and actions at Comma, looking for a crash.
#
#     build-aux/random-input.sh [-s seconds] [seed...]
#
# Each seed is a run of its own on a virtual display, 45 seconds long unless told
# otherwise, and four seeds are picked when none are named. A run fails when
# Comma dies or stops answering, or when undoing everything does not give back
# the file it opened. A seed picks the same input every time, but how much of it
# Comma has taken in before the next arrives is up to the machine, so a failure
# may want its seed run more than once.
#
# The working tree is built and installed under target/random-input. The Comma
# you have installed, its settings and its recent files are left alone.
#
# Author: David M. Anderson
# Built with AI assistance (Claude, Anthropic)

set -euo pipefail

script=$(realpath -- "${BASH_SOURCE[0]}")
source_root=$(dirname -- "$(dirname -- "$script")")
workspace=$source_root/target/random-input
installed=$workspace/installed

object=/com/excelano/Comma/window/1

columns=7
rows=30

usage() {
    echo "usage: random-input.sh [-s seconds] [seed...]" >&2
    exit 2
}

# ---------------------------------------------------------------------------
# One run, inside its own display and session bus.

window_action() {
    timeout 10 gdbus call --session --timeout 8 --dest com.excelano.Comma \
        --object-path "$object" --method "org.gtk.Actions.$1" "${@:2}" 2>&1
}

activate() { window_action Activate "$1" "${2:-[]}" '{}'; }
key() { xdotool key "$1"; }

# The button is held for a moment, as a hand does.
click() {
    xdotool mousemove --window "$window" "$1" "$2" mousedown "${3:-1}"
    sleep 0.05
    xdotool mouseup "${3:-1}"
}

heading() { click $((100 + 160 * (RANDOM % 4))) 62 "$@"; }

ctrl_heading() {
    xdotool keydown ctrl
    heading
    xdotool keyup ctrl
}

type_in_cell() {
    key Return
    xdotool type "$((RANDOM % 100))"
    key Return
}

# The cursor's own row or column more often than one named outright, which is
# what the menus do.
somewhere() {
    if ((RANDOM % 4)); then
        echo '[<int32 -1>]'
    else
        echo "[<int32 $((RANDOM % $1))>]"
    fi
}

random_key() {
    local keys=(shift+Right shift+Left shift+Down shift+Up ctrl+a ctrl+Delete
        Escape Home End Down Tab)
    key "${keys[RANDOM % ${#keys[@]}]}"
}

# How often each is picked is how often it is listed.
steps=(
    toggle-column toggle-column toggle-column select-columns-to select-columns-to
    select-row select-to toggle-row select-all
    delete-column delete-column delete-row delete-row
    insert-column insert-column insert-row insert-row
    undo undo undo undo redo redo
    go-to go-to filter-to-value clear-filters commit-order header
    key key key heading heading ctrl-heading ctrl-heading
    cell cell cell-menu scroll type
)

take_step() {
    case $1 in
        toggle-column | select-columns-to)
            activate "$1" "[<uint32 $((RANDOM % (columns + 2)))>]" ;;
        select-row | select-to | toggle-row)
            activate "$1" "[<uint32 $((RANDOM % rows))>]" ;;
        go-to)
            activate go-to "[<(uint32 $((RANDOM % rows)), uint32 $((RANDOM % columns)))>]" ;;
        delete-column) activate delete-column "$(somewhere "$columns")" ;;
        delete-row) activate delete-row "$(somewhere "$rows")" ;;
        insert-column)
            local sides=(before after)
            activate "insert-column-${sides[RANDOM % 2]}" "$(somewhere "$columns")" ;;
        insert-row)
            local sides=(above below)
            activate "insert-row-${sides[RANDOM % 2]}" "$(somewhere "$rows")" ;;
        header)
            local states=(true false)
            window_action SetState header "<${states[RANDOM % 2]}>" '{}' ;;
        key) random_key ;;
        heading) heading ;;
        ctrl-heading) ctrl_heading ;;
        cell) click $((100 + 160 * (RANDOM % 4))) $((90 + RANDOM % 400)) ;;
        cell-menu)
            click $((100 + 160 * (RANDOM % 4))) $((90 + RANDOM % 400)) 3
            key Escape ;;
        scroll) xdotool mousemove --window "$window" 300 300 click 5 click 5 ;;
        type) type_in_cell ;;
        *) activate "$1" ;;
    esac
}

running() {
    local state
    state=$(ps -o stat= -p "$comma" 2>/dev/null) && [[ $state != Z* ]]
}

fail() {
    echo "seed $seed: FAILED after $taken steps: $1"
    echo "    last steps: $(tail -n 8 "$out/steps" | tr '\n' ' ')"
    grep -A1 -m1 -E 'panicked at|^Gtk:ERROR|^Gdk:ERROR|^GLib.*ERROR' "$out/stderr" |
        sed 's/^/    /' || true
    echo "    kept in $out"
    exit 1
}

# Lines short of the last columns, quoted ones, and two kinds of line ending.
write_file() {
    local row line
    echo 'a,b,c,d,e,f,g'
    for ((row = 1; row <= rows; row++)); do
        line="$row,$((RANDOM % 1000)),\"x, $row\",,\"$row\"\"\",f$((RANDOM % 5)),g"
        case $((RANDOM % 5)) in
            0) echo "$row,$((RANDOM % 1000))" ;;
            1) printf '%s\r\n' "$line" ;;
            *) echo "$line" ;;
        esac
    done
}

run_seed() {
    seed=$1 seconds=$2 out=$3
    RANDOM=$seed
    taken=0
    local file=$out/file.csv
    write_file > "$file"
    cp "$file" "$out/original.csv"
    : > "$out/steps"

    "$installed/bin/comma" "$file" 2> "$out/stderr" &
    comma=$!
    trap 'kill "$comma" 2>/dev/null || true' EXIT

    for _ in {1..100}; do
        window=$(xdotool search --onlyvisible --name file.csv 2>/dev/null | tail -n 1) || true
        [ -n "$window" ] && break
        running || fail "Comma did not start"
        sleep 0.1
    done
    [ -n "$window" ] || fail "no window appeared"
    sleep 1
    xdotool windowfocus "$window"

    local step answer until=$((SECONDS + seconds))
    while ((SECONDS < until)); do
        step=${steps[RANDOM % ${#steps[@]}]}
        echo "$step" >> "$out/steps"
        # Answers are not read here: refusing an action that is switched off is
        # an answer too. Whether Comma is still there is asked below.
        take_step "$step" > /dev/null || true
        taken=$((taken + 1))
        running || fail "Comma died"
    done

    window_action Describe undo > /dev/null || {
        running || fail "Comma died"
        fail "Comma stopped answering"
    }

    key Escape
    key Escape
    # As many undos as there were steps would do; the rest is for a step that
    # was more than one change.
    for ((undone = 0; undone < taken * 2; undone++)); do
        answer=$(window_action Describe undo) || fail "Comma died while undoing"
        [[ $answer == '((true'* ]] || break
        activate undo > /dev/null || true
    done

    # Undone to where it began there is nothing to save, so what would be saved
    # is asked for by way of a change that is easy to take off again: a blank
    # first column, which is one comma in front of every line.
    activate insert-column-before '[<int32 0>]' > /dev/null || true
    activate save > /dev/null || true
    sleep 0.5
    running || fail "Comma died while saving"
    sed 's/^/,/' "$out/original.csv" | cmp -s - "$file" ||
        fail "undoing everything did not give back the file"

    echo "seed $seed: $taken steps, $undone undone, file intact"
    # Without the process, the time and the addresses, the same complaint made
    # twice is one line that says so.
    sed -nE '/CRITICAL|WARNING/{s/^\([^)]*\): //; s/ [0-9:.]+: / /; s/0x[0-9a-f]+//; p}' \
        "$out/stderr" | sort | uniq -c
}

# ---------------------------------------------------------------------------
# Building, and starting the runs.

build() {
    local copy=$workspace/source
    rm -rf "$copy" "$workspace/build" "$installed"
    mkdir -p "$copy"

    # A copy, because configuring writes the install prefix into src/config.rs
    # and a working tree needs its own there. Kept in the same place every time
    # so that Cargo knows it again.
    (
        cd "$source_root"
        git ls-files -z --cached --others --exclude-standard |
            while IFS= read -r -d '' name; do
                if [ -e "$name" ]; then printf '%s\0' "$name"; fi
            done |
            tar --null --files-from=- --create
    ) | tar --extract --directory "$copy"

    meson setup "$workspace/build" "$copy" --prefix="$installed" --buildtype=debug
    meson install -C "$workspace/build"
}

# A session bus that starts nothing by itself, so that no portal, keyring or
# file indexer of this desktop is woken up to talk to the Comma under test.
write_bus_config() {
    cat > "$1" <<'CONFIG'
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONFIG
}

start_seed() {
    local out=$1/seed-$2
    mkdir -p "$out/home" "$out/runtime"
    chmod 700 "$out/runtime"
    env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
        HOME="$out/home" XDG_DATA_HOME="$out/home" XDG_CONFIG_HOME="$out/home" \
        XDG_CACHE_HOME="$out/home" XDG_RUNTIME_DIR="$out/runtime" \
        GSETTINGS_SCHEMA_DIR="$installed/share/glib-2.0/schemas" \
        GSETTINGS_BACKEND=memory GDK_BACKEND=x11 GSK_RENDERER=cairo \
        GDK_DEBUG=no-portals GTK_A11Y=none LC_ALL=C.UTF-8 \
        xvfb-run -a -s '-screen 0 1100x800x24' \
        dbus-run-session --config-file="$1/bus.conf" -- \
        "$script" --run-seed "$2" "$seconds" "$out" 2> "$out/harness"
}

if [ "${1:-}" = --run-seed ]; then
    run_seed "${@:2}"
    exit
fi

seconds=45
while getopts s: option; do
    case $option in
        s) seconds=$OPTARG ;;
        *) usage ;;
    esac
done
shift $((OPTIND - 1))
[[ $seconds =~ ^[1-9][0-9]*$ ]] || usage
for seed; do [[ $seed =~ ^[0-9]+$ ]] || usage; done

for tool in xvfb-run xdotool dbus-run-session gdbus; do
    if ! command -v "$tool" > /dev/null; then
        echo "random-input.sh: $tool is missing; apt install xvfb xdotool dbus libglib2.0-bin" >&2
        exit 1
    fi
done

seeds=("$@")
[ $# -gt 0 ] || seeds=($RANDOM $RANDOM $RANDOM $RANDOM)

mkdir -p "$workspace"
if ! build > "$workspace/build.log" 2>&1; then
    tail -n 30 "$workspace/build.log" >&2
    echo "random-input.sh: Comma did not build" >&2
    exit 1
fi

results=$(mktemp -d)
write_bus_config "$results/bus.conf"

echo "${#seeds[@]} runs of $seconds seconds: ${seeds[*]}"
failed=0
running_seeds=()
for seed in "${seeds[@]}"; do
    # No more at once than leaves the machine usable, since a starved Comma
    # looks like one that has stopped answering.
    if ((${#running_seeds[@]} >= ($(nproc) + 1) / 2)); then
        wait "${running_seeds[0]}" || failed=$((failed + 1))
        running_seeds=("${running_seeds[@]:1}")
    fi
    start_seed "$results" "$seed" &
    running_seeds+=($!)
done
for run in "${running_seeds[@]}"; do
    wait "$run" || failed=$((failed + 1))
done

if ((failed)); then
    echo "$failed of ${#seeds[@]} failed; logs in $results"
    exit 1
fi
rm -rf "$results"
