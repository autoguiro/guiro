# Пачка 18 — SDK для Go

Зависит от: 16; приёмка — 15 (релиз) | Стенд: любая ОС на фикстуре; Ubuntu VM для приёмки | Параллельно с 17, 19, 20

Репозиторий: **`autoguiro/guiro-go`** — отдельный (D20), создаёт владелец.
Пути ниже — от его корня; этот план, contracts.md и PROGRESS — в
репозитории guiro.

До релиза (15) пачка идёт на локальной сборке: бинарь и набор совместимости,
собранные как релизные (пачка 16, п. 12), через `GUIRO_BIN`. Шаги CI и
«Готово», которым нужен релиз, закрываются после 15; статус до этого — 🟡.

## Цель
ИИ пишет на Go тест (`go test`), который поднимает или находит guiro через
`TestMain`/`t.Cleanup` и работает с приложением по HTTP API.

## Прочитать
- [README.md](README.md) — D14–D20.
- [contracts.md](contracts.md) §3, §4, §6, §10, §11.
- Набор совместимости из релиза guiro (§11.5).

## Задачи
1. Корень репозитория — модуль `github.com/autoguiro/guiro-go`, пакет `guiro`, Go ≥1.22, **только
   стандартная библиотека** (`net/http`, `encoding/json`, `os/exec`).
2. Клиент по §11: `guiro.IsRunning(ctx, url)`, `guiro.Connect(ctx, opts)`,
   `guiro.Start(ctx, opts)` → `*Client`; `Close()` останавливает только
   свой сервер. `Options{Port, URL, Token, Binary, Fixture, Args}`; пустые
   поля берутся из окружения и §11.1. Верхнеуровневый
   `guiro.Launch(ctx, cmd, ...)` → `*App`, владеющий своим сервером (§11.2).
   Поиск и скачивание бинаря — §11.6 (`guiro.EnsureBinary(ctx, opts)`):
   stdlib (`net/http`, `compress/gzip`, `crypto/sha256`), таблица sha256 —
   `checksums_gen.go` из `checksums.json` релиза guiro той же версии
   (`go generate` перед тегом, файл коммитится — Go proxy берёт исходники); сообщения —
   `os.Stderr`. `go run <модуль>/cmd/guiro-fetch` — то же из консоли.
3. Методы — по §11.3 в CamelCase, первым аргументом `context.Context`:
   `Apps`, `Launch` → `*App` (`Close`, `Locator`), `Tree`, `Find`,
   `Inspect`, `Wait`, `Screenshot`, `Doctor`, `SelectorFor`; `Locator` с
   `Invoke`, `Click`, `Type`, `Press`, `SetValue`, `Toggle`, `Focus`,
   `Select`, `Expand`, `Collapse`, `Wait`, `WaitGone`, `Exists`, `Inspect`,
   `Text`. Опции действий — функциональные (`guiro.Timeout(d)`,
   `guiro.NoFallback()`).
4. Ошибки — по §11.4: `*guiro.Error{Code, Message, Fix, Candidates}`,
   константы кодов, `errors.Is(err, guiro.ErrNotFound)` и т.д.;
   `ErrNotRunning`, `ErrProtocolMismatch`.
5. Подпакет `guirotest`: `guirotest.Start(t)` (сервер на тест/пакет,
   остановка через `t.Cleanup`), `guirotest.Launch(t, c, cmd, ...)`
   (закрытие через `t.Cleanup`), при `t.Failed()` — снимок и дерево в
   `t.TempDir()` с путём в `t.Log`. Флаги/окружение — §11.1.
6. Тесты: набор совместимости против `guiro serve --port 0 --fixture …`;
   пример `example_test.go` (Example-функция для godoc) и
   `examples/sample_app_test.go`.
7. CI: `go vet`, `go test ./...` на ubuntu/windows/macos; бинарь и набор
   совместимости — из релиза guiro версии из файла `GUIRO_VERSION` (§11.5).

## Не делать
- Сторонние зависимости (testify и т.п.) в модуле SDK.
- Генерацию клиента из OpenAPI: API маленький, ручной клиент проще.

## Готово, когда
- `go test ./...` зелёный на фикстуре, conformance пройден.
- На стенде: тест с `guirotest.Start` + `Launch("kesl-gui")` + `Invoke`
  проходит под `go test` без ИИ; при уже работающем `guiro serve`
  используется он.
- На чистой VM без guiro: `go test` примера скачивает бинарь с
  сообщениями §11.6 в stderr и проходит; второй прогон — из кэша.
- Тесты §11.5 на скачивание проходят.
- `go vet` и `staticcheck` чисты.

## Стоп-и-спроси
- API или набору совместимости чего-то не хватает — не обходить в SDK, а
  записать задачу для репозитория guiro (README «Общие правила»).
- Путь модуля, если репозиторий назван иначе, — до первого тега (21).
