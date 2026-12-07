# Signed release builds

`npm run build` remains the local and CI test build; its artifacts are not release-signed. Run `npm run build:signed` on the target operating system only after installing the signing identity and configuring credentials below. The command validates inputs before preparing the runtime, builds only the platform installer, and fails if signing or notarization fails. It invokes Tauri's normal build and does not publish artifacts. Do not put credentials in the repository or PR jobs.

## macOS DMG

Install a **Developer ID Application** certificate and private key in the build user's keychain. Set `APPLE_SIGNING_IDENTITY` to the identity name shown by `security find-identity -v -p codesigning`. Configure either all of `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), and `APPLE_TEAM_ID`, or all of `APPLE_API_ISSUER`, `APPLE_API_KEY`, and `APPLE_API_KEY_PATH` for App Store Connect. Then run `npm run build:signed` from `desktop/`. Tauri signs and submits for notarization and waits to staple the ticket. This operation contacts Apple and requires valid credentials; it has not been exercised by the preparation work.

## Windows NSIS

Import the code-signing certificate and private key into the current user's certificate store. Set `WINDOWS_CERTIFICATE_THUMBPRINT` to its SHA-1 thumbprint and `WINDOWS_TIMESTAMP_URL` to the certificate provider's RFC 3161 timestamp service URL, then run `npm run build:signed` from `desktop/`. The command supplies Tauri with SHA-256 as the digest algorithm. The Windows signing tools and the certificate must be available to the build user. This path has not been exercised with a certificate.

See the official Tauri guides for [macOS signing and notarization](https://v2.tauri.app/distribute/sign/macos/) and [Windows code signing](https://v2.tauri.app/distribute/sign/windows/).

## Сборка через GitHub Releases

Workflow **Prepare svodka release** запускается на теге `v<версия>`. Версия должна совпадать в `src-tauri/tauri.conf.json` и `src-tauri/Cargo.toml`, а `Cargo.lock` должен содержать ту же версию приложения. Workflow собирает DMG для Apple Silicon и Intel, а также NSIS для Windows x64, затем загружает весь комплект в один черновик. После проверки опубликуйте этот черновик как стабильный релиз. GitHub Actions может запустить workflow повторно для того же тега, пока релиз остаётся черновиком.

Для пробного черновика запустите workflow на теге через GitHub CLI. На `main` к этому моменту должен быть файл workflow, а тег должен указывать на коммит из её истории.

```sh
gh workflow run release-openspeek-desktop.yml --ref v1.0.0 -f allow_installer_only=true
```

Для автоматических запусков на тегах ту же возможность даёт переменная Actions `OPENSPEEK_ALLOW_INSTALLER_ONLY=true`. Если локальный `v1.0.0` относится к старому проекту, создайте релизный тег из отдельного клона `svodka`.

Чтобы workflow подписывал установщики и отправлял сборки macOS на нотарификацию, установите `OPENSPEEK_SIGN_OS=true`:

- macOS — секреты `APPLE_CERTIFICATE` (Developer ID Application в виде .p12 в Base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD` и `APPLE_TEAM_ID`.
- Windows — секреты `WINDOWS_CERTIFICATE` (.pfx в Base64), `WINDOWS_CERTIFICATE_PASSWORD` и переменная `WINDOWS_TIMESTAMP_URL`. Для этого пути нужен экспортируемый закрытый ключ в сертификате. Runner импортирует его в хранилище текущего пользователя и определяет отпечаток.

Перед публикацией проверьте подписи и установку обновления на обеих ОС.

## Настройка автообновления

Для приватного исходного репозитория укажите отдельный **публичный** репозиторий с релизами. Его можно инициализировать одним README. Хранить там исходный код svodka не требуется. В настройках Actions исходного репозитория добавьте:

| Тип | Имя | Значение |
| --- | --- | --- |
| Variable | `OPENSPEEK_RELEASE_REPO` | `владелец/репозиторий` для релизов. Для публичного исходного репозитория можно оставить пустым. |
| Secret | `OPENSPEEK_RELEASE_TOKEN` | Для отдельного репозитория нужен токен GitHub с доступом `Contents: Read and write` к этому репозиторию. |
| Variable | `OPENSPEEK_UPDATE_PUBLIC_KEY` | Содержимое открытого ключа Tauri (`.pub`). |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | Содержимое закрытого ключа Tauri. Храните резервную копию вне GitHub. |
| Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Пароль ключа, если он задан. |

Ключи создаются локально командой `npx tauri signer generate -w ~/.tauri/openspeek.key` из каталога `desktop`. Для установки обновлений нужен тот же открытый ключ, который был встроен в предыдущую сборку. Workflow создаёт `latest.json` из подписей готовых пакетов. Публичный манифест и все пакеты должны быть доступны до того, как релиз станет последним стабильным.

Пользователи старой версии без апдейтера устанавливают первую сборку с апдейтером вручную. При проверке следующей версии дождитесь загрузки обновления, проверьте, что активная запись блокирует установку, затем завершите запись и нажмите «Обновить». После перезапуска система должна показать новую версию. Проверьте этот переход на macOS и Windows.
