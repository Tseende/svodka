# Optional TinyASR CLI (GPL-3.0-or-later)

Independent offline WAV-to-JSON Lines command-line program. It links upstream
TinyASR (GPL-3.0-or-later); the adapter is likewise GPL-3.0-or-later. Svodka's MIT
application does not link or bundle it. It exchanges ordinary WAV and JSONL files
with this separate program. No download happens until the user expressly requests it.

- Upstream: https://github.com/dkaraush/tinyasr (pinned revision `39021c5372df3d311c9968583c60331e03ab097b`).
- Model: https://huggingface.co/TelegramMessenger/TinyASR (GPL-3.0); weights are fetched directly from that repository, not redistributed in Svodka's installer or helper release.
- License: see `LICENSE`, `upstream/LICENSE`, and individual dependency licenses in `vendor/` in the corresponding source archive.

## Normal released application

Settings → Расшифровка → TinyASR → Скачать TinyASR. Svodka downloads the
platform-specific independent CLI and model files only after this action, verifies
exact byte lengths and SHA-256 digests, and installs the executable atomically. The
source button opens the corresponding source archive for the exact release and
platform. Select TinyASR and one of Russian, English or Ukrainian and apply settings.
The model does not auto-switch languages. Recognition works offline after installation.
GigaAM remains the default. Neither the helper nor the weights are baked into the installer.

## Corresponding source and release process

`prepare-release.cjs` fetches the fixed upstream revision, vendors all Cargo source
with their licenses, assembles a complete source archive (including lockfile, build
configuration and scripts), and builds the standalone executable offline from it.
The platform-specific binary hash and size are embedded in the app at build time;
GitHub release assets are fetched by specific version rather than `latest`.
The release workflow verifies native execution and real recognition on each runner,
then uploads the executable, matching source archive and checksum metadata to the
same **draft** release as the application. Do not publish without reviewing legal
obligations, matching binaries/source, native QA and OS signing/notarization as applicable.
Use of a separate process is not a categorical legal exemption from GPL; seek qualified
legal review of the distribution boundary before public release.

An extracted corresponding source archive can be built with the command in `BUILD.txt`;
this requires the indicated Rust toolchain and platform SDK/linker, but no dependency
network access. In a source checkout (without vendored dependencies), run `sh
fetch-upstream.sh` and `cargo build --release --locked`. For a **development build**
without release metadata, copy the local helper to the model folder shown in settings.

## CLI usage

```
svodka-tinyasr-cli en-ru-uk.tzf.gz silero_vad.onnx.gz ru input.wav
```
