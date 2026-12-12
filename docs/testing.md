# Writing a GUI test with guiro

This guide is for an AI agent (or a person) that has to write a test for a
desktop application: explore the application with the guiro MCP server, then
write a test in Python, Go, TypeScript or C# that runs again and again
**without** the AI. The test talks to `guiro serve` through one of the SDKs;
MCP is only for exploring.

## 1. Explore through MCP

Connect the MCP server ([mcp.md](mcp.md)) and look at the application:

1. `list_apps`: is the application running, and which source gives its map?
   "no tree" means it has no accessibility; start it with `launch` (the Qt
   probe gives a map anyway).
2. `snapshot` with `app`: one line per element, `[e12] button "View" #viewButton (invoke)`.
   Narrow it with `selector` or `depth` when the window is large.
3. Try the step you want to test with `act` on the ref, and look at the result
   with `snapshot` or `inspect`.
4. For every element the test needs, call **`selector_for`** with its ref.
   That is the selector to put in the test.

## 2. Carry selectors, never refs

`e12` lives only until the next `snapshot` of this MCP session; a test that
contains `e12` fails on its first run. The test holds the selector from
`selector_for` ([selectors.md](selectors.md)):

```
application[name="kesl-gui"] >> button[name="View"]
*[id="scanButton"]
```

## 3. Act, then check with a wait

Every action of an SDK waits on the server until exactly one visible, enabled
element matches (5 s by default), so there is no `sleep` before it. After an
action, check the result with a **wait** for the state you expect, not with
a read right away: the application may need a moment to change, and a wait
returns as soon as it has.

| To check | Use |
|---|---|
| a page, dialog or message appeared | `wait` on its selector |
| it went away | `wait_gone` |
| a check box is checked, an item selected | `wait("checked")`, `wait("selected")` |
| a field shows a value | `wait` on `edit[value~="391"]` |
| an exact property | `inspect` after the wait, then compare |

## 4. What makes a test stable

- **`id` over position.** `*[id="scanButton"]` survives a new button next to
  it; `button:nth(3)` does not. `selector_for` already prefers `id`, then
  `name`, then position.
- **No sleeps.** Actions wait for their element; results are checked with a
  wait. A fixed sleep is either too short on a slow machine or wastes time.
- **No coordinates.** `click_at` and `click --at X,Y` are for exploring a
  window that has no map. A test clicks an element by selector.
- **`vision` only with `confidence`.** Elements read from pixels carry
  `confidence` (0..1) and nothing else does. A test that has to use them
  checks `confidence` (for example ≥ 0.8) before it trusts `name`, and
  prefers any other source: `--source`/`source` names it explicitly.
- **One error tells what to fix.** `not_found` lists the closest candidates,
  `ambiguous` lists every match with a selector, `disabled` says the element
  is there but not enabled. Read the `fix` line before changing the test.
- **Exact names are not translations.** A name depends on the language of
  the application; a test for several languages uses `id`.

## 5. The same test in four languages

Two scenarios, the same in every SDK; the full projects are in each SDK's
`examples/`:

- **gnome-calculator** (accessibility): press `1 7 × 2 3 =`, wait for the
  display to show `391`;
- **kesl-gui** (Qt probe): press `View`, wait for the page
  `Protection Center`.

### Python (pytest)

```python
def test_multiply(guiro_app):
    app = guiro_app("gnome-calculator")
    for key in ["1", "7", "×", "2", "3", "="]:
        app.locator(f'button[name="{key}"]').invoke()
    app.locator('edit[value~="391"]').wait()

def test_view_opens_protection_center(guiro_app):
    app = guiro_app("/opt/kaspersky/kesl/libexec/kesl-gui", probe="qt5")
    app.locator('*[name="View"]').invoke()
    page = app.locator('pane[name="Protection Center"]').wait(timeout=10_000)
    assert page["name"] == "Protection Center"
```

### Go (`go test`)

```go
func TestMultiply(t *testing.T) {
	ctx := context.Background()
	app := guirotest.Launch(t, guirotest.Start(t), "gnome-calculator")
	for _, key := range []string{"1", "7", "×", "2", "3", "="} {
		if _, err := app.Locator(`button[name="` + key + `"]`).Invoke(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := app.Locator(`edit[value~="391"]`).Wait(ctx); err != nil {
		t.Fatal(err)
	}
}

func TestViewOpensProtectionCenter(t *testing.T) {
	ctx := context.Background()
	app := guirotest.Launch(t, guirotest.Start(t), "/opt/kaspersky/kesl/libexec/kesl-gui", guiro.Probe("qt5"))
	if _, err := app.Locator(`*[name="View"]`).Invoke(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := app.Locator(`pane[name="Protection Center"]`).Wait(ctx, guiro.Timeout(10*time.Second)); err != nil {
		t.Fatal(err)
	}
}
```

