#!/bin/zsh
# install-next: Pointman as an app on this Mac from a release build, and the copy that's running swapped for it.
#
#   macos-next/scripts/install-next.sh [--build] [--bin <path>] [--rev <commit>] [--app <path>]
#                                      [--sign devid|adhoc] [--writes all|<thread id>|keep] [--go | --rollback]
#
# Without --go it only stages: the bundle is made in <app's folder>/.staging, signed and checked, and it says what --go
# would do. Nothing that's running is touched.
#   --build      cargo build --release -p pointman-next first (through ~/vel29/vel63-build.sh where there is one)
#   --bin        the release binary (default: $CARGO_TARGET_DIR, else ~/vel29/target, /release/pointman-next)
#   --rev        the commit it was built from, kept as CFBundleVersion (default: this checkout's HEAD)
#   --app        where the app lives (default: ~/vel29/r44/Pointman.app). A `Pointman Next.app` beside it, the name before
#                MB-1224, is the installed app until --go: it's quit and kept in .prev as Pointman.app, never left there
#   --sign       devid: the Developer ID Application identity ($POINTMAN_SIGN_IDENTITY, else this Mac's first one).
#                A Developer ID signature's designated requirement is the same for every build (identifier + team),
#                so the Keychain's "Always Allow" holds across builds: one prompt after the first such install, then
#                none. adhoc: each build is a new app to the Keychain, which asks again. Default: what the installed
#                app has.
#   --writes     settings.toml's [board] writes after the swap: all, one thread's id, or keep (default). Its copy
#                before is kept beside it as settings.toml.<UTC time>.
#   --go         quits the running copy (SIGTERM, waited for; it's left alone if it doesn't quit in 20 s), keeps the
#                old app as <app's folder>/.prev, moves the new one in, and opens it behind your windows
#   --rollback   the same, with .prev's app back in place (the one it replaces becomes .prev)
#
# Every run is logged to <app's folder>/install-next.log. Exits 1 when a step fails, 2 on a bad argument.
set -uo pipefail

here=${0:A:h}
next=${here:h}
target=${CARGO_TARGET_DIR:-$HOME/vel29/target}
bin=$target/release/pointman-next
rev=""
app="$HOME/vel29/r44/Pointman.app"
sign=""
writes=keep
mode=stage
build=0
bundle_id=${NEXT_BUNDLE_ID:-ai.aurelio.pointman.next}   # (another id only for a test of this script: then it's
extra=""                                                  #  a background-only app, with no Dock icon)
# the board's links, pointman:// and the older schemes, open in it (VEL-94): the real app's only, never a test copy's
schemes="<key>CFBundleURLTypes</key><array><dict><key>CFBundleURLName</key><string>$bundle_id</string>"
schemes+="<key>CFBundleURLSchemes</key><array><string>pointman</string><string>messageboard</string><string>dailies</string></array></dict></array>"
[[ $bundle_id == ai.aurelio.pointman.next ]] || { extra="<key>LSBackgroundOnly</key><true/>"; schemes=""; }
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
settings=${POINTMAN_NEXT_SETTINGS:-"$HOME/Library/Application Support/Pointman Next/settings.toml"}

while (( $# )); do
  case $1 in
    --build) build=1 ;;
    --bin) bin=$2; shift ;;
    --rev) rev=$2; shift ;;
    --app) app=${2:A}; shift ;;
    --sign) sign=$2; shift ;;
    --writes) writes=$2; shift ;;
    --go) mode=go ;;
    --rollback) mode=rollback ;;
    -h|--help) sed -n '2,25p' $0 | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) print -u2 "install-next: what's $1? (--help)"; exit 2 ;;
  esac
  shift
done
[[ $sign == (|devid|adhoc) ]] || { print -u2 "install-next: --sign is devid or adhoc"; exit 2 }
[[ $writes == (keep|all|ch_<->) ]] || { print -u2 "install-next: --writes is all, keep or a channel id (ch_…)"; exit 2 }
[[ $app == *.app ]] || { print -u2 "install-next: --app must end in .app"; exit 2 }

dir=${app:h}
name=${app:t}
staged="$dir/.staging/$name"
prev="$dir/.prev/$name"
exe=pointman-next
id_of() { defaults read "$1/Contents/Info" CFBundleIdentifier 2>/dev/null; }
# the app under the name it had before MB-1224, when that's what is installed here (`now`: the installed app)
old="$dir/Pointman Next.app"
[[ $name == Pointman.app && "$(id_of "$old")" == $bundle_id ]] || old=""
now=$app
[[ -n $old && ! -d $app ]] && now=$old
mkdir -p "$dir"
log="$dir/install-next.log"
say() { print -r -- "install-next: $*"; print -r -- "$(date -u +%FT%TZ) $*" >> "$log"; }
die() { say "STOPPED: $*"; exit 1 }
# (the Swift app was a Pointman.app too)
[[ ! -d $app || "$(id_of "$app")" == $bundle_id ]] || die "$app is another app ($(id_of "$app")): nothing touched"

