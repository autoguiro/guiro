# Selectors

A selector names elements of the map by role, properties and position, the
way a CSS selector names elements of a page. Every command that takes an
element (`find`, `inspect`, `do`, `click`, `wait`, the MCP tools, the HTTP API
and the SDKs) takes the same selector. The grammar is fixed by
[contracts.md §3](plan/contracts.md).

```
application[name="kesl-gui"] >> button[name="Scan"]
window[name~="kaspersky"] >> tab_list > tab:nth(2)
*[id="scanButton"]
```

## Steps and combinators

A selector is a chain of steps:

| Combinator | Meaning |
|---|---|
| `a >> b` | `b` anywhere inside `a` |
| `a > b` | `b` a direct child of `a` |

A step is a role, or `*` for any role, followed by filters and
pseudo-classes. The first step matches applications when its role is
`application` or it has an `app` or `pid` filter; otherwise the search runs
through every application.

## Roles

`application`, `window`, `dialog`, `pane`, `group`, `button`,
`toggle_button`, `check_box`, `radio_button`, `combo_box`, `edit`, `text`,
`document`, `link`, `image`, `list`, `list_item`, `tree`, `tree_item`,
`table`, `row`, `cell`, `column_header`, `tab_list`, `tab`, `tab_panel`,
`menu_bar`, `menu`, `menu_item`, `tool_bar`, `status_bar`, `progress_bar`,
`slider`, `spin_button`, `scroll_bar`, `separator`, `tooltip`, `heading`,
`unknown`.

The role is the same on every OS and every source; the toolkit's own role is
in `native_role`.

## Filters

`[attr op "value"]`, any number per step, all of which must hold.

| Attribute | What it is |
|---|---|
| `name` | the label: the text of a button, the title of a window |
| `id` | the toolkit's identifier: `objectName` in Qt, `AutomationId` in UI Automation, the `id` attribute in AT-SPI, `AXIdentifier` on macOS |
| `class` | the toolkit's class: `QPushButton`, a UIA `ClassName`, a DOM tag |
| `value` | the value of an edit, a slider, a combo box |
| `description` | the accessible description |
| `native_role` | the toolkit's own role name |
| `app` | the application's name |
| `pid` | the application's process id |
| `source` | which source gave the element: `a11y`, `probe`, `cdp`, `vision` |

| Operator | Matches when the attribute |
|---|---|
| `=` | equals the value |
| `~=` | contains the value, case ignored |
| `^=` | starts with the value |
| `$=` | ends with the value |

### Quotes and backslashes

Values are written in double quotes. Inside them `\"` is a quote and `\\` a
backslash; any other character after a backslash is a parse error:

```
*[name="say \"hi\""]
*[name="C:\\Temp"]
```

guiro writes selectors it generates (`inspect`, `selector_for`, the HTTP
`selector` endpoint) the same way, so a selector copied from its output
always parses. In a POSIX shell put the whole selector in single quotes; in
`cmd.exe` put it in double quotes and write each inner `"` as `\"`:

```sh
guiro find '*[name="say \"hi\""]'
```

```bat
guiro tree "application[name=\"Taskmgr\"]"
```

A name with a line break is shown as `⏎` in the text map; the value of the
selector is the name with the real line break.

## Pseudo-classes

| Pseudo-class | Matches |
|---|---|
| `:nth(N)` | the N-th match (from 1) among the matches under one parent |
| `:enabled` | elements that are enabled |
| `:focused` | the element with the keyboard focus |
| `:visible` | elements that are visible |
| `:checked` | checked check boxes, toggle and radio buttons |
| `:selected` | selected items, tabs, rows |

## One element or all of them

`find` returns every match. An action (`do`, `click`, `type --into`) needs
exactly one: several matches are the error `ambiguous`, which lists the
candidates with a selector for each, and none is `not_found`. `wait` waits
until exactly one matches (or, with `--gone`, none).

## Choosing the source

An application can have several maps: UI Automation always has a tree on
Windows, and a Qt application launched with the probe has a second, richer
one. guiro uses the richest by default. `--source S` on `tree`, `find`,
`inspect`, `do`, `click` and `wait` (and `source` in the HTTP API and the MCP
`snapshot`) reads that source's tree and matches only its elements:

```sh
guiro find 'application[name="guiro-qt5-testapp"] >> button' --source probe
```

`[source="probe"]` in a filter does the same for one step.

## Stable selectors for tests

`guiro inspect <selector>` prints a `selector` line: the shortest selector
that finds this element and only it, preferring `id`, then `name`, then the
position. Use it in tests rather than a hand-written path through the tree;
the MCP tool `selector_for` and the HTTP endpoint `selector` return the same.
