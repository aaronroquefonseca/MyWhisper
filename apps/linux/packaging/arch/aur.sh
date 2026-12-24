#!/usr/bin/env bash
# Build or publish the AUR package mywhisper-bin from a stable release.
#   aur.sh render VERSION OUT   write PKGBUILD, .SRCINFO and mywhisper.install
#   aur.sh push OUT             push that folder to the AUR
# render needs curl, python3 and makepkg (not as root). push needs git, ssh and
# AUR_SSH_PRIVATE_KEY. AUR_REMOTE replaces the AUR repository in tests.
set -euo pipefail
script_dir=$(cd -- "$(dirname -- "$0")" && pwd)
files=(PKGBUILD .SRCINFO mywhisper.install)

render() {
  local version=$1 out=$2 release digest
  [[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
    { echo 'Only stable versions go to the AUR.' >&2; exit 2; }
  release=$(curl -fsSL ${GH_TOKEN:+-H "Authorization: Bearer $GH_TOKEN"} \
    "https://api.github.com/repos/aaronroquefonseca/MyWhisper/releases/tags/v$version")
  digest=$(python3 -c 'import json,re,sys
release=json.load(sys.stdin)
if release["draft"] or release["prerelease"]: sys.exit("Release is not stable")
assets=[a for a in release["assets"] if a["name"]==sys.argv[1]]
if len(assets)!=1: sys.exit("Release has no Linux archive")
match=re.fullmatch(r"sha256:([0-9a-f]{64})", assets[0].get("digest") or "")
if not match: sys.exit("Release has no SHA-256 digest")
print(match[1])' "mywhisper-v$version-x86_64-unknown-linux-gnu.tar.gz" <<< "$release")
  mkdir -p -- "$out"
  cp -- "$script_dir/mywhisper.install" "$out/"
  # Prebuilt packages end in -bin on the AUR.
  sed -e '/^#/d' \
    -e 's/^pkgname=.*/pkgname=mywhisper-bin/' \
    -e "s/^pkgver=.*/pkgver=$version/" -e 's/^pkgrel=.*/pkgrel=1/' \
    -e "s/^sha256sums=.*/sha256sums=('$digest')/" \
    -e "/^optdepends=/a provides=('mywhisper')\nconflicts=('mywhisper')\ninstall=mywhisper.install" \
    "$script_dir/PKGBUILD" > "$out/PKGBUILD"
  sed -i '1i # Maintainer: Aarón Roque Fonseca <https://github.com/aaronroquefonseca>' "$out/PKGBUILD"
  (cd -- "$out" && makepkg --printsrcinfo > .SRCINFO)
  grep -qx "pkgbase = mywhisper-bin" "$out/.SRCINFO"
}

push() {
  local out remote version published
  out=$(cd -- "$1" && pwd)
  remote=${AUR_REMOTE:-ssh://aur@aur.archlinux.org/mywhisper-bin.git}
  version=$(sed -n 's/^pkgver=//p' "$out/PKGBUILD")
  work=$(mktemp -d)
  trap 'rm -rf -- "$work"' EXIT
  if [[ $remote == ssh://* ]]; then
    (umask 077; printf '%s\n' "${AUR_SSH_PRIVATE_KEY:?is not set}" > "$work/key")
    echo 'aur.archlinux.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEuBKrPzbawxA/k2g6NcyV5jmqwJ2s+zpgZGZ7tpLIcN' > "$work/known_hosts"
    export GIT_SSH_COMMAND="ssh -i $work/key -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$work/known_hosts"
  fi
  # The AUR answers a clone of a package that doesn't exist yet with an empty
  # repository, and the first push creates it.
  git clone -q -- "$remote" "$work/repo"
  cd "$work/repo"
  if git rev-parse -q --verify HEAD > /dev/null; then
    published=$(sed -n 's/^pkgver=//p' PKGBUILD)
    if [[ $(printf '%s\n' "$published" "$version" | sort -V | tail -n 1) != "$version" ]]; then
      echo "The AUR already has $published, newer than $version." >&2
      exit 1
    fi
  fi
  for file in "${files[@]}"; do cp -- "$out/$file" .; done
  git add -- "${files[@]}"
  if git diff --cached --quiet; then
    echo "mywhisper-bin $version is already on the AUR."
    return
  fi
  git -c user.name='github-actions[bot]' \
    -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
    commit -qm "Update to $version"
  git push -q origin HEAD:master
  echo "Published mywhisper-bin $version."
}

case ${1:-} in
  render) render "${2:?version}" "${3:?output folder}" ;;
  push) push "${2:?rendered folder}" ;;
  *) sed -n '2,6s/^# //p' "$0" >&2; exit 2 ;;
esac
