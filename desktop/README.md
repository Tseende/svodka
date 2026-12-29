# svodka desktop

svodka uses Tauri 2, a Rust backend and a statically exported Next.js UI. Install Rust and Node.js. The macOS bundle requires macOS 13.4 or newer. The backend runs inside the desktop process and listens on a loopback port with a session token.

## Run from source

On macOS, install the Xcode command line tools and `pkgconf` (`brew install pkgconf`). On Windows, install [MSYS2](https://www.msys2.org/) and run `pacman -S --needed diffutils make mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-pkgconf` in its UCRT64 terminal. Set `OPENSPEEK_MSYS2_ROOT` if MSYS2 is installed outside `C:\msys64`.

Run these commands from the repository root:

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

Runtime preparation builds FFmpeg and LAME from pinned sources and stages ONNX Runtime and NVIDIA NeMo-Speech.cpp for the current OS and architecture. Packaged apps include the FFmpeg and LAME sources, license texts and build script. Set `OPENSPEEK_DATA_DIR` to an isolated data directory for development. At launch, `RMBOT_FFMPEG_PATH`, `ORT_DYLIB_PATH` and `OPENSPEEK_NEMO_SPEECH_PATH` can override the bundled paths.

In local transcription mode, svodka prepares GigaAM v4 on startup and then downloads the speaker model in the background. Once cached, both work offline. Audio and video imports are transcribed from the first audio stream. Reports, chat and optional transcript editing use the Ollama, OpenRouter or DeepSeek connection selected in Settings. Ollama runs separately on loopback. The app checks the selected model before sending text and never falls back to a cloud provider. Cloud transcription uses OpenRouter and falls back to local GigaAM if both Whisper models fail.

Speaker diarization uses `nvidia/Nemotron-3-Diarization` through the native NeMo-Speech.cpp CLI. The 107 MB Q8_0 GGUF is cached by pinned revision and SHA-256. If background preparation has not finished, the speaker analysis waits for the model while speech recognition proceeds. Uploaded audio and video files are diarized automatically. Call recordings use channel labels for two participants and Nemotron for three or more: the microphone stays `Микрофон`, while the system channel is split into `Собеседник 1`, `Собеседник 2` and so on. A group call recorded as one mix gets neutral `Участник N` labels. Diarization runs locally; a failure keeps the transcript and adds a warning instead of sending audio to the cloud.

Local transcription and speaker diarization automatically try the platform accelerator first and use CPU on platforms without a supported accelerator. Apple Silicon builds offer Core ML for GigaAM and Metal for Nemotron. On Windows x64, the default is CPU. DirectML is eligible when adapter 0 has at least 4 GiB of dedicated video memory and the driver reports a peak memory bandwidth of at least 128 GB/s (decimal). Missing or zero bandwidth selects CPU before any GPU worker starts. These are conservative hardware thresholds, not measured inference speeds. Because Vulkan device numbering may differ from DXGI on hybrid laptops, Nemotron uses Vulkan only when all enumerated hardware adapters meet the thresholds. Accelerated inference runs in a child process. If it fails, svodka retries that stage on CPU and reports the backend used.

On macOS, grant Microphone to record speech, Screen Recording to capture system audio and Accessibility to paste dictation into other apps.

## Recover an interrupted meeting

Svodka writes microphone and system audio to separate local PCM files in the app data folder under `recordings`. During a meeting it requests a disk sync every two seconds. A sudden shutdown can still lose buffered audio. Dictation does not use this recovery journal.

On the next launch, Svodka assembles interrupted recordings into stereo WAV files and marks them as partial under **Незавершённые записи**. Recovery runs locally. Use the download icon to keep an independent WAV before processing. A complete transcription releases the managed audio after the transcript is saved. Partial transcriptions keep the audio for another attempt. Deleting a draft can also delete its linked history, as described in the confirmation dialog.

If assembly fails, free up disk space and restart Svodka. Leave the recording files and history database together. One hour of stereo audio uses about 660 MiB, with up to twice that space needed while creating the WAV.

## Verify and package

```sh
npm --prefix desktop run prepare-runtime
npm --prefix desktop/ui run build
npm --prefix desktop/ui test
cargo clippy --locked --manifest-path desktop/src-tauri/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --locked --manifest-path desktop/src-tauri/Cargo.toml --features asr-e2e
npm --prefix desktop run build
```

Tauri writes bundles under `src-tauri/target/release/bundle`. Build on the OS and architecture you intend to ship.

The ASR test runs the real HTTP upload and GigaAM pipeline using [seven goldens from public Russian speech](src-tauri/tests/fixtures/gigaam/README.md). Run runtime preparation first. The test downloads verified model weights into its isolated data directory. Set `OPENSPEEK_TEST_MODEL_CACHE` to an existing GigaAM v4 model directory to reuse its assets.

Real diarization checks are ignored by default because they need the bundled NeMo-Speech runtime and a labelled recording. Run them explicitly:

```sh
OPENSPEEK_TEST_MODEL_CACHE="$HOME/Library/Application Support/com.openspeek.desktop/models/gigaam-v4" \
OPENSPEEK_TEST_DIARIZATION_MODEL="/path/to/Nemotron-3-Diarization.q8_0.gguf" \
OPENSPEEK_TEST_VIDEO="/path/to/three-speakers.mp4" \
OPENSPEEK_TEST_CALL_WAV="/path/to/stereo-call.wav" \
OPENSPEEK_TEST_MIC_ONLY_WAV="/path/to/mic-only.wav" \
cargo test --locked --features asr-e2e \
  --manifest-path desktop/src-tauri/Cargo.toml -- --ignored
```

The model and runtime licenses are included under `src-tauri/licenses/nemotron-3-diarization` and inside the bundled `nemo-speech/share/licenses` directory.

svodka stores API keys in macOS Keychain or Windows Credential Manager. Application logs are written to the platform log directory as `openspeek.log`. [Signing and notarization](SIGNING.md)

### Optional local TinyASR

Settings → Transcription lets you select GigaAM v4 (default) or TinyASR INT4
(Russian, English, Ukrainian; fixed language per recording). In release builds,
"Скачать TinyASR" installs an independently distributed GPL CLI and pinned model
weights (~35–37 MiB total). Both are optional; no model or CLI is bundled or obtained
on startup. The executable's exact SHA-256 and length are embedded by the release
workflow, weights are verified against upstream pinned hashes, and the settings
screen links to the corresponding GPL source and model license. The separate CLI
has its own [source and licensing instructions](tools/tinyasr-cli/README.md).
The release workflow prepares all three platforms and a draft only; public distribution
requires review of GPL obligations, actual native tests and OS signing/notarization as applicable.
