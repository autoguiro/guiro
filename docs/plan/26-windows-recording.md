# Пачка 26 — Windows: поток кадров, метки, приёмка записи

Зависит от: 24 | Стенд: Windows (эта машина) | Волна 2, шаг 11, параллельно с 25, 27, 28

## Цель
На Windows запись идёт с нужной частотой, метки стоят на месте клика при
любом DPI, поле пароля даёт `protected`.

## Прочитать
- [README.md](README.md) — D4, D18, D21–D24.
- [contracts.md](contracts.md) §1, §8 (`frames`), §12.
- [platform-notes.md](platform-notes.md) — раздел Windows.
- `crates/guiro-windows/src/` — захват (Graphics.Capture, `PrintWindow`) из 12.

## Задачи
1. Замер опроса `screenshot` (23, п. 2): 1920×1080, 10 fps — fps, CPU,
   задержка `act` во время записи. Если < 9 fps или `act` медленнее на
   > 50 мс — родной поток `Windows.Graphics.Capture` (`Direct3D11CaptureFramePool`,
   `FrameArrived`) для окна и монитора; жёлтую рамку захвата ОС
   отключить (`IsBorderRequired = false`), где ОС позволяет.
2. Координаты меток: физические пиксели (§1) при 100/150/250 %, окно без
   поддержки DPI (`Screen::capture_drawn`, 12) — метки тем же масштабом, что снимок.
3. `protected`: UIA `IsPassword`.
4. Приёмка: запись 60 с — Калькулятор (`17+23=`), Блокнот (набор текста,
   `ctrl+s`), `tests/apps/winforms-sample.ps1` при 250 % с полем пароля, Qt-приложение
   с зондом. `scripts/e2e-record.ps1`: декодированный кадр после клика —
   центр метки в пределах ±4 px; fps и размер файла — в PROGRESS.
5. Кодек: `openh264-…-win64.dll` грузится из кэша без прав администратора;
   SmartScreen/Defender на загрузку DLL из `%LOCALAPPDATA%` — проверить и записать.

## Не делать
- Media Foundation как второй кодировщик (D21: один путь на все ОС).
- Захват защищённых окон (`WDA_EXCLUDEFROMCAPTURE`) в обход ОС.

## Готово, когда
- `scripts/e2e-record.ps1` PASS на целях п. 4, ×3 подряд, на `x86_64`;
  `arm64` — сборка и `guiro fetch video` (без стенда — пометка в PROGRESS).
- fps ≥ 9 при 1080p и 10 fps; `act` медленнее не более чем на 50 мс.

## Стоп-и-спроси
- Антивирус блокирует или удаляет скачанную DLL кодека.
