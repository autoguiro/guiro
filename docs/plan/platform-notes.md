# Платформенные заметки

Известные ловушки — чтобы пачки их не открывали заново. Пометки:
**[lumepeer]** — проверено в проекте lumepeer (ссылка на ADR);
**[док]** — по документации, на стенде hangui не проверено;
**[проверить]** — предположение, пачка обязана подтвердить или опровергнуть
и исправить этот файл.

## Linux

### Доступ к AT-SPI
- AT-SPI2 — отдельная D-Bus шина. Адрес берётся вызовом `GetAddress` у
  `org.a11y.Bus` на сессионной шине. Крейт `atspi` делает это сам. **[док]**
- Процесс должен работать **от того же пользователя и в той же сессии**, что
  и приложение. По SSH сессионной шины нет: нужен
  `DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$UID/bus` (и `DISPLAY` /
  `WAYLAND_DISPLAY` для ввода). Lumepeer упирался в то же на Secret Service
  по SSH. **[lumepeer: docs/platform-support.md]**
- Если GUI запущен от root (`sudo kesl-gui`), его объекты на шине доступности
  root-сеанса — пользовательский процесс их не увидит. **[док]** (kesl-gui на
  стенде работает от пользователя — вопрос не встал, `docs/research/linux-probe.md`)

### Включение доступности в тулкитах
- Флаг `org.a11y.Status.IsEnabled` (свойство на сессионной шине) — сигнал
  «есть ассистивная технология». `hangui a11y enable` выставляет его.
  Многие приложения читают его **только при старте** — после включения
  приложение нужно перезапустить. **[док]**
- GTK3: мост `at-spi2-atk` грузится всегда, если не задан `NO_AT_BRIDGE=1`.
  GTK4: встроенный AT-SPI бэкенд. **[док]**
- GTK3 сам `dlopen`-ит `libatk-bridge-2.0.so.0` при загрузке библиотеки, даже
  если модуля `gtk-3.0/modules/libatk-bridge.so` в системе нет. Поэтому
  `NO_AT_BRIDGE=1` должен стоять в окружении **до запуска процесса**:
  выставленный из уже начавшегося процесса (Python `os.environ` после импорта
  Gtk) не помогает — мост уже загружен. **[проверено в 02: WSL Debian 13]**
- `Application.Id` — **не pid**: GTK3 отдаёт маленький счётчик (2), GTK4 — 0.
  Pid надёжно даёт `org.freedesktop.DBus.GetConnectionUnixProcessID` на шине
  доступности для имени приложения. **[проверено в 02]**
- Имена действий AT-SPI зависят от тулкита: GTK3 отдаёт `Click` (с заглавной),
  GTK4 и Qt — `click`/`press`. Сопоставлять без учёта регистра.
  **[проверено в 02]**
- GTK3 не публикует `accessible_id`: атрибуты узла — только `{toolkit: gtk}`.
  GTK4 публикует имя виджета (`source_view`, `headerbar`). **[проверено в 02/00]**
- `GtkBox` приходит как роль `filler` — это контейнер, а не разделитель;
  нормализуется в `pane` (`separator` остаётся за `separator`/`ruler`).
  **[проверено в 02]**
- Qt5/Qt6: регистрируются, если `IsEnabled=true`, либо при
  `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1` (у старых Qt5 — `QT_ACCESSIBILITY=1`).
  **[док]**
- **Приложение со своим Qt может не иметь моста вовсе.** kesl-gui 12.5 везёт
  Qt 5.9.5, собранный без AT-SPI: ни `IsEnabled`, ни
  `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1` его не показывают. Признак — в
  xcb-плагине (`libqxcb.so`/`libQt5XcbQpa.so`) нет строки `org.a11y`
  (проверять и 8-битные, и UTF-16 строки). `doctor` должен уметь это сказать.
  **[проверено в 00: docs/research/linux-probe.md]**
