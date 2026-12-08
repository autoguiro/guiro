# hangui как MCP-сервер

`hangui mcp` — MCP-сервер по stdio (D11, contracts.md §7). ИИ-агент видит карту
любого приложения и управляет им, не зная, какая ступень лестницы сработала
(a11y, зонд, CDP, пиксели).

## Подключение к Claude Code

Бинарь `hangui` должен быть в `PATH` (или укажите полный путь).

```sh
claude mcp add hangui -- hangui mcp
```

или `.mcp.json` в корне проекта:

```json
{
  "mcpServers": {
    "hangui": { "command": "hangui", "args": ["mcp"] }
  }
}
```

Claude Code должен работать в графическом сеансе того же пользователя, что и
приложения: на Linux серверу нужны `DBUS_SESSION_BUS_ADDRESS` (AT-SPI) и
`DISPLAY`/`WAYLAND_DISPLAY` (ввод и захват). Из SSH без них `doctor` скажет,
чего не хватает. Провайдер открывается при первом инструменте, которому нужно
дерево, поэтому сервер отвечает на `initialize` и без шины доступности.

Для отладки без рабочего стола: `hangui --fixture tests/fixtures/sample-app.json mcp`
— те же инструменты поверх записанного дерева.

## Инструменты

| Инструмент | Аргументы | Что делает |
|---|---|---|
| `list_apps` | — | приложения: имя, pid, источник карты; «no tree» — нужен `launch` |
| `launch` | `command`, `args?`, `probe?` | запуск с зондом (Linux, Qt): карта есть даже без моста a11y |
| `snapshot` | `app?`, `selector?`, `depth?`, `source?` | карта со ссылками `[eN]`; для `vision` — плюс PNG окна |
| `screenshot` | `app` \| `ref` | PNG окна или элемента |
| `click_at` | `app`, `x`, `y` | клик по координатам **в окне** (что модель видит на снимке) |
| `find` | `selector` | все совпадения, со ссылками и путём |
| `inspect` | `ref` \| `selector` | все свойства и устойчивый селектор для теста |
| `act` | `ref` \| `selector`, `action`, `value?` | `invoke`, `focus`, `set_value`, `toggle`, `expand`, `collapse`, `select`, `scroll_into_view`, `click` |
| `type_text` | `text`, `ref?` | ввод текста в элемент или в фокус |
| `press_key` | `chord` | `enter`, `ctrl+a`, `alt+f4` |
| `wait_for` | `selector`, `gone?`, `timeout_ms?` | ждать ровно одно совпадение (или ни одного) |
| `doctor` | `app?` | проверки окружения; для приложения — какие ступени есть |
| `selector_for` | `ref` | устойчивый селектор для теста |

## Карта и ссылки

```
[e1] application "sample-app" [focused]
  [e2] window "Sample Application" #mainWindow [focused]
    [e16] button "Scan" #scanButton [default] (invoke,focus)
    [e18] button "Reports" #reportsButton [disabled] (invoke,focus)
```

Строка — формат §5 с префиксом ссылки. Ссылки живут до следующего `snapshot`
(D7); `find`, `inspect`, `wait_for` и действия добавляют ссылки в ту же
таблицу. Ссылка из старого снимка — ошибка `stale` с подсказкой снять карту
заново.

Без `depth` большое дерево обрезается на 400 узлах (`SNAPSHOT_BUDGET`; число
временное — подобрать на «Параметрах» GNOME, долг приёмки на VM). Обход идёт
по уровням: верх карты полный, у недочитанных узлов `… N children`, в конце —
подсказка взять `depth` или `selector` для части окна.

## Ошибки

Ошибка инструмента — `isError: true` и текст §6 с `fix`, чтобы модель
исправлялась сама:

```
hangui: disabled: button "Reports" is not enabled, `invoke` was not performed
  fix: wait for the element to become enabled, or pick another one
```

Приложение без дерева (`kesl-gui` без моста AT-SPI) в `snapshot` и `list_apps`
помечено подсказкой запустить его через `launch`.

## Проверка (пачка 08, «Готово»)

На Ubuntu VM Claude Code с этим конфигом без подсказок выполняет:
1. «посчитай 17*23 в калькуляторе и скажи результат» (a11y, gnome-calculator);
2. «запусти kesl-gui и скажи, что написано в статусе Protection Center» (зонд).

Лог вызовов — в `docs/plan/PROGRESS.md`.
