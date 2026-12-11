# Пачка 20 — SDK для C# (.NET)

Зависит от: 16; приёмка — 15 (релиз) | Стенд: Windows-машина владельца на фикстуре; Ubuntu VM для приёмки | Параллельно с 17, 18, 19

Репозиторий: **`autoguiro/guiro-dotnet`** — отдельный (D20), создаёт
владелец. Пути ниже — от его корня; этот план, contracts.md и PROGRESS —
в репозитории guiro.

До релиза (15) пачка идёт на локальной сборке: бинарь и набор совместимости,
собранные как релизные (пачка 16, п. 12), через `GUIRO_BIN`. Шаги CI и
«Готово», которым нужен релиз, закрываются после 15; статус до этого — 🟡.

## Цель
ИИ пишет тест на xUnit, NUnit или MSTest: фикстура класса/сборки поднимает
или находит guiro и работает с приложением по HTTP API.

## Прочитать
- [README.md](README.md) — D14–D20.
- [contracts.md](contracts.md) §3, §4, §6, §10, §11.
- Набор совместимости из релиза guiro (§11.5).

## Задачи
1. Корень репозитория — решение с пакетом `Guiro` (NuGet), цели `net8.0` и
   `netstandard2.0`, зависимости — только `System.Text.Json` (для
   netstandard2.0). Nullable включён, XML-документация в пакете.
2. Клиент по §11: `GuiroClient.IsRunningAsync(...)`,
   `GuiroClient.ConnectAsync(options)`, `GuiroClient.StartAsync(options)`
   → `GuiroClient : IAsyncDisposable` (останавливает только свой сервер).
   `GuiroOptions { Port, Url, Token, Binary, Fixture, Args }`; пустые поля
   — из окружения и §11.1. Верхнеуровневый `Guiro.LaunchAsync(command, ...)`
   → `GuiroApp`, владеющий своим сервером (§11.2).
   Поиск и скачивание бинаря — §11.6 (`Guiro.EnsureBinaryAsync()`):
   `HttpClient`, `GZipStream`, `SHA256` (всё есть в netstandard2.0);
   `chmod +x` на Linux/macOS — `File.SetUnixFileMode` на net8.0, на
   netstandard2.0 — `chmod` через `Process`. Таблица sha256 — генерируемый при
   сборке `Checksums.g.cs` из `checksums.json` релиза guiro той же версии; сообщения — `Console.Error`.
3. Методы — по §11.3 в PascalCase с суффиксом `Async` и
   `CancellationToken`: `AppsAsync`, `LaunchAsync` → `GuiroApp`
   (`CloseAsync`, `Locator`), `TreeAsync`, `FindAsync`, `InspectAsync`,
   `WaitAsync`, `ScreenshotAsync`, `DoctorAsync`, `SelectorForAsync`;
   `Locator` с `InvokeAsync`, `ClickAsync`, `TypeAsync`, `PressAsync`,
   `SetValueAsync`, `ToggleAsync`, `FocusAsync`, `SelectAsync`,
   `ExpandAsync`, `CollapseAsync`, `WaitAsync`, `WaitGoneAsync`,
   `ExistsAsync`, `InspectAsync`, `TextAsync`.
4. Ошибки — по §11.4: `GuiroException { Code, Fix, Candidates }`,
   `enum GuiroErrorCode`, подклассы `NotFoundException`,
   `TimeoutException`, …; `GuiroNotRunningException`,
   `GuiroProtocolMismatchException`.
5. Интеграции — без зависимостей ядра от фреймворков: пакет
   `Guiro.Xunit` (`GuiroFixture : IAsyncLifetime` для `IClassFixture`/
   `ICollectionFixture`, `AppFixture`); для NUnit и MSTest — примеры
   `[OneTimeSetUp]`/`[AssemblyInitialize]` в документации, без пакетов.
   При падении — снимок и дерево в каталог результатов теста.
6. Тесты: набор совместимости на xUnit против
   `guiro serve --port 0 --fixture …`; примеры `examples/` (xUnit, NUnit,
   MSTest).
7. CI: `dotnet test` на ubuntu/windows/macos; бинарь и набор совместимости —
   из релиза guiro версии из файла `GUIRO_VERSION` (§11.5).

## Не делать
- Синхронные дубли методов (`.Result` в тестах — на совести пользователя).
- Пакеты `Guiro.NUnit`/`Guiro.MSTest` — пока хватает примеров.

## Готово, когда
- `dotnet test` зелёный на фикстуре, conformance пройден, сборка
  без предупреждений (`TreatWarningsAsErrors`).
- На стенде: xUnit-тест с `GuiroFixture` запускает kesl-gui, нажимает
  «View», ждёт результат, закрывает — без ИИ.
- На чистой VM без guiro: `dotnet test` примера скачивает бинарь с
  сообщениями §11.6 в stderr и проходит; второй прогон — из кэша; тесты
  §11.5 на скачивание проходят.

## Стоп-и-спроси
- API или набору совместимости чего-то не хватает — не обходить в SDK, а
  записать задачу для репозитория guiro (README «Общие правила»).
- Префикс `Guiro` на NuGet занят или требует резервирования — до
  публикации (21).
