<h1 align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/svodka.svg#still">
    <img src="docs/images/svodka.svg" alt="Svodka" width="100%">
  </picture>
</h1>

<p align="center">
  <strong>On-device transcription for Russian speech</strong><br>
  Svodka turns calls, audio and video into searchable transcripts with timestamps and speaker labels.<br>
  Once the models are downloaded, transcription works offline without an API key.
</p>

<!-- svodka:downloads -->
<p align="center">
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-windows-x86_64.exe"><img src="docs/images/download-windows.svg" alt="Download Svodka v1.1.0 for Windows x64, EXE, 65 MB"></a>
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-darwin-aarch64.dmg"><img src="docs/images/download-apple-silicon.svg" alt="Download Svodka v1.1.0 for Mac Apple Silicon, DMG, 72 MB"></a>
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-darwin-x86_64.dmg"><img src="docs/images/download-intel.svg" alt="Download Svodka v1.1.0 for Mac Intel, DMG, 61 MB"></a>
  <br>
  <sub><a href="https://github.com/Tseende/svodka/releases/tag/v1.1.0">Unsigned v1.1.0 installers</a> · macOS 13.4+ · <a href="https://github.com/Tseende/svodka/releases">Releases</a></sub>
</p>
<!-- /svodka:downloads -->

<p align="center">
  <a href="README.md"><strong>Русский</strong></a> ·
  <a href="#quick-start">Quick&nbsp;start</a> ·
  <a href="#what-leaves-your-device">Privacy</a> ·
  <a href="#run-from-source">Build</a>
</p>

## Who’s updating the website copy by Friday?

Press <kbd>⌘</kbd>+<kbd>K</kbd> on Mac or <kbd>Ctrl</kbd>+<kbd>K</kbd> on Windows to search across meetings. In this example, selecting a match for `тексты` (“copy”) highlights the line at `00:00:07` where **Maxim** gets the assignment.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/search-dark.png">
    <img src="docs/images/search-light.png" width="100%" alt="A search for тексты in the sample release planning meeting highlights the answer at 00:00:07. Maxim will update the copy by Friday.">
  </picture>
</p>

<details>
<summary><strong>Watch the 20-second demo</strong> · from import to export</summary>

![Svodka imports План релиза.wav and produces a timestamped transcript with two speakers.](docs/media/svodka-demo.gif)

[Download the MP4](docs/media/svodka-demo.mp4?raw=true)

</details>

## Quick start