- Ubuntu задаёт `QT_ACCESSIBILITY=1` глобально; это не мост AT-SPI. **[проверено в 00]**
- Chromium/Electron: при `IsEnabled=false` приложения нет на шине AT-SPI
  даже с `--force-renderer-accessibility`; при `IsEnabled=true` дерево
  веб-контента есть и без флага — флаг ступень a11y не меняет. Дерево a11y
  бедное (Electron-образец: 5–8 узлов против 16 у CDP), поэтому для
  Chromium/Electron основная ступень — CDP (`hangui launch --cdp`).
  **[проверено в 10: Electron 45.7, VS Code 1.150, Debian 13]**
- Chromium оставляет пустыми, а Firefox заполняет `;;;` локализованные имена
  действий в `Action.GetActions`; машинное имя (`press`, `click`) есть только
  в `GetName(i)` — без него `invoke` не находит действие. **[проверено в 10]**
- GTK 4.18 публикует у активных виджетов только `sensitive` (без `enabled`) —
  hangui считает `sensitive` за `enabled`; `GetApplication` отвечает корнем
  реестра (владелец — at-spi2-registryd), поэтому pid берётся по шинному
  имени самого элемента. У `GtkMenuButton` нет интерфейса `Action`
  («Main Menu» gnome-text-editor 48 не вызвать). **[проверено в 10]**
- Java Swing: нужен `java-atk-wrapper` — вне плана.

### Координаты
- X11: `Component.GetExtents(Screen)` даёт экранные координаты. **[док]**
- Wayland: у клиента нет глобальных координат. GTK4 на GNOME 50:
  `GetExtents(SCREEN)` = `0,0` у каждого узла, `GetExtents(WINDOW)` —
  правильные координаты в окне. **[проверено в 00 на gnome-calculator]**
  GTK3 с мостом на том же Wayland отдаёт в `SCREEN` **оконные** координаты
  (`SCREEN == WINDOW` у каждого узла) — выглядит правдоподобно, но это не
  экран. **[проверено в 02: WSL Debian 13 / WSLg]**
  Вывод: по одному значению `SCREEN` отличить «нет координат» от «есть»
  нельзя. hangui публикует `bounds` только для приложений, у которых есть
  окно X11 (процесс-владелец `_NET_WM_PID`), и всегда публикует
  `window_bounds` (§1).
  Hit-test `--at X,Y` и клик по координатам на Wayland — опираться на
  семантические действия. Для `bounds` правило из contracts.md §1: не
  подставлять оконные координаты как экранные. Qt под Wayland —
  **[проверить в 08]**.
- Клиент X11 в XWayland отдаёт координаты **пространства XWayland**, а не
  глобальные координаты композитора (кнопка: `bounds x=312 y=406` при
  `window_bounds x=10 y=39`). Для `inspect --at` и клика это то же
  пространство, что и у X-сервера, поэтому они согласованы; с координатами
  Wayland-композитора — нет. **[проверено в 02]**
- Окно X11-клиента в XWayland остаётся `IsUnMapped` в `GetWindowAttributes`,
  хотя композитор его показывает; фильтровать окна по map-state нельзя.
  **[проверено в 02: WSLg]**
- Rootless XWayland (WSLg, Weston) не публикует `_NET_CLIENT_LIST`. Окна
  верхнего уровня — не сами дети корня: xwm Weston кладёт клиента в рамку,
  а среди детей корня лежит и «лидер» GTK 10×10 с `_NET_WM_PID` (его
  `GetImage` → BadMatch). Клиент — окно с `WM_STATE` под ребёнком корня.
  `_NET_ACTIVE_WINDOW` в WSLg 2026-12 есть (в 03 не было).
  **[проверено в 02/03, уточнено в 06]**
- Hit-test на Wayland: `Component.GetAccessibleAtPoint` принимает те же
  координаты, что `GetExtents(Screen)`, т.е. у нативного Wayland-клиента
  попадание в точку проверить нечем — `inspect --at` и `watch --hover`
  отвечают `unsupported` с советом взять `--focused`. **[проверено в 03]**
- Позицию указателя на Wayland-сеансе отдаёт только X-сервер (`QueryPointer`
  по корневому окну XWayland): это координаты XWayland, про нативные
  Wayland-окна они ничего не говорят. **[проверено в 03]**
