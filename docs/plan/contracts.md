# Контракты guiro

Единый источник имён, которые используют несколько пачек. Меняет только та
пачка, что вводит элемент; изменение — отдельной строкой в PROGRESS.md.

## 1. Узел (`guiro_core::Node`)

JSON-вид (поле опускается, если ОС его не дала; `null` не пишется):

```json
{
  "ref": "e12",
  "role": "button",
  "native_role": "push button",
  "source": "a11y",
  "confidence": 1.0,
  "name": "Scan",
  "description": "Start a full scan",
  "value": "42",
  "native_id": "scanButton",
  "class": "QPushButton",
  "app": "kesl-gui",
  "pid": 1234,
  "bounds": { "x": 10, "y": 20, "w": 80, "h": 24 },
  "window_bounds": { "x": 24, "y": 428, "w": 56, "h": 40 },
  "states": ["enabled", "visible", "focusable"],
  "actions": ["invoke", "focus"],
  "child_count": 0,
  "children": []
}
```

- `ref` — есть только в MCP/TUI (D7). В CLI отсутствует.
- `source` — `a11y` | `probe` | `cdp` | `vision` (architecture.md).
  `confidence` — только у `vision` (0..1); у остальных поле опускается.
- `class` — класс тулкита (`QPushButton`, `KLButton_QMLTYPE_10`, UIA
  `ClassName`, DOM-тег для `cdp`; AX — `AXSubrole`, класса в AX нет: пачка 13).
- `native_id` — UIA `AutomationId`, AT-SPI `accessible_id` (атрибут `id`),
  AX `AXIdentifier`.
- `bounds` — экранные координаты в физических пикселях (Windows, X11) или
  точках (macOS); на Wayland — отсутствует, если ОС не дала глобальных
  координат (не подставлять оконные).
- `window_bounds` — координаты внутри окна верхнего уровня (введено пачкой 02:
  AT-SPI `Component.GetExtents(Window)`). Есть, когда ОС дала их, и независимо
  от `bounds`; на Wayland это единственный источник координат.
- `children` — только в выводе `tree`; в остальных — `child_count`.

**Состояния** (`states`): `enabled`, `visible`, `showing`, `offscreen`,
`focusable`, `focused`, `selectable`, `selected`, `checkable`, `checked`,
`mixed`, `expandable`, `expanded`, `editable`, `read_only`, `modal`, `busy`,
`default`. Это множество: в JSON состояния идут в порядке этого списка, а не
в порядке источника, — вывод не зависит от ОС.

## 2. Роли (`guiro_core::Role`, snake_case)

`application`, `window`, `dialog`, `pane`, `group`, `button`,
`toggle_button`, `check_box`, `radio_button`, `combo_box`, `edit`, `text`,
`document`, `link`, `image`, `list`, `list_item`, `tree`, `tree_item`,
`table`, `row`, `cell`, `column_header`, `tab_list`, `tab`, `tab_panel`,
`menu_bar`, `menu`, `menu_item`, `tool_bar`, `status_bar`, `progress_bar`,
`slider`, `spin_button`, `scroll_bar`, `separator`, `tooltip`, `heading`,
`unknown`.

Таблицы соответствия (AT-SPI role / UIA ControlType / AX role) живут в
коде платформенного крейта рядом с тестом, проверяющим, что каждая
нормализованная роль кем-то покрыта.

## 3. Селекторы

```
selector := step ( combinator step )*
combinator := ">"        прямой потомок
            | ">>"       любой потомок
step     := (role | "*") filter* pseudo*
filter   := "[" attr op quoted "]"
quoted   := '"' ( знак, кроме " и \  |  '\"'  |  '\\' )* '"'
attr     := name | id | class | value | description | native_role | app | pid | source
op       := "="  точное | "~=" подстрока без учёта регистра | "^=" начало | "$=" конец
pseudo   := ":nth(N)"  (с 1, среди совпавших у одного родителя)
          | ":enabled" | ":focused" | ":visible" | ":checked" | ":selected"
```

Первый шаг матчится с приложениями (`application[name="kesl-gui"]`), если
роль `application` или есть фильтр `app`/`pid`; иначе поиск идёт по всем
приложениям. Примеры:

```
application[name="kesl-gui"] >> button[name="Scan"]
window[name~="kaspersky"] >> tab_list > tab:nth(2)
*[id="scanButton"]
```

В значении `\"` — кавычка, `\\` — обратная косая черта; другой знак после `\`
— ошибка разбора. Генераторы селекторов (`selector_for`, §10.3 `selector`)
экранируют так же (`guiro_core::quote`), поэтому `id` и имя с кавычкой
остаются короткой формой. В оболочке селектор обычно в одинарных кавычках
(`'*[name="say \"hi\""]'`); в cmd.exe — в двойных, с `\"` вместо каждой `"`
(`"application[name=\"Taskmgr\"]"`).

`find` возвращает все совпадения; действия требуют ровно одно совпадение,
иначе ошибка `ambiguous` со списком кандидатов.

## 4. Действия

Семантические (через API доступности): `invoke`, `focus`, `set_value`
(аргумент `value`), `toggle`, `expand`, `collapse`, `select`,
`scroll_into_view`.

Ввод (синтетический, D1): `click` (`button`: left/right/middle, `count`),
`type` (`text`), `key` (`chord`: `ctrl+s`, `alt+f4`, `enter`; имена клавиш —
по позиции, evdev-коды как канонические, как в lumepeer ADR 0065/0108).

Результат действия:
```json
{ "ok": true, "action": "invoke", "via": "semantic", "target": { ...Node } }
```
`via`: `semantic` (API доступности или семантика зонда), `in_process`
(событие тулкита, отправленное зондом внутри процесса), `input` (ввод ОС по
координатам). Порядок попыток — этот же; `--no-fallback` разрешает только
`semantic`. Перед действием узел перечитывается: нет `enabled` → `disabled`.

## 5. CLI (`guiro`)

```
guiro doctor [<app>] [--request]           окружение; для app — доступные ступени;
                                            --request — системные запросы Accessibility и
                                            Screen Recording (macOS)