# the pids of copies running from this app (never another build's pointman-next, such as a test's)
running() {
  local p cmd
  for p in $(pgrep -x $exe); do
    cmd=$(ps -o command= -p $p 2>/dev/null)
    [[ $cmd == "$app/Contents/MacOS/$exe"* || ( -n $old && $cmd == "$old/Contents/MacOS/$exe"* ) ]] && print $p
  done
}

# Quit what runs from $app: SIGTERM, then up to 20 s for it to go
quit_running() {
  local pids=($(running)) i
  (( ${#pids} )) || { say "nothing running from $now"; return 0 }
  say "asking pid ${pids[*]} to quit"
  kill -TERM $pids 2>/dev/null
  for i in {1..40}; do
    pids=($(running)); (( ${#pids} )) || { say "quit"; return 0 }
    sleep 0.5
  done
  die "pid ${pids[*]} still runs after 20 s: nothing swapped (quit it from its menu, then run this again)"
}

open_app() {
  open -g "$app" --args -ApplePersistenceIgnoreState YES || die "open refused $app"
  local i pid=""
  for i in {1..40}; do pid=$(running | head -1); [[ -n $pid ]] && break; sleep 0.5; done
  [[ -n $pid ]] || die "$app didn't start in 20 s"
  sleep 5
  kill -0 $pid 2>/dev/null || die "pid $pid started, then quit within 5 s (Console.app has why)"
  say "running: pid $pid, $(defaults read "$app/Contents/Info" CFBundleVersion), $(signer "$app")"
}

signer() {
  local d; d=$(codesign -dvv "$1" 2>&1)
  if [[ $d == *"Authority=Developer ID Application:"* ]]; then
    print -r -- "signed: ${${d#*Authority=}%%$'\n'*}"
  elif [[ $d == *"Signature=adhoc"* ]]; then
    print "signed ad hoc"
  else
    print "not signed"
  fi
}

set_writes() {
  [[ $writes == keep ]] && return 0
  [[ -f $settings ]] || die "no settings file at $settings"
  local keep="$settings.$(date -u +%Y%m%dT%H%M%SZ)"
  cp -p "$settings" "$keep" || die "couldn't copy $settings"
  # the [board] table's writes line, replaced (or added under [board])
  awk -v w="$writes" '
    /^\[/ { if (inboard && !done) { print "writes = \"" w "\""; done = 1 } inboard = ($0 == "[board]") }
    inboard && /^[ \t]*writes[ \t]*=/ { if (!done) print "writes = \"" w "\""; done = 1; next }
    { print }
    END { if (inboard && !done) print "writes = \"" w "\"" }
  ' "$keep" > "$settings.new" && mv "$settings.new" "$settings" || die "couldn't write $settings"
  grep -q '^\[board\]' "$settings" || die "$settings has no [board] table: nothing to set (its copy: $keep)"
  say "settings: [board] writes = \"$writes\" (before: $keep)"
}

swap_in() {   # $1 the app to put in place
  rm -rf "$dir/.prev.old"
  [[ -d $dir/.prev ]] && mv "$dir/.prev" "$dir/.prev.old"
  mkdir -p "$dir/.prev"
  if [[ -d $now ]]; then mv "$now" "$prev" || die "couldn't move $now aside"; fi
  mv "$1" "$app" || { [[ -d $prev ]] && mv "$prev" "$now"; die "couldn't move the new app in (the old one is back)" }
  rm -rf "$dir/.prev.old"
  # Launch Services knows one app for the id: this one (a notification's click opens it, not the copy in .prev); the
  # touch has the Dock and Finder read its icon again, not the one they cached for the app before
  touch "$app"
  if [[ -n $old ]]; then $lsregister -u "$old" 2>/dev/null; rm -rf "$old"; fi
  $lsregister -u "$prev" 2>/dev/null; $lsregister -f "$app" 2>/dev/null
}

say "---- $mode, $(whoami)@$(hostname -s)"

if [[ $mode == rollback ]]; then
  [[ -d $prev ]] || die "no earlier app at $prev"
  say "rolling back to $(defaults read "$prev/Contents/Info" CFBundleVersion 2>/dev/null) ($(signer "$prev"))"
  quit_running
  mkdir -p "$dir/.staging"; rm -rf "$staged"; mv "$prev" "$staged" || die "couldn't take $prev"
  swap_in "$staged"
  set_writes
  open_app
  exit 0
fi

# ---- the binary
if (( build )); then
  cd "$next" || die "no $next"
  if [[ -x $HOME/vel29/vel63-build.sh ]]; then
    $HOME/vel29/vel63-build.sh build --release -p pointman-next || die "the release build failed"
  else
    CARGO_TARGET_DIR=$target cargo build --release -p pointman-next || die "the release build failed"
  fi
  bin=$target/release/pointman-next
fi
[[ -x $bin ]] || die "no release binary at $bin (--build makes one)"
if [[ -z $rev ]]; then
  rev=$(git -C "$next" rev-parse --short=8 HEAD 2>/dev/null) || die "no --rev, and $next isn't a checkout"
  [[ -z "$(git -C "$next" status --porcelain --untracked-files=no 2>/dev/null)" ]] || rev="$rev+"
fi
# a binary with GPUI's test dispatcher in it isn't the app (a test build)
(( $(nm "$bin" 2>/dev/null | grep -c TestDispatcher) == 0 )) || die "$bin is a test build (it has TestDispatcher)"
[[ "$(lipo -archs "$bin" 2>/dev/null)" == *"$(uname -m)"* ]] || die "$bin isn't built for $(uname -m)"
say "binary $bin ($(( $(stat -f %z "$bin") / 1048576 )) MB, $(date -u -r $(stat -f %m "$bin") +%FT%TZ)), rev $rev"

# ---- the identity
if [[ -z $sign ]]; then
  if [[ -d $now && "$(signer "$now")" == signed:* ]]; then sign=devid; else sign=adhoc; fi
  say "signing as the installed app is: $sign"
fi
if [[ $sign == devid ]]; then
  identity=${POINTMAN_SIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)}
  [[ $identity == "Developer ID Application:"* ]] || die "no Developer ID Application identity on this Mac (security find-identity -v -p codesigning)"
else
  identity=-
fi

# ---- the bundle, staged beside the app
rm -rf "$staged"; mkdir -p "$staged/Contents/MacOS"
cp "$bin" "$staged/Contents/MacOS/$exe" || die "couldn't copy $bin"
# the Dock's icon (VEL-99): app/resources/PointmanNext.icns, sealed by the signature below
mkdir -p "$staged/Contents/Resources"
cp "$next/app/resources/PointmanNext.icns" "$staged/Contents/Resources/PointmanNext.icns" || die "no icon at $next/app/resources/PointmanNext.icns"
cat > "$staged/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Pointman</string>
<key>CFBundleDisplayName</key><string>Pointman</string>
<key>CFBundleIdentifier</key><string>$bundle_id</string>
<key>CFBundleExecutable</key><string>$exe</string>
<key>CFBundleIconFile</key><string>PointmanNext</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.54</string>
<key>CFBundleVersion</key><string>$rev</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Pointman uses the microphone in voice calls with your agents, and for agents and terminals on this Mac that use one.</string>
<key>NSCameraUsageDescription</key><string>Pointman uses the camera when you share it in a call, and for agents and terminals on this Mac that use one.</string>
$schemes
$extra
</dict></plist>
PL
# (no hardened runtime: it's for notarising a download, and this app isn't one)
codesign --force --timestamp=none --sign "$identity" "$staged" >> "$log" 2>&1 || die "codesign refused (as $identity): $log"
codesign --verify --strict "$staged" >> "$log" 2>&1 || die "the signature doesn't verify: $log"
req=$(codesign -d -r- "$staged" 2>&1 | sed -n 's/^#* *designated => //p')
say "staged $staged, $(signer "$staged")"
say "designated requirement: $req"

if [[ $mode == stage ]]; then
  pids=($(running))
  say "staged only. --go would: quit pid ${pids[*]:-(none running)}, keep $(defaults read "$now/Contents/Info" CFBundleVersion 2>/dev/null || print none) as $prev, move $rev in, set writes: $writes, open it behind your windows"
  exit 0
fi

# ---- --go
quit_running
swap_in "$staged"
set_writes
open_app
[[ $sign == devid && "$(signer "$prev" 2>/dev/null)" != signed:* ]] \
  && say "first Developer ID build: the Keychain asks once for the board's sign-in; Always Allow, and later builds won't ask"
exit 0