1. **[Install Svodka](https://github.com/Tseende/svodka/releases/latest)** and let it download the models. The first run needs internet access to download about 245 MB for speech recognition and another 107 MB for speaker separation.
2. **Try a short recording.** Save [this Russian speech sample (OGG, 7 seconds)](desktop/src-tauri/tests/fixtures/gigaam/01-mono.ogg?raw=true). In the Russian interface, open **Файлы** (Files), drop in the recording and select **Только расшифровать** (Transcribe only).
3. **Search your history** for `звонок` (“doorbell”). Select the quote, then click **Скачать** (Download) below the transcript. Choose TXT or Markdown for notes, or SRT or VTT for timed subtitles.

> Он сказал, что создал дверной **звонок**, работающий от Wi-Fi.
>
> <sub>“He said he’d built a Wi-Fi doorbell.” The banner shows the waveform of this [FLEURS recording](desktop/src-tauri/tests/fixtures/gigaam/README.md) from 1.858 to 6.142 seconds.</sub>

<details>
<summary><strong>Installation warnings and missing audio</strong></summary>

- If an installer from the [latest release](https://github.com/Tseende/svodka/releases/latest) lacks an Apple or Windows code signature, Gatekeeper or SmartScreen may show a warning or block launch. The `.sig` files and `latest.json` are for automatic updates.
- On macOS, grant **Microphone** access for your voice and **Screen Recording** access for system audio. Pasting dictation into other apps may require **Accessibility** access.
- When importing a video, Svodka reads the first audio track. If the file contains several tracks, check which one carries the conversation.

</details>

## Working with meetings

- **Record a call.** In **Звонки** (Calls), choose your microphone and the number of participants. For two-person calls, Svodka distinguishes your microphone from system audio by channel. For group calls and imported files, it separates speakers on your device.
- **See how much each person spoke.** For transcripts with speaker labels, select **Разговор** (Conversation) to see each participant’s speaking time, share of the conversation and word count.
- **Write up a meeting.** Connect OpenRouter or DeepSeek and choose **Договорённости по встрече: кто что делает** (Who does what). You can also create a template or ask the meeting chat “Which tasks still need a deadline?”
- **Dictate a reply.** Set a shortcut in **Настройки → Запись и диктовка** (Settings → Recording and dictation). Press it once to record and again to transcribe. Svodka can paste the result into the active field in another app.

## What leaves your device

For local processing, select **Настройки → Расшифровка → Локально · GigaAM** (Settings → Transcription → Local). If a provider is connected, turn off **Исправлять расшифровку** (Correct transcript) under **Облачные модели** (Cloud models). When enabled, correction sends text to the provider even in **Transcribe only** mode.

| Action | What the provider receives |
| --- | --- |
| Local transcription without correction, search or export | No meeting data. Svodka stores your history locally in SQLite. |
| Reports, meeting chat or transcript correction | OpenRouter or DeepSeek receives text. Chat also sends your question. |
| **Облако · Whisper** (Cloud) transcription | OpenRouter receives audio after you confirm the upload. |

## Run from source

Install Node.js 22, stable Rust, the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and the [FFmpeg build tools for your platform](desktop/README.md#run-from-source).

These commands use the `developer` branch, which includes the [updated LAME download URL](https://github.com/Tseende/svodka/commit/276cfaa3767e7dfc640b2ca0b31b36d003d7a6f6). Its interface may differ from the latest stable release.

```sh
git clone --branch developer https://github.com/Tseende/svodka.git
cd svodka
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

`prepare-runtime` builds FFmpeg and LAME and downloads ONNX Runtime and NeMo-Speech.cpp. Set `OPENSPEEK_DATA_DIR` before launch to keep development data separate.

<details>
<summary><strong>How Svodka works</strong> · from audio track to searchable quotes</summary>

![FFmpeg and on-device models turn a recording into a searchable transcript for export or an optional cloud report.](docs/images/svodka-pipeline-en.svg)

- The **[Next.js 15 and React 19 interface](desktop/ui)** runs in a Tauri 2 window. [Rust](desktop/src-tauri/src/main.rs) handles recording, keyboard shortcuts and the local API.
- **[Speech recognition](desktop/src-tauri/src/asr.rs)** runs through ONNX Runtime. Silero VAD detects speech and GigaAM v4 transcribes it. If [Nemotron 3](desktop/src-tauri/src/diarization.rs) can’t separate speakers, you still get the transcript.
- **[Search](desktop/src-tauri/src/store.rs)** uses SQLite FTS5. Each indexed line links to its meeting and timestamp. [Subtitle export](desktop/src-tauri/src/export.rs) uses the same segment boundaries.

The first Python and Electron prototype shipped with a roughly 220 MB installer. With Rust and Tauri, the <!-- svodka:sizes -->v1.1.0 installers range from 61 to 72 MB<!-- /svodka:sizes --> depending on the platform. The models download separately. You no longer need to install Python.

</details>

<details>
<summary><strong>Tests and packaging</strong></summary>

Once the runtime is ready, run these commands from the repository root.

```sh
npm --prefix desktop/ui test
cargo test --locked --manifest-path desktop/src-tauri/Cargo.toml
npm --prefix desktop run build
```

Build on the OS and architecture you intend to ship. Tauri writes the installers to `desktop/src-tauri/target/release/bundle/`.

[Speech recognition tests with seven recordings](desktop/README.md#verify-and-package) · [Implementation notes](desktop/IMPLEMENTATION.md) · [Signing and updates](desktop/SIGNING.md)

</details>

---

[Report a bug](https://github.com/Tseende/svodka/issues) · [Report a vulnerability privately](SECURITY.md) · [MIT license](LICENSE)

Models and third-party components have their own licenses.
