#!/usr/bin/env bash
# Installs the Neumes desktop app for the current user (Linux x86_64):
#
#   curl -fsSL https://raw.githubusercontent.com/dommcdev/neumes/main/install.sh | bash
#
# Run it again to update. NEUMES_VERSION=v0.2.0 installs a specific release,
# PREFIX changes where it goes (default ~/.local), and `bash -s -- --uninstall`
# removes it.
set -euo pipefail

repo=dommcdev/neumes
id=net.dommcdev.neumes
prefix="${PREFIX:-$HOME/.local}"
files=(
  bin/neumes
  share/applications/$id.desktop
  share/icons/hicolor/scalable/apps/$id.svg
  share/mime/packages/$id.xml
)

refresh() {
  if command -v update-mime-database >/dev/null; then update-mime-database "$prefix/share/mime" || true; fi
  if command -v update-desktop-database >/dev/null; then update-desktop-database -q "$prefix/share/applications" || true; fi
  touch "$prefix/share/icons/hicolor" 2>/dev/null || true
}

if [[ "${1:-}" == "--uninstall" ]]; then
  for f in "${files[@]}"; do rm -f "$prefix/$f"; done
  refresh
  echo "Removed Neumes from $prefix."
  exit 0
fi

if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  echo "Neumes release builds are Linux x86_64 only. Build from source instead." >&2
  exit 1
fi

if [[ -n "${NEUMES_VERSION:-}" ]]; then
  url="https://github.com/$repo/releases/download/$NEUMES_VERSION/neumes-linux-x86_64.tar.gz"
else
  url="https://github.com/$repo/releases/latest/download/neumes-linux-x86_64.tar.gz"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
echo "Downloading $url"
curl -fsSL "$url" | tar xz -C "$tmp" --strip-components=1

install -Dm755 "$tmp/bin/neumes" "$prefix/bin/neumes"
for f in "${files[@]:1}"; do install -Dm644 "$tmp/$f" "$prefix/$f"; done
# Launchers often don't have ~/.local/bin on PATH, so point Exec at the binary.
sed -i "s|^Exec=neumes |Exec=\"$prefix/bin/neumes\" |" "$prefix/share/applications/$id.desktop"
refresh

echo "Installed Neumes to $prefix/bin/neumes."
case ":$PATH:" in
  *":$prefix/bin:"*) ;;
  *) echo "Add $prefix/bin to your PATH to run \`neumes\` from a terminal." ;;
esac
