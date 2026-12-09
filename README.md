<h1 align="center">Svodka</h1>

<p align="center"><strong>Запишите разговор. Найдите нужную реплику. Проверьте договорённость.</strong><br>
Record a conversation. Find the exact words. Check what was agreed.</p>

<p align="center">Windows x64 · macOS 13.4+ (Apple Silicon / Intel) · MIT</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-stable-A44D28?style=flat&amp;logo=rust&amp;logoColor=white" alt="Rust stable">
  <img src="https://img.shields.io/badge/Tauri-2-1C6880?style=flat&amp;logo=tauri&amp;logoColor=white" alt="Tauri 2">
  <img src="https://img.shields.io/badge/Next.js-15-282C3B?style=flat&amp;logo=nextdotjs&amp;logoColor=white" alt="Next.js 15">
  <img src="https://img.shields.io/badge/SQLite-local-285E81?style=flat&amp;logo=sqlite&amp;logoColor=white" alt="SQLite local storage">
  <img src="https://img.shields.io/badge/FFmpeg-audio-2F6E52?style=flat&amp;logo=ffmpeg&amp;logoColor=white" alt="FFmpeg audio processing">
  <img src="https://img.shields.io/badge/GigaAM-v4-654FA1?style=flat" alt="GigaAM v4 speech recognition">
</p>

<p align="center">
  <a href="https://github.com/Tseende/svodka/releases"><strong>Скачать / Releases</strong></a> ·
  <a href="#ru">Русский</a> · <a href="#en">English</a> ·
  <a href="https://github.com/Tseende/svodka/issues">Issues</a>
</p>

<p align="center"><img src="docs/media/svodka-demo.gif" alt="Перетащите запись встречи в Svodka и получите расшифровку с таймкодами / Drop a meeting recording into Svodka and get a timestamped transcript"></p>

<p align="center"><a href="docs/media/svodka-demo.mp4?raw=true">Видео на 20 секунд / 20-second video (MP4)</a><br>
<sub>Локальная расшифровка вымышленной встречи · On-device transcription of a fictional meeting</sub></p>

<a name="ru"></a>

## Русский

**Svodka** записывает созвоны и расшифровывает аудио и видео на компьютере. После первой загрузки моделей для локальной расшифровки не нужны интернет или API-ключ. Если нужен протокол встречи, можно отдельно подключить OpenRouter или DeepSeek.

### Что можно сделать

- **Записать созвон или открыть файл.** Запись захватывает микрофон и системный звук. Можно также импортировать готовое аудио или видео. Диктовка по горячей клавише включается отдельно.
- **Найти, кто и что сказал.** Расшифровка сохраняет таймкоды и метки говорящих. По истории можно искать фразы; текст и субтитры можно экспортировать в TXT, Markdown, SRT и VTT. Для субтитров нужны таймкоды.
- **Подготовить отчёт.** Выберите готовый шаблон под задачу: итоги встречи, 1:1, онбординг, интервью или сбор требований. Можно добавить свой шаблон или задать вопрос по встрече в чате. Эти функции требуют подключения провайдера.

### Быстрый старт

