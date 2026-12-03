#!/usr/bin/env bash
set -euo pipefail

REPO="Andres77872/velt"
BINARY_NAME="velt"
APP_NAME="Velt.app"
APP_ID="io.velt.desktop"

# --- output helpers (TTY-aware, NO_COLOR-aware) --------------------------------
if [ -t 2 ] && [ -z "${NO_COLOR:-}" ]; then
  c_reset=$(printf '\033[0m')
  c_bold=$(printf '\033[1m')
  c_red=$(printf '\033[31m')
  c_green=$(printf '\033[32m')
  c_yellow=$(printf '\033[33m')
  c_blue=$(printf '\033[34m')
else
  c_reset=""; c_bold=""; c_red=""; c_green=""; c_yellow=""; c_blue=""
fi

step_n=0
total_steps=6

info() { printf '%s\n' "$*" >&2; }
step() {
  step_n=$((step_n + 1))
  printf '%s[%d/%d]%s %s\n' "$c_blue$c_bold" "$step_n" "$total_steps" "$c_reset" "$*" >&2
}
success() { printf '%s\xe2\x9c\x93%s %s\n' "$c_green" "$c_reset" "$*" >&2; }
warn()    { printf '%swarning:%s %s\n' "$c_yellow" "$c_reset" "$*" >&2; }
err()     { printf '%serror:%s %s\n' "$c_red" "$c_reset" "$*" >&2; }
die()     { err "$*"; exit 1; }

# --- cleanup state -------------------------------------------------------------
WORKDIR=""
TMP_INSTALL=""
TMP_DESKTOP=""
TMP_APP_STAGE=""
TMP_APP_BACKUP=""
APP_DEST_PATH=""

cleanup() {
  [ -n "$WORKDIR" ] && rm -rf "$WORKDIR" 2>/dev/null || true
  [ -n "$TMP_INSTALL" ] && rm -f "$TMP_INSTALL" 2>/dev/null || true
  [ -n "$TMP_DESKTOP" ] && rm -f "$TMP_DESKTOP" 2>/dev/null || true
  [ -n "$TMP_APP_STAGE" ] && rm -rf "$TMP_APP_STAGE" 2>/dev/null || true
  if [ -n "$TMP_APP_BACKUP" ] && [ -e "$TMP_APP_BACKUP" ]; then
    if [ -n "$APP_DEST_PATH" ] && [ ! -e "$APP_DEST_PATH" ]; then
      mv "$TMP_APP_BACKUP" "$APP_DEST_PATH" 2>/dev/null || true
    else
      rm -rf "$TMP_APP_BACKUP" 2>/dev/null || true
    fi
  fi
}
trap cleanup EXIT HUP INT TERM

need_cmd() {
  for cmd in "$@"; do
    command -v "$cmd" >/dev/null 2>&1 || die "need $cmd but it's not available"
  done
}

need_cmd_any() {
  for cmd in "$@"; do
    if command -v "$cmd" >/dev/null 2>&1; then
      return 0
    fi
  done
  die "need one of $* but none are available"
}

detect_os() {
  case "$(uname -s)" in
    Linux)  printf '%s\n' linux ;;
    Darwin) printf '%s\n' darwin ;;
    *)      die "unsupported OS: $(uname -s)" ;;
  esac
}

detect_arch() {
  case "$(uname -m)" in
    x86_64|amd64)   printf '%s\n' amd64 ;;
    arm64|aarch64)  printf '%s\n' arm64 ;;
    *)              die "unsupported arch: $(uname -m)" ;;
  esac
}

http_tool() {
  if command -v curl >/dev/null 2>&1; then
    printf '%s\n' curl
  elif command -v wget >/dev/null 2>&1; then
    printf '%s\n' wget
  else
    die "need curl or wget"
  fi
}

