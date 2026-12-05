# svodka

svodka записывает встречи и диктовку, расшифровывает звук из аудио и видео и помогает готовить отчёты. Настольное приложение использует Tauri 2, Rust и Next.js. Локальная расшифровка GigaAM v4 работает офлайн после первой загрузки модели. Говорящих в видео и групповых звонках разделяет локальный Nemotron 3 Diarization.

## Запуск из исходников

```sh
npm ci --prefix desktop
npm ci --prefix desktop/ui
npm --prefix desktop run prepare-runtime
npm --prefix desktop run dev
```

[Требования, тесты и сборка для macOS и Windows](desktop/README.md) · [Устройство приложения](desktop/IMPLEMENTATION.md)

## Ветки

Разработка идёт в `developer`. Для релиза перенесите проверенные изменения в `main` через pull request и поставьте тег `v<версия>` на коммит из `main`.