guiro launch [--probe auto|qt5|qt6|none] [--cdp] [--timeout MS] -- <cmd> [args]
                                            запуск приложения с зондом/CDP;
                                            `--cdp` (Linux): Chromium/Electron с
                                            `--remote-debugging-port=0`, порт из лога
                                            или `DevToolsActivePort`; на Windows/macOS — `unsupported`
                                            ждёт `hello` (10000 мс), json: {pid,app,sources,log}
guiro apps                                 [--format text|json]
guiro tree [<selector>] [--depth N] [--all] [--source S] [--format text|json]
guiro screenshot (<selector> | --app A | --screen) -o <file.png>
guiro find <selector> [--source S]         [--format text|json]
guiro inspect (<selector> | --at X,Y | --focused) [--source S] [--format text|json]
guiro watch [--focus] [--hover]            поток событий до Ctrl+C
guiro do <action> <selector> [--value V] [--no-fallback] [--dry-run] [--source S]
guiro click (<selector> | --at X,Y) [--button B] [--count N] [--source S]
guiro type <text> [--into <selector>]
guiro key <chord>
guiro wait <selector> [--gone] [--state S] [--timeout MS] [--source S]
guiro serve [--port N] [--host A] [--token T] [--keep-apps] [--exit-with PID]
                                            локальный HTTP API (§10)
guiro a11y (status | enable)               только Linux
guiro mcp                                  MCP-сервер по stdio
guiro tui                                  интерактивный инспектор
guiro version [--format text|json]         {"name":"guiro","version":"…","protocol":1,"os":"linux","arch":"x86_64"}
guiro fetch ocr [--format text|json]       скачать модели OCR в кэш заранее (architecture.md «Поставка»),
                                            json: {dir,files}
```

`--fixture <file.json>` (скрытый) — подставляет провайдер-фикстуру вместо ОС.
`--source S` (`a11y`, `probe`, `cdp`, `vision`): приложение, которое знают
несколько источников, показывает дерево этого источника, а селектор совпадает
только с его узлами (`Selector::only_from` — фильтр `[source="S"]` на последнем
шаге). Без `--source` у приложения с непустым деревом доступности остаётся оно
(§8): на Windows UIA перечисляет приложения по окнам, поэтому у Qt-приложения
дерево UIA есть всегда, и узлы только зонда (самодельные элементы QML)
адресуют `--source probe`: `guiro do invoke --source probe '… >> *[name="View"]'`.
По умолчанию `tree` скрывает `offscreen`/невидимые узлы; `--all` показывает.

Текстовый формат дерева (для человека и LLM, одна строка на узел):
```
window "Kaspersky Endpoint Security" [focused]
  tab_list
    tab "Monitoring" [selected]
    button "Scan" #scanButton (invoke)
```
`#…` — `native_id`, `[…]` — значимые состояния, `(…)` — действия.
Имя в кавычках записано как значение селектора (§3: `\"`, `\\`), его можно
скопировать в `[name="…"]`. Перевод строки в имени и в `native_id` (UIA:
`Line 1,⏎Column 1` в строке состояния Блокнота) печатается знаком `⏎`, чтобы
узел оставался одной строкой; такое имя адресуют частью без переноса
(`[name~="Column 1"]`). JSON (§1) отдаёт имя без изменений.
В `[…]` не печатаются `enabled`, `visible`, `showing`, `focusable`,
`selectable` (они есть почти у каждого узла); если у узла **с действиями** нет
`enabled`, вместо него печатается `disabled` — так выключенный элемент виден в
карте, которую читает ИИ (D9).

Узел `vision` (кроме приложения) кончается местом в окне, ` @x,y wxh`
(`window_bounds`): по нему модель сверяет строку с PNG окна.

Модели OCR (пачка 07) не входят в бинарь: `<cache>/guiro/models/`
(`<cache>` как в §11.6 п. 3) — `text-detection.onnx`, `text-recognition.onnx`;
адрес — `<base>/models/<файл>`, `<base>` — `GUIRO_DOWNLOAD_URL`, иначе
хранилище моделей `ocrs`. sha256 и размер вшиты в бинарь; запись во
временный файл и атомарное переименование; `GUIRO_DOWNLOAD=0`,
`GUIRO_DOWNLOAD_TIMEOUT_MS` и строки `guiro:` в stderr — как в §11.6.
Скачиваются при первом чтении `vision` или `guiro fetch ocr`. Сеть, HTTP или
сумма — `internal`, `GUIRO_DOWNLOAD=0` — `unsupported`; `fix` — адреса файлов и
каталог, куда положить их вручную.