1. Откройте [Releases](https://github.com/Tseende/svodka/releases) и выберите установщик: `.exe` для Windows x64, `.dmg` для Mac с чипом Apple (M‑серия) или Intel. Если готового релиза ещё нет, [запустите из исходников](#ru-source).
2. Импортируйте аудио или видео и нажмите **«Только расшифровать»**. При первом запуске нужен интернет для загрузки локальных моделей.
3. Откройте расшифровку, найдите нужный фрагмент или экспортируйте результат. Хотите оставить обработку на устройстве? Не включайте облачную расшифровку и облачную правку текста.

Для записи на macOS разрешите доступ к микрофону и **«Запись экрана»** для системного звука. Для вставки диктовки в другие приложения может понадобиться разрешение **«Универсальный доступ»**.

### Что остаётся на устройстве

| Режим | Какие данные отправляются провайдеру |
| --- | --- |
| Локальная расшифровка без облачной правки | Никакие данные встречи. Аудио обрабатывается на устройстве, история хранится в локальной SQLite. |
| Облачная расшифровка | Аудио передаётся OpenRouter после выбора облачного режима и подтверждения отправки. |
| Отчёт, чат или включённая правка расшифровки | Текст отправляется настроенному провайдеру. Если облачная правка включена, она может работать и в режиме «Только расшифровать», даже когда аудио распознано локально. |

### Как устроена Svodka

![Схема обработки: запись или файл, локальная расшифровка, история и необязательный облачный отчёт](docs/images/svodka-pipeline-ru.svg)

**GigaAM v4** расшифровывает речь, **Silero VAD** помогает выделить участки со звуком речи, **Nemotron 3** разделяет говорящих в импортированных записях и групповых звонках. В звонке на двоих микрофон и собеседник различаются по каналам. Если разделение спикеров не сработало, текст всё равно сохраняется. Из импортированного видео используется первая звуковая дорожка.

Первый рабочий прототип я собрал летом 2026 года на **Python и Electron**. Установщик включал Chromium, а Python-библиотеки нужно было загружать отдельно. После перехода на **Rust, Tauri 2 и Next.js** установщик в моём сравнении уменьшился **примерно с 220 до 60 МБ**. Это размер установщика, а не приложения с моделями: веса загружаются отдельно. Пользователю не нужно устанавливать Python.

<a name="ru-source"></a>

### Из исходников

Понадобятся Node.js 22, Rust stable и [системные зависимости Tauri](https://v2.tauri.app/start/prerequisites/). Перед запуском настройте [инструменты сборки FFmpeg для вашей ОС](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/README.md#run-from-source). Откройте ветку [`release/svodka-public-v1`](https://github.com/Tseende/svodka/tree/release/svodka-public-v1) и выполните команды из корня репозитория:

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

[Тесты и упаковка](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/README.md#verify-and-package) · [Устройство приложения](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/IMPLEMENTATION.md) · [Подписание и обновления](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/SIGNING.md)

---

<a name="en"></a>

## English

**Svodka** records calls and transcribes audio and video on your computer. Once the models are downloaded, local transcription does not need an internet connection or an API key. Connect OpenRouter or DeepSeek separately if you want meeting reports or other optional AI features.

### What you can do

- **Record or import.** Capture your microphone and system audio during a call, or open an existing audio or video file. Hotkey dictation is opt-in.
- **Find what was said.** Work with timestamped, speaker-labeled transcripts, search past meetings, or export to TXT, Markdown, SRT, and VTT. Subtitle export requires timestamps.
- **Write up a meeting.** Use built-in templates for meeting notes, one-on-ones, onboarding, interviews, or requirements sessions. Add your own template or ask the meeting chat a question. These features require a connected provider.

### Quick start

1. Open [Releases](https://github.com/Tseende/svodka/releases) and choose an installer: `.exe` for Windows x64 or the matching `.dmg` for Apple Silicon or Intel. If no release has been published, [run from source](#en-source).
2. Import an audio or video file and choose the transcript-only action. The first run needs internet access to download the local models.
3. Open the transcript, find a passage, or export your result. To keep the processing on your device, leave cloud transcription and cloud transcript correction off.

On macOS, grant Microphone access to capture your voice and Screen Recording access to capture system audio. Pasting dictation into other apps may require Accessibility access.

### What leaves the device

| Mode | Data sent to a provider |
| --- | --- |
| Local transcription without cloud correction | No meeting data. Audio is processed on your device and history is stored in local SQLite. |
| Cloud transcription | Audio goes to OpenRouter only after you select cloud mode and confirm the upload. |
| Reports, meeting chat, or transcript correction | Text goes to the configured provider. When enabled, cloud correction can run even in transcript-only mode after local audio recognition. |

### How it works

![Processing flow: recording or file, local transcription, history and optional cloud reports](docs/images/svodka-pipeline-en.svg)

**GigaAM v4** recognizes speech, **Silero VAD** detects speech regions, and **Nemotron 3** separates speakers on imported recordings and group calls. In two-person calls, the microphone and the other side are identified by their audio channels. If speaker separation fails, the transcript remains available. Video imports use the first audio track.

I built the first working prototype in summer 2026 with **Python and Electron**. The installer included Chromium and the Python libraries had to be downloaded separately. Swapping the stack for **Rust, Tauri 2, and Next.js** brought the installer in my comparison **from about 220 MB to 60 MB**. That is the installer size, not the size with model weights. Users no longer need to install Python.

<a name="en-source"></a>

### Run from source

You’ll need Node.js 22, stable Rust, and the [Tauri system prerequisites](https://v2.tauri.app/start/prerequisites/). Set up the [FFmpeg build tools for your platform](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/README.md#run-from-source). Check out [`release/svodka-public-v1`](https://github.com/Tseende/svodka/tree/release/svodka-public-v1) and run these commands from the repository root:

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

[Tests and packaging](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/README.md#verify-and-package) · [Implementation notes](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/IMPLEMENTATION.md) · [Signing and updates](https://github.com/Tseende/svodka/blob/release/svodka-public-v1/desktop/SIGNING.md)

---

**Лицензия / License:** [MIT](LICENSE)<br>
У моделей и сторонних компонентов свои лицензии. / Models and third-party components have their own licenses.
