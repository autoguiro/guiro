# Прогресс

Статусы: ⬜ не начата · 🟡 в работе (ставится и коммитится до первой правки)
· ✅ готово · ⛔ заблокирована (причина ниже).

| №  | Пачка                                         | Статус |
|----|-----------------------------------------------|--------|
| 00 | Разведка стенда Linux и kesl-gui              | ✅     |
| 01 | Скелет workspace, модель, селекторы, CLI      | ✅     |
| 02 | Linux: чтение дерева AT-SPI                   | ✅     |
| 03 | Linux: поиск, hit-test, фокус                 | ✅     |
| 04 | Linux: семантические действия                 | ✅     |
| 05 | Зонд Qt: из PoC в продукт, kesl-gui           | ✅     |
| 06 | Linux: ввод и захват                          | 🟡 код готов, ждёт VM |
| 07 | Визуальный слой                               | 🟡 код готов, ждёт VM |
| 08 | MCP-сервер                                    | 🟡 код готов, ждёт VM |
| 09 | TUI-инспектор                                 | 🟡 код готов, ждёт VM |
| 10 | CDP и матрица Linux                           | ✅ (долг: KDE, Qt-приложения, входные сеансы X11) |
| 11 | Windows: чтение                               | ✅     |
| 12 | Windows: действия, ввод, захват, зонд         | ✅ (вопрос: `do` до узлов только зонда) |
| 13 | macOS: чтение                                 | ✅     |
| 14 | macOS: действия, ввод, захват                 | 🟡 код готов, ждёт GUI мака |
| 15 | Релиз                                         | 🟡 задачи 1–5 сделаны, 6 — без сертификатов (ответ владельца); ждёт приёмку kesl-gui на debian |
| 16 | Локальный HTTP API (`guiro serve`)           | 🟡 код готов, ждёт VM |
| 17 | SDK Python                                    | 🟡 CI зелёный, ждёт VM |
| 18 | SDK Go                                        | 🟡 CI зелёный, ждёт VM |
| 19 | SDK TypeScript/JavaScript                     | 🟡 CI зелёный, ждёт VM |
| 20 | SDK C#                                        | 🟡 CI зелёный, ждёт VM |
| 21 | Руководство для ИИ, публикация SDK            | 🟡 задачи 1–6 сделаны; ждёт приёмку с Claude Code на debian |

## Стенды

- Ubuntu VM (VMware), kesl-gui — `C:\Users\beta_win\Documents\Virtual Machines\Ubuntu 64-bit\Ubuntu 64-bit.vmx`,
  сеть VMnet8 (NAT), адрес 192.168.40.128 (DHCP, может смениться: `vmrun list` + `arp -a | grep 192.168.40.`).
  `ssh beta@192.168.40.128` по ключу `~/.ssh/id_ed25519`. Ubuntu 26.04.1, GNOME 50 на Wayland.
  sudo по паролю агент не использует — команды с root запускает владелец.
- Сборка Linux-кода и зондов — WSL Debian 13 (g++ 14, без root); заголовки Qt —
  `.deb` из архивов, распакованные в `~/guiro-deps/` (см. `docs/research/qt-probe-poc.md`).
