#!/usr/bin/env bash
# Prints the release description: the changelog section for this version,
# a table that links every build artifact, followed by GitHub's generated notes.
#
# Usage: release-notes.sh <tag> <owner/repo> <dist dir> [generated notes file]
#
# Without the notes file only the changelog and download table are printed.
set -euo pipefail

tag=$1
repo=$2
dist=$3
notes=${4:-}

base="https://github.com/$repo/releases/download/$tag"

# Percent-encodes a file name for use in a download URL.
urlencode() { jq -rn --arg s "$1" '$s | @uri'; }

# Extract the changelog section for this version from CHANGELOG.md.
# The tag is vX.Y.Z; the changelog heading is ## [X.Y.Z].
changelog_section() {
  local version="${tag#v}"
  local changelog="$(dirname "$0")/../../CHANGELOG.md"
  if [[ ! -f "$changelog" ]]; then
    return 0
  fi
  # Print from "## [version]" until the next "## [" or end of file.
  awk -v ver="$version" '
    $0 ~ "^## \\[" ver "\\]" { in_section=1 }
    in_section && $0 ~ "^## \\[" && $0 !~ "^## \\[" ver "\\]" { exit }
    in_section { print }
  ' "$changelog"
}

# Print the changelog for this version first.
changelog_section
echo

# Display order of the platforms; each entry is "label|install hint", where
# FILE stands for the file name.
categories=(
  'Fedora / RHEL|`sudo dnf install ./FILE`'
  'Debian / Ubuntu|`sudo apt install ./FILE`'
  'Arch Linux|`sudo pacman -U FILE`'
  'Linux (portable)|Extract, run `wow_butler`'
  'Windows (MSI)|Double-click or `msiexec /i FILE`'
  'Windows (portable)|Extract, run `wow_butler.exe`'
  'macOS (DMG)|Open, drag the app to Applications'
  'macOS (ZIP)|Extract, move the app to Applications'
  'Checksums|Verify with `sha256sum -c FILE`'
  'Other|'
)

# Prints the index into `categories` for a file name.
category_of() {
  case "$1" in
    *.rpm) echo 0 ;;
    *.deb) echo 1 ;;
    *.pkg.tar.zst) echo 2 ;;
    *linux*.tar.gz) echo 3 ;;
    *.msi) echo 4 ;;
    *windows*.zip) echo 5 ;;
    *.dmg) echo 6 ;;
    *macos*.zip) echo 7 ;;
    *SHA256SUMS*) echo 8 ;;
    *) echo 9 ;;
  esac
}

declare -A rows=()
found=0
while IFS= read -r file; do
  name=$(basename "$file")
  index=$(category_of "$name")
  IFS='|' read -r label hint <<<"${categories[$index]}"
  url="$base/$(urlencode "$name")"
  install=${hint//FILE/$name}
  rows[$index]+="| $label | [$name]($url) | $install |"$'\n'
  found=1
done < <(find "$dist" -maxdepth 1 -type f | sort)

if [[ $found -eq 0 ]]; then
  echo "No build artifacts in $dist" >&2
  exit 1
fi

echo "## Downloads"
echo
echo "| Platform | File | Install |"
echo "| --- | --- | --- |"
for index in "${!categories[@]}"; do
  printf '%s' "${rows[$index]:-}"
done
echo
echo 'The builds are not signed or notarized. Verify downloads with the'
echo 'included `SHA256SUMS.txt` files.'
echo
echo '**Windows note:** The Inno Setup `setup.exe` installer has been replaced'
echo 'by the MSI. If you previously installed via Inno Setup, uninstall it'
echo 'first, then install the MSI. Your data is not affected.'

if [[ -n "$notes" && -s "$notes" ]]; then
  echo
  cat "$notes"
fi
