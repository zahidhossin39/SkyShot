#!/bin/sh
# Install (or update) Sky Shot on macOS or Linux:
#
#   curl -fsSL https://raw.githubusercontent.com/zahidhossin39/SkyShot/main/install.sh | sh
#
# macOS: the universal app into /Applications.
# Linux: .deb on Debian/Ubuntu/Mint/Pop, .rpm on Fedora/RHEL/openSUSE, otherwise the
# self-updating AppImage in ~/.local/bin (Arch, immutable distros, everything else).
# Set SKYSHOT_FORMAT=appimage|deb|rpm to choose yourself. On Linux the package and command are
# `skyshot`. Sky Shot used to be called Shutter; an old copy is replaced.
set -eu

REPO="zahidhossin39/SkyShot"
say() { printf '%s\n' "$*"; }
fail() { say "Sky Shot install: $*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
as_root() {
  if [ "$(id -u)" = 0 ]; then
    "$@"
  elif have sudo; then
    sudo "$@"
  elif have doas; then
    doas "$@"
  elif have su; then
    cmd=""
    for arg in "$@"; do
      esc=$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")
      cmd="$cmd '$esc'"
    done
    su -c "${cmd# }"
  else
    fail "need root privileges (sudo, doas, or su not found)"
  fi
}

os_release_file() {
  if [ -r /etc/os-release ]; then
    printf '%s\n' /etc/os-release
  elif [ -r /usr/lib/os-release ]; then
    printf '%s\n' /usr/lib/os-release
  fi
}

glibc_ok() {
  ver=""
  if have getconf; then
    ver=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '/^glibc / { print $2 }') || ver=""
  fi
  if [ -z "$ver" ] && have ldd; then
    ldd_out=$(LC_ALL=C ldd --version 2>&1 | head -n 1) || true
    case "$ldd_out" in
      *musl*) fail "Sky Shot Linux builds require glibc 2.35+ (detected musl libc)" ;;
      *GLIBC*|*"GNU libc"*|*glibc*)
        ver=$(printf '%s\n' "$ldd_out" | grep -oE '[0-9]+\.[0-9]+' | tail -n 1) || ver="" ;;
    esac
  fi
  [ -n "$ver" ] || return 0
  maj=${ver%%.*}
  min=${ver#*.}
  min=${min%%.*}
  case "$maj$min" in
    ''|*[!0-9]*) return 0 ;;
  esac
  if [ "$maj" -lt 2 ] || { [ "$maj" -eq 2 ] && [ "$min" -lt 35 ]; }; then
    fail "Sky Shot requires glibc 2.35 or newer (found $ver). Try building from source or upgrading your distro."
  fi
}

