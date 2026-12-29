<h1 align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/svodka.svg#still">
    <img src="docs/images/svodka.svg" alt="Svodka" width="100%">
  </picture>
</h1>

<p align="center">
  <strong>Локальная расшифровка русской речи</strong><br>
  Svodka превращает звонки, аудио и видео в текст с таймкодами и метками говорящих.<br>
  После загрузки моделей распознавание работает офлайн, без API-ключа.
</p>

<p align="center">
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-windows-x86_64.exe"><img src="docs/images/download-windows.svg" alt="Скачать для Windows x64, EXE, 65 МБ"></a>
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-darwin-aarch64.dmg"><img src="docs/images/download-apple-silicon.svg" alt="Скачать для Mac с чипом Apple, DMG, 72 МБ"></a>
  <a href="https://github.com/Tseende/svodka/releases/download/v1.1.0/svodka-1.1.0-darwin-x86_64.dmg"><img src="docs/images/download-intel.svg" alt="Скачать для Mac с процессором Intel, DMG, 61 МБ"></a>
  <br>
  <sub><a href="https://github.com/Tseende/svodka/releases/tag/v1.1.0">Установщики v1.1.0 без подписи</a> · macOS 13.4+ · <a href="https://github.com/Tseende/svodka/releases">Релизы</a></sub>
</p>

<p align="center">
  <a name="en" href="README.en.md"><strong>English</strong></a> ·
  <a href="#быстрый-старт">Быстрый&nbsp;старт</a> ·
  <a href="#что-уходит-в-облако">Данные</a> ·
  <a href="#из-исходников">Сборка</a>
</p>

## Кто обновит тексты к пятнице?

Откройте поиск по встречам (<kbd>⌘</kbd>+<kbd>K</kbd> на Mac, <kbd>Ctrl</kbd>+<kbd>K</kbd> в Windows). Введите `тексты` и выберите цитату. В примере ниже Svodka подсвечивает ответ на `00:00:07` — тексты обновит **Максим**.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/search-dark.png">
    <img src="docs/images/search-light.png" width="100%" alt="Поиск по слову «тексты» в примере «План релиза». На отметке 00:00:07 участник говорит «Максим обновит тексты к пятнице».">
  </picture>
</p>

<details>
<summary><strong>Посмотреть демо за 20 секунд</strong> · от загрузки файла до экспорта</summary>

![Демо Svodka. Файл «План релиза.wav» превращается в расшифровку с двумя голосами и таймкодами.](docs/media/svodka-demo.gif)

[Скачать видео в MP4](docs/media/svodka-demo.mp4?raw=true)

</details>

## Быстрый старт

