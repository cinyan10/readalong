#!/usr/bin/env bash

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app_name="Readalong.app"
built_app="$repo_root/src-tauri/target/release/bundle/macos/$app_name"
installed_app="${READALONG_APP_PATH:-/Applications/$app_name}"
skip_pull=false
relaunch=false

usage() {
  cat <<'EOF'
Usage: bun run app:update -- [--local] [--open]

Builds Readalong and safely replaces the installed macOS app.

  --local    Build the current checkout without pulling from Git first.
  --open     Launch Readalong after installing it.

Set READALONG_APP_PATH to a different .app path to change the install location.
EOF
}

for argument in "$@"; do
  case "$argument" in
    --local)
      skip_pull=true
      ;;
    --open)
      relaunch=true
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $argument" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This command only installs the macOS app bundle." >&2
  exit 1
fi

cd "$repo_root"

verify_readalong_bundle() {
  local bundle="$1"
  local identifier
  if [[ ! -d "$bundle" || -L "$bundle" || -L "$bundle/Contents" || -L "$bundle/Contents/Info.plist" ]] ||
     ! identifier="$(plutil -extract CFBundleIdentifier raw -o - "$bundle/Contents/Info.plist" 2>/dev/null)" ||
     [[ "$identifier" != com.cinyan10.readalong ]]; then
    echo "Expected a Readalong application bundle at $bundle" >&2
    return 1
  fi
}

if [[ "$installed_app" != /* ]]; then
  installed_app="$repo_root/$installed_app"
fi
if [[ "$installed_app" != *.app ]]; then
  echo "READALONG_APP_PATH must point to a .app bundle." >&2
  exit 1
fi
if [[ -e "$installed_app" || -L "$installed_app" ]]; then
  verify_readalong_bundle "$installed_app"
fi

if [[ "$skip_pull" == false ]]; then
  if ! git diff --quiet || ! git diff --cached --quiet; then
    echo "Note: local changes are present; Git will keep them while fast-forwarding."
  fi
  git pull --ff-only
fi

bun install --frozen-lockfile
bun run tauri:build

if [[ ! -d "$built_app" ]]; then
  echo "Build completed without producing $built_app" >&2
  exit 1
fi

install_dir="$(dirname "$installed_app")"
mkdir -p "$install_dir"
work_dir="$(mktemp -d "$install_dir/.${app_name}.XXXXXXXX")"
staged_app="$work_dir/$app_name"
backup_app="$work_dir/previous.app"

cleanup() {
  rm -rf "$staged_app"
  rmdir "$work_dir" 2>/dev/null || echo "Previous app retained at $backup_app" >&2
}
trap cleanup EXIT

ditto "$built_app" "$staged_app"
verify_readalong_bundle "$staged_app"

osascript -e 'tell application id "com.cinyan10.readalong" to quit' >/dev/null 2>&1 || true

if [[ -e "$installed_app" || -L "$installed_app" ]]; then
  verify_readalong_bundle "$installed_app"
  mv "$installed_app" "$backup_app"
fi

if ! mv "$staged_app" "$installed_app"; then
  if [[ -e "$backup_app" ]]; then
    mv "$backup_app" "$installed_app"
    echo "Installation failed. The previous app was restored." >&2
  else
    echo "Unable to install Readalong at $installed_app" >&2
  fi
  exit 1
fi

if [[ -e "$backup_app" ]]; then
  verify_readalong_bundle "$installed_app"
  verify_readalong_bundle "$backup_app"
  rm -rf "$backup_app"
fi

if [[ "$relaunch" == true ]]; then
  open "$installed_app"
fi

echo "Installed the latest Readalong build at $installed_app"