Windows (пачка 12): по умолчанию тоже `ocrs`; `GUIRO_OCR=os` читает
`Windows.Media.Ocr` (языки профиля пользователя, без моделей) — быстрее, но
теряет подписи из одного знака (platform-notes.md, Windows). Окно, которое не
следует DPI монитора (WinForms при 250 %), рисует себя меньше, чем стоит на
экране: `vision` читает его в этом размере и пересчитывает рамки в физические
пиксели, `screenshot` такого окна растянут до физического размера попиксельно
(`guiro_vision::Screen::capture_drawn`).

macOS (пачка 14): по умолчанию OCR ОС — Vision (`VNRecognizeTextRequest`,
accurate, en-US и ru-RU), моделей не качает; `GUIRO_OCR=ocrs` — модели как
выше. Снимок окна — ScreenCaptureKit, нужно разрешение Screen Recording
(`doctor`, строка `screen_recording`); без него `screenshot` и
`--source vision` — `permission_denied` с шагами в `fix`.

Linux (2026-12-11): `doctor` пишет строку `compositor_fds` — открытые fd
оболочки рабочего стола этого пользователя (`cinnamon`, `gnome-shell`,
`kwin_wayland`, `kwin_x11`, `mutter`, `muffin`, `xfwm4`, `marco`, `openbox`)
против её мягкого лимита: `ok` до 80 %, дальше `warning` с `fix`
(перезапуск оболочки или перелогин). Оболочки нет — строки нет. Приложение с
мостом at-spi2-atk держит 3 pidfd на каждого клиента AT-SPI, открывшего к нему
p2p-соединение; guiro p2p не открывает (`vendor/atspi`).

## 6. Ошибки и коды выхода

| Код ошибки | Exit | Когда |
|---|---|---|
| — | 0 | успех |
| `internal` | 1 | непредвиденная ошибка |
| `usage` | 2 | неверные аргументы, синтаксис селектора |
| `not_found` | 3 | селектор ничего не нашёл |
| `ambiguous` | 4 | действие, а совпадений > 1 |
| `unsupported` | 5 | ОС/оболочка не даёт нужного API (D9) |
| `permission_denied` | 6 | ОС отказала, есть что включить; несёт `fix` |
| `timeout` | 7 | `wait` или действие не дождались |
| `stale` | 8 | ссылка/элемент больше не существует |
| `disabled` | 9 | элемент выключен (`enabled` нет), действие не выполнялось |
| `port_in_use` | 10 | `guiro serve`: порт занят (§10.1) |
| `forbidden` | — | только HTTP: нет токена, `Origin`, чужой `Host` (§10.2) |

JSON ошибки: `{ "error": "permission_denied", "message": "...", "fix": "..." }`.
Два кода несут больше полей: `ambiguous` — `candidates`, список путей к
совпадениям в формате §5 (`window "X" > tab_list > tab "Network"`), `timeout` —
`cause`, последняя ошибка до истечения срока (§10.4).

## 7. MCP-инструменты (`guiro mcp`)

| Инструмент | Аргументы | Возвращает |
|---|---|---|
| `list_apps` | — | приложения (имя, pid, доступные ступени) |
| `launch` | `command`, `args?`, `probe?` | pid; приложение с зондом |
| `snapshot` | `app?`, `selector?`, `depth?`, `source?` | текстовое дерево со ссылками `[e12]`; `source` показывает эту ступень и у приложения, у которого есть богаче; для `vision` — плюс PNG окна |
| `screenshot` | `app` \| `ref` | PNG |
| `click_at` | `app`, `x`, `y` (в окне) | результат §4, `via: input` |
| `find` | `selector` | узлы со ссылками |
| `inspect` | `ref` \| `selector` | все свойства узла |
| `act` | `ref` \| `selector`, `action`, `value?` | результат §4 |
| `type_text` | `text`, `ref?` | результат §4 |
| `press_key` | `chord` | результат §4 |
| `wait_for` | `selector`, `gone?`, `timeout_ms?` | узел или `timeout` |
| `doctor` | `app?` | список проверок; для `app` — его ступени |
| `selector_for` | `ref` | устойчивый селектор для теста (тот же порядок, что §10.3 `selector`; HTTP вдобавок отдаёт `alternatives`) |

Ссылки живут до следующего `snapshot` в этой сессии (D7).
Строка `snapshot` — формат §5 с префиксом `[eN] `; `find`, `inspect`,
`wait_for` и действия добавляют ссылки в ту же таблицу. Без `depth` снимок
обходит дерево по уровням и останавливается на `SNAPSHOT_BUDGET` узлах
(`guiro_mcp`, пачка 08): у недочитанного узла ` … N children`, в конце
подсказка. Ошибка инструмента — `isError: true` и текст §6 (`error_text`) с
`fix`. Реализация — `crates/guiro-mcp`; платформа (провайдер, `launch`,
`doctor`) приходит через трейт `guiro_core::Host` (пачка 16 вынесла его в ядро,
`guiro_mcp::Host` — реэкспорт; см. §10). `snapshot` с `source` берёт провайдер
`Host::open_for(source)` (пачка 07; по умолчанию — `open`); ссылка помнит этот
источник, и `act`/`inspect`/`type_text`/`screenshot`/`selector_for` по ней идут
в тот же провайдер (долг 12: у провайдера `open` нет соединения с зондом).

## 8. Трейт `Provider` (сигнатуры зафиксированы пачкой 01)

