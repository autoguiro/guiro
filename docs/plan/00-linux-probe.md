# Пачка 00 — Разведка стенда Linux и kesl-gui

Зависит от: — | Стенд: Ubuntu VM (VMware) с запущенным kesl-gui | Код: не пишется

## Цель
До первой строки Rust узнать, что kesl-gui вообще отдаёт через AT-SPI и в
каких условиях. Это решает, сколько работы в пачках 02–05.

## Прочитать
- [platform-notes.md](platform-notes.md) — раздел Linux.

## Задачи
1. Доступ: SSH с Windows-машины на VM по ключу (IP, пользователь —
   мои). Записать хост в PROGRESS.
2. Окружение: версия Ubuntu, `XDG_SESSION_TYPE`, оболочка
   (`XDG_CURRENT_DESKTOP`), есть ли на экране входа сеанс Xorg.
3. kesl-gui: от какого пользователя запущен (`ps -o user,pid,args`), какой
   тулкит (`ldd $(readlink -f /proc/<pid>/exe) | grep -E 'Qt|gtk'`),
   переменные окружения процесса (`/proc/<pid>/environ`: `QT_*`, `NO_AT_BRIDGE`).
4. Шина доступности: `busctl --user get-property org.a11y.Bus /org/a11y/bus
   org.a11y.Status IsEnabled`; список приложений на шине (`accerciser` или
   `python3 -c` с `pyatspi`, если есть — это проба, не продукт).
5. Если kesl-gui на шине не виден: включить `IsEnabled`, перезапустить
   kesl-gui (и/или с `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`), повторить п. 4.
6. Снять дамп дерева kesl-gui (роль, имя, id, действия, extents) глубиной
   до 6 в `docs/research/kesl-gui-tree.txt` — это будущая фикстура пачки 01
   и эталон для пачки 02.
7. Проверить из пробы: на X11 и на Wayland — дают ли `extents` экранные
   координаты; работает ли `do_action(0)` на одной безопасной кнопке
   (переключение вкладки/раздела, не запуск проверки и не изменение настроек).

## Не делать
- Не менять настройки защиты KESL, не запускать проверки, не отключать
  самозащиту.
- Не ставить пакеты сверх `accerciser`/`python3-pyatspi`/`at-spi2-core`, не
  записав их в PROGRESS.

## Готово, когда
- `docs/research/linux-probe.md`: ответы на п. 2–7 с командами и выводом.
- `docs/research/kesl-gui-tree.txt` существует (или записано, почему дерева нет).
- Пометки **[проверить]** в platform-notes.md про Qt, root и Wayland-координаты
  заменены на результат.

## Стоп-и-спроси
- Нет SSH-доступа или пароля sudo.
- kesl-gui работает от root или в изолированном сеансе — выбор подхода
  (запуск guiro от root / от пользователя GUI) решу сам.
- Дерево пустое при всех способах включения.
