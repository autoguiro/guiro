# Пачка 25 — Linux: поток кадров, метки, приёмка записи

Зависит от: 24 | Стенд: `debian` (Cinnamon Wayland, GNOME 48, X11 во вложенном Xephyr), WSLg | Волна 2, шаг 11, параллельно с 26, 27, 28

## Цель
На Linux запись идёт с нужной частотой и не мешает действиям, метки стоят
точно на месте клика под X11, XWayland и Wayland, поле пароля даёт
`protected`.

## Прочитать
- [README.md](README.md) — D3, D18, D21–D24.
- [contracts.md](contracts.md) §1, §8 (`frames`), §12.
- [platform-notes.md](platform-notes.md) — раздел Linux.
- `crates/guiro-linux/src/` — захват (`XGetImage`, ScreenCast) из 06.

## Задачи
1. Замер опроса `screenshot` (23, п. 2) на стенде: 1920×1080, 10 fps —
   эффективный fps, CPU процесса guiro, задержка `act` во время записи.
   Если < 9 fps или `act` медленнее на > 50 мс — родной поток:
   X11 — `MIT-SHM` (`x11rb` `shm`, без новой линковки, D18);
   Wayland — поток PipeWire той же сессии ScreenCast + RemoteDesktop (06),
   кадры по мере прихода, без второго диалога согласия.
2. Координаты меток: X11 — `bounds` минус угол окна; Wayland — координаты
   потока портала (они же у ввода, architecture.md «Захват пикселей»),
   иначе `window_bounds`; масштаб HiDPI (GNOME 200 %) — проверить и учесть.
3. `protected`: AT-SPI роль `PASSWORD_TEXT`, зонд Qt — `QLineEdit::echoMode
   != Normal`, CDP — `input[type=password]`.
4. `doctor`: `video_encoder` (23) и, на Wayland, — разрешён ли ScreenCast.
5. Приёмка: запись 60 с при 10 fps для
   - kesl-gui с зондом (Cinnamon Wayland): клики по «Scan», «Update», «View»;
   - gnome-calculator под XWayland: `click` 7 + 5 =;
   - X11 во вложенном Xephyr: `tests/apps/gtk3-sample.py` с вводом текста
     и паролем.
   Проверка скриптом `scripts/e2e-record.sh`: декодировать (OpenH264,
   23 п. 10) кадр сразу после каждого клика — центр метки в пределах
   ±4 px от точки клика; fps и размер файла — в PROGRESS.

## Не делать
- Запись чужого сеанса или другого пользователя, запись без согласия портала.
- Свой композитор/захват в обход портала на Wayland.

## Готово, когда
- `scripts/e2e-record.sh` PASS на трёх целях из п. 5, ×3 подряд.
- fps ≥ 9 при 1080p и 10 fps; `act` во время записи медленнее не более чем на 50 мс.
- В поле пароля видео показывает `•`, а не текст.

## Стоп-и-спроси
- Портал требует второго согласия на поток кадров при уже идущем вводе.
- Композитор Cinnamon снова копит fd во время записи (PROGRESS «Стенды»).