```rust
pub trait Provider: Send + Sync {
    fn apps(&self) -> Result<Vec<(Handle, Node)>>;
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>>;
    fn node(&self, handle: &Handle) -> Result<Node>;        // перечитать
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>>;
    fn focused(&self) -> Result<Option<(Handle, Node)>>;
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>>;   // None у приложения
    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome>;
    fn plan(&self, handle: &Handle, action: &Action) -> Result<String>;   // для --dry-run
    fn subscribe(&self, kinds: &[EventKind]) -> Result<()>;        // добавить виды
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>>;  // None = срок вышел
    fn pointer(&self) -> Result<(i32, i32)>;                  // те же координаты, что at_point
    fn doctor(&self) -> Vec<Check>;
    // пачка 06; по умолчанию `unsupported`
    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()>;   // click --at, type, key
    fn screenshot(&self, shot: &Shot) -> Result<Image>;
}

pub enum Shot { App(String), Element(Handle), Screen }   // --app, <selector>, --screen

pub enum EventKind { Focus, Name, State, Children }

pub struct Event {
    pub kind: EventKind,
    pub detail: Option<String>,   // что сказал источник: имя состояния, свойство
    pub handle: Handle,
    pub node: Node,               // перечитана после изменения
}

pub struct Handle { /* ключ + непрозрачный платформенный объект */ }
impl Handle {
    pub const ROOT: Handle;                        // общий «родитель» приложений
    pub fn opaque(key: impl Into<String>) -> Self; // ключ описывает элемент целиком
    pub fn with_data(key: impl Into<String>, data: Arc<dyn Any + Send + Sync>) -> Self;
    pub fn key(&self) -> &str;
    pub fn data<T: Any>(&self) -> Option<&T>;      // живой объект платформы
}

pub struct Check {
    pub name: String,
    pub status: CheckStatus,                       // `ok` | `warning` | `missing`
    pub detail: Option<String>,
    pub fix: Option<String>,
}
```

`Handle` — непрозрачный платформенный указатель (AT-SPI: bus name + object
path; UIA: элемент + RuntimeId; AX: `AXUIElementRef`, ключ `app:<pid>` у приложения и
`ax:<pid>:<CFHash>` ниже (пачка 13); зонд: pid + id объекта;
vision: ключ `v<pid>/w<окно>/<роль>@x,y,w,h`, прямоугольник в окне; при
перечитывании элемент ищется по прямоугольнику с IoU > 0,5). Равенство, хэш и `Debug` — по ключу; ключ
остаётся прежним между вызовами, умерший элемент → `stale`. `apps()` отдаёт
`Handle` вместе с `Node`, иначе в приложение нельзя спуститься.

Каждый `Node`, который возвращает провайдер, — без `children` и с заполненным
`child_count` (§1); дерево собирает `guiro_core::read_tree(provider, handle,
node, &TreeOptions { depth, all, source })` по одному вызову `children` на
уровень. Поиск по селектору (§3) — `guiro_core::find` / `find_one`; они тоже
читают только нужные уровни. `guiro_core::FixtureProvider` (§5 `--fixture`) —
эталонная реализация поверх JSON-дерева: на ней тестируются ядро и CLI до
появления платформенных крейтов. Её `screenshot` (пачка 16) — серый PNG
размером `bounds` элемента или первого окна приложения (так SDK проверяют
путь PNG без графики); `Shot::Screen`, `at_point`, `input` — `unsupported`.

События (`watch`) — пачка 03: `subscribe` регистрирует виды в источнике,
`next_event` ждёт одно событие не дольше `timeout` и перечитывает узел, поэтому
`Event.node` показывает состояние **после** изменения. `plan` (пачка 04)
возвращает текст вызова, который сделает `perform`, — его печатает
`do --dry-run`; по умолчанию это имя действия. Ожидание (`wait`, `wait_for`, §10.4) —
`guiro_core::wait_for(provider, &selector, &WaitOptions { gone, state, timeout })`
(пачка 08): события плюс опрос раз в 250 мс; ждёт только `not_found`/`stale`. `input` (пачка 06) — ввод без элемента
(`click --at`, `type` без `--into`, `key`); ввод в элемент идёт через `perform` (узел перечитывается).
`screenshot` возвращает RGBA (`guiro_core::Image`), CLI пишет PNG. Имена клавиш аккорда —
`guiro_core::Chord` (позиции US-раскладки → evdev). `pointer` и `at_point`
работают в одних координатах (§1): там, где экранных координат нет (Wayland),
оба отвечают `unsupported`. `parent` нужен генератору селекторов —
`guiro_core::selector_for(provider, handle, node) -> Result<String>`: самый
короткий уникальный из `application[…] >> *[id=…]`, `application[…] >>
role[name=…]` и пути `application[…] > *:nth(N) > …`; селектор ограничен
приложением, как в §11.3. `selector_candidates` (пачка 16) отдаёт все
уникальные из них в том же порядке — первый совпадает с `selector_for`. Несколько провайдеров (a11y, зонд, CDP, vision)
объединяет `guiro_core::MergedProvider::new(providers, prefer: Option<Source>)`
(пачка 05): ключи оборачиваются как `"<номер провайдера>|<ключ>"`; на один
pid — одно приложение: первый провайдер (a11y), у чьего узла есть дети
(`child_count > 0`), иначе первый; `prefer` (`tree --source`) выбирает
источник явно. На Linux порядок провайдеров — CDP, a11y, зонд, vision
(пачка 10): приложение, запущенное с `--cdp`, отвечает деревом CDP; ключи
CDP — `cdp:<pid>`, `cdp:<pid>:<target>`, `cdp:<pid>:<target>:b<backendNodeId>`
(узел без DOM-узла — `a<AXNodeId>`). Перерисованный фреймворком узел (DOM-узел
заменён) остаётся тем же элементом, если в странице ровно один узел с его
ролью, именем, DOM-id и тегом. `at_point` и `focused` спрашивают провайдеры с последнего
(зонд раньше a11y) и берут первый непустой ответ. `input` и `screenshot`
(кроме `Shot::Element`, который идёт источнику элемента) — первому
провайдеру, ответившему не `unsupported`; на Linux без шины AT-SPI место
a11y занимает рабочий стол пачки 06 (`guiro_linux::connect`).

