# Signed release builds

`npm run build` remains the local and CI test build; its artifacts are not release-signed. Run `npm run build:signed` on the target operating system only after installing the signing identity and configuring credentials below. The command validates inputs before preparing the runtime, builds only the platform installer, and fails if signing or notarization fails. It invokes Tauri's normal build and does not publish artifacts. Do not put credentials in the repository or PR jobs.

## macOS DMG

Install a **Developer ID Application** certificate and private key in the build user's keychain. Set `APPLE_SIGNING_IDENTITY` to the identity name shown by `security find-identity -v -p codesigning`. Configure either all of `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), and `APPLE_TEAM_ID`, or all of `APPLE_API_ISSUER`, `APPLE_API_KEY`, and `APPLE_API_KEY_PATH` for App Store Connect. Then run `npm run build:signed` from `desktop/`. Tauri signs and submits for notarization and waits to staple the ticket. This operation contacts Apple and requires valid credentials; it has not been exercised by the preparation work.

## Windows NSIS

Import the code-signing certificate and private key into the current user's certificate store. Set `WINDOWS_CERTIFICATE_THUMBPRINT` to its SHA-1 thumbprint and `WINDOWS_TIMESTAMP_URL` to the certificate provider's RFC 3161 timestamp service URL, then run `npm run build:signed` from `desktop/`. The command supplies Tauri with SHA-256 as the digest algorithm. The Windows signing tools and the certificate must be available to the build user. This path has not been exercised with a certificate.

See the official Tauri guides for [macOS signing and notarization](https://v2.tauri.app/distribute/sign/macos/) and [Windows code signing](https://v2.tauri.app/distribute/sign/windows/).

## Сборка через GitHub Releases

Обычные CI-сборки из веток остаются тестовыми: без упакованного автообновления и без секретов выпуска. Стабильный workflow **Prepare svodka release** запускается только на теге `v<версия>`, который указывает на коммит из `main`. Версия должна совпадать в `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` и `src-tauri/Cargo.lock`. Не используйте теги от прежних проектов, если они сохранились в локальном клоне.

Workflow собирает три платформы: Apple Silicon, Intel Mac и Windows x64. Перед загрузкой черновика он проверяет подпись и подписанную версию каждого пакета обновления. В черновик попадают обычные установщики, пакеты обновления, их подписи и `latest.json`. Повторный запуск разрешён только пока релиз остаётся черновиком. Обновления доступны пользователям только после публикации стабильного релиза.

Для стабильного выпуска нужны публичный репозиторий, переменная `OPENSPEEK_UPDATE_PUBLIC_KEY` и закрытый ключ в защищённом GitHub Actions environment `release`. Выпуск без ключа невозможен.

1. В настройках репозитория создайте environment `release`. Разрешите деплой только с релизных тегов `v*.*.*`. Отдельным ruleset запретите обновление и удаление этих тегов и ограничьте их создание доверенными сопровождающими. Не добавляйте ключ на уровень всего репозитория.
2. Если ключ для этого канала уже существует, используйте его. Иначе создайте новый ключ Tauri локально вне рабочей папки и сохраните резервную копию закрытого ключа в защищённом хранилище. После первого релиза нельзя просто заменить пару: предыдущие версии доверяют исходному публичному ключу.
3. В переменную Actions репозитория `OPENSPEEK_UPDATE_PUBLIC_KEY` положите содержимое файла `.pub`. В секреты environment `release` положите содержимое закрытого ключа (`TAURI_SIGNING_PRIVATE_KEY`) и пароль ключа, если он задан (`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Не передавайте закрытый ключ через чат или репозиторий.
4. Создайте новый релизный тег после слияния в `main`. Для повторного запуска используйте `gh workflow run release-openspeek-desktop.yml --ref v<версия>`.

Чтобы workflow также подписывал установщики средствами ОС, установите переменную `OPENSPEEK_SIGN_OS=true`:

- macOS — секреты environment `release`: `APPLE_CERTIFICATE` (Developer ID Application в виде .p12 в Base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` и `APPLE_TEAM_ID`.
- Windows — секреты того же environment `WINDOWS_CERTIFICATE` (.pfx в Base64), `WINDOWS_CERTIFICATE_PASSWORD` и переменная репозитория `WINDOWS_TIMESTAMP_URL`. Для этого пути нужен экспортируемый закрытый ключ в сертификате.

Подпись Tauri для обновлений не заменяет Developer ID и нотарификацию macOS или Authenticode Windows. Если подпись ОС не настроена, черновик помечается соответствующей заметкой. Перед публичным релизом проверьте установку на чистой машине каждой поддерживаемой платформы.

## Описание релиза и кнопки скачивания

**Prepare svodka release** выбирает предыдущую опубликованную стабильную версию из истории тега. В черновик попадают до 12 изменений приложения, сначала явные заметки и коммиты `feat`, `fix` и `perf`. Для служебного релиза без изменений приложения используются остальные коммиты. В каждом языковом разделе есть прямые ссылки на Windows x64, Mac Apple Silicon и Mac Intel. В конце описания есть ссылка на полное сравнение версий.

Параллельно со сборкой отдельное задание с правом чтения загружает Qwen3 4B Instruct и llama.cpp (около 2,5 ГБ) и проверяет SHA-256. Модель группирует до 24 заголовков коммитов и составляет краткие парные заметки. Если модель недоступна или её ответ не проходит проверку, Bergamot переводит отдельные заголовки. Все переводы выполняются на сервере сборки без внешнего API. В установщики эти модели не входят.

Готовые заметки имеют приоритет. Если задана только одна языковая версия, Bergamot переведёт её на второй язык. Для точной формулировки можно добавить в конце сообщения коммита одну или обе строки после пустой строки.

```text
Release-Note-Ru: Теперь в настройках можно искать по названию параметра.
Release-Note-En: You can now search settings by name.
```

Перед публикацией проверьте машинный перевод в черновике. Повторная сборка сохраняет правки в списке изменений, пока остаются служебная метка и те же параметры установщиков. Публикация остаётся отдельным действием.

После публикации **Sync release downloads** сверяет имена, адреса и размеры всех трёх файлов последнего стабильного релиза. Скрипт обновляет блоки `svodka:downloads` и `svodka:sizes` в обоих README и размеры на трёх кнопках SVG. Если есть изменения, workflow создаёт PR в `main` и сливает его с проверкой SHA своего коммита. Нужна настройка GitHub Actions **Allow GitHub Actions to create and approve pull requests**. Действуют обычные правила защиты ветки. Для повторной синхронизации запустите **Sync release downloads** вручную на `main`. При совпадении ссылок и размеров новый PR не создаётся.

Для проверки из корня репозитория выполните `npm ci --ignore-scripts --prefix desktop/scripts/release-notes` и `node --test desktop/scripts/release*.test.cjs`.

## Проверка обновления

Старые тестовые сборки без апдейтера не обновятся сами: нужно один раз установить сборку со встроенным ключом. Для проверки перехода установите прежнюю сборку с этим ключом, затем проверьте наличие новой подписанной версии, скачивание, блокировку установки при активной записи и успешное обновление после остановки записи. После перезапуска проверьте версию и сохранность истории/настроек. Повторите на Windows, Mac Intel и Mac Apple Silicon. Для локальной проверки в CI есть `node --test desktop/scripts/release.test.cjs`; она проверяет подпись, версию и реакцию на подмену, но не заменяет установку на устройствах.