# http_get URL [OUTFILE] [show_progress]
http_get() {
  local url="$1"
  local out="${2:-}"
  local show_progress="${3:-0}"
  local tool
  tool=$(http_tool)

  if [ "$tool" = "curl" ]; then
    set -- -fL --retry 2
    if [ "$show_progress" = "1" ] && [ -t 2 ]; then
      set -- "$@" --progress-bar
    else
      set -- "$@" -sS
    fi
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      set -- "$@" -H "Authorization: Bearer ${GITHUB_TOKEN}"
    fi
    if [ -n "$out" ]; then
      curl "$@" -o "$out" "$url"
    else
      curl "$@" "$url"
    fi
  else
    set -- --tries=2
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      set -- "$@" --header="Authorization: Bearer ${GITHUB_TOKEN}"
    fi
    if [ -n "$out" ]; then
      wget -q "$@" -O "$out" "$url"
    else
      wget -q "$@" -O- "$url"
    fi
  fi
}

parse_tag_name() {
  printf '%s' "$1" | tr -d '\n\r' \
    | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p'
}

parse_tag_from_release_url() {
  local url="$1"
  case "$url" in
    */releases/tag/*)
      local tag="${url##*/releases/tag/}"
      tag="${tag%%\?*}"
      tag="${tag%%#*}"
      tag="${tag%%/*}"
      printf '%s' "$tag"
      ;;
  esac
}

latest_tag_from_redirect() {
  local release_url="https://github.com/${REPO}/releases/latest"
  local tool final_url
  tool=$(http_tool)

  if [ "$tool" = "curl" ]; then
    final_url=$(curl -fsSLI --retry 2 -o /dev/null -w '%{url_effective}' "$release_url" 2>/dev/null || true)
  else
    final_url=$(wget --max-redirect=5 --spider -S "$release_url" 2>&1 \
      | awk '/^[[:space:]]*[Ll]ocation:/ { loc = $2 } END { gsub(/\r/, "", loc); print loc }' || true)
  fi

  parse_tag_from_release_url "$final_url"
}

latest_tag() {
  local api_url="https://api.github.com/repos/${REPO}/releases/latest"
  local response="" tag=""

  if response=$(http_get "$api_url" "" 0 2>/dev/null); then
    tag=$(parse_tag_name "$response")
  fi

  if [ -z "$tag" ]; then
    tag=$(latest_tag_from_redirect)
  fi

  if [ -z "$tag" ]; then
    err "could not determine the latest release from GitHub (${REPO})"
    if [ -z "${GITHUB_TOKEN:-}" ]; then
      err "if this is GitHub API rate limiting, set GITHUB_TOKEN and retry"
    fi
    die "failed to resolve latest version"
  fi

  printf '%s\n' "$tag"
}

normalize_version() {
  printf '%s' "$1" | tr -d '\r\n' | sed 's/^[[:space:]]*//; s/[[:space:]]*$//; s/^v//'
}

extract_semver() {
  printf '%s\n' "$1" | awk '
    !found {
      for (i = 1; i <= NF; i++) {
        tok = $i
        sub(/^v/, "", tok)
        if (tok ~ /^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/) {
          print tok
          found = 1
          break
        }
      }
    }
  '
}

# Prints 1 if $1 > $2, 0 if $1 == $2, -1 if $1 < $2 (SemVer 2.0.0).
compare_versions() {
  awk -v a="$1" -v b="$2" '
    function split_ver(v, out,    idx, core, pre, n, parts) {
      sub(/^v/, "", v)
      sub(/\+.*$/, "", v)
      idx = index(v, "-")
      if (idx > 0) {
        core = substr(v, 1, idx - 1)
        pre = substr(v, idx + 1)
      } else {
        core = v
        pre = ""
      }
      n = split(core, parts, ".")
      out["major"] = (n >= 1 ? parts[1] + 0 : 0)
      out["minor"] = (n >= 2 ? parts[2] + 0 : 0)
      out["patch"] = (n >= 3 ? parts[3] + 0 : 0)
      out["pre"] = pre
    }
    function cmp_pre(pa_str, pb_str,    na, nb, pa, pb, lim, i, anum, bnum) {
      if (pa_str == "" && pb_str == "") return 0
      if (pa_str == "") return 1
      if (pb_str == "") return -1
      na = split(pa_str, pa, ".")
      nb = split(pb_str, pb, ".")
      lim = (na < nb ? na : nb)
      for (i = 1; i <= lim; i++) {
        if (pa[i] == pb[i]) continue
        anum = (pa[i] ~ /^[0-9]+$/)
        bnum = (pb[i] ~ /^[0-9]+$/)
        if (anum && bnum) {
          return (pa[i] + 0 > pb[i] + 0) ? 1 : -1
        } else if (anum) {
          return -1
        } else if (bnum) {
          return 1
        } else {
          return (pa[i] > pb[i]) ? 1 : -1
        }
      }
      if (na == nb) return 0
      return (na > nb) ? 1 : -1
    }
    BEGIN {
      split_ver(a, va)
      split_ver(b, vb)
      if (va["major"] != vb["major"]) { print (va["major"] > vb["major"] ? 1 : -1); exit }
      if (va["minor"] != vb["minor"]) { print (va["minor"] > vb["minor"] ? 1 : -1); exit }
      if (va["patch"] != vb["patch"]) { print (va["patch"] > vb["patch"] ? 1 : -1); exit }
      print cmp_pre(va["pre"], vb["pre"])
    }
  '
}