## 9. Протокол зондов (`probes/*` ↔ `guiro-probe`)

Сокет: Linux/macOS — `$XDG_RUNTIME_DIR/guiro/<toolkit>-<pid>.sock`
(иначе `$TMPDIR`), права только владельца; Windows — named pipe
`\\.\pipe\guiro-<toolkit>-<pid>`. Одна JSON-строка на запрос и на ответ.

| Запрос | Ответ |
|---|---|
| `{"cmd":"hello"}` | `{"toolkit":"qt5","version":"5.9.5","pid":…,"app":"…","platform":"xcb","protocol":1}` |
| `{"cmd":"tree","depth":N?}` | `{…заголовок hello…,"windows":[{id,class,title,visible,active,geometry,root}]}`; узел: `id`, `class`, `objectName?`, `visible`, `enabled`, `focused?`, `rect` (в окне), `z?`, `props{}`, `writable[]` (`text`/`value`/`checked`), `methods[]` (`click`/`clicked`/`toggle`), `acc{role,name,description?,value?,states[],actions[]}?`, `children[]?`, `child_count` |
| `{"cmd":"act","id":…,"action":"invoke"\|"focus"\|"set_value"\|"toggle","value"?:…,"no_fallback"?:true}` | `{"ok":true,"via":"semantic"\|"in_process"}` или ошибка §6 |
| `{"cmd":"key","id"?:…,"chord":"ctrl+a"}`, `{"cmd":"type","id"?:…,"text":"…"}` | как `act` |

Qt 5: сокет `qt5-<pid>.sock`, на Windows — pipe `\\.\pipe\guiro-qt5-<pid>` (зонд грузит `guiro launch`: процесс создаётся приостановленным, `LoadLibraryW` удалённым потоком; файл зонда — `guiro_qt5_probe.dll`, на Linux `libguiro_qt5_probe.so`, на macOS `libguiro_qt5_probe.dylib` (`DYLD_INSERT_LIBRARIES`; программам с hardened runtime без entitlement `allow-dyld-environment-variables` и системным под SIP dyld его не даёт: `launch --probe qt5` — `unsupported`, `auto` запускает без зонда, `doctor <app>` пишет строку `injection`), в `$GUIRO_PROBE_DIR/qt5/<major.minor>/`); ответ уходит до действия (действие —
`QTimer::singleShot(0)`), поэтому клиент ждёт ~150 мс перед проверкой.
`focused` есть только у узла с фокусом в активном окне приложения.
`z` — `QQuickItem::z`, только если не 0: Qt Quick рисует соседей и проверяет попадание по `z`, затем по порядку.
Hit-test (`inspect --at`, `watch --hover`) идёт по соседям в обратном порядке отрисовки, проходит сквозь
безымянный лист-`pane` без действий (рамка окна поверх содержимого) и останавливается на кнопкоподобном
узле (button, toggle, check box, radio, menu item, link): его значок и подпись — часть кнопки.
`no_fallback` запрещает синтетический `QMouseEvent` (`via: in_process`).
`id` живёт, пока жив объект; мёртвый → `stale`.

## 10. HTTP API (`guiro serve`, пачка 16)

Тела — те же JSON, что у CLI `--format json` (§1, §4, §6). Адресация —
только селекторы §3 (D7, D15); ссылок `eN` в HTTP нет.

### 10.1 Запуск

```
guiro serve [--port N] [--host 127.0.0.1] [--token T] [--fixture F]
             [--keep-apps] [--exit-with PID]
```

- `--port`: по умолчанию **7357** (D15); `0` — свободный порт от ОС.
  Порт занят → exit 10 `port_in_use`; в `fix` — pid чужого `guiro serve`,
  если есть его файл состояния, иначе «другая программа» / «ОС не даёт
  порт» (на Windows — диапазон исключённых портов, `netsh int ipv4 show
  excludedportrange protocol=tcp`), и совет `--port 0`.
- `--exit-with PID`: сервер завершается, когда процесс PID умер (проверка
  раз в 500 мс; SDK передаёт свой pid — упавший прогон тестов не оставляет сервер).
- Готовность — одна JSON-строка в stdout, больше в stdout ничего не пишется:
  `{"event":"listening","url":"http://127.0.0.1:7357","port":7357,"pid":…,"state_file":"…"}`.
  В stderr — по строке на запрос (`guiro: POST /v1/act 200 12 ms`); читать
  его обязательно (в файл или поток), иначе полный pipe остановит сервер.
