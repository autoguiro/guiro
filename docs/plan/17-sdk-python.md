# Пачка 17 — SDK для Python (`guiro`, pytest)

Зависит от: 16; приёмка — 15 (релиз) | Стенд: любая ОС на фикстуре; Ubuntu VM для приёмки | Параллельно с 18, 19, 20

Репозиторий: **`insigmo/guiro-python`** — отдельный (D20), создаёт
владелец. Пути ниже — от его корня; этот план, contracts.md и PROGRESS —
в репозитории guiro.

До релиза (15) пачка идёт на локальной сборке: бинарь и набор совместимости,
собранные как релизные (пачка 16, п. 12), через `GUIRO_BIN`. Шаги CI и
«Готово», которым нужен релиз, закрываются после 15; статус до этого — 🟡.

## Цель
ИИ пишет на Python тест, который потом сам по себе запускается `pytest`:
фикстура поднимает (или находит) guiro, тест запускает приложение, жмёт,
проверяет, закрывает.

## Прочитать
- [README.md](README.md) — D14–D20.
- [contracts.md](contracts.md) §3, §4, §6, §10, §11.
- Набор совместимости из релиза guiro (§11.5).

## Задачи
1. Корень репозитория — пакет `guiro` (PyPI), Python ≥3.9, `pyproject.toml`
   (hatchling), **без зависимостей во время выполнения** (`urllib.request`,
   `json`, `subprocess`). Полные аннотации типов, `py.typed`.
2. Клиент по §11: `guiro.is_running(url=None)`, `guiro.connect(...)`,
   `guiro.start(port=None, fixture=None, binary=None, args=())` →
   `Guiro` (контекстный менеджер; `close()` останавливает только свой сервер).
   Порядок настроек и порт по умолчанию — §11.1. Верхнеуровневый
   `guiro.launch(command, ...)` → `App`, владеющий своим сервером (§11.2).
   Поиск и скачивание бинаря — §11.6 (`guiro.ensure_binary()`): stdlib
   (`urllib.request`, `gzip`, `hashlib`, блокировка — `fcntl`/`msvcrt`),
   таблица sha256 — модуль `guiro/_checksums.py`, генерируется при сборке пакета из
   `checksums.json` релиза guiro той же версии; сообщения — `print(..., file=sys.stderr)`.
   `python -m guiro fetch` — то же из консоли (для образов CI).
3. Методы — по §11.3 в snake_case: `apps()`, `launch(...)` → `App`
   (`app.close()`, `app.locator(...)`), `tree`, `find`, `inspect`, `wait`,
   `screenshot(path)`, `doctor`, `selector_for`; `Locator` с `invoke`,
   `click`, `type`, `press`, `set_value`, `toggle`, `focus`, `select`,
   `expand`, `collapse`, `wait`, `wait_gone`, `exists`, `inspect`, `text`.
4. Ошибки — по §11.4: `GuiroError(code, message, fix, candidates)` и
   подклассы по коду (`NotFound`, `Ambiguous`, `Disabled`, `Timeout`, …),
   плюс `NotRunning`, `ProtocolMismatch`. Сообщение включает `fix`.
5. Плагин pytest (entry point `pytest11`, модуль `guiro.pytest_plugin`):
   фикстура `guiro` (scope `session`: `start()` / остановка), фикстура
   `guiro_app` (фабрика: `guiro_app("kesl-gui", probe="auto")` —
   запуск в тесте, закрытие в teardown), опции `--guiro-port`,
   `--guiro-url`, `--guiro-bin`, `--guiro-fixture`. При падении теста —
   снимок экрана и текстовое дерево приложения в `tmp_path` и в отчёт.
6. Тесты пакета: набор совместимости против
   `guiro serve --port 0 --fixture …`; юнит-тесты разбора настроек;
   пример `examples/test_sample_app.py` на фикстуре.
7. CI: Python 3.9 и 3.13 на ubuntu/windows/macos; бинарь и набор
   совместимости — из релиза guiro версии из файла `GUIRO_VERSION` (§11.5).

## Не делать
- async-API (`asyncio`) — после первого релиза, если попросят.
- Запуск guiro через CLI вместо HTTP (кроме `guiro serve` в `start()`).
- Обёртки над unittest/robotframework — достаточно обычного клиента.

## Готово, когда
- `pytest` зелёный на фикстуре, conformance пройден полностью.
- На стенде: тест из трёх строк (`guiro_app("kesl-gui")` →
  `locator('button[name="View"]').invoke()` → `wait`) проходит под
  `pytest` без ИИ; второй запуск при уже работающем `guiro serve` его
  использует и не останавливает.
- На чистой VM без guiro: `pip install` пакета, затем
  `guiro.launch("gnome-calculator")` в `python -c` — в stderr строки §11.6
  о скачивании, приложение запущено; второй запуск — без сети, из кэша.
- Тесты §11.5 на скачивание проходят.
- `mypy --strict` и `ruff` чисты.

## Стоп-и-спроси
- API или набору совместимости чего-то не хватает — не обходить в SDK, а
  записать задачу для репозитория guiro (README «Общие правила»).
- Имя `guiro` на PyPI занято — предложить другое до публикации (21).