file_size() {
  wc -c < "$1" | tr -d ' '
}

human_size() {
  local bytes="$1"
  if [ "$bytes" -ge 1048576 ]; then
    awk -v b="$bytes" 'BEGIN { printf "%.1f MiB", b/1048576 }'
  elif [ "$bytes" -ge 1024 ]; then
    awk -v b="$bytes" 'BEGIN { printf "%.1f KiB", b/1024 }'
  else
    printf '%s B' "$bytes"
  fi
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print tolower($1)}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print tolower($1)}'
  else
    die "need sha256sum or shasum for checksum verification"
  fi
}

verify_checksum() {
  local archive="$1"
  local checksums_file="$2"
  local archive_name expected actual

  archive_name=$(basename "$archive")
  expected=$(awk -v f="$archive_name" '
    $2 == f || $2 == "./" f || $2 == "*" f { print tolower($1); exit }
  ' "$checksums_file")

  if [ -z "$expected" ]; then
    die "no checksum entry for $archive_name"
  fi

  actual=$(sha256_file "$archive")
  [ "$actual" = "$expected" ]
}

# --- installed version detection -----------------------------------------------
xdg_data_home() {
  printf '%s\n' "${XDG_DATA_HOME:-$HOME/.local/share}"
}

version_stamp_path() {
  printf '%s/%s/.installed-version\n' "$(xdg_data_home)" "$APP_ID"
}

read_version_stamp() {
  local binary_path="$1"
  local stamp_file recorded_ver recorded_hash actual_hash

  stamp_file=$(version_stamp_path)
  [ -f "$stamp_file" ] || return 0
  [ -f "$binary_path" ] || return 0

  recorded_ver=$(awk 'NR==1 {print $1}' "$stamp_file" 2>/dev/null || true)
  recorded_hash=$(awk 'NR==1 {print tolower($2)}' "$stamp_file" 2>/dev/null || true)
  [ -n "$recorded_ver" ] && [ -n "$recorded_hash" ] || return 0

  actual_hash=$(sha256_file "$binary_path" 2>/dev/null || true)
  if [ -n "$actual_hash" ] && [ "$actual_hash" = "$recorded_hash" ]; then
    extract_semver "$recorded_ver"
  fi
}

write_version_stamp() {
  local binary_path="$1"
  local version="$2"
  local stamp_file stamp_dir hash tmp_stamp

  stamp_file=$(version_stamp_path)
  stamp_dir=$(dirname "$stamp_file")
  mkdir -p "$stamp_dir" 2>/dev/null || return 0

  hash=$(sha256_file "$binary_path" 2>/dev/null || true)
  [ -n "$hash" ] || return 0

  tmp_stamp=$(mktemp "${stamp_dir}/.installed-version.XXXXXX" 2>/dev/null || true)
  [ -n "$tmp_stamp" ] || return 0
  printf '%s %s\n' "$version" "$hash" > "$tmp_stamp" 2>/dev/null || { rm -f "$tmp_stamp"; return 0; }
  mv -f "$tmp_stamp" "$stamp_file" 2>/dev/null || rm -f "$tmp_stamp"
}

# Queries `<binary> --version` in an isolated environment (no DISPLAY/WAYLAND/DBUS)
# so older binaries without --version cannot hang or launch a GUI window.
query_binary_version() {
  local binary_path="$1"
  local out=""

  [ -x "$binary_path" ] || return 0

  if command -v timeout >/dev/null 2>&1; then
    out=$( (ulimit -c 0 2>/dev/null || true; timeout 3 env -i PATH="$PATH" "$binary_path" --version) 2>/dev/null || true )
  else
    out=$( (ulimit -c 0 2>/dev/null || true; env -i PATH="$PATH" "$binary_path" --version) 2>/dev/null || true )
  fi

  extract_semver "$out"
}

read_plist_value() {
  local plist="$1"
  local key="$2"
  local val=""

  [ -f "$plist" ] || return 0

  if [ -x /usr/libexec/PlistBuddy ]; then
    val=$(/usr/libexec/PlistBuddy -c "Print :${key}" "$plist" 2>/dev/null || true)
  fi

  if [ -z "$val" ]; then
    val=$(awk -v k="$key" '
      $0 ~ "<key>" k "</key>" { found = 1; next }
      found && $0 ~ /<string>/ {
        sub(/^.*<string>/, "")
        sub(/<\/string>.*$/, "")
        print
        exit
      }
    ' "$plist" 2>/dev/null || true)
  fi

  printf '%s' "$val"
}

pick_macos_app_path() {
  if [ -d "/Applications/${APP_NAME}" ]; then
    printf '/Applications/%s\n' "$APP_NAME"
  elif [ -d "$HOME/Applications/${APP_NAME}" ]; then
    printf '%s/Applications/%s\n' "$HOME" "$APP_NAME"
  elif [ -w "/Applications" ]; then
    printf '/Applications/%s\n' "$APP_NAME"
  else
    printf '%s/Applications/%s\n' "$HOME" "$APP_NAME"
  fi
}

macos_app_executable() {
  local app_path="$1"
  local exec_name=""

  exec_name=$(read_plist_value "${app_path}/Contents/Info.plist" "CFBundleExecutable")
  if [ -n "$exec_name" ] && [ -f "${app_path}/Contents/MacOS/${exec_name}" ]; then
    printf '%s/Contents/MacOS/%s\n' "$app_path" "$exec_name"
  elif [ -f "${app_path}/Contents/MacOS/${BINARY_NAME}" ]; then
    printf '%s/Contents/MacOS/%s\n' "$app_path" "$BINARY_NAME"
  else
    find "${app_path}/Contents/MacOS" -maxdepth 1 -type f 2>/dev/null | awk 'NR==1 { print }'
  fi
}

get_installed_version() {
  local os="$1"
  local binary_path="$2"
  local app_path="${3:-}"
  local ver=""

  if [ "$os" = "darwin" ]; then
    if [ -d "$app_path" ]; then
      ver=$(extract_semver "$(read_plist_value "${app_path}/Contents/Info.plist" "CFBundleShortVersionString")")
      if [ -z "$ver" ]; then
        local app_bin
        app_bin=$(macos_app_executable "$app_path")
        if [ -n "$app_bin" ]; then
          ver=$(query_binary_version "$app_bin")
        fi
      fi
    elif [ -x "$binary_path" ]; then
      ver=$(query_binary_version "$binary_path")
    fi
  else
    if [ -x "$binary_path" ]; then
      ver=$(query_binary_version "$binary_path")
      if [ -z "$ver" ]; then
        ver=$(read_version_stamp "$binary_path")
      fi
    fi
  fi

  printf '%s' "$ver"
}

# --- platform installers -------------------------------------------------------
desktop_exec_line() {
  local path="$1"
  case "$path" in
    *[[:space:]\"\'\\]*)
      local escaped
      escaped=$(printf '%s' "$path" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf 'Exec="%s" --show' "$escaped"
      ;;
    *)
      printf 'Exec=%s --show' "$path"
      ;;
  esac
}

install_linux_desktop_assets() {
  local stage_root="$1"
  local binary_path="$2"
  local data_home apps_dir svg_dir png_dir desktop_src desktop_dst exec_line

  data_home=$(xdg_data_home)
  desktop_src="${stage_root}/${APP_ID}.desktop"

  if [ -f "$desktop_src" ]; then
    apps_dir="${data_home}/applications"
    desktop_dst="${apps_dir}/${APP_ID}.desktop"
    if mkdir -p "$apps_dir" 2>/dev/null; then
      TMP_DESKTOP=$(mktemp "${apps_dir}/.${APP_ID}.desktop.XXXXXX" 2>/dev/null || true)
      if [ -n "$TMP_DESKTOP" ]; then
        exec_line=$(desktop_exec_line "$binary_path")
        VELT_EXEC_LINE="$exec_line" awk '
          /^Exec=/ { print ENVIRON["VELT_EXEC_LINE"]; next }
          { print }
        ' "$desktop_src" > "$TMP_DESKTOP" \
          && chmod 0644 "$TMP_DESKTOP" \
          && mv -f "$TMP_DESKTOP" "$desktop_dst" \
          && TMP_DESKTOP="" \
          || { rm -f "$TMP_DESKTOP" 2>/dev/null || true; TMP_DESKTOP=""; }
      fi
    fi
  fi

  if [ -f "${stage_root}/velt.svg" ]; then
    svg_dir="${data_home}/icons/hicolor/scalable/apps"
    mkdir -p "$svg_dir" 2>/dev/null && cp -f "${stage_root}/velt.svg" "${svg_dir}/velt.svg" 2>/dev/null || true
  fi

  if [ -f "${stage_root}/velt.png" ]; then
    png_dir="${data_home}/icons/hicolor/128x128/apps"
    mkdir -p "$png_dir" 2>/dev/null && cp -f "${stage_root}/velt.png" "${png_dir}/velt.png" 2>/dev/null || true
  fi

  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${data_home}/applications" >/dev/null 2>&1 || true
  fi
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f "${data_home}/icons/hicolor" >/dev/null 2>&1 || true
  fi
}

install_linux() {
  local workdir="$1"
  local install_dir="$2"
  local binary_path="$3"
  local target_version="$4"
  local binary stage_root

  if [ -f "${workdir}/${BINARY_NAME}" ]; then
    binary="${workdir}/${BINARY_NAME}"
  else
    binary=$(find "$workdir" -name "$BINARY_NAME" -type f | awk 'NR==1 { print }')
    if [ -z "$binary" ]; then
      die "could not find $BINARY_NAME in archive"
    fi
  fi
  stage_root=$(dirname "$binary")

  step "Installing to $install_dir"
  mkdir -p "$install_dir" || die "could not create $install_dir"

  # Atomic replacement in the same directory avoids ETXTBSY if Velt is running.
  TMP_INSTALL=$(mktemp "${install_dir}/.${BINARY_NAME}.XXXXXX") \
    || die "could not create temp file in $install_dir"
  cp "$binary" "$TMP_INSTALL" || die "failed to stage binary"
  chmod 0755 "$TMP_INSTALL" || die "failed to chmod staged binary"
  mv -f "$TMP_INSTALL" "$binary_path" || die "failed to install binary to $binary_path"
  TMP_INSTALL=""

  install_linux_desktop_assets "$stage_root" "$binary_path"
  write_version_stamp "$binary_path" "$target_version"

  success "Installed: $binary_path"
}

install_macos() {
  local workdir="$1"
  local install_dir="$2"
  local binary_path="$3"
  local app_path="$4"
  local extracted_app app_parent app_bin

  extracted_app=$(find "$workdir" -maxdepth 3 -name "$APP_NAME" -type d | awk 'NR==1 { print }')
  if [ -z "$extracted_app" ]; then
    die "could not find $APP_NAME in archive"
  fi

  app_parent=$(dirname "$app_path")
  step "Installing to $app_path"
  mkdir -p "$app_parent" || die "could not create $app_parent"
  [ -w "$app_parent" ] || die "cannot write to $app_parent (permission denied)"
  if [ -d "$app_path" ] && [ ! -w "$app_path" ]; then
    die "cannot replace $app_path (permission denied)"
  fi

  APP_DEST_PATH="$app_path"
  TMP_APP_STAGE=$(mktemp -d "${app_parent}/.${APP_NAME}.XXXXXX") \
    || die "could not create staging directory in $app_parent"
  rmdir "$TMP_APP_STAGE"
  cp -Rp "$extracted_app" "$TMP_APP_STAGE" || die "failed to stage $APP_NAME"

  if [ -d "$app_path" ]; then
    TMP_APP_BACKUP=$(mktemp -d "${app_parent}/.${APP_NAME}.old.XXXXXX") \
      || die "could not create backup directory in $app_parent"
    rmdir "$TMP_APP_BACKUP"
    mv "$app_path" "$TMP_APP_BACKUP" || die "failed to back up existing $app_path"
    if ! mv "$TMP_APP_STAGE" "$app_path"; then
      mv "$TMP_APP_BACKUP" "$app_path" 2>/dev/null || true
      TMP_APP_BACKUP=""
      die "failed to install $app_path"
    fi
    TMP_APP_STAGE=""
    rm -rf "$TMP_APP_BACKUP" 2>/dev/null || true
    TMP_APP_BACKUP=""
  else
    mv "$TMP_APP_STAGE" "$app_path" || die "failed to install $app_path"
    TMP_APP_STAGE=""
  fi
  APP_DEST_PATH=""

  app_bin=$(macos_app_executable "$app_path")
  if [ -n "$app_bin" ] && [ -f "$app_bin" ]; then
    chmod 0755 "$app_bin" 2>/dev/null || true
    mkdir -p "$install_dir" || die "could not create $install_dir"
    ln -sfn "$app_bin" "$binary_path" || die "failed to create CLI symlink at $binary_path"
  fi

  success "Installed: $app_path"
  if [ -L "$binary_path" ]; then
    success "CLI link:  $binary_path"
  fi
}

# --- PATH guidance -------------------------------------------------------------
detect_rc_file() {
  local shell_name
  shell_name=$(basename "${SHELL:-}")
  case "$shell_name" in
    zsh)  printf '%s\n' "$HOME/.zshrc" ;;
    bash)
      if [ -f "$HOME/.bashrc" ]; then printf '%s\n' "$HOME/.bashrc"
      else printf '%s\n' "$HOME/.bash_profile"; fi ;;
    *)
      if [ -f "$HOME/.zshrc" ]; then printf '%s\n' "$HOME/.zshrc"
      elif [ -f "$HOME/.bashrc" ]; then printf '%s\n' "$HOME/.bashrc"
      else printf '%s\n' "$HOME/.profile"; fi ;;
  esac
}