- Ошибка запуска — exit-код §6 и **последней строкой stderr** — ошибка §6
  одной строкой JSON (у `serve` всегда JSON, флага `--format` нет).
- Файл состояния `serve-<port>.json` (`{url,port,pid,token,version,protocol}`,
  права только владельца — каталог 0700, файл 0600): Linux/macOS —
  `$XDG_RUNTIME_DIR/guiro/` (иначе `$TMPDIR/guiro-<uid>/`), Windows —
  `%LOCALAPPDATA%\guiro\run\`. Удаляется при остановке.
- Остановка: `POST /v1/shutdown` (ответ уходит, затем выход с кодом 0),
  Ctrl+C/SIGTERM, смерть `--exit-with`. Приложения, запущенные через
  `launch`, закрываются (§10.3 `close`, 5000 мс), если нет `--keep-apps`.
- Запросы к провайдеру выполняются по одному (мьютекс, `spawn_blocking`);
  `health` и `shutdown` его не ждут. Паника обработчика — `500 internal`,
  сервер продолжает работу.

### 10.2 Безопасность

- По умолчанию слушает только `127.0.0.1`. `--host` не-loopback без
  `--token` — exit 2 `usage`.
- Проверки в таком порядке, каждая — `403 forbidden`: заголовок `Origin`
  есть (запрос из браузера; **включая** `GET /v1/health`); `Host` не
  `127.0.0.1:<port>`/`localhost:<port>` (или `<--host>:<port>`) — DNS
  rebinding; нет/неверный `Authorization: Bearer <token>` — у всех запросов,
  кроме `GET /v1/health`. Токен — `--token` или случайный (48 hex-символов,
  в файле состояния); в `fix` отказа — путь файла состояния.

### 10.3 Эндпоинты

| Запрос | Тело | Ответ |
|---|---|---|
| `GET /v1/health` | — | `{"name":"guiro","version":"…","protocol":1,"pid":…,"fixture":false}` |
| `GET /v1/doctor?app=…` | — | `{"checks":[…]}`; на `--fixture` — проверка `fixture` |
| `GET /v1/apps` | — | `{"apps":[Node]}`, у каждого — `sources` (пока `[source]`; несколько — когда слияние их покажет) |
| `POST /v1/launch` | `command`, `args?`, `env?` (объект, добавляется к окружению), `cwd?`, `probe?` (`auto`\|`qt5`\|`qt6`\|`none`), `cdp?`, `timeout_ms?`=10000 | `{"pid":…,"app":Node,"sources":[…],"log":"…"}` — после появления приложения с этим pid в дереве |
| `POST /v1/close` | `pid`, `timeout_ms?`=5000 | `{"ok":true,"killed":false}` |
| `POST /v1/tree` | `selector?`, `depth?`, `all?`, `source?`, `format?` (`json`\|`text`) | Node с `children` (несколько корней — массив) \| `{"text":"…"}` |
| `POST /v1/find` | `selector`, `source?`, `timeout_ms?`=0 | `{"nodes":[Node]}` |
| `POST /v1/inspect` | `selector` \| `at:{x,y}` \| `focused:true`, `source?`, `timeout_ms?`=5000 | Node |
| `POST /v1/act` | `action` (§4), `selector?`, `at?`, `value?`, `text?`, `chord?`, `button?`, `count?`, `no_fallback?`, `source?`, `timeout_ms?`=5000 | результат §4 |
| `POST /v1/wait` | `selector`, `gone?`, `state?`, `source?`, `timeout_ms?`=5000 | Node \| `{"gone":true}` |
| `POST /v1/screenshot` | `selector?` \| `app?` \| `screen?:true`, `timeout_ms?`=5000 | `image/png` |
| `POST /v1/selector` | `at:{x,y}` \| `focused:true` \| `selector`, `source?`, `timeout_ms?`=0 | `{"selector":"…","unique":true,"alternatives":[…]}` |
| `POST /v1/fixture/reset` | — | `{"ok":true}`; без `--fixture` → `unsupported` |
| `POST /v1/shutdown` | — | `{"ok":true}`, затем выход |

Ошибка — тело §6, статус: `usage` 400, `forbidden` 403, `permission_denied`
403, `not_found` 404, `timeout` 408, `ambiguous` 409, `stale` 410,
`disabled` 422, `internal` 500, `unsupported` 501. Клиент различает ошибки
по полю `error`, статус — для людей и `curl`. `port_in_use` по HTTP не
приходит (только exit 10 при запуске).

Уточнения (пачка 16, сверено с реализацией и набором совместимости):

- Неизвестный путь — `404 not_found`; не тот метод — `400 usage`; тело не
  JSON или поле не того типа — `400 usage`; пустое тело = `{}`. Неизвестные
  поля тела игнорируются (новый клиент не ломает старый сервер, §11.5).
- `launch`: на `--fixture` — `unsupported`; `cdp` работает на Linux (пачка 10), на
  Windows/macOS — `unsupported`.
  Без зонда (`probe: none`; на macOS — и `auto`, зондов там ещё нет)
  сервер ждёт приложение с этим pid в дереве до `timeout_ms`; процесс
  вышел раньше — `internal` с путём лога (лаунчер, передавший работу другому
  процессу: искать приложение через `apps`). Запущенный pid запоминается.
- `close`: только pid, запущенные этим сервером, иначе `404 not_found`.
  Мягко — Linux/macOS `SIGTERM`, Windows `WM_CLOSE` всем окнам верхнего
  уровня процесса; не вышел за `timeout_ms` — `SIGKILL`/`TerminateProcess`,
  `killed: true`.
- `tree`: один корень — сам узел, несколько — массив; узел, обрезанный
  `depth`, — `children: []` и настоящий `child_count`.
- `find`: ничего не нашлось — `404 not_found` (как CLI); `count()` в SDK
  превращает это в 0.
- `inspect`, `selector`: ровно одно из `selector`/`at`/`focused`, иначе `usage`.
- `act`: `at` — только для `click` (экранные координаты §1); `type`/`key`
  без `selector` — ввод в фокус; ответ без элемента —
  `{"ok":true,"action":…,"via":"input"}` без `target`. `chord` проверяется
  до обращения к провайдеру (`usage`).
- `wait` — это `guiro_core::wait_for` (§8), общий с CLI и MCP: события плюс
  опрос раз в 250 мс; `ambiguous` и прочие ошибки, кроме
  `not_found`/`stale`, заканчивают ожидание сразу своим кодом.

### 10.4 Автоожидание

`act`, `inspect`, `screenshot` с селектором и `find` с `timeout_ms > 0`
перечитывают дерево каждые 100 мс до выполнения условия: `act` — ровно одно
совпадение с `visible` и `enabled`; `inspect`, `screenshot` — ровно одно;
`find` — хотя бы одно. Ждут сквозь `not_found`, `stale`, `ambiguous`,
`disabled`; любая другая ошибка (`usage`, `unsupported`,
`permission_denied`, …) возвращается сразу. `timeout_ms: 0` — одна попытка,
ошибка сразу своим кодом. По истечении — `timeout`, в котором `cause` —
последняя причина (`not_found`, `ambiguous` с `candidates`, `disabled`).
Реализация — `guiro_core::auto_wait` (общий слой операций, пачка 16);
`wait` — §10.3 выше.

## 11. Общий контракт SDK (репозитории `guiro-<язык>`, пачки 17–20)

SDK живут в отдельных репозиториях (README D20) и ссылаются на этот раздел
по тегу версии guiro (`…/blob/v<версия>/docs/plan/contracts.md`).

Имена ниже — нейтральные; каждый SDK пишет их в стиле языка
(`wait_gone` / `WaitGone` / `waitGone` / `WaitGoneAsync`).

### 11.1 Настройки (первое найденное побеждает)

| Что | Явный аргумент | Окружение | Дальше |
|---|---|---|---|
| адрес | `url` или `port` | `GUIRO_URL`, затем `GUIRO_PORT` | `http://127.0.0.1:7357` |
| токен | `token` | `GUIRO_TOKEN` | файл состояния порта (только loopback) |
| бинарь | `binary` | `GUIRO_BIN` | `PATH`, кэш, скачивание — §11.6 |
| таймаут действий | `timeout` | `GUIRO_TIMEOUT_MS` | 5000 мс |