- GTK3 сообщает о смене фокуза как `object:state-changed:focused`, а не
  `object:focus`; тулкит шлёт несколько сигналов на один перенос фокуса
  (новый элемент, старый элемент, иногда дважды) — `watch --focus` фильтрует
  потери фокуса и повторы. **[проверено в 03]**
- GTK4: `Action.DoAction(click)` и `EditableText.SetTextContents` работают;
  `Component.GrabFocus` возвращает ошибку. **[проверено в 00]**

### Синтетический ввод
- Тип сеанса: `XDG_SESSION_TYPE`, затем `WAYLAND_DISPLAY`, затем `DISPLAY`;
  неизвестный считать Wayland. **[lumepeer: crates/media/src/capture/mod.rs `detect_session_type`]**
- X11: XTest через `x11rb`; keycode X11 = evdev + 8. **[lumepeer: ADR 0003, linux_x11.rs]**
- Wayland: портал `org.freedesktop.portal.RemoteDesktop` через `ashpd`
  (`notify_pointer_motion_absolute`, `notify_keyboard_keycode`,
  `notify_pointer_button`, `notify_pointer_axis`). Первое подключение
  показывает диалог согласия. **[lumepeer: ADR 0010]**
- Запомнить согласие: `persist_mode` + `restore_token` в `SelectDevices`;
  работает с xdg-desktop-portal ≥ 1.17, GNOME-бэкенд ≥ 45, KDE ≥ 6.0;
  токен одноразовый — сохранять новый после каждого `Start`. Ловушка GNOME:
  если запомненный монитор исчез, сеанс восстанавливается без потока.
  **[lumepeer: ADR 0160]**
- Cinnamon на Wayland не имеет бэкенда RemoteDesktop/ScreenCast → ошибка
  `unsupported`, совет «войти в сеанс Cinnamon (X11)». **[lumepeer: ADR 0166]**
  На Cinnamon 6.4 Wayland XTest через XWayland доходит до X11-клиентов
  (`GDK_BACKEND=x11 mousepad`: `type --into` вводит текст), до нативных
  Wayland-окон — нет: `type` отвечает `ok`, а текста в поле нет. **[проверено в 10]**
- Абсолютные координаты в портале — в координатах потока ScreenCast, т.е.
  для ввода по координатам на Wayland нужен ещё и выбор монитора. **[lumepeer: ADR 0010]**
- XTest в XWayland не обходит портал: на GNOME XWayland запущен с
  `-enable-ei-portal`, и `XTestFakeMotionEvent` ничего не двигает, а
  открывает диалог «Remote Desktop». Для X11-клиентов на Wayland-сеансе
  нужен тот же портал. **[проверено в 00: XWayland 24.1.10, GNOME 50]**
- XTest в XWayland **WSLg** в портал не уходит: клики и клавиши доходят до
  X11-клиентов (портала RemoteDesktop там нет). **[проверено в 06]**
- Первое событие XTEST после запуска X-сервера переключает базовое устройство:
  нажатие, пришедшее вместе с переключением, терялось, а `GetKeyboardMapping`
  до первой клавиши XTEST отдавал раскладку сеанса, после — раскладку
  клавиатуры XTEST (`us`). hangui сначала шлёт сдвиг указателя на 1 px и
  Shift, потом читает раскладку и нажимает. **[проверено в 06: WSLg]**
- `type` через XTest: символа нет на уровнях 1–2 первой группы → ошибка
  `unsupported` со списком символов, ничего не набирается. Портал получает
  keysym (кириллица — legacy keysym `0x6xx`), раскладку выбирает композитор.
  **[проверено в 06 для XTest; портал — проверить на VM]**
- Окно под точкой активируется перед кликом (`_NET_ACTIVE_WINDOW`, источник 2),
  как сделал бы настоящий клик. **[код 06]**
- `/dev/uinput` (ydotool) требует root или udev-правила — вне плана.

### Захват пикселей
- `XGetImage` окна XWayland-клиента на GNOME/Wayland работает без портала
  (окно kesl-gui, 47 различных цветов в выборке). **[проверено в 00]**
  В WSLg — окно `gtk3-sample.py` 680×560, без диалогов. **[проверено в 06]**
