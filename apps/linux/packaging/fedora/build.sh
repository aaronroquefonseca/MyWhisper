#!/usr/bin/env bash
# Build the Fedora packages of the committed source into FOLDER.
#   build.sh FOLDER
# Needs git, rpm-build and the BuildRequires of mywhisper.spec, plus network
# access for the Cargo dependencies.
set -euo pipefail
out=$(realpath -m -- "${1:?output folder}")
cd -- "$(dirname -- "$0")/../../../.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' apps/linux/Cargo.toml | head -n 1)
# RPM versions can't contain a hyphen; ~ sorts a prerelease before the release.
version=${version/-/\~}
mkdir -p -- "$out"
sed "s/^Version:.*/Version:        $version/" apps/linux/packaging/fedora/mywhisper.spec > "$out/mywhisper.spec"
git archive --prefix="mywhisper-$version/" -o "$out/mywhisper-$version.tar.gz" \
  HEAD LICENSE apps/linux assets shared
rpmbuild -ba --define "_topdir $out/build" --define "_sourcedir $out" \
  --define "_rpmdir $out" --define "_srcrpmdir $out" "$out/mywhisper.spec"