is_immutable_root() {
  [ -e /run/ostree-booted ] && return 0
  have transactional-update && return 0
  osrel=$(os_release_file)
  if [ -n "$osrel" ] &&
     grep -qiE '^VARIANT_ID=["'\'']?(silverblue|kinoite|sericea|onyx|sway-atomic|budgie-atomic|cosmic-atomic|aurora|bluefin|bazzite)(["'\'']|$)' "$osrel"; then
    return 0
  fi
  if [ -r /proc/mounts ]; then
    awk '
      $2 == "/usr" { usr_opts = $4 }
      $2 == "/" { root_opts = $4 }
      END {
        opts = (usr_opts != "" ? usr_opts : root_opts)
        n = split(opts, a, ",")
        for (i = 1; i <= n; i++) if (a[i] == "ro") exit 0
        exit 1
      }
    ' /proc/mounts && return 0
  fi
  return 1
}

has_fuse2() {
  if PATH="${PATH:-}:/sbin:/usr/sbin" ldconfig -p 2>/dev/null | grep -q 'libfuse\.so\.2'; then
    return 0
  fi
  for lib in /lib/libfuse.so.2* /lib64/libfuse.so.2* /lib/*-linux-gnu/libfuse.so.2* \
             /usr/lib/libfuse.so.2* /usr/lib64/libfuse.so.2* /usr/lib/*-linux-gnu/libfuse.so.2*; do
    [ -e "$lib" ] && return 0
  done
  return 1
}

have curl || fail "curl is needed"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

# Download links of the newest release, from the updater's latest.json: a plain download
# (the GitHub API allows only 60 requests an hour per network). No jq needed.
assets=$(curl -fsSL "https://github.com/$REPO/releases/latest/download/latest.json" |
  grep -o '"url": *"[^"]*"' | sed 's/.*"\(https[^"]*\)"$/\1/' | sort -u) ||
  fail "couldn't reach GitHub"
pick() { printf '%s\n' "$assets" | grep -E "$1" | head -n 1; }
fetch() { # url file
  [ -n "$1" ] || fail "this release has no build for your system yet"
  say "Downloading $(basename "$1")"
  curl -fL --progress-bar -o "$2" "$1"
}

install_mac() {
  # The universal .app (both chips), the same archive the in-app updater uses.
  fetch "$(pick 'universal\.app\.tar\.gz$')" "$tmp/app.tar.gz"
  tar -xzf "$tmp/app.tar.gz" -C "$tmp"
  [ -d "$tmp/Sky Shot.app" ] || fail "unexpected download contents"
  app="/Applications/Sky Shot.app"
  osascript -e 'quit app "Sky Shot"' -e 'quit app "Shutter"' >/dev/null 2>&1 || true
  if [ -w /Applications ]; then rm -rf "$app" /Applications/Shutter.app && mv "$tmp/Sky Shot.app" /Applications/
  else as_root rm -rf "$app" /Applications/Shutter.app && as_root mv "$tmp/Sky Shot.app" /Applications/; fi
  # Downloaded by curl, so there's no quarantine flag; clear it anyway in case.
  xattr -dr com.apple.quarantine "$app" 2>/dev/null || true
  say "Installed $app"
  say "First capture: macOS asks for Screen Recording permission (System Settings >"
  say "Privacy & Security). Turn Sky Shot on there, then reopen it."
  open "$app"
}

install_appimage() {
  bin="$HOME/.local/bin"
  apps="$HOME/.local/share/applications"
  icons="$HOME/.local/share/icons/hicolor/128x128/apps"
  mkdir -p "$bin" "$apps" "$icons"
  fetch "$(pick '\.AppImage$')" "$tmp/SkyShot.AppImage"
  chmod +x "$tmp/SkyShot.AppImage"
  mv -f "$tmp/SkyShot.AppImage" "$bin/SkyShot.AppImage"
  # Remove old package/symlink names before creating either symlink or wrapper script.
  rm -f "$bin/skyshot" "$bin/Shutter.AppImage" "$bin/shutter-app" "$bin/sky-shot" \
    "$apps/shutter.desktop" "$apps/sky-shot.desktop"
  if curl -fsSL "https://raw.githubusercontent.com/$REPO/main/src-tauri/icons/128x128.png" -o "$icons/skyshot.png" 2>/dev/null; then
    :
  elif (cd "$tmp" && "$bin/SkyShot.AppImage" --appimage-extract "usr/share/icons/hicolor/128x128/apps/*.png" >/dev/null 2>&1); then
    copied_icon=0
    for extracted_icon in "$tmp"/squashfs-root/usr/share/icons/hicolor/128x128/apps/*.png; do
      [ -f "$extracted_icon" ] || continue
      cp -f "$extracted_icon" "$icons/skyshot.png"
      copied_icon=1
      break
    done
    [ "$copied_icon" = 1 ] || rm -f "$icons/skyshot.png"
  else
    rm -f "$icons/skyshot.png"
  fi
  quoted_app=$(printf '%s' "$bin/SkyShot.AppImage" | sed 's/\\/\\\\/g; s/"/\\"/g; s/\$/\\$/g; s/`/\\`/g')
  sq_app=$(printf '%s' "$bin/SkyShot.AppImage" | sed "s/'/'\\\\''/g")
  # AppImages mount with FUSE 2, which newer Ubuntu/Fedora may omit; run unpacked instead.
  if has_fuse2; then
    exec_line="\"$quoted_app\""
    ln -sf "$bin/SkyShot.AppImage" "$bin/skyshot"
  else
    exec_line="env APPIMAGE_EXTRACT_AND_RUN=1 \"$quoted_app\""
    cat >"$bin/skyshot" <<EOF
#!/bin/sh
exec env APPIMAGE_EXTRACT_AND_RUN=1 '$sq_app' "\$@"
EOF
    chmod +x "$bin/skyshot"
    say "Note: FUSE 2 (libfuse.so.2) not found, so Sky Shot runs unpacked (a little slower to start)."
  fi
  cat >"$apps/skyshot.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Sky Shot
Comment=Screenshots with blur, OCR and annotations
Exec=$exec_line
Icon=skyshot
StartupWMClass=skyshot
Categories=Utility;Graphics;
Terminal=false
EOF
  if have update-desktop-database; then update-desktop-database "$apps" >/dev/null 2>&1 || true; fi
  if have gtk-update-icon-cache; then gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true; fi
  case ":${PATH:-}:" in
    *":$bin:"*) ;;
    *) say "Note: $bin is not in your PATH. Add it to run 'skyshot' from a terminal." ;;
  esac
  say "Installed $bin/SkyShot.AppImage (updates itself from Settings)"
}

install_linux() {
  [ "$(uname -m)" = x86_64 ] || fail "only x86_64 builds so far (this is $(uname -m))"
  glibc_ok
  id_like=""
  osrel=$(os_release_file)
  if [ -n "$osrel" ]; then id_like=$(. "$osrel" && echo "${ID:-} ${ID_LIKE:-}"); fi
  format=${SKYSHOT_FORMAT:-}
  if [ -z "$format" ]; then
    if is_immutable_root; then format=appimage
    elif have apt-get && echo "$id_like" | grep -qiE 'debian|ubuntu'; then format=deb
    elif { have dnf || have zypper; } && echo "$id_like" | grep -qiE 'fedora|rhel|centos|suse'; then format=rpm
    else format=appimage; fi
  fi
  case "$format" in
    deb)
      fetch "$(pick '_amd64\.deb$')" "$tmp/skyshot.deb"
      chmod a+rx "$tmp"
      chmod a+r "$tmp/skyshot.deb"
      as_root apt-get install -y "$tmp/skyshot.deb" ;;
    rpm)
      fetch "$(pick '\.x86_64\.rpm$')" "$tmp/skyshot.rpm"
      if have dnf; then as_root dnf install -y --nogpgcheck "$tmp/skyshot.rpm"
      else as_root zypper --non-interactive install --allow-unsigned-rpm "$tmp/skyshot.rpm"; fi ;;
    appimage) install_appimage ;;
    *) fail "unknown SKYSHOT_FORMAT '$format' (use appimage, deb or rpm)" ;;
  esac
  say "Done. Open Sky Shot from your app menu."
  if [ -n "${WAYLAND_DISPLAY:-}" ] || [ "${XDG_SESSION_TYPE:-}" = wayland ]; then
    say "Wayland: on first start your desktop asks to confirm Sky Shot's shortcuts. If it"
    say "doesn't, add one in your desktop's keyboard settings that runs:  skyshot --capture"
  fi
}

case "$(uname -s)" in
  Darwin) install_mac ;;
  Linux) install_linux ;;
  *) fail "this script is for macOS and Linux; on Windows use the installer from the releases page" ;;
esac