- Нативное Wayland-окно положения не знает: `screenshot --app` отвечает
  `unsupported`; есть только монитор целиком через ScreenCast
  (`screenshot --screen`). Совпадают ли координаты XWayland-окна с кадром
  монитора (п. 5 пачки 06) — **[проверить на VM]**.
- libpipewire грузится `dlopen` при первом ScreenCast; кадр 320×240 из
  `videotestsrc`→`pipewiresink` получен (BGRx, memfd). **[проверено в 06: WSL]**

### Зонд внутри процесса (Qt)
- Qt 5 экспортирует `qtHookData` (хук `Startup`, индекс 5) — точка входа
  зонда, как у GammaRay. `LD_PRELOAD` срабатывает, если у бинаря нет file
  capabilities и setuid (`getcap` пусто у kesl-gui). **[проверено: docs/research/qt-probe-poc.md]**
- Зонд собирать под точную минорную версию Qt цели: заголовки 5.15 против
  5.9 дали пустой JSON (раскладка `QJsonObject`). Линковать с библиотеками
  цели (`-Wl,--no-undefined`), `-static-libstdc++` (свой libstdc++ у
  приложения может быть старым). **[проверено]**
- Не запускать цель через shell-обёртку с `LD_PRELOAD`: зонд попадёт и в
  `/bin/sh`. Повторить окружение обёртки и запустить бинарь. **[проверено]**
- `ptrace_scope=1` (Ubuntu по умолчанию): подключиться к уже работающему
  процессу может только родитель или root → основной путь — `hangui launch`.
  **[проверено в 00: `/proc/sys/kernel/yama/ptrace_scope`]**
- `QAccessible::isActive()` без платформенного моста остаётся `false`, но
  `queryAccessibleInterface` отдаёт роли/действия; имена кастомных QML-кнопок
  пустые — брать свойство `text`. **[проверено]**

## Windows

- UIA-клиент: `CoInitializeEx(COINIT_MULTITHREADED)`, `CUIAutomation8`.
  Обход — `TreeWalker` (ControlView по умолчанию, RawView для `--all`).
  Пакетное чтение свойств — `CacheRequest` (иначе каждый вызов —
  межпроцессный). **[док]**
- Обработчики событий UIA нельзя добавлять/снимать из потока обработчика;
  держать отдельный поток. **[док]**
- **UIPI:** процесс со средним уровнем целостности не управляет окнами
  повышенных процессов (диспетчер задач, regedit, установщики, VMware).
  Нужен запуск от администратора или `uiAccess=true` (подписанный бинарь в
  Program Files). Ошибка — `permission_denied` с этим советом.
  **[lumepeer: ADR 0169]**
- Защищённый рабочий стол (UAC, Ctrl+Alt+Del) недоступен обычному процессу. **[lumepeer: ADR 0056]**
- DPI: процесс объявляет Per-Monitor-V2 (`SetProcessDpiAwarenessContext`),
  иначе `BoundingRectangle` и `SendInput` живут в разных пикселях. **[док]**
- Клавиши — по позиции (scan-коды), аккорды не печатать как символы.
  **[lumepeer: ADR 0065, `capture::windows::physical_key`]**
- Старые Win32/VB-приложения: часть данных только через
  `LegacyIAccessible` (MSAA) — использовать как запасной источник `name`/`value`.
- COM-UIA (`CUIAutomation8`) молча не отдаёт окна процессов выше нашего
  уровня целостности — ни в детях корня, ни обходом `TreeWalker`
  (managed `System.Windows.Automation` их видит). Список таких окон —
  `EnumWindows`, проверка — уровень целостности токена; `ElementFromPoint`
  над ними — `E_ACCESSDENIED`. **[замер, пачка 11]**
- Свойства паттернов (`ToggleState`, …) у элемента без паттерна приходят не
  «не поддерживается», а значением по умолчанию (`Indeterminate` у каждого
  pane Блокнота): читать только при `Is*PatternAvailable`. **[замер, пачка 11]**
- «Нет объекта» (нет детей в кэше, нет родителя) — `S_OK` с нулевым
  указателем; крейт `windows` отдаёт это как `Err` с кодом успеха. **[замер]**
