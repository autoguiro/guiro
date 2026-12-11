# Пачка 19 — SDK для TypeScript и JavaScript

Зависит от: 16; приёмка — 15 (релиз) | Стенд: любая ОС на фикстуре; Ubuntu VM для приёмки | Параллельно с 17, 18, 20

Репозиторий: **`autoguiro/guiro-ts`** — отдельный (D20), создаёт владелец.
Пути ниже — от его корня; этот план, contracts.md и PROGRESS — в
репозитории guiro.

До релиза (15) пачка идёт на локальной сборке: бинарь и набор совместимости,
собранные как релизные (пачка 16, п. 12), через `GUIRO_BIN`. Шаги CI и
«Готово», которым нужен релиз, закрываются после 15; статус до этого — 🟡.

## Цель
Один npm-пакет для TS и JS: тест на Vitest, Jest, `node:test` или
Playwright Test поднимает или находит guiro в `globalSetup`/`beforeAll` и
работает с приложением по HTTP API.

## Прочитать
- [README.md](README.md) — D14–D20.
- [contracts.md](contracts.md) §3, §4, §6, §10, §11.
- Набор совместимости из релиза guiro (§11.5).

## Задачи
1. Корень репозитория — пакет `guiro` (npm), исходник на TypeScript, сборка в ESM
   и CJS + `.d.ts` (`tsup`), Node ≥18, **без зависимостей во время
   выполнения** (встроенный `fetch`, `child_process`). JS-пользователь
   получает тот же API, TS — типы узлов, ролей, кодов ошибок из §1–§6.
2. Клиент по §11: `isRunning(opts?)`, `connect(opts?)`, `start(opts?)` →
   `Guiro`; `close()` останавливает только свой сервер; поддержка
   `await using` (`Symbol.asyncDispose`). Настройки и порт — §11.1.
   Верхнеуровневый `launch(command, opts?)` → `App`, владеющий своим
   сервером (§11.2).
   Поиск и скачивание бинаря — §11.6 (`ensureBinary(opts?)`): встроенные
   `fetch`, `zlib.gunzip`, `crypto`; встроенный `fetch` в Node 18–22 не
   читает `HTTPS_PROXY` — при заданном прокси идти через `node:https` +
   `CONNECT`, без зависимостей. Таблица sha256 — `src/checksums.ts`, генерируется при
   сборке пакета из `checksums.json` релиза guiro той же версии; сообщения — `process.stderr`.
   `npx guiro fetch` — то же из консоли (поле `bin` пакета).
3. Методы — по §11.3 в camelCase, все `async`: `apps`, `launch` → `App`
   (`close`, `locator`), `tree`, `find`, `inspect`, `wait`, `screenshot`,
   `doctor`, `selectorFor`; `Locator` с `invoke`, `click`, `type`, `press`,
   `setValue`, `toggle`, `focus`, `select`, `expand`, `collapse`, `wait`,
   `waitGone`, `exists`, `inspect`, `text`.
4. Ошибки — по §11.4: `GuiroError` с `code`, `fix`, `candidates`;
   `NotRunningError`, `ProtocolMismatchError`; объединение строковых
   литералов кодов в типах.
5. Интеграции без зависимостей от фреймворков (подпути экспорта):
   `guiro/global-setup` — функция для `globalSetup` Vitest/Jest/Playwright
   (сервер на весь прогон, URL передаётся воркерам через `GUIRO_URL`);
   `guiro/test` — `useGuiro()` и `useApp(cmd, opts)` для
   `beforeAll`/`afterAll` любого раннера. При падении — снимок и дерево в
   каталог отчётов.
6. Тесты: набор совместимости на `node:test` против
   `guiro serve --port 0 --fixture …`; примеры `examples/`
   (`vitest`, `jest`, `node:test`, обычный `.mjs` без TS).
7. CI: Node 18/22 на ubuntu/windows/macos, `tsc --noEmit`, eslint; бинарь
   и набор совместимости — из релиза guiro версии из файла
   `GUIRO_VERSION` (§11.5).

## Не делать
- Браузерную сборку (API отклоняет запросы с `Origin`, §10.2).
- Отдельные пакеты под каждый раннер.

## Готово, когда
- `npm test` зелёный на фикстуре, conformance пройден; пакет
  импортируется и из ESM, и из CJS (тест на оба).
- На стенде: тест Vitest с `globalSetup` запускает kesl-gui, нажимает
  «View», ждёт результат, закрывает — без ИИ.
- На чистой VM без guiro: `npm i` пакета и `node -e` с `launch(...)` —
  скачивание с сообщениями §11.6, второй запуск из кэша; тесты §11.5 на
  скачивание проходят.

## Стоп-и-спроси
- API или набору совместимости чего-то не хватает — не обходить в SDK, а
  записать задачу для репозитория guiro (README «Общие правила»).
- Имя `guiro` на npm занято — предложить scope (`@<owner>/guiro`) до
  публикации (21).
