#!/bin/bash
# Uses the real application on Linux, on a virtual screen, and checks what it does to the screen and to the files.
# Needs xvfb, openbox, xdotool and imagemagick. Usage: bench/linux.sh [executable] [folder of the screenshots]
exe=$(realpath "${1:-target/release/stick-it}")
out=$(mkdir -p "${2:-bench-out}" && realpath "${2:-bench-out}")
demo=$(realpath "$(dirname "$0")/demo")
work=$(mktemp -d)
failures=0

check() { # description, command…
    local description=$1
    shift
    if "$@"; then echo "ok    $description"; else
        echo "FAIL  $description"
        failures=$((failures + 1))
    fi
}
shot() { import -window root "$out/linux-$1.png"; }
click() { xdotool mousemove "$1" "$2" sleep 0.1 click "${3:-1}" sleep 0.4; }
type_text() { xdotool type --delay 15 "$1"; }
start() { "$exe" "$@" 2>"$work/log" & pid=$! && sleep 2.5; }
stop() { kill "-$1" $pid && wait $pid 2>/dev/null; }
is_open() { [ "$(xdotool search --onlyvisible --name '^Stick-It$' 2>/dev/null | sort -u | wc -l)" -eq "$1" ]; }
cpu() { awk '{ print $14 + $15 }' /proc/$pid/stat; }

display=:$((90 + RANDOM % 900))
Xvfb $display -screen 0 1400x950x24 2>/dev/null &
screen=$!
sleep 1
export DISPLAY=$display
openbox 2>/dev/null &
manager=$!
trap 'kill $pid $manager $screen 2>/dev/null; rm -rf "$work"' EXIT
sleep 1

mkdir -p "$work"/{state,runtime,config}
chmod 700 "$work/runtime"
cp -r "$demo" "$work/notes"
echo "not a note" >"$work/notes/other.txt"
export STICKIT_DIR=$work/notes STICKIT_STATE_DIR=$work/state XDG_RUNTIME_DIR=$work/runtime XDG_CONFIG_HOME=$work/config

# Takes the place of the PDF reader.
mkdir "$work/bin"
printf '#!/bin/bash\ncp "$1" "%s/printed.pdf"\n' "$out" >"$work/bin/xdg-open"
chmod +x "$work/bin/xdg-open"
export PATH=$work/bin:$PATH
rm -f "$out/printed.pdf"

start
shot 1-start
check "the four notes are shown" is_open 4
places=$(for id in $(xdotool search --onlyvisible --name '^Stick-It$'); do xdotool getwindowgeometry --shell "$id"; done | sed -n 's/^[XY]=//p' | paste -d, - - | sort)
check "at their places" [ "$(xargs <<<"$places")" = "40,40 400,400 400,80 740,120" ]
sleep 8 # the caret of the active note stops blinking
before=$(cpu)
sleep 3
check "nothing runs at rest" [ "$(cpu)" -eq "$before" ]

# "Night" is at (740, 120), 280 by 240.
click 850 300
type_text " saved at the end of the session"
stop TERM
check "a stopped session keeps what was just typed" grep -q "saved at the end of the session" "$work/notes/c.md"

start
click 850 300
type_text " saved after a pause"
sleep 1.5
stop KILL
check "a killed process loses nothing older than a second" grep -q "saved after a pause" "$work/notes/c.md"

start
check "a killed process leaves nothing that prevents the next start" is_open 4
layouts=$(sort "$work"/state/*/layouts.txt)

click 550 180
xdotool key ctrl+p sleep 2
check "Ctrl+P makes a PDF and opens it" grep -q "%%EOF" "$out/printed.pdf"
check "in the local data" [ "$(ls "$work/state/print")" = "Stick-It - Ideas.pdf" ]

# A right click low on "Emojis" (400, 400): the whole menu does not fit below.
click 550 650 3
sleep 0.5
eval "$(xdotool getactivewindow getwindowgeometry --shell)"
shot 2-menu-low
check "the menu stays on the screen" [ $((Y + HEIGHT)) -le 950 -a "$HEIGHT" -gt 400 ]
xdotool key Escape sleep 0.4

# The ⋯ button, then the last item of the menu.
click 972 138
shot 2-menu
eval "$(xdotool getactivewindow getwindowgeometry --shell)"
click $((X + 80)) $((Y + HEIGHT - 24))
sleep 0.5
shot 3-trashed
check "a deleted note goes to the trash" [ -f "$work/notes/.trash/c.md" ]
click 960 240
sleep 0.5
check "\"Undo\" brings it back" [ -f "$work/notes/c.md" ]
check "the trash is empty again" [ -z "$(ls "$work/notes/.trash")" ]

# The folded corner of "Night".
xdotool mousemove 1008 348 sleep 0.4 mousedown 1 sleep 0.1 mousemove 1040 380 sleep 0.1 mousemove 1048 388 sleep 0.1 mouseup 1 sleep 1.2
check "the folded corner resizes the note" grep -q "^@740,120 3[12][0-9].*c$" "$work"/state/*/layouts.txt
check "the other notes did not move" [ "$(grep -v 'c$' <<<"$layouts")" = "$(sort "$work"/state/*/layouts.txt | grep -v 'c$')" ]

# Another program changes a note, and adds one.
echo "Added by another program" >>"$work/notes/b.md"
echo "A new file" >"$work/notes/new.md"
sleep 3
shot 4-changes
check "a file added by another program becomes a note" is_open 5
click 550 180
type_text "x"
sleep 1.5
check "its change is not overwritten" grep -q "Added by another program" "$work/notes/b.md"

timeout 5 "$exe"
check "a second start ends at once" [ $? -eq 0 ]
sleep 1
shot 5-list
check "and shows the list" is_open 6

# The drive is unplugged, then plugged again.
mv "$work/notes" "$work/away"
click 550 180
type_text "y"
sleep 2
check "a folder that disappears closes no note" is_open 6
mv "$work/away" "$work/notes"
sleep 6
check "what was typed meanwhile is saved when it is back" [ "$(grep -c 'xy\|yx' "$work/notes/b.md")" -eq 1 ]

# The ✕ button of "Ideas".
click 550 180
click 683 98
check "✕ hides a note" is_open 5
timeout 5 "$exe"
sleep 1
check "which stays hidden when Stick-It starts again" is_open 5
check "and is kept" [ -f "$work/notes/b.md" ]
stop TERM

mv "$work/notes" "$work/away"
start
shot 6-folder-missing
check "a missing folder is announced" is_open 1
check "and no empty one takes its place" [ ! -e "$work/notes" ]
mv "$work/away" "$work/notes"
stop TERM

mkdir "$work/new"
export STICKIT_DIR=$work/new/notes STICKIT_STATE_DIR=$work/new/state
start
shot 7-welcome
check "the very first start writes one welcome note" [ "$(ls "$work/new/notes" | wc -l)" -eq 1 ]
stop TERM

check "other files are untouched" [ "$(cat "$work/notes/other.txt")" = "not a note" ]
check "nothing unexpected is written" [ -z "$(find "$work/notes" -type f ! -name '*.md' ! -name other.txt)" ]
exit $((failures > 0))