- UWP-окно — рамка `ApplicationFrameHost`; приложение — процесс дочернего
  окна `Windows.UI.Core.CoreWindow`. **[замер, Параметры]**
- Вызов паттерна, открывающий модальное окно (`Invoke` у «Сохранить как»),
  не возвращается, пока окно открыто: вызывать в отдельном потоке с
  тайм-аутом (3 с) и считать тайм-аут успехом. **[замер, пачка 12]**
- Меню WinUI (Блокнот Windows 11): раскрытое меню живёт не под
  `menu_item "Edit"`, а под `pane "PopupHost" > … > menu` того же
  приложения — искать пункт через `application[…] >> menu_item[…]`.
  **[замер, пачка 12]**
- `type` через `KEYEVENTF_UNICODE` (`VK_PACKET`): приложение берёт символ
  пакета из состояния потока при `TranslateMessage`, поэтому пакеты,
  скопившиеся, пока оно занято, выходят копиями последнего («ab cd» в
  Блокноте Windows 11 → «ab dd»); клавиши подряд через 2 мс Блокнот
  теряет. Поэтому символ, который есть в раскладке окна (`VkKeyScanExW`),
  идёт scan-кодом (+Shift; Caps Lock учтён), остальные — пакетом;
  пауза 10 мс после клавиши, 25 мс после пакета: 30 из 30 смешанных
  текстов (кириллица, эмодзи, символы) без потерь. **[замер, пачка 12]**
- Захват окна: `PrintWindow(PW_RENDERFULLCONTENT)` рисует и WinUI/DirectX
  окна; обрезать до `DWMWA_EXTENDED_FRAME_BOUNDS` (тень DWM); свёрнутое
  окно и одноцветный кадр — откат на `BitBlt` с экрана. Скрытые
  (`DWMWA_CLOAKED`) окна в список окон не попадают. **[замер, пачка 12]**
- OCR: `Windows.Media.Ocr` быстрее `ocrs` вдвое (Блокнот 4,0 с против
  8,1 с, Параметры 4,3 против 11,1), но не читает подписи из одного знака
  (цифры и знаки Калькулятора) и попадает в рамку реже (IoU > 0,5:
  Блокнот 4/24 против 6/24, Параметры 21/65 против 25/65). По умолчанию —
  `ocrs`; `HANGUI_OCR=os` включает OCR ОС (`scripts/vision-compare.ps1`).
  **[замер, пачка 12]**
- Зонд Qt: `hangui launch` создаёт процесс с `CREATE_SUSPENDED`,
  `LoadLibraryW` в нём удалённым потоком (`VirtualAllocEx` +
  `CreateRemoteThread`), потом продолжает главный поток; разрядность
  цели — из PE-заголовка. Зонд слушает `\\.\pipe\hangui-qt5-<pid>`
  (`QLocalServer` с голым именем). Инъекция проверена на системной DLL;
  на настоящем Qt-приложении — нет (долг пачки 12). **[замер, пачка 12]**
- Windows PowerShell 5.1 выбрасывает `"` из аргумента внешней программы:
  селектор писать с `\"` (`'application[name=\"Notepad\"]'`), пустой
  аргумент теряется (`--value=` вместо `--value ''`); PowerShell 7.3+
  передаёт как есть. Скрипт `.ps1` с не-ASCII — в UTF-8 с BOM, иначе 5.1
  читает его в ANSI. **[замер, пачка 12]**

## macOS

- Разрешение **Accessibility** (TCC) выдаётся бинарю, который делает вызовы;
  при запуске из Terminal/iTerm — самому терминалу. Проверка
  `AXIsProcessTrusted()`, запрос — `AXIsProcessTrustedWithOptions` с
  `kAXTrustedCheckOptionPrompt`. **[lumepeer: macos_permissions.rs]**
- Ввод через CGEvent требует того же разрешения
  (`CGPreflightPostEventAccess`). **[lumepeer: macos_permissions.rs]**
- Клавиши — по позиции: таблица evdev → `kVK_*`; `CGEventKeyboardSetUnicodeString`
  не несёт key code, аккорды ломаются. **[lumepeer: ADR 0108]**