report_path_status() {
  local dir="$1"
  local binary_path="$2"
  local resolved rc_file export_line

  case ":$PATH:" in
    *":$dir:"*)
      resolved=$(command -v "$BINARY_NAME" 2>/dev/null || true)
      if [ -n "$resolved" ] && [ "$resolved" != "$binary_path" ]; then
        warn "another '$BINARY_NAME' earlier on PATH will shadow $binary_path: $resolved"
      else
        success "PATH already configured ($dir is on PATH)"
      fi
      return 0
      ;;
  esac

  export_line="export PATH=\"$dir:\$PATH\""
  rc_file=$(detect_rc_file)
  warn "$dir is not on your PATH"
  info "Add this line to ${c_bold}$rc_file${c_reset}:"
  info "  ${c_bold}$export_line${c_reset}"
  info "Then restart your shell or run: source \"$rc_file\""
}

# --- main ----------------------------------------------------------------------
main() {
  if [ "$#" -gt 0 ]; then
    die "this installer does not accept arguments; run it directly to install or upgrade Velt"
  fi

  need_cmd_any curl wget
  need_cmd_any sha256sum shasum
  need_cmd uname mktemp awk sed tar find

  local os arch tag normalized_target
  os=$(detect_os)
  arch=$(detect_arch)

  step "Resolving latest version"
  tag=$(latest_tag)
  normalized_target=$(normalize_version "$tag")
  if [ -z "$(extract_semver "$normalized_target")" ]; then
    die "unexpected release tag format from GitHub: $tag"
  fi
  info "Latest release:  ${c_bold}$tag${c_reset}"

  local install_dir binary_path app_path install_location
  install_dir="$HOME/.local/bin"
  binary_path="${install_dir}/${BINARY_NAME}"
  app_path=""
  if [ "$os" = "darwin" ]; then
    app_path=$(pick_macos_app_path)
    install_location="$app_path"
  else
    install_location="$binary_path"
  fi

  local installed_version="" has_existing=0
  if [ "$os" = "darwin" ] && [ -d "$app_path" ]; then
    has_existing=1
  elif [ -x "$binary_path" ]; then
    has_existing=1
  fi

  if [ "$has_existing" = "1" ]; then
    installed_version=$(get_installed_version "$os" "$binary_path" "$app_path")
  fi

  if [ -n "$installed_version" ]; then
    info "Current version: ${c_bold}v${installed_version}${c_reset}"
  elif [ "$has_existing" = "1" ]; then
    info "Current version: ${c_bold}<unknown>${c_reset}"
  else
    info "Current version: ${c_bold}<not installed>${c_reset}"
  fi
  info "Install path:    $install_location"

  if [ -n "$installed_version" ]; then
    local cmp
    cmp=$(compare_versions "$normalized_target" "$installed_version")
    if [ "$cmp" = "0" ]; then
      success "Already up to date (${c_bold}v${installed_version}${c_reset}) — nothing to do"
      info "Location: $install_location"
      exit 0
    elif [ "$cmp" = "-1" ]; then
      success "Installed version (${c_bold}v${installed_version}${c_reset}) is already newer than ${c_bold}v${normalized_target}${c_reset} — nothing to do"
      info "Location: $install_location"
      exit 0
    fi
    info "Newer version available — upgrading ${c_bold}v${installed_version}${c_reset} -> ${c_bold}v${normalized_target}${c_reset}"
  fi

  local archive_name checksums_name base_url archive_url checksums_url arc_bytes
  archive_name="${BINARY_NAME}_${normalized_target}_${os}_${arch}.tar.gz"
  checksums_name="${BINARY_NAME}_${normalized_target}_checksums.txt"
  base_url="https://github.com/${REPO}/releases/download/${tag}"
  archive_url="${base_url}/${archive_name}"
  checksums_url="${base_url}/${checksums_name}"

  WORKDIR=$(mktemp -d)

  step "Downloading $archive_name ($os/$arch)"
  if ! http_get "$archive_url" "${WORKDIR}/${archive_name}" 1; then
    err "failed to download $archive_url"
    err "the release asset may not exist for $os/$arch, or tag $tag may be missing"
    err "check available assets: https://github.com/${REPO}/releases/tag/${tag}"
    die "download failed"
  fi
  if [ ! -s "${WORKDIR}/${archive_name}" ]; then
    die "downloaded archive is empty: $archive_url"
  fi
  arc_bytes=$(file_size "${WORKDIR}/${archive_name}")
  info "Downloaded $(human_size "$arc_bytes")"

  step "Verifying checksum"
  if ! http_get "$checksums_url" "${WORKDIR}/${checksums_name}" 0; then
    die "failed to download checksums: $checksums_url"
  fi
  if [ ! -s "${WORKDIR}/${checksums_name}" ]; then
    die "downloaded checksums file is empty: $checksums_url"
  fi
  verify_checksum "${WORKDIR}/${archive_name}" "${WORKDIR}/${checksums_name}" \
    || die "checksum verification failed for $archive_name"
  success "Checksum verified"

  step "Extracting"
  tar -xzf "${WORKDIR}/${archive_name}" -C "$WORKDIR" || die "failed to extract $archive_name"

  if [ "$os" = "darwin" ]; then
    install_macos "$WORKDIR" "$install_dir" "$binary_path" "$app_path"
  else
    install_linux "$WORKDIR" "$install_dir" "$binary_path" "$normalized_target"
  fi

  local new_version
  new_version=$(get_installed_version "$os" "$binary_path" "$app_path")
  [ -n "$new_version" ] || new_version="$normalized_target"

  step "Done"
  if [ -n "$installed_version" ]; then
    success "${c_bold}Upgraded v${installed_version} -> v${new_version}${c_reset}"
  elif [ "$has_existing" = "1" ]; then
    success "${c_bold}Upgraded to v${new_version}${c_reset}"
  else
    success "${c_bold}Installed v${new_version}${c_reset}"
  fi

  if [ "$has_existing" = "1" ] && command -v pgrep >/dev/null 2>&1 && pgrep -x "$BINARY_NAME" >/dev/null 2>&1; then
    info "Velt is currently running; quit and relaunch it to use v${new_version}."
  fi

  echo >&2
  report_path_status "$install_dir" "$binary_path"
  echo >&2
  info "Verify: ${c_bold}$BINARY_NAME --version${c_reset}"
}

main "$@"
