# Svodka

**Сделайте расшифровку встречи, аудио или видео, не отправляя запись в облако.**<br>
**Transcribe meetings, audio, and video without sending the recording to the cloud.**

Windows x64 · macOS 13.4+ (Apple Silicon / Intel)

[Русский](#ru) · [English](#en) · [GitHub Releases](https://github.com/Tseende/svodka/releases)

<a name="ru"></a>

## Русский

Svodka записывает звонки, расшифровывает аудио и видео и позволяет найти нужную реплику по тексту и таймкоду. Аудио можно обработать целиком на устройстве. После первой загрузки моделей для этого не нужны интернет, API-ключ или отдельный сервер.

- **Запись и импорт:** микрофон и системный звук, аудио- и видеофайлы, диктовка по горячей клавише.
- **Текст, с которым можно работать:** метки говорящих, таймкоды, поиск по истории и экспорт в TXT, Markdown, SRT или VTT. Субтитры доступны, если у записи есть таймкоды.
- **Отчёт и чат по встрече:** необязательные облачные функции через OpenRouter или DeepSeek.

### Как попробовать

1. Скачайте установщик из [Releases](https://github.com/Tseende/svodka/releases), если он уже опубликован: `.exe` для Windows или `.dmg` для вашей версии Mac. Если релиза ещё нет, [запустите из исходников](#ru-source).
2. Откройте аудио или видео и нажмите **«Только расшифровать»**. Для первой загрузки моделей нужен интернет.
3. Откройте результат: найдите фразу в расшифровке или экспортируйте текст и субтитры.

На macOS для захвата системного звука нужно разрешение **«Запись экрана»**, для записи голоса — доступ к микрофону.

### Как это работает

![Путь записи в Svodka: локальная обработка аудио, расшифровка, история и необязательный облачный отчёт](docs/images/svodka-pipeline-ru.svg)

Из видео извлекается первая звуковая дорожка. **GigaAM v4** переводит речь в текст, а **Nemotron 3** разделяет говорящих в загруженных файлах и групповых звонках от трёх участников. В звонке на двоих Svodka различает микрофон и собеседника по каналам. Если модель разделения речи не сработает, расшифровка всё равно останется доступна.

| Режим | Что отправляется провайдеру |
| --- | --- |
| Локальная расшифровка | Ничего: запись обрабатывается на устройстве, история хранится в SQLite. |
| Облачная расшифровка | Аудио в OpenRouter, только если выбран облачный режим и подтверждена отправка. |
| Отчёт и чат | Текст встречи в OpenRouter или DeepSeek, в том числе если расшифровка была локальной. |

### Почему я переписал приложение

Первый прототип я собрал летом 2026 года на **Python и Electron**. Он позволил проверить сценарий целиком, но установщик был тяжёлым: вместе с приложением шёл Chromium, а Python-библиотеки приходилось докачивать. В простое прототип тоже потреблял больше памяти.

Я перенёс приложение на **Rust и Tauri 2**, с интерфейсом на **Next.js**. Установленной версии больше не нужен Python. В моём сравнении двух сборок размер установщика сократился **примерно с 220 до 60 МБ**. Это сравнение установщиков: веса локальных моделей скачиваются отдельно.

Главная архитектурная развилка: всё необходимое для получения текста работает локально, а отчёты и чат можно подключить отдельно. При сбое аппаратного ускорения Svodka повторяет локальную обработку на CPU.

### Что проверено

[GitHub Actions](https://github.com/Tseende/svodka/actions/runs/47702334386) прогнал тесты и собрал установщики для **Windows x64, macOS Apple Silicon и macOS Intel**. Один из тестов проверяет загрузку файла и реальную расшифровку GigaAM на [семи аудио- и видеопримерах русской речи](desktop/src-tauri/tests/fixtures/gigaam/README.md).

<a name="ru-source"></a>

### Запуск из исходников

Нужны Node.js 22, Rust stable, [системные зависимости Tauri 2](https://v2.tauri.app/start/prerequisites/) и [инструменты сборки FFmpeg](desktop/README.md#run-from-source). Работайте из корня ветки с каталогом `desktop/`. Если его ещё нет в `main`, используйте ветку [`developer`](https://github.com/Tseende/svodka/tree/developer).

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

[Тесты и упаковка](desktop/README.md) · [Устройство приложения](desktop/IMPLEMENTATION.md) · [Сообщить о проблеме](https://github.com/Tseende/svodka/issues)

---

<a name="en"></a>

## English

Svodka records calls, transcribes audio and video, and helps you find the exact moment someone said something. It can process the entire recording on your device. Once the local models are downloaded, you don’t need an internet connection, an API key, or a separate server to transcribe.

- **Record and import:** capture the microphone and system audio, open audio and video files, or dictate with a keyboard shortcut.
- **Work with the transcript:** speaker labels, timestamps, searchable history, and export to TXT, Markdown, SRT, or VTT. Subtitle export requires timing data.
- **Get a report or ask about the meeting:** optional cloud features powered by OpenRouter or DeepSeek.

### Try it

1. Download an installer from [Releases](https://github.com/Tseende/svodka/releases) when available: `.exe` for Windows or the `.dmg` that matches your Mac. If no release has been published, [run from source](#en-source).
2. Open an audio or video file and choose the transcript-only action. The first model download requires an internet connection.
3. Open the result to find a phrase, export the text, or save subtitles.

On macOS, grant **Screen Recording** permission to capture system audio and **Microphone** permission to record your voice.

### How it works

![Recording workflow in Svodka: on-device processing, transcript and local history, and optional cloud reports](docs/images/svodka-pipeline-en.svg)

Svodka extracts the first audio track from imported video. **GigaAM v4** turns speech into text, and **Nemotron 3** separates speakers in imported files and calls with three or more participants. For a two-person call, the microphone and the other side are identified by their audio channels. If speaker separation fails, the transcript is still available.

| Mode | What is sent to a provider |
| --- | --- |
| Local transcription | Nothing: the recording is processed on-device, and history is stored in SQLite. |
| Cloud transcription | Audio goes to OpenRouter only if you select cloud mode and confirm the upload. |
| Reports and chat | Meeting text goes to OpenRouter or DeepSeek, including when you transcribed the recording locally. |

### Why I rewrote it

I built the first prototype in summer 2026 with **Python and Electron**. It let me test the workflow end to end, but the installer bundled Chromium, Python packages had to be downloaded separately, and the prototype used more memory at idle.

I rewrote the desktop app in **Rust and Tauri 2**, with a **Next.js** interface. The installed app no longer needs Python. In my comparison of two builds, installer size dropped **from about 220 MB to about 60 MB**. That is the installer size only; local model weights are downloaded separately.

The key design choice was to keep everything needed to produce the transcript on-device and make reports and chat optional. If hardware acceleration fails, Svodka retries local processing on the CPU.

### What’s been tested

[GitHub Actions](https://github.com/Tseende/svodka/actions/runs/47702334386) ran the tests and packaged installers for **Windows x64, macOS Apple Silicon, and macOS Intel**. One test exercises file upload and real GigaAM transcription on [seven Russian speech audio and video samples](desktop/src-tauri/tests/fixtures/gigaam/README.md).

<a name="en-source"></a>

### Run from source

You’ll need Node.js 22, stable Rust, the [Tauri 2 system prerequisites](https://v2.tauri.app/start/prerequisites/) and the [FFmpeg build tools](desktop/README.md#run-from-source). Run these commands from the root of a branch containing `desktop/`. If it isn’t in `main` yet, use [`developer`](https://github.com/Tseende/svodka/tree/developer).

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

[Tests and packaging](desktop/README.md) · [Implementation notes](desktop/IMPLEMENTATION.md) · [Report an issue](https://github.com/Tseende/svodka/issues)

---

**Автор / Author:** [Jean Petkov](https://github.com/Tseende) · **Лицензия / License:** [MIT](LICENSE)<br>
У моделей и сторонних компонентов свои лицензии. / Models and third-party components have their own licenses.
