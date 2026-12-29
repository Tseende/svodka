#!/bin/sh
set -eu
cd "$(dirname "$0")"
if [ -e upstream ]; then echo "upstream already exists; verify the revision before building."; exit 1; fi
git init upstream
git -C upstream remote add origin https://github.com/dkaraush/tinyasr
git -C upstream sparse-checkout init --cone
git -C upstream sparse-checkout set src include
git -C upstream fetch --depth 1 --filter=blob:none origin 39021c5372df3d311c9968583c60331e03ab097b
git -C upstream checkout --detach FETCH_HEAD
test "$(git -C upstream rev-parse HEAD)" = 39021c5372df3d311c9968583c60331e03ab097b