- `AXUIElementSetMessagingTimeout` — иначе зависшее приложение вешает обход. **[док]**
- Chromium/Electron: выставить `AXManualAccessibility` (Electron) или
  `AXEnhancedUserInterface` на элементе приложения, иначе дерева нет. Electron 45:
  после `AXManualAccessibility` дерево веб-страницы есть сразу (ссылки, заголовки).
  **[пачка 13]**
- Координаты AX — точки, начало в левом верхнем углу главного дисплея. **[док]**
- `AXObserver` (события) требует CFRunLoop в своём потоке. **[док]**

Замеры пачки 13 (macOS 26.7.2, x86_64, всё по SSH):

- **TCC по SSH** списывается на «ответственный» процесс
  `/usr/libexec/sshd-keygen-wrapper` (не на бинарь hangui): запись в Accessibility
  нужна ему, и тогда она есть у любого SSH-входа. Первое включение переключателя
  не сработало (`authValue=0, authReason=4`); помогло удалить запись «−» и добавить
  «+». Диагностика: `/usr/bin/log show --last 1m --predicate 'process == "tccd"'`,
  строки `AUTHREQ_ATTRIBUTION`/`AUTHREQ_RESULT` (в zsh `log` — встроенная команда,
  нужен полный путь).
- Системный `AXFocusedUIElement` из SSH-сессии отвечает `kAXErrorCannotComplete`;
  hit-test (`AXUIElementCopyElementAtPosition` на системном элементе) работает.
  Фокус берётся у приложения с `AXFrontmost`.
- `NSWorkspace.runningApplications` в долгоживущем процессе без главного run loop
  (`serve`, `mcp`) замирает на первом чтении. Вместо него — `proc_listallpids` +
  `NSRunningApplication(processIdentifier:)` на каждый вызов (~0,1 с).
- `AXFocused = 1` бывает не только у элемента с фокусом: у каждой ячейки сайдбара
  Finder. Ниже окна `focused` — только у `AXFocusedUIElement` приложения.
- Chromium отдаёт `AXExpanded`/`AXDisclosing = false` у каждого веб-элемента:
  «можно развернуть» — только при `true` или у ролей, которые раскрываются.
- `CFHash` одного элемента одинаков между чтениями и процессами — годится в ключ.
- Экран заблокирован (`CGSSessionScreenIsLocked` в `CGSessionCopyCurrentDictionary`) —
  AX скрывает окна, у приложений остаётся только меню; CGWindowList окна видит.
- Приложение без окон перечисляет в `AXChildren` само себя (`CFEqual`) — его надо
  пропускать, иначе обход зацикливается.

Пачка 14 (действия, ввод, захват; тот же стенд):

- Зонд Qt 5 грузится `DYLD_INSERT_LIBRARIES`. dyld выбрасывает переменную у
  программ с hardened runtime (флаг `CS_RUNTIME` в CodeDirectory) без
  entitlement `com.apple.security.cs.allow-dyld-environment-variables`, у
  `CS_RESTRICT` и у системных под SIP (`/System`, `/usr`, `/bin`, `/sbin`).
  hangui читает подпись Mach-O сам (`hangui-probe/src/macho.rs`), без `codesign`.
- Тестовое приложение зонда, собранное clang++ против Qt 5.15.2 (`clang_64`),
  принимает зонд: `launch` видит `hello`, `tree --source probe` отдаёт дерево
  виджетов и QML. Сокет — в `$TMPDIR/hangui` (`XDG_RUNTIME_DIR` на macOS нет).
- У Qt-приложения на macOS AX-дерево не пустое (Qt-плагин cocoa публикует AX, и
  меню-бар есть всегда), поэтому слияние ступеней выбирает a11y; зонд — по
  `tree --source probe`. Это поведение лестницы, а не ошибка.
- download.qt.io со стенда не открывается (таймаут), зеркала открываются;
  aqtinstall берёт контрольные суммы только с download.qt.io и падает. Qt ставится
  вручную: архивы `qtbase`/`qtdeclarative` с зеркала, sha1 рядом, распаковка py7zr.
