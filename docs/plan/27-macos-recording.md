# Пачка 27 — macOS: поток кадров, метки, приёмка записи

Зависит от: 24 | Стенд: `betals-mac` (macOS 26, x86_64) | Волна 2, шаг 11, параллельно с 25, 26, 28

## Цель
На macOS запись идёт через ScreenCaptureKit с нужной частотой, метки стоят
на месте клика на Retina и без, поле пароля даёт `protected`.

## Прочитать
- [README.md](README.md) — D5, D18, D21–D24.
- [contracts.md](contracts.md) §1, §8 (`frames`), §12.
- [platform-notes.md](platform-notes.md) — раздел macOS.
- `crates/guiro-macos/src/` — захват ScreenCaptureKit из 14.

## Задачи
1. Замер опроса `screenshot` (23, п. 2): fps, CPU, задержка `act` во время
   записи. Если < 9 fps или `act` медленнее на > 50 мс — родной поток
   `SCStream` (окно или дисплей, `minimumFrameInterval` = 1/fps).
2. Координаты меток: точки AX против пикселей кадра (`backingScaleFactor`),
   окно на втором мониторе другой плотности.
3. `protected`: роль/подроль `AXSecureTextField`.
4. Разрешение Screen Recording: `doctor` и ошибка `record` без него —
   `permission_denied` с шагами (как `screenshot`, §5). **Я** выдаю
   его снова на время пачки (снято 2026-12-14) и снимает после.
5. Приёмка: запись 60 с — TextEdit (текст, `cmd+s`), Калькулятор,
   Qt-приложение с зондом (`~/guiro_qt5_testapp`), поле пароля (диалог
   входа в любое приложение-образец). `scripts/e2e-record.sh` (общий с 25):
   центр метки ±4 px; fps и размер — в PROGRESS.
6. Кодек: `libopenh264-…-mac-x64.dylib` из кэша грузится без подписи
   (Gatekeeper/карантин у скачанного `dlopen`-файла) — проверить; если
   мешает карантин, guiro снимает его сам после проверки sha256.

## Не делать
- VideoToolbox как второй кодировщик (D21).
- Обход TCC: без Screen Recording записи нет.

## Готово, когда
- `scripts/e2e-record.sh` PASS на целях п. 5, ×3 подряд, на x86_64;
  arm64 — сборка и `guiro fetch video` (без стенда — пометка в PROGRESS).
- fps ≥ 9 при разрешении стенда и 10 fps; `act` медленнее не более чем на 50 мс.

## Стоп-и-спроси
- `dlopen` скачанной библиотеки Cisco запрещён политикой ОС без подписи.