### TypeScript (Vitest)

```ts
import { afterAll, beforeAll, beforeEach, expect, test } from "vitest";
import { useApp } from "@autoguiro/guiro/test";

const hooks = { beforeAll, afterAll, beforeEach };
const calc = useApp("gnome-calculator", { hooks });

test("17 × 23 = 391", async () => {
  for (const key of ["1", "7", "×", "2", "3", "="]) {
    await calc.locator(`button[name="${key}"]`).invoke();
  }
  await calc.locator('edit[value~="391"]').wait();
});
```

```ts
const kesl = useApp("/opt/kaspersky/kesl/libexec/kesl-gui", { probe: "qt5", hooks });

test("View opens Protection Center", async () => {
  await kesl.locator('*[name="View"]').invoke();
  const page = await kesl.locator('pane[name="Protection Center"]').wait({ timeout: 10_000 });
  expect(page.name).toBe("Protection Center");
});
```

### C# (xUnit)

`AppFixture` and `GuiroTest<T>` are in `Guiro.Xunit` (package `Guiro.Xunit`),
`Probe` in `Guiro`:

```csharp
using System;
using System.Threading.Tasks;
using Guiro;
using Guiro.Xunit;
using Xunit;

public sealed class Calculator : AppFixture
{
    protected override string Command => "gnome-calculator";
}

public class CalculatorTests : GuiroTest<Calculator>, IClassFixture<Calculator>
{
    public CalculatorTests(Calculator app) : base(app) { }

    [Fact]
    public async Task Multiplies()
    {
        foreach (var key in new[] { "1", "7", "×", "2", "3", "=" })
            await App!.Locator($"button[name=\"{key}\"]").InvokeAsync();
        await App!.Locator("edit[value~=\"391\"]").WaitAsync();
    }
}
```

```csharp
public sealed class KeslGui : AppFixture
{
    protected override string Command => "/opt/kaspersky/kesl/libexec/kesl-gui";
    protected override Probe? Probe => Guiro.Probe.Qt5;
}

public class ProtectionCenterTests : GuiroTest<KeslGui>, IClassFixture<KeslGui>
{
    public ProtectionCenterTests(KeslGui app) : base(app) { }

    [Fact]
    public async Task ViewOpensProtectionCenter()
    {
        await App!.Locator("*[name=\"View\"]").InvokeAsync();
        await App.Locator("pane[name=\"Protection Center\"]").WaitAsync(timeout: TimeSpan.FromSeconds(10));
    }
}
```

## 6. Errors

Every SDK raises one error type with `code`, `message`, `fix` and
`candidates`; its text includes the fix and the candidates.

| Code | Meaning | What to change |
|---|---|---|
| `not_found` | nothing matched (after the wait) | the selector; compare with the candidates or a fresh `snapshot` |
| `ambiguous` | several matched, an action needs one | add `id`, a parent step or `:nth(N)` |
| `disabled` | the element is there but not enabled | wait for the state that enables it |
| `timeout` | a wait ran out | the expected state, or a longer `timeout` |
| `unsupported` | this source cannot do the action | another action, or `--source` |
| `permission_denied` | the OS refused (macOS permissions, Wayland input) | what `doctor` says |
| `stale` | the element is gone (MCP refs) | take a new `snapshot` |
| `protocol_mismatch` | SDK and guiro are different versions | install guiro of the SDK's version |

## 7. Running the tests in CI

The SDK packages do not contain guiro: on first use the SDK looks for it
(`GUIRO_BIN`, then `PATH`, then the cache) and otherwise downloads the guiro
release of **its own version**, checking its sha256 against the table built
into the package. For CI:

| Variable | Effect |
|---|---|
| `GUIRO_BIN` | use this binary; nothing is downloaded |
| `GUIRO_DOWNLOAD=0` | never download: fail with `binary_not_found` instead |
| `GUIRO_DOWNLOAD_URL` | download from a mirror with the release's file names |
| `GUIRO_CACHE_DIR` | where the binary and the OCR models are cached |

On a machine without network, put the binary in place ahead of time
(`python -m guiro fetch`, `npx guiro fetch`, `go run github.com/autoguiro/guiro-go/cmd/guiro-fetch`,
`GuiroClient.EnsureBinaryAsync()` in .NET, or the file from the release) and set `GUIRO_BIN` or `GUIRO_CACHE_DIR`.
The tests need a graphical session of the same user as the application
(see [mcp.md](mcp.md), "Where it has to run").