### 11.2 Жизненный цикл

- `is_running(url?)` — `GET /v1/health` ≤1 с; `true`, только если ответил
  guiro. Не бросает.
- `connect(opts?)` — подключиться к работающему; нет → `not_running` с
  `fix` («запустите `guiro serve` или используйте `start()`»); `protocol`
  другой → `protocol_mismatch` (какую версию поставить).
- `start(opts?)` — если на порту уже guiro → подключиться (сервер чужой,
  не останавливать); порт занят не guiro → `port_in_use`; иначе найти или
  скачать бинарь (§11.6) и запустить
  `guiro serve --port P --exit-with <свой pid> [--fixture F]`, ждать
  строку готовности ≤10 с (`GUIRO_START_TIMEOUT_MS`), stderr — в лог SDK.
  `port: 0` — всегда свой сервер на свободном порту (параллельные воркеры).
- `close()` — закрыть приложения, запущенные этим клиентом; сервер — только
  если его запустил этот клиент (`shutdown`, затем kill через 5 с).
- `launch(command, …)` верхнего уровня (без клиента) = `start()` +
  `client.launch(...)`; возвращённый `App` владеет клиентом: `app.close()`
  закрывает приложение и свой сервер (чужой — не трогает). Для скрипта в
  три строки, где setup-фикстуры нет.
- `ensure_binary(opts?)` → путь к бинарю по §11.6 без запуска сервера (для
  подготовки образов CI и кэша заранее).

### 11.3 Поверхность

- **Клиент:** `apps`, `launch(command, args?, probe?, cdp?, env?, cwd?)` →
  `App`, `tree`, `find`, `inspect`, `wait`, `screenshot`, `doctor`,
  `selector_for`, `locator(selector)`, `type(text)`, `press(chord)`,
  `reset_fixture`.
- **App:** `pid`, `name`, `locator(selector)` (префикс
  `application[pid="N"] >> `), `tree`, `screenshot`, `close`.
- **Locator** (ленивый: селектор вычисляется при каждом вызове):
  `invoke`, `click(button?, count?)`, `type(text)`, `press(chord)`,
  `set_value`, `toggle`, `focus`, `select`, `expand`, `collapse`,
  `scroll_into_view`, `wait(state?)`, `wait_gone`, `exists` (без ожидания),
  `inspect`, `text` (`value`, иначе `name`), `count`, `screenshot`.
  У каждого действия — `timeout` и `no_fallback`.