1. **[Установите Svodka](https://github.com/Tseende/svodka/releases/latest)** и дождитесь загрузки моделей. При первом запуске понадобится интернет, чтобы скачать около 245 МБ для распознавания речи и ещё 107 МБ для разделения голосов.
2. **Откройте вкладку «Файлы».** Сохраните [короткую запись на русском языке (OGG, 7 с)](desktop/src-tauri/tests/fixtures/gigaam/01-mono.ogg?raw=true), перетащите её в окно и нажмите **«Только расшифровать»**.
3. **Введите в поиске** `звонок`. Откройте цитату и нажмите **«Скачать»** под текстом. Для заметок выберите TXT или Markdown, для субтитров с таймкодами — SRT или VTT.

> Он сказал, что создал дверной **звонок**, работающий от Wi-Fi.
>
> <sub>На обложке — звуковая волна этой фразы из [записи FLEURS](desktop/src-tauri/tests/fixtures/gigaam/README.md) с 1,858 до 6,142 секунды.</sub>

<details>
<summary><strong>Предупреждения при установке и проблемы со звуком</strong></summary>

- Установщики [v1.1.0](https://github.com/Tseende/svodka/releases/tag/v1.1.0) не подписаны сертификатами Apple и Windows. Gatekeeper или SmartScreen могут предупредить об этом или заблокировать запуск. Файлы `.sig` и `latest.json` нужны для обновлений.
- На macOS дайте Svodka доступ к **Микрофону** для записи своего голоса и к **Записи экрана** для захвата системного звука. Для вставки диктовки в другие приложения может понадобиться **Универсальный доступ**.
- При импорте видео Svodka берёт первую звуковую дорожку. Если в файле несколько дорожек, проверьте, на какой из них записан разговор.

</details>

## На созвоне и после него

- **Запишите обе стороны звонка.** На вкладке **«Звонки»** выберите микрофон и число участников. В разговоре на двоих Svodka различает микрофон и системный звук по каналам. В групповых звонках и файлах голоса разделяет локальная модель.
- **Узнайте, кто сколько говорил.** Если у реплик есть метки говорящих, нажмите **«Разговор»**. Для каждого участника вы увидите время речи, его долю в разговоре и число слов.
- **Составьте протокол.** Подключите OpenRouter или DeepSeek. Выберите шаблон «Договорённости по встрече: кто что делает», создайте свой или спросите в чате встречи «Какие задачи остались без срока?»
- **Продиктуйте ответ.** В разделе **Настройки → Запись и диктовка** задайте сочетание клавиш. Нажмите один раз для записи, ещё раз для расшифровки. Svodka может вставить текст в активное поле другого приложения.

## Что уходит в облако

В этой ветке доступна [локальная обработка текста через Ollama](desktop/MEETINGS.md#локальные-отчёты-и-чат-с-ollama). Настройка находится в разделе **Модели ИИ**. При выборе Ollama и GigaAM расшифровка, вычитка, протокол и чат работают на компьютере. Ниже описана версия 1.1.0.

Для локальной расшифровки выберите **Настройки → Расшифровка → Локально · GigaAM**. Если подключён провайдер, отключите **«Исправлять расшифровку»** в разделе **«Облачные модели»**. При включённой правке текст уходит провайдеру даже в режиме **«Только расшифровать»**.

| Действие | Что получает провайдер |
| --- | --- |
| Локальная расшифровка без правки, поиск, экспорт | Никаких данных встречи. История хранится на компьютере в SQLite. |
| Отчёт, чат по встрече или правка текста | OpenRouter или DeepSeek получает текст. В чате провайдер также получает ваш вопрос. |
| Расшифровка в режиме **Облако · Whisper** | После подтверждения OpenRouter получает аудио. |

## Из исходников

Понадобятся Node.js 22, Rust stable, [системные зависимости Tauri](https://v2.tauri.app/start/prerequisites/) и [инструменты сборки FFmpeg для вашей ОС](desktop/README.md#run-from-source).

Команды ниже собирают версию для разработки. В ветке `developer` уже [исправлен адрес загрузки LAME](https://github.com/Tseende/svodka/commit/276cfaa3767e7dfc640b2ca0b31b36d003d7a6f6). Интерфейс может отличаться от v1.1.0.

```sh
git clone --branch developer https://github.com/Tseende/svodka.git
cd svodka
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

`prepare-runtime` собирает FFmpeg и LAME, загружает ONNX Runtime и NeMo-Speech.cpp. Чтобы хранить тестовые встречи отдельно, перед запуском задайте переменную `OPENSPEEK_DATA_DIR`.

<details>
<summary><strong>Как устроена Svodka</strong> · от аудиодорожки до поиска по цитатам</summary>

![Путь записи через FFmpeg, локальные модели и историю до экспорта или облачного отчёта](docs/images/svodka-pipeline-ru.svg)

- **[Интерфейс](desktop/ui)** на Next.js 15 и React 19 работает в окне Tauri 2. [Rust](desktop/src-tauri/src/main.rs) управляет записью, горячими клавишами и локальным API.
- **[Распознавание](desktop/src-tauri/src/asr.rs)** идёт через ONNX Runtime. Silero VAD находит участки речи, GigaAM v4 превращает их в текст. Если [Nemotron 3](desktop/src-tauri/src/diarization.rs) не смог разделить голоса, текст всё равно сохраняется.
- **[Поиск](desktop/src-tauri/src/store.rs)** использует SQLite FTS5. В индексе у каждой реплики есть связь с записью и таймкодом. [Экспорт](desktop/src-tauri/src/export.rs) использует те же границы реплик для субтитров.

Установщик первого прототипа на Python и Electron занимал около 220 МБ. После перехода на Rust и Tauri установщики v1.1.0 занимают 61–72 МБ в зависимости от платформы. Модели загружаются отдельно. Python больше не нужен.

</details>

<details>
<summary><strong>Тесты и сборка установщика</strong></summary>

Когда окружение готово, запустите тесты и сборку из корня репозитория.

```sh
npm --prefix desktop/ui test
cargo test --locked --manifest-path desktop/src-tauri/Cargo.toml
npm --prefix desktop run build
```

Собирайте установщик на целевой ОС и архитектуре. Готовые пакеты появятся в `desktop/src-tauri/target/release/bundle/`.

[Проверка распознавания на семи записях](desktop/README.md#verify-and-package) · [Устройство приложения](desktop/IMPLEMENTATION.md) · [Подписание и обновления](desktop/SIGNING.md)

</details>

---

[Сообщить об ошибке](https://github.com/Tseende/svodka/issues) · [Сообщить об уязвимости приватно](SECURITY.md) · [Лицензия MIT](LICENSE)

У моделей и сторонних компонентов свои лицензии. Отдельный загружаемый [CLI-движок TinyASR](desktop/tools/tinyasr-cli/README.md) лицензирован под GPL-3.0-or-later; веса модели TinyASR скачиваются с Hugging Face и имеют собственную лицензию GPL-3.0. Основной установщик их не содержит.