- **2026-12-05: Ubuntu VM не запускается** — `Ubuntu 64-bit.vmdk` отсутствует
  (поиск по всему `C:\` пуст, на диске свободно 9.8 ГБ), `vmrun start` отвечает
  «A file was not found». Пока диск не восстановлен, Linux-приёмка идёт в
  **WSL Debian 13 + WSLg**: там есть systemd, сессионная шина, at-spi2-core
  2.56 (`at-spi-bus-launcher`, `at-spi2-registryd`), GTK3/GTK4, XWayland
  (`DISPLAY=:0`) и Wayland (`wayland-0`) — т.е. обе сессии из пачек 02–04.
  Цель AT-SPI — `tests/apps/gtk3-sample.py` (GTK3 + libatk-bridge, есть режим
  `--no-a11y`: видимое окно без дерева, как kesl-gui).
- **2026-12-08:** диска VM по-прежнему нет (в папке VM только `.vmx`/`.nvram`/логи).
- **2026-12-09: новые стенды** (временные VM владельца, удалит после проверки guiro;
  ставить в них можно что угодно без root). Доступ по ключу `~/.ssh/id_ed25519`;
  sudo по-прежнему требует пароль — команды с root запускает владелец.
  - `ssh beta@debian` (Tailscale, ~450 мс): Debian 13 trixie, 8 ядер, 7 ГБ,
    с 2026-12-09 Wayland-сессия на seat0 (`wayland-0` + Xwayland), AT-SPI запущен, есть `gnome-calculator`, GTK3 для
    `tests/apps/gtk3-sample.py`, Rust 1.100.1 (rustup, `~/.cargo/bin`).
    Заменяет Ubuntu VM для долга приёмки, включая пункты про Wayland.
    **С 2026-12-10 kesl установлен:** `kesl` + `kesl-gui` 12.5.0-1569 (пробная лицензия, без KSN), `klnagent64`
    17.0.0-3992 на `127.0.0.1` (без него не проходит `kesl-setup.pl`); `beta` в `kesladmin`. Ссылки и SHA256 —
    API страницы загрузок Kaspersky (`products.s.kaspersky-labs.com/endpoints/keslinux10/12.5.0.1569/…`).
    Запуск с зондом: `~/k5-env.sh` (переменные сеанса, `GUIRO_PROBE_DIR=~/probes`), guiro — `~/guiro-m`.
    Долги с kesl-gui (07, 08, 09, 16, 18–20) больше не ждут пакета.
    **2026-12-10:** сеанс seat0 — Cinnamon 6.4.10 на Wayland; установлены ещё GNOME 48,
    XFCE 4.20, MATE 1.26, LXDE (входить в них агент не может — матрица 10 гоняла их
    вложенными в `Xephyr :2`). Без root поставлены: Electron 45.7.0 — `~/apps/electron/`,
    VS Code 1.150.0 — `~/apps/VSCode-linux-x64/`; есть firefox-esr 153, mousepad,
    gnome-text-editor. Qt-приложений, KDE и labwc нет. **Композитор Cinnamon на Wayland
    теряет `pidfd`** (~1000 за 40 мин прогонов) и после 1024 fd перестаёт принимать
    клиентов: сеанс перезапускает `cinnamon --replace`, а AT-SPI-вызовы к повисшим
    приложениям висят. На 2026-12-10 03:40 сеанс в этом состоянии — нужен перезапуск
    Cinnamon (Alt+F2 `r`) или перелогин. В 15:11 то же: у `cinnamon` 1024 fd, `doctor` в сеансе висит; обход без
    перезапуска — вложенный `Xephyr :3` + `dbus-run-session` (`~/kesl-run.sh`).
    **2026-12-11, причина найдена** (`docs/research/atspi-p2p-pidfd-leak.md`): приложение с мостом at-spi2-atk
    (Cinnamon, любое GTK3) держит 3 pidfd на каждого клиента AT-SPI, открывшего к нему p2p-соединение, а guiro
    открывал p2p ко всем приложениям при каждом запуске (`atspi` 0.30 включал `p2p` вопреки манифесту).
    `guiro apps`/`doctor`: 3 fd на вызов → 0 (`vendor/atspi`); клиент libatspi по-прежнему даёт 3 — чужая ошибка,
    воспроизведение `docs/research/atspi-p2p-pidfd-repro.sh`. Счётчик: `doctor` → строка `compositor_fds`;
    e2e-скрипты не стартуют от 80 % лимита (`scripts/compositor-fds.sh`). Старые сборки guiro (`~/guiro-m`,
    `~/guiro-acc` до пересборки) всё ещё течут. 2026-12-11 у `cinnamon` было 984 из 1024 fd; владелец
    перезапустил Cinnamon (новый pid 190325, 75 fd). `xapp-sn-watcher` (GTK3) накопил ту же утечку (917 fd) и
    сбрасывается только своим перезапуском.
  - `ssh beta@betals-mac`: macOS 26.7.2 (x86_64), 4 ядра, 8 ГБ, Command Line Tools
    (без полного Xcode), Rust 1.100.1 (rustup). Стенд для пачек 13 и 14.
    С 2026-12-10 Accessibility выдан `/usr/libexec/sshd-keygen-wrapper` (так TCC видит
    SSH-сессии): **владелец выключает его после пачки 14**. Electron 45.7.0 (официальный
    релиз) — `~/Applications/Electron.app`. Сборка с Windows: `scripts/mac-sync.sh`.
    Пачка 14: Qt 5.15.2 clang_64 — `~/Qt/5.15.2/5.15.2/clang_64` (вручную с зеркала ftp.fau.de: download.qt.io
    со стенда не открывается), зонд — `~/guiro-probes/qt5/5.15/`, тестовое приложение — `~/guiro_qt5_testapp`.

## Размеры бинарей

Бюджет владельца — 15 МиБ (15 728 640 Б) на бинарь; рост больше 5 % к прошлому релизу
release.yml пропускает только со строкой здесь: `- vX.Y.Z <os>-<arch>: причина`.
Размеры — распакованного бинаря, в байтах.

| Версия | linux-x86_64 | linux-arm64 | windows-x86_64 | windows-arm64 | macos-x86_64 | macos-arm64 |
|---|---:|---:|---:|---:|---:|---:|
| 0.1.0 | 10 816 896 | 9 586 032 | 9 741 312 | 8 374 784 | 7 715 112 | 7 076 176 |

## Долг приёмки на VM

Пункты «Готово», которые пачки закрыли в WSL вместо Ubuntu VM. Закрываются одной
сессией, когда VM восстановлена; закрытый пункт вычеркнуть с выводом команды.

**2026-12-10, приёмка на `ssh beta@debian`** (Cinnamon 6.4.10 на Wayland, GTK 4.18.6, gnome-calculator 48.1,
gnome-control-center 48 с `XDG_CURRENT_DESKTOP=GNOME`; дерево — `~/guiro-acc`, окружение — `~/acc-env.sh`).
Cinnamon перезапущен в 15:37 (60 fd); в 16:10:11 перезапустился сам посреди прогона (ядра и строк в журнале нет;
рядом шёл чужой вложенный сеанс). Пакеты `kesl`/`kesl-gui` к вечеру установлены — пункты с kesl-gui вела другая
сессия (`~/k5-*.sh`), здесь не трогались. Исправлено по ходу (тесты в крейтах):
1. GTK4 публикует поля ввода как AT-SPI `text` + `editable` → теперь роль `edit` (было `text [editable]`).
2. GTK4 и под XWayland отвечает `GetExtents(Screen)` = `0,0` у каждого узла → `bounds` у GTK4 не публикуется
   (было `x=0 y=0`, клик ушёл бы в угол экрана).
3. `screenshot --screen` без портала отвечал «CDP captures pages» — теперь причина платформы с `fix`.
4. `inspect --focused`/режим фокуса TUI находили окно-сцену `cinnamon` (всегда `focused`) раньше фокуса активного
   окна — обход теперь по одному приложению, активное первым.

- ~~02~~: `tree` калькулятора — `button "7" (invoke,…)`, `edit [editable] (focus,set_value,…)`; `#source_view` нет:
  GTK 4.18 отдаёт пустой `AccessibleId` (проверено python-Atspi), это стенд. `doctor`: `warning window_without_tree
  Kaspersky Endpoint Security 12.5 for Linux (pid 110840, window 0x400004)`; через `env -i`: `warning session_bus
  DBUS_SESSION_BUS_ADDRESS is not set` + `fix: export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus`.
  «Параметры»: `--depth 10` — 23 узла, 0.057 с; всё дерево — 342 узла, 0.51–0.54 с (3 прогона).
- ~~03~~: `inspect --at 191,245` (центр «Scan» GTK3-окна под XWayland) → `button "Scan"`; `watch --focus` + Tab×4:
  GTK3 `display → 7 → + → 5`, GTK4-калькулятор `edit → C → ( → ) → mod`. GTK4: координат нет нигде,
  `inspect --at` → `not_found` + совет `--focused`; нативный Wayland — то же.
- ~~04~~: `e2e-a11y.sh` с умолчаниями ×3 PASS (калькулятор; «Параметры» закрыты — пропуск); полный §4 на
  `gtk3-sample.py` ×3 PASS; `do focus` на GTK4 → exit 5 `unsupported` GrabFocus. **Не выполнимо на стенде:**
  у строк боковой панели GNOME Settings 48 нет интерфейса `Action` (`button "Network" (focus,select)`), `do select`
  двигает выделение без перехода на страницу.
- 06 (частично): `screenshot --app kesl-gui` → 1000x580 без диалогов. В Cinnamon нет портала RemoteDesktop/
  ScreenCast (только Screenshot) — ввод идёт откатом XTest в XWayland: `e2e-input.sh` на gtk3-sample ×3 —
  клик по селектору (`7`), по координатам (`75`), `key ctrl+a`, `type "Hello, world 123"` ок; кириллица на `us` →
  `unsupported`, на `us,ru` → `fix: the characters are on another layout`. **Осталось** (нужен вход владельца в
  сеанс «GNOME» на Wayland): диалог портала и токен, `screenshot --screen`, п. 5 (координаты XWayland vs кадр).
  GTK4-калькулятор под X11: клик по элементу → `unsupported` (нет координат), снимок элемента режется без
  `_GTK_FRAME_EXTENTS` (выходит тень) — долг кода.
- 08 (частично): `e2e-mcp.py` с умолчаниями — PASS (`1 7 × 2 3 =` → 391). `SNAPSHOT_BUDGET` = 400 оставлен: 10 из 11
  панелей «Параметров» целиком (170–342 узла), «Apps» 932 узла → снимок 400 строк, 35.7 тыс. символов, 0.61 с,
  130 узлов с `…`, подсказка в конце. **Осталось:** Claude Code с `guiro mcp` — MCP через `ssh -T beta@debian`
  подключился (13 инструментов), но CLI на Windows: «OAuth session expired» — владельцу `claude` → `/login`;
  (б) kesl-gui.
- 09 (частично): `e2e-tui.py` под XWayland — 5 из 6 PASS (3 подряд); первый после сборки не дождался события
  фокуса. **Осталось:** kesl-gui с зондом.
- 16 (частично): `scripts/conformance-release.sh` → `34/34 passed in 1.3 s`, `PASS: GUIRO_BIN=…/guiro-0.1.0-linux-x86_64`.
  **Осталось:** `e2e-http.sh` с kesl-gui.

- **02:** `guiro tree 'application[name="gnome-calculator"]'` содержит `button "7" (invoke)` и
  `edit #source_view`, diff с дампом 00; замер «Параметров» глубиной 10; `doctor` показывает
  kesl-gui как «окно без дерева»; `doctor` по SSH без переменных — `fix` про `DBUS_SESSION_BUS_ADDRESS`.
- **03:** `watch --focus`, `inspect --at`, Wayland-поведение — на gnome-calculator / «Параметрах»
  (пункты с kesl-gui перенесены в 05, п. 7).
- **04:** `scripts/e2e-a11y.sh` с умолчаниями (gnome-calculator + «Параметры») 3 раза подряд;
  `focus` на GTK4 → `unsupported`.
- ~~**05:** `guiro launch -- /opt/kaspersky/kesl/libexec/kesl-gui`, `tree` = карта PoC, `invoke` «View» →
  «Protection Center», «Reports» → exit 9, `watch --hover`, `doctor kesl-gui`, `scripts/e2e-probe.sh` на VM~~ —
  закрыто 2026-12-10 на `debian`, вывод — в журнале, «05 (приёмка, 2026-12-10)».
- **06:** `guiro screenshot --app kesl-gui -o k.png` без диалогов; портал на GNOME/Wayland —
  первый `click --at` показывает диалог, второй нет (`doctor`: `portal_token ok`), версия портала ≥ 2
  (иначе стоп-и-спроси пачки); `scripts/e2e-input.sh` с умолчаниями (gnome-calculator: «7» по
  экранным координатам, `type "Hello, мир 123"` через keysym портала, `key ctrl+a`) 3 раза подряд;
  `screenshot --screen` (ScreenCast + PipeWire); п. 5 — совпадают ли координаты XWayland-окна с кадром
  монитора (масштаб, два монитора) → способ и результат в platform-notes; X11-сеанс с `us,ru` — `type`
  кириллицы отвечает «на другой раскладке».
- **08:** Claude Code с `guiro mcp` (конфиг — `docs/mcp.md`) без подсказок: (а) «посчитай 17*23 в калькуляторе» на
  gnome-calculator, (б) «запусти kesl-gui и скажи статус Protection Center» (зонд); лог вызовов сюда.
  `scripts/e2e-mcp.py` с умолчаниями (gnome-calculator, `1 7 × 2 3 =` → 391). Подобрать `SNAPSHOT_BUDGET` (сейчас 400)
  на «Параметрах» GNOME.
- **09:** kesl-gui с зондом (05), `guiro tui` в терминале графического сеанса: режим «под курсором» (`c`)
  над кнопкой kesl-gui выбирает её; `y` (OSC 52) → `guiro find '<скопированное>'` находит ровно её;
  скриншот терминала в PROGRESS. Если на GNOME/Wayland `pointer` ответит `unsupported`, `c` выключается
  с этим сообщением — тогда приёмка в X11-сеансе; записать, что дал стенд. Плюс `scripts/e2e-tui.py`.
- **16:** `scripts/e2e-http.sh` с умолчаниями (curl: `launch` kesl-gui с зондом `qt5/5.9` → `find`/`act` «View» →
  `wait` «Protection Center» → `tree` → `close` → `shutdown`) на VM; плюс `conformance/run.py` против Linux-бинаря
  из `scripts/conformance-release.sh` там же.
- **10:** строки `docs/linux-matrix.md`, которых нет или которые сняты во вложенном Xephyr: (а) KDE Plasma X11 и
  Wayland — нужен root: `sudo apt install kde-plasma-desktop`; (б) kwrite (Qt6) — `sudo apt install kwrite`, Qt5 —
  например `sudo apt install vlc`; kesl-gui — пакет `kesl` от владельца; (в) GNOME 48 на Wayland (вход в сеанс;
  ввод — портал с диалогом согласия); XFCE на Wayland — `sudo apt install labwc`; (г) X11-сеансы GNOME, XFCE, MATE,
  Cinnamon **со входа** (не Xephyr): столбец «ввод» у GTK — во вложенном сеансе окно не получало фокус X, а у
  mousepad под GNOME `--builtin` не было дерева. Команда строки — `scripts/matrix.sh` (шапка файла).
- **18:** в `guiro-go`: `GUIRO_STAND_APP=/opt/kaspersky/kesl/libexec/kesl-gui go test -run TestStandKeslGUI -v
  ./examples` (`guirotest.Start` + `Launch` + `Invoke` «View» → «Protection Center», без ИИ) — дважды: без сервера
  (свой) и при запущенном `guiro serve` (лог: `own: false`); селекторы теста не проверены на kesl-gui. После 15 —
  на чистой VM без guiro `go test ./examples` дважды: первый качает (строки §11.6 в stderr), второй — из кэша —
  **закрыто 2026-12-12** (журнал «SDK из реестров на чистой машине»).
- **19:** в `guiro-js`: `cd examples/vitest && npm i && KESL_GUI=/opt/kaspersky/kesl/libexec/kesl-gui npx vitest run kesl-gui`
  (`globalSetup` + `useApp` с зондом `qt5`, `invoke` «View» → `wait` «Protection Center», закрытие, без ИИ) — дважды: без сервера
  и при запущенном `guiro serve`; селекторы теста на kesl-gui не проверены. После 15 — на чистой VM без guiro `npm i` пакета и
  `node -e "import('guiro').then(h=>h.launch(...))"` дважды: первый качает (строки §11.6 в stderr), второй — из кэша —
  **закрыто 2026-12-12** (`npx guiro fetch`, журнал «SDK из реестров на чистой машине»).
- **20:** в `guiro-dotnet`: `scripts/fetch-guiro.sh` и `GUIRO_KESL_GUI=/opt/kaspersky/kesl/libexec/kesl-gui dotnet test
  examples/XunitExample` (`AppFixture` с зондом `qt5`, `GuiroTest<KeslGui>`: `invoke` «View» → `wait` «Protection Center»,
  закрытие, без ИИ) — дважды: без сервера и при запущенном `guiro serve`; селекторы на kesl-gui не проверены. После 15 — на
  чистой VM без guiro `dotnet test` примера дважды: первый качает (строки §11.6 в stderr), второй — из кэша —
  **закрыто 2026-12-12** (`EnsureBinaryAsync` + `StartAsync` на записанном дереве).

- **07:** снимок kesl-gui без зонда (`XGetImage`) и gnome-calculator: `guiro tree --source vision` —
  доля прочитанных подписей и время; `python3 scripts/vision-compare.py 'application[name="kesl-gui"]'
  --truth probe --expect Scan,Update,Reports,Settings,View --min-iou 0.8` (kesl-gui запущен через
  `guiro launch`, зонд — правда); `guiro do invoke` по `vision`-узлу «View» → «Protection Center» (на
  Wayland — через портал); MCP `snapshot` kesl-gui с `source: vision` → карта и PNG.
- ~~**12 (Windows, не VM):** зонд Qt на настоящем Qt 5-приложении для Windows~~ — **закрыт 2026-12-10**
  (журнал «Долг 12»): Qt 5.15.2 msvc2019_64 без админа (`uv tool run --from aqtinstall aqt install-qt windows desktop
  5.15.2 win64_msvc2019_64 -O $HOME\Qt`), `probes\qt5\build.ps1` → зонд 95 232 Б, `probes\qt5\testapp\build.ps1` →
  приложение. `launch -- guiro_qt5_testapp.exe` → `probe qt5 5.15.2 build for Qt 5.15`; `doctor guiro_qt5_testapp.exe`
  → `ok probe: connected (pid 54192)`; `tree --source probe` — 9 виджетов; `do invoke … button[name="Greet"]` → `ok invoke
  via semantic` (UIA), `Reports` → exit 9; действия самого зонда — MCP `snapshot source=probe` + `act`: `set_value`,
  `invoke` «Greet» → `text "Hello, probe on Windows"`, `toggle`, Quick «View» → `"Protection Center"`. Остаток — «Открытые
  вопросы владельцу», 12: CLI/HTTP `do` до узлов только зонда на Windows не достаёт.
- **14 (macOS, не VM):** приёмка с экраном на `betals-mac`. Весь 2026-12-10 экран был заблокирован, а у
  `sshd-keygen-wrapper` не было Screen Recording; ждали час.
  Шаги владельца:
  1. Войти на маке и разблокировать экран. В System Settings → Lock Screen поставить «Never» для «Start
     Screen Saver» и «Turn display off», чтобы сеанс не блокировался во время прогона.
  2. System Settings → Privacy & Security → Screen & System Audio Recording → «+». В окне выбора нажать
     Cmd+Shift+G, ввести `/usr/libexec/sshd-keygen-wrapper` и включить переключатель. Если `guiro doctor`
     по SSH всё ещё пишет `warning screen_recording`, удалить запись «−» и добавить снова (так же было с
     Accessibility в 13).
  3. Проверка по SSH: `~/guiro/target/debug/guiro doctor` — строки `screen_recording` и `session` = `ok`.

  Затем агент:
  - `GUIRO=target/debug/guiro scripts/e2e-macos.sh` 3 раза подряд. Селектор разделов System Settings
    угадан: роль `tree_item`, переопределяется `GUIRO_E2E_ROW_ROLE`.
  - `scripts/e2e-mcp.py` на Calculator: `GUIRO_E2E_APP=Calculator`, кнопки и дисплей подобрать по `tree`.
    `guiro-mcp` не менялся.
  - Сравнить Vision с `ocrs` на окне TextEdit (`GUIRO_OCR=ocrs`): доля прочитанных подписей и время → в
    platform-notes. Если Vision хуже, по умолчанию оставить `ocrs`.
  - Первый `screenshot` смотреть отдельно: мак — VM без Metal. По lumepeer ADR 0181 поток YUV там роняет
    WindowServer и разлогинивает пользователя, поэтому захват берёт только BGRA и не переконфигурируется.

  После приёмки владелец снимает у `sshd-keygen-wrapper` Accessibility и Screen Recording.

## Открытые вопросы владельцу

Нет (последние закрыты 2026-12-12, см. журнал).

## Журнал

<!-- Каждая пачка: ≤10 строк. Что сделано, что проверено на стенде (команда),
что не получилось, изменения contracts.md. -->

**00 (2026-10-29)** — `docs/research/linux-probe.md`, `kesl-gui-tree.txt`.
- kesl-gui (Qt 5.9.5 свой, xcb/XWayland, от `beta`) **не виден в AT-SPI**: мост не вкомпилирован; `IsEnabled` и `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1` не помогают.
- AT-SPI работает: gnome-calculator (GTK4/Wayland) — `click` и `set_text_contents` через API работают, `grab_focus` нет; экранные координаты `0,0`.
- XTest в XWayland уходит в портал RemoteDesktop (диалог) — ввод на этом стенде только через портал.
- platform-notes обновлены. Стенд: `IsEnabled=true`.

**Решение владельца (2026-10-29):** «нужно, чтобы управлялся любой GUI». Принято: лестница источников
(architecture.md) — a11y → зонд/CDP → пиксели+OCR. Доказательство зонда — `docs/research/qt-probe-poc.md`:
карта kesl-gui и нажатие «View» через `LD_PRELOAD`-зонд без портала. План перенумерован (добавлены 05, 07).
Стенд сейчас: kesl-gui запущен с зондом (юнит `guiro-kesl-gui-probe`), на странице «Protection Center».

**Решение владельца (2026-10-29):** SDK для тестов, которые пишет ИИ и которые потом идут без ИИ —
Python, Go, TS/JS, C#. Принято: D14–D17, пачки 16–21; `guiro serve` — локальный HTTP API на порту 7357
(contracts.md §10), общий контракт SDK — §11; §6 (`port_in_use`, `forbidden`) и §7 (`selector_for`)
записаны заранее, пачка 16 сверяет их с реализацией.

**Решение владельца (2026-10-29):** бинарь — без зависимостей во время выполнения, минимального размера, умеет
всё на всех ОС; сборка может качать что угодно. Принято: D18 + architecture.md «Поставка» (Linux — только glibc
2.17, не musl: musl не подгрузит libpipewire; Windows `+crt-static`; зонды вшиты сжатыми; модели OCR скачиваются
при первом `vision`; бюджет ≤ 10 МБ, CI-гейт +5%). SDK при `launch`/`start` сам находит или скачивает guiro
и пишет об этом в stderr: D19, contracts.md §11.6 (+ `guiro version`, `guiro fetch ocr` в §5). Затронуты
пачки 01, 06, 07, 12, 14, 15, 17–21.

**Решение владельца (2026-10-29):** SDK — в отдельных репозиториях (`guiro-python`, `-go`, `-js`, `-dotnet`),
не в этом. Принято: D20. guiro пишется как продукт для пакетов: HTTP API §10 — публичный контракт, набор
совместимости — `conformance/` и релизный `guiro-conformance-<версия>.tar.gz` (§11.5), `checksums.json` — в
релизе; SDK собираются против релиза, не исходников. Затронуты architecture.md «Модули», contracts.md §11,
пачки 15–21; статус 17–20 ведётся здесь.

**Решение владельца (2026-11-07):** номер пачки больше не задаёт очерёдность, порядок — README «Порядок
выполнения». Зависимости сверены с задачами и «Готово» пачек и дополнены: 05 (пп. 5–6) → 02, 07 → 05,
09 → 04 и 05 (вместо 03), 12 и 14 → 08, 15 → 10 и 16, 16 → 06, 17–20 → 15 (приёмка). 17–20 до релиза идут на
локальной сборке из п. 12 пачки 16 и остаются 🟡 до шага 9. 08 идёт раньше 07, поэтому `snapshot` с PNG для
`vision` проверяет 07. Затронуты README, пачки 05, 07–09, 12, 14–20.

**01 (2026-12-05)** — workspace (resolver 3, edition 2024, stable), `crates/guiro-core`, `apps/guiro`.
- Ядро: модель §1/§2/§4, `Error` §6, селекторы §3 (парсер с позицией и ожиданием; матчер ленивый — `>` не
  читает глубже), рендер §5/§1, `FixtureProvider`, трейт `Provider` §8. Фикстуры: `tests/fixtures/`
  `sample-app.json` (a11y) и `kesl-gui-probe.json` (373 узла, `source: probe`, из `kesl-gui-probe-tree.json`;
  соответствие классов QML ролям §2 временное, настоящее — в пачке 05).
- CLI: `apps`, `tree`, `find`, `inspect`, `do`, `version`, скрытый `--fixture`. Без `--fixture` — `unsupported`
  (exit 5): платформенного провайдера ещё нет. `do` принимает только семантические действия §4.
- Проверено на Windows (rustc 1.98.0) и в WSL Debian 13 (rustc 1.100.1): `cargo test --workspace` — 51 тест,
  fmt и `clippy --all-targets -D warnings` чисты. Приёмка: `tree` печатает §5, `do toggle` меняет `checked`,
  `do invoke` по выключенной «Reports» — exit 9; коды §6 (2/3/4/5/9) и JSON-ошибка в stderr при `--format json`.
- Бюджет D18, точка отсчёта: release-бинарь Windows 723 456 Б (706 КиБ), Linux/glibc 798 008 Б (779 КиБ);
  зависимости — clap 4.6 (без default-features), serde, serde_json. `ldd`: libc, libgcc_s, ld-linux —
  `libgcc_s` от `panic = "unwind"`; станет ли `abort` — решает пачка 16 вместе с устойчивостью `serve`.
- contracts.md: §8 — сигнатуры зафиксированы (`apps()` отдаёт `Handle`; описаны `Handle`, `Check`,
  `read_tree`/`find`); §5 — какие состояния печатаются и откуда `disabled`; §6 — `candidates` у `ambiguous`
  (пути §5) и `cause` у `timeout`; §1 — `states` в JSON в порядке списка.
- **Стоп-и-спроси (§3):** значение фильтра не экранируется, поэтому значение с `"` невыразимо. Молча не
  расширял — предлагаю либо `\"`, либо правило «в значении не бывает `"`».

**02 (2026-12-05)** — `crates/guiro-linux` (atspi 0.30 + zbus 5.19, tokio current-thread — D6),
в CLI: `doctor`, `a11y status|enable`, на Linux вместо `unsupported` — провайдер AT-SPI.
- **Стенд заменён:** VM не стартует (нет `.vmdk`, см. «Стенды»). Приёмка — в WSL Debian 13/WSLg на
  `tests/apps/gtk3-sample.py` вместо gnome-calculator. Повторить на VM: diff дерева с дампом 00,
  `edit #source_view`, замер «Параметров» глубиной 10, kesl-gui как «окно без дерева».
- Роли AT-SPI → §2: матч исчерпывающий (новая роль AT-SPI ломает сборку) + тест-свидетель на каждую
  из 39 ролей §2. StateSet → §1 (`offscreen` в AT-SPI отсутствует). Действия §4 — из интерфейсов и
  имён действий, без учёта регистра (GTK3 отдаёт `Click`).
- `bounds` публикуется только для X11-клиентов (pid — владелец окна с `_NET_WM_PID`), иначе только
  `window_bounds` — новое поле §1 (введено этой пачкой, contracts.md §1 + рендер `inspect`).
- pid приложения — `GetConnectionUnixProcessID` на шине доступности: `Application.Id` у GTK3 = 2, у GTK4 = 0.
- Замер (WSL, Python/GTK3, 1262 узла): последовательно 3.3 с → параллельно 2.4 с (`tokio::join!` на
  свойства + JoinSet на уровень); `--depth 3` — 25 мс. Узкое место — ~10 round-trip на узел в
  однопоточное приложение; AT-SPI `Cache`/`Collection` пакетной выдачи свойств не дают.
- Нет шины → `permission_denied` + `fix` про `DBUS_SESSION_BUS_ADDRESS` (exit 6, проверено подменой
  адреса); приложение умерло при обходе → узел пропускается, обход продолжается.
- D18: release-бинарь Linux 798 008 Б → **2 751 456 Б** (2.6 МБ из 10). `ldd`: libc, libm, libgcc_s,
  ld-linux — libxcb подгружается `dlopen` (x11rb с `dl-libxcb`), AT-SPI — чистый Rust.
- Правка чужого файла: тест 01 `every_exit_code_of_section_six_is_reachable` — на Linux случай
  «нет провайдера» недостижим, ожидание exit 5 заменено на «0/3/6 по окружению».
- platform-notes (Linux): GTK3 сам dlopen-ит мост и `NO_AT_BRIDGE` нужен до exec; `Application.Id` ≠ pid;
  `Click` vs `click`; GTK3 не отдаёт `accessible_id`; `GtkBox` = `filler` → `pane`; GTK3 на Wayland
  отдаёт в `SCREEN` оконные координаты; окно X11-клиента в XWayland `IsUnMapped`; в rootless XWayland
  нет `_NET_CLIENT_LIST`.

**03 (2026-12-05)** — поиск, hit-test, фокус, события. Стенд тот же: WSL Debian 13/WSLg (VM без диска).
- **contracts.md §8**: у `Provider` — `parent`, `subscribe(kinds)`, `next_event(timeout)`, `pointer`;
  описаны `EventKind`/`Event` и `selector_for` (id → name → путь `*:nth`, в пределах приложения).
- CLI: `inspect --at X,Y` (`GetAccessibleAtPoint` от окна, содержащего точку, и вниз), `inspect --focused`
  (поиск `focused`, активное X11-окно первым), `watch --focus|--hover`, в `inspect` — селектор узла.
- События: задача-помпа на рантайме + канал; `object:focus`, `window:activate`, `state-changed` (GTK3
  сообщает о фокусе именно так), `property-change` (только `*name*`), `children-changed`. Потеря фокуса
  и повторы отфильтрованы — одна строка на смену.
- Проверено в WSL: `watch --focus` на цикле фокуса печатает 7 → + → 5 → = → C → 7; `inspect --at 285,300`
  (центр `bounds` кнопки «7», `GDK_BACKEND=x11`) возвращает `button "7"`; `watch --hover` после варпа
  курсора на «7» печатает её; на Wayland `--at` и `--hover` — `unsupported` с советом взять `--focused`.
- Тест `selector_gen.rs`: для всех 20 узлов sample-app и всех 373 узлов kesl-gui-probe сгенерированный
  селектор находит ровно этот узел (sample: 9 id / 8 name / 2 путь; probe: 25 name / 347 путь).
- `tests/apps/gtk3-sample.py`: `--cycle-focus` и `--warp LABEL` — приёмка `watch` без человека
  (GDK3 варпает курсор устройством `seat.get_pointer().warp(...)`, не seat).
- platform-notes (Linux): события фокуса в GTK3, hit-test и указатель на Wayland, в rootless XWayland
  нет `_NET_ACTIVE_WINDOW`.
- D18: добавлен `futures-lite` (только `StreamExt`), release-бинарь Linux 2 751 456 Б → **3 025 248 Б**
  (2.9 МБ из 10). `ldd` не изменился: libc, libm, libgcc_s, ld-linux.

**04 (2026-12-05)** — семантические действия §4 и `guiro wait`. Стенд тот же: WSL Debian 13/WSLg.
- `crates/guiro-linux/src/act.rs`: invoke/toggle/expand/collapse — `Action.DoAction` по имени (порядок
  `click`→`press`→`activate`→`jump` в `map::INVOKE_NAMES`; для expand/collapse впереди `expand`/`collapse`,
  потом `activate`); focus — `Component.GrabFocus` (отказ → `unsupported`, не «ok»); set_value —
  `EditableText.SetTextContents`, иначе `Value.SetCurrentValue`; select — `Selection.SelectChild` у
  родителя по `GetIndexInParent`; scroll_into_view — `Component.ScrollTo`. `via` всегда `semantic`.
- Узел перечитывается до действия (нет `enabled` → `disabled`, exit 9) и после; `verify()` даёт ошибку,
  если `checked`/`expanded`/`value` не изменились как должны. `scroll_into_view` на уже видимом узле —
  успех (тулкит отвечает false, когда скроллить нечего); expand/collapse идемпотентны: GTK-экспандер
  даёт только `Activate` и уже развёрнутый элемент свернёт обратно.
- `do --dry-run` печатает узел, путь и выбранный вызов; **contracts.md §8** — добавлен `Provider::plan`.
- `wait <selector> [--gone] [--state S] [--timeout MS]` (5000 мс по умолчанию): события пачки 03 +
  опрос раз в 250 мс страховкой; по истечении — exit 7 с `cause` (§6).
- `scripts/e2e-a11y.sh`: **3 прогона подряд PASS** в WSL на `tests/apps/gtk3-sample.py` (переопределены
  `GUIRO_E2E_APP`/`GUIRO_E2E_DISPLAY`); по умолчанию сценарий написан под gnome-calculator и
  «Параметры» на VM. Проверено на реальных элементах: invoke (7/+/5/= → 12), set_value (`2*21` → 42),
  focus (GTK3 `GrabFocus` работает), toggle (check_box), select (tab «Lists» → `selected`),
  expand/collapse («Advanced»), scroll_into_view (строка списка), disabled → exit 9, `wait`/`--gone`/
  `--state`. Шаг «Параметры» в WSL пропущен (нет gnome-control-center) — **повторить на VM**.
- D18: новых зависимостей нет; release-бинарь Linux 3 025 248 Б → **3 136 992 Б** (3.0 МБ из 10).

**06 (2026-12-08)** — ввод и захват; стенд WSL Debian 13/WSLg (VM без диска), цель `gtk3-sample.py` (x11).
- Ввод: X11 → XTest (keycode = evdev + 8); Wayland → портал RemoteDesktop+ScreenCast одной сессией
  (`ashpd` 0.13, `persist_mode=2`, токен в `$XDG_STATE_HOME/guiro/portal-token`); нет портала → XTest через
  XWayland. Замер: в WSLg XTest **не** уходит в портал (в отличие от GNOME, 00). Аккорды — `guiro_core::Chord`.
- Захват: `GetImage` окна по `_NET_WM_PID`; `--screen` — портал + libpipewire через `dlopen` (кадр gst
  `videotestsrc`→`pipewiresink` 320×240 получен). Запасной путь `invoke`/`set_value` → клик (`via: input`), `doctor`.
- Найдено в WSLg: клиент сидит в рамке Weston → искать `WM_STATE`; первое событие XTEST терялось (смена
  slave-устройства) — разогрев; кириллица при раскладке `us` → `unsupported` со списком символов.
- `scripts/e2e-input.sh` (gtk3-sample): **3 PASS подряд**; fmt/clippy/test чисты: Windows 77, WSL 106 тестов.
- **contracts.md §5** `screenshot --screen`; **§8** `Provider::input`, `Provider::screenshot`, `Shot`.
- D18: release Linux 3 136 992 → **3 902 768 Б**; `NEEDED`: libgcc_s, libm, libc (pipewire/xcb — `dlopen`).

**Сверка плана (2026-12-08)** — 01–04 сделаны агентом Qwen за 2026-12-05, слиты в master и запушены.
- Проверено: `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace`
  чисты на Windows и в WSL Debian 13 (74 теста, из них 15 в `guiro-linux`); `todo!`/`unwrap` вне тестов нет.
- Задачи 01–04 по файлам пачек выполнены; отклонение одно — приёмка 02–04 в WSL вместо VM
  (диск VM пропал), список повторов — «Долг приёмки на VM».
- Ошибка плана: «Готово» 03 требовало hover/фокус kesl-gui через AT-SPI, а моста у kesl-gui нет (00).
  Перенесено в 05, п. 7; 09 ссылается туда же.
- По старому порядку 05 шла вместе с 02 — пропущена; теперь шаг 1 вместе с 06 и 11 (README).
- Не закрыто: стоп-и-спроси 01 об экранировании `"` в селекторе — «Открытые вопросы владельцу».

**Исправления после ревью 01–04 (2026-12-08)** — 7 дефектов, на каждый тест. Стенд: Windows + WSL Debian 13/WSLg.
- `>>` под вложенными совпадениями (GTK: `pane` в `pane`) отдавал узел по разу на каждого предка: на
  `gtk3-sample.py` `pane >> button` — 27 строк на 10 кнопок, `do invoke 'pane >> button[name="7"]'` — exit 4
  «3 nodes match». Теперь обход помнит пройденные узлы: 10 строк, exit 0; `:nth` считает узел один раз.
- `wait`: ждёт только `not_found`/`stale`; `ambiguous`, `unsupported`, ошибки шины — сразу своим кодом (было: exit 7
  через 5153 мс, стало: exit 4 за 223 мс). После первого совпадения проверяет только приложения, где нашёл
  (`find_in`, contracts §8 не меняется); таймаут неограниченного селектора советует `application[name=…]`.
- `watch` не обрывается, если селектор для ушедшего элемента не строится — пишет `(no selector: …)`.
- AT-SPI: из пакета чтения выпадают только `stale`/`unsupported` элементы, прочие ошибки и паника задачи — ошибка
  вызова (раньше молча терялись и сдвигали `:nth`). Подписка на сигнал запоминается только после успеха.
- `selector_for`: id с `"` больше не роняет генерацию — переход к имени/пути.
- Проверено: fmt/clippy/test на Windows (70 тестов) и в WSL (89); `scripts/e2e-a11y.sh` на gtk3-sample — 3 PASS подряд.

**05 (2026-12-08)** — зонд Qt 5 по §9, `crates/guiro-probe`, `guiro launch`, слияние источников. Стенд: WSL Debian 13/WSLg.
- Зонд: `hello`/`tree`/`act`/`key`/`type`, деревья QWidget и Quick, JSON вручную; invoke — press → `click()` → `clicked()` →
  `QMouseEvent`. `probes/qt5/fetch-qt.sh 5.9.5|5.15` (`.deb` без root), `probes/qt5/testapp/`, `scripts/e2e-probe.sh`.
- **Гипотеза п. 4 — в одну сторону:** сборка 5.9 работает в приложении на 5.15.15 (дерево и все действия); сборка 5.15 в
  приложении на 5.9.5 — `version 'Qt_5.15' not found`, не стартует. Правило: новейшая сборка с минорной ≤ цели.
- e2e-probe PASS на 5.9.5 и 5.15: tree, set_value/invoke/toggle, disabled → exit 9, Quick `clicked()`, `type --into`
  (`in_process`), `inspect --at` центр «Greet» → он, `watch --focus`: #nameEdit → Greet → Remember → #count → Quit → ….
- Слияние с 06: `MergedProvider` отдаёт `input`/`screenshot` первому способному источнику; e2e-input на gtk3-sample PASS
  (ASCII: в WSL раскладка `us`). `click` по узлу зонда — `unsupported`. Вшивание зондов (D18) — пачка 15.
- contracts §5/§8/§9; D18: зонд +280 448 Б (→ 3 417 440), с 06 — **4 173 232 Б**. Тесты: Windows 100, WSL 133.

**05 (приёмка, 2026-12-10)** — `ssh beta@debian`, Cinnamon/Wayland, kesl-gui через XWayland. Владелец поставил
`kesl` + `kesl-gui` 12.5.0-1569 (пробная лицензия) и `klnagent64` 17.0.0-3992 (`KLNAGENT_SERVER=127.0.0.1`: без него
`kesl-setup.pl --autoinstall` отвечает «Network Agent (klnagent) is not installed»). Зонд `qt5/5.9` собран в WSL против
`libQt5*.so.5` самого kesl (`--no-undefined` прошёл), guiro — из `master` на стенде.
- `launch` → `launched … (pid …) probe qt5 5.9.5 build for Qt 5.9`; `tree` (188 строк) = карта PoC: «The application is
  currently unavailable», `button "View"`, `tab "Scan"`/`"Update"`, `button "Reports" [disabled]`, Backup/Settings/
  Temporary access/Support `[disabled]`.
- `do invoke '*[name="Reports"]'` → exit 9 `disabled`. `do invoke '*[name="View"]'` дословно → exit 4 `ambiguous`: у
  открытого GNOME Terminal есть меню «View»; с `application[name="kesl-gui"] >> *[name="View"]` → `ok invoke via
  in_process`, новый `tree`: `pane "Protection Center"`, `text "Application stopped"` (как в PoC).
- `doctor kesl-gui`: `toolkit Qt 5.9.5`, `warning atspi_bridge AT-SPI: no bridge (Qt 5.9.5 built without atspi)`,
  `ok probe: available through guiro launch …`.
- **Найдено и исправлено:** `inspect --at` в центр кнопки отдавал `QQuickRectangle_QML_40` на всё окно — лист с
  `z: 10` поверх содержимого (рамка). Зонд не передавал `z`, а hit-test брал последнего соседа. Теперь зонд пишет `z`
  (§9), hit-test идёт в порядке отрисовки, проходит сквозь безымянный лист-`pane` без действий и останавливается на
  кнопке (значок внутри неё — часть кнопки). Тест — на записанном ответе kesl-gui
  (`tests/data/kesl-gui-live-qt5.9.5.json`). После: `inspect --at` центр «назад» → `button (invoke)`, центр «View» →
  `button "View"`; `watch --hover` (указатель сдвинут XTest в XWayland) → `hover button "View" (invoke) ->
  application[name="kesl-gui"] >> button[name="View"]`.
- `scripts/e2e-probe.sh` (testapp и Qt 5.9.5 через `fetch-qt.sh` на стенде) — PASS, все 20 проверок.
- Через ~25 мин прогонов Cinnamon упал («WL: file descriptor expected», та же утечка fd), с ним Xwayland, kesl-gui и
  GNOME Terminal владельца; сеанс поднялся сам. Тесты: Windows 251, Linux (стенд) 273; fmt/clippy чисты на обеих.

**11 (2026-12-08)** — `crates/guiro-windows`: UIA (`CUIAutomation8`) на выделенном MTA-потоке, PMv2 DPI. Стенд: Windows 11.
- Приложение — процесс окон верхнего уровня (exe, заголовок в `description`, pid; UWP — процесс `CoreWindow`); уровень
  дерева — один `CacheRequest` + счёт детей, `--all` → RawView; ControlType → §2 (тест на 39 ролей), MSAA — запас `name`/`value`.
- Приёмка: `tree` Блокнота, Проводника, Параметров, Docker Desktop (Electron); Проводник `--all` — 0.7–0.95 с (порог 2 с);
  `watch --hover` печатает кнопки Проводника, `watch --focus` — смену фокуса; `do` — `unsupported` до 12.
- Диспетчер задач без админа: COM-UIA его окно не отдаёт — список из `EnumWindows`, чтение — exit 6 `permission_denied`
  с `fix`, `doctor` — уровень целостности и такие окна. С правами — «Открытые вопросы». Ядро: `find` без привязки к
  приложению его пропускает, `tree` без селектора печатает без поддерева, `watch --hover` над ним не обрывается.
- D18: `.cargo/config.toml` с `+crt-static`; бинарь Windows 723 456 → **1 198 080 Б** (~99 КБ — статический CRT),
  `dumpbin /dependents` — только системные DLL. После слияния с 05/06: тесты Windows 111, WSL 144; fmt/clippy чисты.

**08 (2026-12-08)** — `crates/guiro-mcp` (`rmcp` 3.12, stdio, tokio current-thread + `spawn_blocking`), `guiro mcp`,
`docs/mcp.md`. Стенд: Windows + WSL Debian 13/WSLg (VM без диска).
- 13 инструментов §7 поверх `Session` (синхронна, тестируется без транспорта); платформа — трейт `Host` в `apps/guiro`
  (`mcp.rs`: провайдер открывается лениво, на Linux — без обязательной шины AT-SPI; `launch` — общий с CLI `probe::start`).
- Ссылки `[eN]`: `snapshot` обнуляет, `find`/`inspect`/`wait_for`/действия добавляют; чужая ссылка — `stale` с `fix`.
  Снимок без `depth` — обход по уровням до 400 узлов, `… N children` и подсказка. Ошибки — §6-текст с `fix` (`isError`).
  `vision` — плюс PNG; приложение без дерева — подсказка `launch`. Ожидание вынесено в ядро: `guiro_core::wait_for`.
- Найдено: провайдер со своим tokio (AT-SPI, зонд) ронял процесс паникой при выходе (drop внутри `block_on`) —
  `Session::close` после `block_on`. Два `guiro-sample` от параллельной сессии 09 в одном WSLg → `ambiguous`; e2e — по pid.
- Приёмка в WSL: `scripts/e2e-mcp.py` (gtk3-sample, `C 7 + 5 =` → `12`) **3 PASS подряд**; через MCP `launch` тестового
  Qt-приложения с зондом 5.9 → `snapshot` → `act` «Greet» → `find` «Hello» — PASS. Claude Code на VM — в долг.
- contracts §7 (формат снимка, `doctor app?`, `Host`), §8 (`wait_for`). D18: Linux 4 173 232 → **5 639 376 Б**,
  Windows 1 198 080 → **3 251 712 Б** (rmcp тянет tokio-util, schemars, jiff, sha2, uuid). Тесты: Windows 129, WSL 162.

**09 (2026-12-08)** — `guiro tui` (ratatui 0.30 + `ratatui::crossterm`), `apps/guiro/src/tui/`. Стенд: Windows + WSL/WSLg.
- `state.rs` (без терминала): ленивое дерево (Enter/→/←), свойства §1 + `selector_for`, `f` фокус / `c` курсор (опрос 200 мс),
  `/` поиск §3 + `n`/`N`, `r`/`R` обновление с сохранением открытого, `.` скрытые, `y` OSC 52, `a` меню §4 → подтверждение
  с `plan` → `perform`. `mod.rs` — отрисовка; тесты на sample-app/kesl-gui-probe + `TestBackend`; без терминала — exit 2.
- `scripts/e2e-tui.py` (pty, ловит OSC 52) на gtk3-sample/X11, 13 проверок (курсор → `button "Scan"`, скопированное → `find`
  ровно одна, фокус, поиск, действие): на master **5 PASS подряд**. Сбои пока в WSLg шла e2e пачки 08 (второй
  `guiro-sample`, её `pkill`) — чужое окно/фокус, не код. Один WSLg на две сессии — запускать e2e по очереди.
- Исправлено (правка 02): `guiro-linux` `parent` окна давал `None` (корень приложения и рабочий стол — оба `…/root`);
  теперь `None` только у приложения (§8). contracts.md не менялся. Приёмка kesl-gui — «Долг приёмки на VM».
- D18: 09 даёт Linux +156 176, Windows +273 408 Б; со 08 — **5 890 080** / **3 518 464 Б**. Тесты: Windows 150, WSL 183.

**Правка (2026-12-09)** — `--at -3,421` (окно за краем экрана) теперь значение, а не флаг clap; `find` пропускает приложение, которое реестр AT-SPI ещё держит после выхода (`stale` на его детях), а не обрывает поиск. Тесты: Windows 152, WSL 185.

**16 (2026-12-09)** — `guiro serve` (§10): крейт `guiro-http` (axum 0.8, tokio current-thread, `spawn_blocking` под одним Mutex),
общий слой операций `guiro_core::ops` (Host, автоожидание §10.4, `selector_report`) — его же берёт MCP. Стенд: Windows + WSL/WSLg.
- `conformance/` (34 проверки, `run.py` на stdlib) + Rust-раннер; `scripts/conformance-release.sh` — release-бинарь и набор в `dist/`,
  прогон вне дерева: **34/34** на Windows и в WSL (`GUIRO_BIN=dist/guiro-0.1.0-<os>-x86_64`).
- Стенд (проверено): `scripts/e2e-http.sh` в WSL — Qt-testapp 5.9.5 с зондом, «View» → «Protection Center» — PASS; gtk3-sample
  по AT-SPI — PASS. Windows: WinForms-образец — launch/find/selector/tree/close PASS, `act` → 501 `unsupported` (действия — 12).
- Найдено: у WinForms `AutomationId` = номер HWND, `selector_for` выбирает нестабильный `*[id="461426"]` — для 11/12.
- Изменено поведение: MCP `launch` на Windows без зонда теперь запускает программу (раньше `unsupported`); фикстура даёт серый PNG.
- contracts: §5 `serve`, §7 Host → `guiro_core::Host`, §8 `selector_candidates` и скриншот фикстуры, §10.1–10.4 по реализации, §11.5.
- D18: Linux 5 890 080 → **6 433 824 Б** (+9 %), Windows 3 518 464 → **4 279 808 Б** (+22 %: axum/hyper); NEEDED — libc, libm,
  libgcc_s. Тесты (после слияния с master): Windows 170, WSL 203. Приёмка kesl-gui — «Долг приёмки на VM».

**07 (2026-12-09)** — `crates/guiro-vision` (`ocrs` 0.14 вместо 0.13 — последняя, `rten` 0.28), `guiro fetch ocr`. Стенд: WSL/WSLg.
- Снимок → OCR (детектор плитками, строки делятся по пробелам) + прямоугольники (заливка, рамка) → `text`/`button`/`edit`,
  вложенность; ключ ищется по рамке без текста и дочитывается. Модели ONNX — `<cache>/guiro/models/` (12 МБ, sha256 вшиты;
  `ureq`+`rustls`/ring). `invoke` — клик в центр, `set_value` — клик + ctrl+a + ввод (`via: input`); `doctor` предлагает vision.
- WSL, `scripts/vision-compare.py`: gtk3-sample против a11y — подписи 15–16/17, IoU > 0,5 у 10/17 (плоские кнопки — только
  текст), 0,9–1,9 с; Qt 5.9.5 против зонда — 3/4 и 3/4, 0,5 с. Ниже 90% → вопрос владельцу. `do invoke` «7», «5» → «75».
- MCP (проверено на стенде): Qt-приложение с зондом, `snapshot source: vision` → карта + PNG; `act set_value` «Vision» и
  `invoke` «Greet» по ссылкам vision → в карте зонда «Hello, Vision». Для этого `open_for(source)` в `guiro_core::Host` (16).
- contracts §5 (`fetch ocr --format`, ` @x,y wxh` у vision, модели OCR), §7 (`source` у `snapshot`; `open_for` в трейте `Host` пачки 16), §8 (ключ vision).
- D18 (после слияния с 16): Linux 6 433 824 → **10 667 536 Б** (+4,2 МБ: `rten`/`ocrs` + `ureq`/`rustls`/ring); Windows 4 279 808 →
  **5 703 168 Б** (+1,4 МБ: только скачивание; vision на Windows — пачка 12, OCR вырезает LTO). Тесты: Windows 189, WSL 222.

**18 (2026-12-10)** — Go SDK в отдельном репозитории `C:\Users\beta_win\git\guiro-go` (ветка master, `a86df72`; GitHub
`autoguiro/guiro-go` ещё не создан — origin и push после владельца). Модуль `github.com/autoguiro/guiro-go`, Go 1.22, только stdlib.
- §11.2–11.4: `IsRunning`/`Connect`/`Start`/`Launch` (свой сервер с `--exit-with`, чужой не трогает), `Client`/`App`/`Locator`,
  функциональные опции, `*guiro.Error` + `errors.Is`; §11.6 `EnsureBinary` (PATH → кэш → скачивание, блокировка, stderr),
  `cmd/guiro-fetch`, `go generate` → `checksums_gen.go` (пока пустая: релиза нет); `guirotest` (Start/Main/Launch/OnFailure).
- Проверено (локальная сборка п. 12 пачки 16, `GUIRO_BIN`): Windows и Linux/WSL (бинарь b07) — `go test ./...` зелёный,
  conformance **33/33 + shutdown**, §11.5-скачивание с поддельным релизом (кэш, неверная сумма, `GUIRO_DOWNLOAD=0`, два процесса →
  одна загрузка); `go vet`, `staticcheck` (linux/darwin/windows) чисты. Ждёт 15: CI (`.github/workflows/ci.yml`), таблица сумм, VM.
- Отклонение: артефакты упавшего теста — не в `t.TempDir()` (он удаляется после теста), а в `GUIRO_ARTIFACTS_DIR`/`$TMP/guiro-artifacts`.
- Для guiro (в SDK не обходилось): `serve --fixture <нет файла>` печатает ready и падает `usage` лишь на запросе — проверять при
  запуске; ошибки clap у `serve` (`--no-such-flag`) — не JSON §6 в stderr (§10.1 обещает JSON); формат `checksums.json` в §11.6 не
  описан (генератор принимает `{имя: sha256}`); скриншот `App` по `application[pid=…]` — `unsupported` (нет `bounds`), SDK шлёт
  `app: <имя>` — при двух экземплярах неоднозначно, нужен `pid` в `/v1/screenshot`; тип `cdp` в `/v1/launch` не указан (SDK — `true`).

**19 (2026-12-10)** — TS/JS SDK в отдельном репозитории `C:\Users\beta_win\git\guiro-js` (ветка master, `a56fc2e`; GitHub
`autoguiro/guiro-ts` ещё не создан — origin и push после владельца; npm-имя `guiro` на 2026-12-09 свободно). Пакет `guiro`: TS → ESM+CJS+`.d.ts`
(tsup), Node ≥18, без зависимостей; `start`/`connect`/`isRunning`/`launch`/`ensureBinary`, `Guiro`/`App`/`Locator`, `await using`, ошибки §11.4
по подтипам; §11.6 на `node:http(s)` + `CONNECT` для `HTTPS_PROXY` (один путь вместо fetch), блокировка, `npx guiro fetch`; `guiro/global-setup`,
`guiro/global-teardown` (Jest), `guiro/test` (`useGuiro`, `useApp`, `withArtifacts`; артефакты сами — только в Vitest через `onTestFailed`).
- Проверено (локальная сборка п. 12 пачки 16, Windows, Node 24): `npm test` **74/74** — conformance **33/33 + shutdown**, API на фикстуре,
  §11.5-скачивание (поддельный релиз, кэш, сумма, 404, редирект, `GUIRO_DOWNLOAD=0`, два процесса → одна загрузка, PATH, прокси), ESM и CJS;
  примеры Vitest/Jest/`node:test` на фикстуре зелёные; живой `launch charmap.exe` → дерево и закрытие (действия на Windows — 12). Node 18 и
  Linux/macOS — только в CI (`.github/workflows/ci.yml`), ждёт 15 вместе с таблицей сумм и VM.
- Для guiro — те же находки, что у 18: формат `checksums.json` не описан (генератор принимает `{ключ: sha256}`), скриншот `App` без `pid`.

**17 (2026-12-10)** — SDK Python, локальный репозиторий `C:\Users\beta_win\git\guiro-python` (ветка master, `5333160`; GitHub-репозиторий
`autoguiro/guiro-py` ещё не создан — origin и push после создания). Пакет `guiro` 0.1.0, stdlib, hatchling, `py.typed`, pytest11.
- Сделано: §11.1–11.6, `python -m guiro fetch`, плагин pytest (`guiro`, `guiro_app`, `--guiro-*`, артефакты упавшего теста),
  `examples/test_sample_app.py`, CI-файл (3 ОС × 3.9/3.13, бинарь и набор — из релиза по `GUIRO_VERSION`; не запускался — нет репозитория и релиза).
- Проверено (локальная сборка `scripts/conformance-release.sh`): conformance через SDK 34/34, всего 102 теста на Windows (3.9 и 3.13),
  103 в WSL (Linux); тесты §11.5 на скачивание — против поддельного релиза; `mypy --strict` (win/linux/darwin) и `ruff` чисты.
- Стенд WSLg, gtk3-sample: тест в три строки (`guiro_app` → `invoke` «7» → `wait` display=7) под pytest без ИИ — PASS; второй прогон при
  запущенном `guiro serve` его использует и не останавливает — PASS; упавший тест кладёт дерево в `tmp_path` (снимок: `unsupported`, окно Wayland).
- Ждёт релиза (15)/VM: CI в GitHub, `pip install` + скачивание на чистой VM (gnome-calculator), тест на kesl-gui. Имя `guiro` на PyPI свободно (2026-12-10).
- Задачи для guiro: формат `checksums.json` не записан в §11.6 (SDK принимает 3 формы, `scripts/gen_checksums.py`) — зафиксировать в 15;
  `serve --fixture <нет файла>` стартует и слушает вместо ошибки запуска; `screenshot` `app` — только имя, двух экземпляров не различить (нужен pid);
  `conformance-release.sh` в Git Bash: `python3` — заглушка WindowsApps (exit 49), прогон набора не идёт, бинарь и архив собираются.

**20 (2026-12-10)** — SDK C#, `C:\Users\beta_win\git\guiro-dotnet` (master, `c4b8c8c`; GitHub `autoguiro/guiro-dotnet` не создан — origin и push после владельца; NuGet — нет).
- `Guiro` (net8.0 + netstandard2.0, зависимость только `System.Text.Json`, XML-доки, `TreatWarningsAsErrors`): §11.1–11.6, `Checksums.g.cs` из `checksums.json`
  релиза при сборке (версия сверяется); `Guiro.Xunit` (v3): `GuiroFixture`, `AppFixture`, `GuiroTest<T>` — снимок и дерево упавшего теста + вложения.
  Примеры xUnit/NUnit/MSTest, `scripts/fetch-guiro.sh` (релиз или локальный `dist/`), CI на 3 ОС + pack — не запускался (нет репозитория и релиза).
- Проверено (локальная сборка п. 12 пачки 16, Windows): `dotnet test` 201 (1 пропуск — стенд kesl-gui), 3 прогона: conformance 33/33 + процессы + shutdown
  на net8.0 и net472 (сборка netstandard2.0), §11.5-скачивание с поддельным релизом (stderr, кэш без сети, сумма, 404, `GUIRO_DOWNLOAD=0`, PATH, два
  процесса → одна загрузка); снимки при падении — во всех трёх раннерах; живой `launch charmap.exe` → дерево, `set_value` → `unsupported` (12), закрытие.
- Отклонения: `GuiroApp.LaunchAsync`/`GuiroClient.EnsureBinaryAsync` вместо `Guiro.*` (класс не называют как пространство имён), `GuiroTimeoutException`
  (не `System.TimeoutException`). Windows: отказ на закрытом loopback-порту ~2 с — проба сначала TCP; перенаправленный `Console.Error` в OEM («—» → «-»),
  SDK пишет UTF-8. Для guiro — находки 17–19 (формат `checksums.json`; снимок приложения без `bounds` — SDK снимает `… > window:nth(1)`).

**12 (2026-12-10)** — Windows: действия через паттерны UIA, ввод `SendInput`, захват окна и vision, зонд Qt. Стенд: Windows 11 (эта машина) + WSL.
- §4: Invoke, Value/RangeValue, Toggle, ExpandCollapse, SelectionItem, ScrollItem, `SetFocus`, запасной MSAA `DoDefaultAction`; вызов паттерна — в
  потоке с тайм-аутом 3 с (модальный диалог не вешает guiro). `via: input` и `--no-fallback` как на Linux; UIPI и запертый стол → `permission_denied`.
- `SendInput`: мышь по сетке виртуального экрана, клавиши — scan-коды из evdev (`keys.rs`); `type` — клавиши раскладки окна, прочее `VK_PACKET`,
  10/25 мс между символами (без пауз Блокнот терял символы и множил последний пакет; 30/30 текстов после правки — platform-notes).
- `screenshot`/`tree --source vision`: `PrintWindow` + рамка DWM; OCR — `ocrs`: Windows.Media.Ocr вдвое быстрее, но не читает одиночные знаки
  (`scripts/vision-compare.ps1`, цифры в platform-notes), включается `GUIRO_OCR=os`. `guiro-vision` не менялся.
- Зонд: Qt по импортам PE, `guiro launch` — `CREATE_SUSPENDED` + `LoadLibraryW` удалённым потоком, pipe `\\.\pipe\guiro-qt5-<pid>`,
  `probes/qt5/build.ps1`. Настоящий Qt 5 на Windows — долг (нет SDK и приложения). Общий с Linux код запуска — `start.rs`; в WSL зонд из
  изменённого исходника + `scripts/e2e-probe.sh` на Qt 5.9.5 — PASS.
- Проверено: `scripts/e2e-windows.ps1` (Блокнот: `set_value`, `type` «Hello, мир 123», ctrl+a, меню Edit → Select all, fallback и `--no-fallback`
  → exit 5, скриншоты, окно через vision; Параметры: два раздела, заголовки) — PASS 3 раза подряд; `scripts/e2e-mcp.ps1` (17 × 23 = 391 в
  Калькуляторе через `guiro mcp`) — PASS, `guiro-mcp` не менялся (D2). uiAccess для этих сценариев не понадобился.
- contracts §5 (OCR на Windows), §9 (pipe Qt 5, файл и загрузка зонда), §10 (`launch` с `auto` на Windows).
- D18: Windows 5 703 168 → **9 585 152 Б** (+3,9 МБ: на Windows теперь работает OCR `ocrs`/`rten`, WinRT OCR и захват). Тесты (после слияния с master): Windows 207, WSL 229.

**Долг 12 (2026-12-10)** — зонд Qt 5 на настоящем Qt 5.15.2 для Windows. Стенд: Windows 11 (эта машина), VS 2022 (v143), без админа.
- SDK: `aqtinstall` через `uv tool run` (Python в системе нет) → `$HOME\Qt\5.15.2\msvc2019_64`, 608 МБ, 49 с. Цель —
  `probes/qt5/testapp` (новый `testapp\build.ps1`: cl + `windeployqt` с QML-импортом рядом с exe).
- `build.ps1` ни разу не запускался — два дефекта: `Join-Path $inc ''` кончается на `\`, и `/I"…\include\"` экранировал
  кавычку (cl: `D8003 missing source filename`); stderr `vcvars64.bat` («'vswhere.exe' is not recognized») под
  `ErrorActionPreference=Stop` в PowerShell 5.1 обрывал сборку. Оба исправлены.
- `doctor guiro_qt5_testapp.exe` и `doctor <путь.exe>` писали a11y и vision `missing`: имя приложения в UIA — без `.exe`.
  Теперь `guiro_windows::app_query` берёт имя программы; колонка имени в тексте `doctor` больше не слипается с деталью.
- MCP: `act` по ссылке из `snapshot source=probe` уходил в провайдер `open` → `stale: probe:<pid> is gone`. Ссылка
  помнит источник (contracts §7), тест `a_ref_from_a_sourced_snapshot_is_acted_on_by_that_source`.
- Приёмка — пункт «12 (Windows, не VM)» долга; `do` по узлам только зонда — «Открытые вопросы владельцу».
- Агент Claude видит `%LOCALAPPDATA%` через MSIX-перенаправление: зонд из этой сессии лежит в
  `…\AppData\Local\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Local\guiro\probes\qt5\5.15\`; из своего терминала —
  собрать заново той же командой или скопировать оттуда.
- Проверено: fmt/clippy `-D warnings`/test — Windows 250, WSL 273. Исходник зонда не менялся (Linux-сборка не нужна).

**13 (2026-12-10)** — `crates/guiro-macos`: AX через `objc2-application-services` 0.3 (D5), тонкий `extern "C"` — только
`CGEventCreate`/`CGEventGetLocation` (указатель). Стенд: `betals-mac`, macOS 26.7.2 x86_64, всё по SSH.
- Приложение — процесс с regular activation policy (`app:<pid>`), дети — `AXChildren` приложения (окна, меню);
  ниже ключ `ax:<pid>:<CFHash>`. Узел — один `AXUIElementCopyMultipleAttributeValues` (18 атрибутов, `AXChildren`
  целиком — счёт детей) + `AXUIElementCopyActionNames`; `AXUIElementSetMessagingTimeout` 3 с на системном элементе.
  `AXRole`/`AXSubrole` → §2 (тест на 39 ролей), `class` — `AXSubrole`. Hit-test — системный элемент; фокус — он же,
  иначе `AXFrontmost`-приложение; события — `AXObserver` на приложение в потоке с CFRunLoop, новые приложения раз в 1 с.
- Без Accessibility любая команда — exit 6 `permission_denied` с путём в Системных настройках и тем, кому выдать
  (по SSH — `sshd-keygen-wrapper`); `doctor` — `missing` с тем же `fix`; `doctor --request` — системный запрос.
- Приёмка (debug, экран разблокирован): `tree` TextEdit 55 строк / 0,9 с, Finder 103 / 1,0 с, Системные
  настройки 134 / 6,1 с, Electron 45.7.0 73 строки; `apps` 0,8 с. `watch --hover` в Finder: Recents, Shared, Applications, Desktop, вид
  значков — по строке на элемент; `watch --focus` при смене приложений `open -a`: поле TextEdit, вид Finder,
  сайдбар Настроек. Electron — дерево страницы (ссылки, заголовки) сразу после `AXManualAccessibility`.
- Найдено на стенде (platform-notes, «Замеры пачки 13»): TCC по SSH — на `sshd-keygen-wrapper`; системный
  `AXFocusedUIElement` по SSH — `kAXErrorCannotComplete`; `NSWorkspace.runningApplications` замирает в `serve` —
  заменён на `proc_listallpids` + `NSRunningApplication` (проверено: Calculator появляется и пропадает в `/v1/apps`);
  `AXFocused` у всех ячеек Finder; Chromium `AXExpanded = false` везде.
- Системные настройки читаются медленно (6,1 с: SwiftUI отвечает на каждый запрос долго); порога нет — замечание.
- Заблокированный экран: AX отдаёт у приложений только меню (CGWindowList окна видит) — `doctor` пишет `warning
  session`. Release-замеры `tree` не сняты: к их прогону экран заблокировался. Приложение без окон перечисляет само
  себя в `AXChildren` (TextEdit, Finder) — пропускается, иначе обход зацикливался (переполнение стека).
- contracts §1 (`class` у AX), §5 (`doctor --request`), §8 (ключи AX). `scripts/mac-sync.sh` — сборка на Mac с Windows.
- После слияния с 12: тест `guiro-probe` `a_windows_executable_names_its_qt` канонизирует каталог на unix (на macOS
  `/var` → `/private/var`), код не менялся.
- D18: macOS release **4 599 032 Б** (впервые); `otool -L` — только системные: libSystem, libobjc, libiconv,
  CoreFoundation, CoreGraphics, ApplicationServices, AppKit, Foundation, Security. Тесты (после слияния с master):
  Windows 217, macOS 207; fmt/clippy чисты на обеих (на macOS — прежнее `unused dependency guiro-probe`).

**10 (2026-12-10)** — `crates/guiro-cdp`, `guiro launch --cdp` (Linux), матрица `docs/linux-matrix.md` (ссылка в README). Стенд: `ssh beta@debian`.
- **Отклонение от плана:** не `chromiumoxide` 0.9, а синхронный `tungstenite` 0.30 + JSON (D18: генерируемый протокол и
  async-рантайм в бинарь). Порт — из лога «DevTools listening» или `DevToolsActivePort`; реестр `$XDG_RUNTIME_DIR/guiro/cdp-<pid>.json`.
- CDP: `getFullAXTree` + `DOMSnapshot` → узлы `cdp`, действия JS-кликом/сеттером значения, ввод `Input.*`. Провайдеры Linux:
  CDP, a11y, зонд, vision. Перерисованный узел (VS Code) — тот же элемент, если в странице один такой (§8).
- Проверено: `scripts/e2e-cdp.sh` (Electron-образец + VS Code: меню, вкладки, Toggle Panel → Problems) — PASS, PASS, третий
  повис на вызове AT-SPI без тайм-аута при старте Electron (провайдер a11y, не CDP; продолжение), дальше заклинил композитор. `--force-renderer-accessibility`
  ступень a11y не меняет (platform-notes).
- Найдено и исправлено в guiro-linux: pid GTK 4.18 (был at-spi2-registryd), `sensitive` = `enabled`, имена действий Chromium/Firefox
  (`GetName`). Сбои матрицы с причинами — заметки в `docs/linux-matrix.md`; Escape через XTest в Xephyr завершал Electron 45 — не разобрано.
- contracts §5 (`launch --cdp`), §8 (порядок провайдеров, ключи CDP), §10.3. D18: Linux release **10 881 808 Б** (после слияния с
  master; было 10 667 536). Тесты: Windows 237, Linux 260 (стенд — без шины: сеанс Cinnamon повис, см. «Стенды»).

**14 (2026-12-10)** — macOS: действия AX, ввод CGEvent, захват ScreenCaptureKit, OCR Vision, зонд через `DYLD_INSERT_LIBRARIES`. Стенд: `betals-mac` по SSH; экран весь день заблокирован — живая приёмка в долге.
- `act.rs`: invoke — `AXPress`/`AXPick`/`AXConfirm`; set_value — `AXValue` (текст или число); focus — `AXFocused`, окно — `AXRaise`+`AXMain`; expand/collapse — `AXDisclosing`/`AXExpanded`, иначе `AXShowMenu`/`AXCancel`; select — `AXSelected` или `AXSelectedRows` родителя. Вызов в потоке с таймаутом 2 с (`AXPress` меню отвечает после закрытия меню). Проверка эффекта вынесена из Windows в `guiro_core::unmet_effect`.
- `input.rs`: мышь в точках (левый верх главного дисплея), клавиши по позиции (evdev → `kVK_*`, `keys.rs`), `type` — Unicode-строкой события, только текст; разрешение — `CGPreflightPostEventAccess` (Input Monitoring не нужен). Fallback `via: input`: активировать окно, клик в центр, для set_value — cmd+a и текст; `--no-fallback` → exit 5.
- `capture.rs`: окна — CGWindowList, кадр — `SCScreenshotManager` (BGRA, без курсора, без переконфигурации: lumepeer ADR 0181); `doctor` — строка `screen_recording`, `--request` спрашивает и её. `ocr.rs`: `VNRecognizeTextRequest` (accurate, en/ru) — OCR по умолчанию на macOS, `GUIRO_OCR=ocrs` — модели.
- Зонд: Mach-O (тонкий и fat) читается сам — `@rpath` Qt-фреймворков, флаги CodeDirectory и entitlements; hardened runtime/SIP → `--probe qt5` `unsupported`, `auto` без зонда, `doctor <app>` — строка `injection`. `probes/qt5/build.sh` и `testapp/build.sh` — ветка clang++ для macOS. На стенде (Qt 5.15.2 с зеркала): `launch` получает `hello`, `tree --source probe` — дерево виджетов и QML.
- `scripts/e2e-macos.sh` (TextEdit: set_value, `type`, cmd+a, меню Format и Edit → Select All, fallback, скриншоты, vision; System Settings: два раздела) написан, но не прогнан — экран заблокирован, Screen Recording не выдан (долг «14» с шагами владельцу). `guiro-mcp` не менялся.
- contracts §5 (`doctor --request`, OCR и захват на macOS), §9 (`.dylib`, `DYLD_INSERT_LIBRARIES`, hardened runtime); platform-notes «Пачка 14».
- D18: macOS release 4 599 032 → **7 711 040 Б** (+3,1 МБ: слой vision с `ocrs`/`rten`, захват и Vision); `otool -L` — только системные, добавились Vision и ScreenCaptureKit. Тесты: Windows 248, macOS 240; fmt/clippy чисты на Windows, macOS и в WSL (на macOS — прежнее `unused dependency` у guiro-linux).

**Утечка fd в Cinnamon (2026-12-11)** — стенд `ssh beta@debian`, сборка `~/guiro-fd`. Отчёт: `docs/research/atspi-p2p-pidfd-leak.md`.
- Копились `anon_inode:[pidfd]` мёртвых процессов (553 из 617 fd сразу после рестарта). Серии по 20–50: X-клиенты,
  GTK3 под Wayland, `guiro --version` — 0; `guiro apps`, `doctor` — **3 на вызов**; клиент libatspi — тоже 3.
  `strace -k` на Cinnamon: `SO_PEERPIDFD` в libdbus при приёме p2p-соединения на сокет моста at-spi2-atk.
- Причина в guiro: `atspi` 0.30 тянет `atspi-connection` с фичами по умолчанию (`p2p`), и `AccessibilityConnection::new()`
  открывает p2p ко всем приложениям. Исправлено: `vendor/atspi` + `[patch.crates-io]` (`default-features = false`).
  После: `apps`/`tree`/`doctor`/`inspect --at` ×50, `watch --hover` ×20, `launch`+kill ×10 — **0 fd на вызов**.
- Чужая часть: мост держит pidfd отключившихся p2p-клиентов (dbus-daemon на той же libdbus — нет). Воспроизведение без
  guiro: `docs/research/atspi-p2p-pidfd-repro.sh` (10 клиентов `gdbus` → 30 pidfd в GTK3-приложении); черновик отчёта
  в at-spi2-core там же, не отправлен.
- Защита: `doctor` — строка `compositor_fds` (contracts §5, `warning` от 80 %); `scripts/compositor-fds.sh` в
  `e2e-a11y.sh` и `e2e-probe.sh` — стоп от 80 % лимита, провал при росте больше `GUIRO_E2E_FD_GROWTH` (5).
- При 984 из 1024 скрипты (верно) не стартовали. После перезапуска Cinnamon владельцем: `e2e-a11y.sh` (gnome-calculator)
  ×3 — PASS, fd 79 → 79 каждый раз; `e2e-probe.sh` (`~/e2e/guiro_qt5_testapp`, Qt 5.9.5) ×3 — PASS, 79 → 81 сразу
  после прогона (закрытие окна Xwayland), к следующему старту снова 79. Тесты: Windows 252, Linux 280; fmt/clippy чисты.

**SDK на GitHub (2026-12-11)** — репозитории `autoguiro/guiro-py`, `guiro-go`, `guiro-ts`, `guiro-dotnet` (локально `C:\Users\beta_win\git\guiro-python`, `guiro-go`, `guiro-ts`, `guiro-dotnet`); ссылки и Go-модуль — `github.com/autoguiro/...`.
- Первые репозитории были в формате SHA-256: на них `actions/checkout` не находит коммит («couldn't find remote ref»), CI падает до тестов. Они переименованы в `autoguiro/guiro-*-sha256` (удалить, когда не нужны); под прежними именами — новые SHA-1 репозитории с исходной историей, хеши пачек 17–20 действительны. LICENSE (autoguiro) и `.gitignore` (свои строки + шаблон GitHub) взяты из их «Initial commit» отдельным коммитом. Локальные `.git` прежних версий — в `C:\Users\beta_win\git\.sdk-sha1-backup\`.
- Ветка — `main`, CI запускается на push в `main`. В `guiro-go` CI не разбирался (`: ` в plain scalar шага `fresh-machine`) — исправлено.
- В `guiro-py` Python 3.9 проверяется на `ubuntu-24.04`: на `ubuntu-latest` (26.04) сборки 3.9 нет.
- CI всех SDK скачивает бинарь и набор совместимости из релиза `v0.1.0` репозитория `autoguiro/guiro`; релизов там пока нет, поэтому тестовые job'ы краснеют на шаге скачивания (checkout, setup и `lint and types` в `guiro-ts` — зелёные). Зелёный CI SDK — после первого релиза guiro (пачка 15).

**Релиз и CI (2026-12-11)** — пачки 15 (частично) и 21 (п. 5, 6). Порядок выпуска и настройка реестров — `docs/releasing.md`.
- guiro: `.github/workflows/ci.yml` (fmt на Linux, clippy `-D warnings`, test на ubuntu/windows/macos; `conformance-release.sh`) — зелёный. `release.yml` по тегу `v*`: шесть бинарей (Linux через `cargo zigbuild` под glibc 2.17, Windows с `+crt-static`, windows-arm64 на `windows-11-arm`, macOS x86_64 кросс-сборкой на arm64), `.gz` для SDK, архивы для людей, `checksums.json` (плоский объект «имя файла → sha256 распакованного бинаря»), `SHA256SUMS`, набор совместимости; перед публикацией — набор совместимости на Linux-бинаре релиза. Ручной запуск (`workflow_dispatch`) — сухой прогон без публикации.
- Опубликован релиз **v0.1.0** (15 файлов). Зависимости: Linux — libc, libm, libpthread, libdl; macOS — только `/System/Library` и `/usr/lib`; Windows — `dumpbin` в CI не подключён (долг п. 3). Размеры: linux-x86_64 **10 816 896 Б** (больше бюджета 10 МБ — CI предупреждает, не падает; долг п. 4), linux-arm64 9 586 032, windows-arm64 8 374 784, macos-arm64 7 076 176. Чистые контейнеры (Ubuntu 18.04, Fedora, Server Core), зонды внутри бинаря, приёмка на VM — не сделаны.
- Скрипты `*.sh` были в индексе без бита исполнения (коммиты с Windows) — исправлено во всех репозиториях.
- SDK: CI всех четырёх зелёный против релиза v0.1.0, примеры на записанном приложении — в CI каждого (в Python добавлен шаг `pytest examples`). Найдено и исправлено: Python — `GUIRO_CONFORMANCE` указывал на архив, тесты совместимости молча пропускались; `Path.write_text(newline=)` нет в 3.9; wheel из sdist не видел `checksums.json`. Go — гонка в тестовом фейк-релизе (`delay`), Go 1.22 не запускается на текущей macOS (нет LC_UUID) — исключён из матрицы; gofmt только на Linux (CRLF). TS — тест `fetch` ждал пустую таблицу сумм. В `guiro-go` закоммичен `checksums_gen.go` релиза 0.1.0.
- Публикация: `release.yml` по тегу `vX.Y.Z` в каждом SDK — PyPI (trusted publishing, environment `pypi`), npm (provenance; первый раз — секрет `NPM_TOKEN`), NuGet (`NuGet/login`, переменная `NUGET_USER`), Go (тег + прогрев proxy). Настройка реестров — за владельцем (`docs/releasing.md`); теги SDK не ставились.
- **2026-12-12:** теги `v0.1.0` в guiro-py, guiro-ts, guiro-dotnet. PyPI `guiro` 0.1.0 опубликован (wheel + sdist); Go v0.1.0 в proxy. Проверка из реестров на Windows в чистом venv / модуле с пустым `GUIRO_CACHE_DIR`: `pip install guiro` и `go get …@v0.1.0` сами скачали бинарь, «sha256 ok», примеры на `sample-app.json` — 4 passed / 4 PASS. npm упал на `EOTP` (токен `NPM_TOKEN` требует одноразовый пароль, нужен токен с обходом 2FA); NuGet — `NUGET_USER` заведён секретом, а `release.yml` читает переменную (`vars.NUGET_USER` пуст). Ждут владельца; после правки — перезапуск упавших job тех же тегов.
- **2026-12-12, после правки владельца:** NuGet `Guiro` и `Guiro.Xunit` 0.1.0 опубликованы (перезапуск job тега); из nuget.org в чистом проекте (свой `NUGET_PACKAGES`, пустой кэш) xUnit-пример сам скачал бинарь, «sha256 ok», 4/4. npm авторизацию прошёл, но отказал: `E403 Package name too similar to existing package tjiro` — имя `guiro` без scope не дадут (риск из пачки 19); нужен scope, выбор за владельцем. Владелец выбрал `@autoguiro/guiro` (организация npm `autoguiro` есть) и разрешил переставить тег: guiro-ts переименован (804c298, CI зелёный: 73 passed + 1 skipped `await using` на Node 18/22, локально на Node 24 — 74/0), `v0.1.0` поставлен заново. Публикация: `E404 Not Found - PUT …/@autoguiro%2fguiro` — у `NPM_TOKEN` нет права публиковать в scope `@autoguiro`; ждёт владельца.
- **SDK 0.1.0 во всех реестрах (2026-12-12):** владелец дал токену scope `@autoguiro`, перезапуск job — `+ @autoguiro/guiro@0.1.0` с provenance. `npm i @autoguiro/guiro@0.1.0` в чистом каталоге (свой npm-кэш, пустой `GUIRO_CACHE_DIR`): бинарь скачан сам, «sha256 ok», пример `node:test` — 2/2. Итого из реестров на Windows: PyPI 4/4, Go 4/4, NuGet 4/4, npm 2/2. Первая публикация npm шла через `NPM_TOKEN` — владельцу: включить trusted publisher и удалить секрет (`docs/releasing.md`).
- **11, приёмка с правами — закрыта (2026-12-12):** владелец из cmd администратора, `target\release\guiro.exe` 0.1.0, `tree "application[name=\"Taskmgr\"]"` → полное UIA-дерево Диспетчера задач (навигация, панель команд, таблица процессов со строками, заголовок окна). В cmd селектор пишется в двойных кавычках с `\"` внутри; одинарные кавычки cmd не понимает.
- **Ответы владельца (2026-12-12), пачки 01, 07, 11, 12, 15:** кавычки в селекторе — `\"` и `\\` (f10c51f, §3, `guiro_core::quote`); перевод строки в имени UIA печатается `⏎`, имена в кавычках — значения селектора (18155dd, §5); `--source S` у find/inspect/do/click/wait и `source` в HTTP — `probe` на Windows, где у UIA всегда есть дерево (697d885, §5, §10.3); бюджет 15 МиБ + рост ≤ 5 %, `dumpbin` на Windows, чистые контейнеры ubuntu:18.04/debian/fedora × x86_64/arm64 — сухой прогон `release.yml` зелёный (00f6ad1).
- **07, OCR ≥ 95 % — закрыт (2026-12-12):** `ocrs` по умолчанию; подписи 47/47 на трёх окнах, каждое ×3 подряд: gtk3-sample в WSL 17/17 (было 15/17), Qt 5.9.5 testapp против зонда 4/4 (было 3/4), WinForms на Windows 11 (250 %) 26/26 (было 21/30 и IoU 0). Что изменено: строке из одного слова — запас 0,2 высоты сверху и снизу и распознавание в 2× («7»→«T», «9»→«g», «0»→«O», «%»); «=» и «-» в клавише — по форме (две полосы / одна), модель читает их «E», «D» или никак; клавиши светлее окна (белые кнопки Windows 11) тоже дочитываются; значок флажка «(]», «C», «I» перед подписью с заглавной отбрасывается; слова строки склеиваются слева направо. Время чтения gtk3-sample 0,66 → 0,8 с.
- Windows, найдено попутно: окно без поддержки DPI (WinForms при 250 %) `PrintWindow` рисует в своём размере в левом углу — рамки vision были в 2,5 раза меньше и смещены, клики мимо. Теперь OCR читает окно в его размере, рамки пересчитываются в физические пиксели (`Screen::capture_drawn`), `screenshot` растягивает снимок попиксельно. `scripts/vision-compare.py` не считает кнопки заголовка Windows (значки без текста); `cargo run -p guiro-vision --example ocr_eval -- <png> @<эталон>` — замер на сохранённом снимке. Тесты: Windows 259/0, WSL 286/0 (+1 ignored — живой узел PipeWire).
- **12, зонд на Windows — проверен (2026-12-12):** зонд, собранный против Qt 5.9.9 msvc2017_64 (`aqt`), грузится в приложение на Qt 5.15.2 msvc2019_64: `launch` → `probe qt5 5.15.2 build for Qt 5.9`, `tree --source probe` — дерево виджетов, `do invoke … Greet` → «Hello, ». Найдено: на Windows запущенное приложение наследовало стандартные дескрипторы guiro, и тот, кто читал вывод `launch` через канал (SDK, `$(…)`), ждал закрытия приложения; теперь их наследование снимается перед запуском (на Linux и macOS дескрипторы 0–2 подменяются сами).
- **15, зонды Qt внутри бинаря и документация (2026-12-12):** задание `probes` в `release.yml` собирает зонд Qt 5 против
  Qt 5.9 (грузится в 5.9–5.15): Linux x86_64/arm64 — Qt 5.9.5 Ubuntu 18.04 в docker, Windows x86_64 — 5.9.9 msvc2017_64
  (`aqt`; заголовкам 5.9 нужен `probes/qt5/msvc-stdext.h` под MSVC раннеров), macOS — 5.9.9 clang_64, только x86_64.
  `crates/guiro-probe/build.rs` сжимает (deflate) каталог `GUIRO_EMBED_PROBES`, `embedded.rs` при первом `launch`
  распаковывает в `<cache>/guiro/<версия>/probes` со сверкой sha256; `doctor` — `qt5 5.9 (in the binary)`. Сжато: 117 КБ
  Linux, 37 КБ Windows, 32 КБ macOS (лимит 2 МБ). У windows-arm64 зонда нет (нет Qt 5). Прогон `release.yml`
  48964994610 зелёный (17 заданий). Проверено: Windows — Qt 5.15.2 testapp, `find --source probe` 3 кнопки; мак —
  Qt 5.15.2 testapp, `do invoke Greet` ok, `Reports` → exit 9. Доки: README (один файл, `doctor`, 5 примеров),
  `docs/selectors.md`, `docs/mcp.md` (сверен с `guiro-mcp`), `docs/testing.md`, `llms.txt`; в README SDK — раздел
  «Writing a test» и таблица ошибок, примеры gnome-calculator (`1 7 × 2 3 =` → 391) рядом с kesl-gui во всех четырёх.
- **SDK из реестров на чистой машине (2026-12-12), пачки 17–21:** `ssh beta@debian` без guiro в `PATH`, пустой
  `GUIRO_CACHE_DIR` на каждый SDK; uv, Go 1.27.5, Node 24.24, .NET 10.0.405 — в `~/sdk-tools` (скрипт стенда
  `~/clean-sdk.sh`). PyPI `guiro==0.1.0`, `guiro-go@v0.1.0`, `@autoguiro/guiro@0.1.0`, NuGet `Guiro 0.1.0`: первый
  `fetch` — четыре строки §11.6 и `sha256 ok` (24–52 с через Tailscale), второй — `using …/guiro (0.1.0)` за 0.09–0.34 с.
  Примеры на записанном дереве: pytest 4 passed, `go test …/examples` ok, `node --test` 2 pass, .NET `SelectorFor`
  → `application[name="sample-app"] >> *[id="scanButton"]`. Найдено: TS писал размер `.gz` (4.9 MB), остальные — бинаря
  (10.8 MB) → исправлено в guiro-ts `a9610b6`. 21/4, 21/6 уже были: `ProtocolMismatch` во всех SDK, `release.yml` SDK
  сверяет тег, `GUIRO_VERSION`, версию пакета и ответ 200 у каждого `.gz`.