### 11.4 Ошибки

Один базовый тип с полями `code` (строка §6), `message`, `fix`,
`candidates`, `cause`; подтипы по кодам §6 и кодам SDK: `not_running`,
`protocol_mismatch`, `port_in_use`, `server_start_failed`,
`binary_not_found`, `download_failed` (§11.6). Неизвестный код
от сервера — базовый тип с этим кодом (новый сервер не ломает старый SDK).
Текст ошибки включает `fix` и кандидатов — его читает ИИ, чинящий тест.

### 11.5 Тесты

- Интеграция с раннерами: сервер на прогон (`start`, в конце `close`),
  приложение на тест (закрывается в teardown), при падении — снимок окна и
  текстовое дерево (§5) в артефакты теста.
- Каждый SDK проходит набор совместимости против
  `guiro serve --port 0 --fixture sample-app.json`. Набор — артефакт
  релиза guiro `guiro-conformance-<версия>.tar.gz`: `cases.json` (запрос →
  ожидаемый ответ/ошибка) и `fixtures/sample-app.json`; в репозитории
  guiro — каталог `conformance/`; формат и правила раннера —
  `conformance/README.md`, эталонный раннер — `conformance/run.py`
  (только стандартная библиотека Python). CI SDK скачивает набор и бинарь той
  версии guiro, под которую выпускается SDK (файл версии в корне
  репозитория SDK), исходники guiro ему не нужны.
- Версия SDK = версия guiro: SDK выходит после релиза guiro той же
  версии; `protocol` растёт только при несовместимом изменении §10.
- Каждый SDK проверяет §11.6 против локального HTTP-сервера с поддельным
  релизом (`GUIRO_DOWNLOAD_URL=http://127.0.0.1:…`, пустой `PATH`,
  временный `GUIRO_CACHE_DIR`): скачал, распаковал, запустил, сообщения в
  stderr; второй вызов — из кэша без сети; неверная сумма →
  `download_failed`, в кэше ничего; `GUIRO_DOWNLOAD=0` →
  `binary_not_found`; два процесса одновременно → одно скачивание. Таблицу
  сумм тест подменяет средствами языка, не переменной окружения.

### 11.6 Поиск и скачивание бинаря (D19)

Выполняется, когда SDK нужен свой сервер (`start()`, `launch(...)` верхнего
уровня, фикстуры раннеров, `ensure_binary()`). При подключении к уже
работающему guiro бинарь не ищется.

1. **Явно:** `binary` или `GUIRO_BIN` — путь как есть; файла нет →
   `binary_not_found` (явную настройку не подменять скачиванием).
2. **`PATH`:** `guiro` (`guiro.exe`) — берётся, если
   `guiro version --format json` даёт тот же `protocol`, что у SDK; иначе
   сообщение (п. 5) и дальше к п. 3.
3. **Кэш:** `<cache>/guiro/<версия SDK>/guiro[.exe]`; `<cache>` —
   `GUIRO_CACHE_DIR`, иначе `$XDG_CACHE_HOME` (`~/.cache`) /
   `%LOCALAPPDATA%` / `~/Library/Caches`.
4. **Скачивание:** `<base>/v<версия>/guiro-<версия>-<os>-<arch>.gz`;
   `<base>` — `GUIRO_DOWNLOAD_URL`, иначе релизы GitHub проекта; `os` ∈
   `linux`/`windows`/`macos`, `arch` ∈ `x86_64`/`arm64`. Один gzip-файл
   (не tar/zip — их нет в стандартной библиотеке Node и netstandard2.0).
   sha256 распакованного бинаря сверяется с таблицей, **вшитой в пакет SDK**
   при релизе (не со скачанным файлом сумм). Запись — во временный файл в
   том же каталоге, `chmod +x`, атомарное переименование; параллельные
   процессы ждут блокировку `<версия>/.lock` и берут готовый файл. Таймаут —
   `GUIRO_DOWNLOAD_TIMEOUT_MS` (по умолчанию 120 000); прокси — из
   `HTTPS_PROXY`/`NO_PROXY`.
5. **Сообщения — всегда в stderr** (не через логгер, который раннер может
   заглушить), с префиксом `guiro:`, на английском, по строке на шаг:
   ```
   guiro: binary not found (GUIRO_BIN, PATH, cache) — downloading 0.4.0 for linux-x86_64
   guiro: https://github.com/<owner>/guiro/releases/download/v0.4.0/guiro-0.4.0-linux-x86_64.gz
   guiro:   -> /home/u/.cache/guiro/0.4.0/guiro
   guiro: 6.2 MB, sha256 ok, ready in 3.1 s
   ```
   Найден в `PATH`/кэше — одна строка `guiro: using /…/guiro (0.4.0)`
   при первом запуске сервера в процессе; `PATH` с другим `protocol` —
   строка, какая версия найдена и какая скачивается.
6. **Ошибки:** `GUIRO_DOWNLOAD=0` (или `false`) и бинаря нет →
   `binary_not_found`, `fix` — адрес файла и `GUIRO_BIN`; сеть, HTTP-статус
   или сумма → `download_failed` с `cause`, недокачанный файл удаляется,
   битый бинарь в кэш не попадает; нет сборки для этой ОС/архитектуры →
   `binary_not_found` со списком доступных.
