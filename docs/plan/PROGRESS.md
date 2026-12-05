# Прогресс

Статусы: ⬜ не начата · 🟡 в работе (ставится и коммитится до первой правки)
· ✅ готово · ⛔ заблокирована (причина ниже).

| №  | Пачка                                         | Статус |
|----|-----------------------------------------------|--------|
| 00 | Разведка стенда Linux и kesl-gui              | ✅     |
| 01 | Скелет workspace, модель, селекторы, CLI      | ✅     |
| 02 | Linux: чтение дерева AT-SPI                   | 🟡     |
| 03 | Linux: поиск, hit-test, фокус                 | ⬜     |
| 04 | Linux: семантические действия                 | ⬜     |
| 05 | Зонд Qt: из PoC в продукт, kesl-gui           | ⬜     |
| 06 | Linux: ввод и захват                          | ⬜     |
| 07 | Визуальный слой                               | ⬜     |
| 08 | MCP-сервер                                    | ⬜     |
| 09 | TUI-инспектор                                 | ⬜     |
| 10 | CDP и матрица Linux                           | ⬜     |
| 11 | Windows: чтение                               | ⬜     |
| 12 | Windows: действия, ввод, захват, зонд         | ⬜     |
| 13 | macOS: чтение                                 | ⬜     |
| 14 | macOS: действия, ввод, захват                 | ⬜     |
| 15 | Релиз                                         | ⬜     |
| 16 | Локальный HTTP API (`hangui serve`)           | ⬜     |
| 17 | SDK Python                                    | ⬜     |
| 18 | SDK Go                                        | ⬜     |
| 19 | SDK TypeScript/JavaScript                     | ⬜     |
| 20 | SDK C#                                        | ⬜     |
| 21 | Руководство для ИИ, публикация SDK            | ⬜     |

## Стенды

- Ubuntu VM (VMware), kesl-gui — `C:\Users\beta_win\Documents\Virtual Machines\Ubuntu 64-bit\Ubuntu 64-bit.vmx`,
  сеть VMnet8 (NAT), адрес 192.168.40.128 (DHCP, может смениться: `vmrun list` + `arp -a | grep 192.168.40.`).
  `ssh beta@192.168.40.128` по ключу `~/.ssh/id_ed25519`. Ubuntu 26.04.1, GNOME 50 на Wayland.
  sudo по паролю агент не использует — команды с root запускает владелец.
- Сборка Linux-кода и зондов — WSL Debian 13 (g++ 14, без root); заголовки Qt —
  `.deb` из архивов, распакованные в `~/hangui-deps/` (см. `docs/research/qt-probe-poc.md`).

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
Стенд сейчас: kesl-gui запущен с зондом (юнит `hangui-kesl-gui-probe`), на странице «Protection Center».

**Решение владельца (2026-10-29):** SDK для тестов, которые пишет ИИ и которые потом идут без ИИ —
Python, Go, TS/JS, C#. Принято: D14–D17, пачки 16–21; `hangui serve` — локальный HTTP API на порту 7357
(contracts.md §10), общий контракт SDK — §11; §6 (`port_in_use`, `forbidden`) и §7 (`selector_for`)
записаны заранее, пачка 16 сверяет их с реализацией.

**Решение владельца (2026-10-29):** бинарь — без зависимостей во время выполнения, минимального размера, умеет
всё на всех ОС; сборка может качать что угодно. Принято: D18 + architecture.md «Поставка» (Linux — только glibc
2.17, не musl: musl не подгрузит libpipewire; Windows `+crt-static`; зонды вшиты сжатыми; модели OCR скачиваются
при первом `vision`; бюджет ≤ 10 МБ, CI-гейт +5%). SDK при `launch`/`start` сам находит или скачивает hangui
и пишет об этом в stderr: D19, contracts.md §11.6 (+ `hangui version`, `hangui fetch ocr` в §5). Затронуты
пачки 01, 06, 07, 12, 14, 15, 17–21.

**Решение владельца (2026-10-29):** SDK — в отдельных репозиториях (`hangui-python`, `-go`, `-js`, `-dotnet`),
не в этом. Принято: D20. hangui пишется как продукт для пакетов: HTTP API §10 — публичный контракт, набор
совместимости — `conformance/` и релизный `hangui-conformance-<версия>.tar.gz` (§11.5), `checksums.json` — в
релизе; SDK собираются против релиза, не исходников. Затронуты architecture.md «Модули», contracts.md §11,
пачки 15–21; статус 17–20 ведётся здесь.

**Решение владельца (2026-11-07):** номер пачки больше не задаёт очерёдность, порядок — README «Порядок
выполнения». Зависимости сверены с задачами и «Готово» пачек и дополнены: 05 (пп. 5–6) → 02, 07 → 05,
09 → 04 и 05 (вместо 03), 12 и 14 → 08, 15 → 10 и 16, 16 → 06, 17–20 → 15 (приёмка). 17–20 до релиза идут на
локальной сборке из п. 12 пачки 16 и остаются 🟡 до шага 9. 08 идёт раньше 07, поэтому `snapshot` с PNG для
`vision` проверяет 07. Затронуты README, пачки 05, 07–09, 12, 14–20.

**01 (2026-12-05)** — workspace (resolver 3, edition 2024, stable), `crates/hangui-core`, `apps/hangui`.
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
