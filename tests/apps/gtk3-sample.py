#!/usr/bin/env python3
"""A widget gallery that publishes an AT-SPI tree, for the Linux batches.

It doubles as a small calculator whose elements are named like
gnome-calculator's (`button "7"`, entry `source_view`), so
`scripts/e2e-a11y.sh` runs against either one.

GTK3 normally loads the AT-SPI bridge as `gtk-3.0/modules/libatk-bridge.so`,
which is not installed everywhere (WSL, minimal images). Calling
`atk_bridge_adaptor_init` is what that module does, so no package is needed.

Usage: gtk3-sample.py [--backend wayland|x11] [--password]
"""

import argparse
import ctypes
import os
import sys

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402


def enable_atspi():
    """Load the AT-SPI bridge the way the GTK module does."""
    for name in ("libatk-bridge-2.0.so.0", "libatk-bridge-2.0.so"):
        try:
            ctypes.CDLL(name).atk_bridge_adaptor_init(None, None)
        except OSError:
            continue
        return name
    print("warning: libatk-bridge not found, no tree will be published", file=sys.stderr)
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--backend",
        choices=("wayland", "x11"),
        default=None,
        help="GDK_BACKEND, to compare coordinates between sessions",
    )
    parser.add_argument(
        "--no-a11y",
        action="store_true",
        help="publish no tree: a visible window that accessibility cannot see",
    )
    parser.add_argument(
        "--rows",
        type=int,
        default=3,
        help="list rows, to grow the tree for a timing measurement",
    )
    parser.add_argument(
        "--cycle-focus",
        action="store_true",
        help="move the focus once a second, to exercise `watch --focus`",
    )
    parser.add_argument(
        "--warp",
        metavar="LABEL",
        default=None,
        help="put the pointer on the button with this label, to exercise `watch --hover`",
    )
    parser.add_argument(
        "--password",
        action="store_true",
        help="add a password entry under the calculator",
    )
    args = parser.parse_args()
    if args.backend:
        os.environ["GDK_BACKEND"] = args.backend
    if args.no_a11y and not os.environ.get("GUIRO_SAMPLE_NO_A11Y"):
        # GTK reads NO_AT_BRIDGE while its library loads, so it has to be in
        # the environment of a fresh process: re-exec once with it set.
        os.environ["NO_AT_BRIDGE"] = "1"
        os.environ["GUIRO_SAMPLE_NO_A11Y"] = "1"
        os.execv(sys.executable, [sys.executable, *sys.argv])
    GLib.set_prgname("guiro-sample")
    GLib.set_application_name("guiro-sample")
    if not args.no_a11y:
        enable_atspi()
    sample = Sample(args.rows, args.password)
    sample.window.show_all()
    if args.cycle_focus:
        sample.start_focus_cycle()
    if args.warp:
        # After the window has its final position, not before.
        GLib.timeout_add(1500, sample.warp_to, args.warp)
    Gtk.main()
    return 0


class Sample:
    """Everything a selector, an action and a state check need to see."""

    def __init__(self, rows=3, password=False):
        self.rows = rows
        self.password = password
        self.focus_cycle = []
        self.focus_index = 0
        self.window = Gtk.Window(title="guiro sample")
        self.window.set_name("sample_window")
        self.window.set_default_size(680, 560)
        self.window.connect("destroy", Gtk.main_quit)

        root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        root.set_margin_top(6)
        root.set_margin_bottom(6)
        root.set_margin_start(6)
        root.set_margin_end(6)
        self.window.add(root)

        root.pack_start(self._menu_and_toolbar(), False, True, 0)
        root.pack_start(self._calculator(), False, True, 0)
        root.pack_start(self._notebook(), True, True, 0)
        root.pack_start(self._statusbar(), False, True, 0)

    def _menu_and_toolbar(self):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)

        menubar = Gtk.MenuBar()
        file_item = Gtk.MenuItem(label="File")
        menu = Gtk.Menu()
        open_item = Gtk.MenuItem(label="Open")
        quit_item = Gtk.MenuItem(label="Quit")
        quit_item.connect("activate", lambda *_: Gtk.main_quit())
        menu.append(open_item)
        menu.append(quit_item)
        file_item.set_submenu(menu)
        menubar.append(file_item)
        box.pack_start(menubar, False, True, 0)

        toolbar = Gtk.Toolbar()
        toolbar.set_name("toolbar")
        scan = Gtk.ToolButton(label="Scan")
        scan.set_name("scanButton")
        reports = Gtk.ToolButton(label="Reports")
        reports.set_sensitive(False)
        toolbar.add(scan)
        toolbar.add(reports)
        toolbar.add(Gtk.SeparatorToolItem())
        box.pack_start(toolbar, False, True, 0)
        return box

    def _calculator(self):
        """`7 + 5 =` -> `12`, the shape `scripts/e2e-a11y.sh` drives."""
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        box.set_name("calculator")

        self.display = Gtk.Entry()
        self.display.set_name("source_view")
        self.display.set_placeholder_text("0")
        # GTK3's bridge publishes no accessible-id, and an entry has no name
        # of its own: give the display one so a selector can address it.
        self.display.get_accessible().set_name("display")
        box.pack_start(self.display, False, True, 0)

        keys = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=4)
        for label in ("7", "+", "5", "=", "C"):
            button = Gtk.Button(label=label)
            button.connect("clicked", self._on_key)
            keys.pack_start(button, False, True, 0)
            self.focus_cycle.append(button)
        box.pack_start(keys, False, True, 0)
        if self.password:
            secret = Gtk.Entry()
            secret.set_name("password")
            secret.set_visibility(False)
            secret.get_accessible().set_name("password")
            box.pack_start(secret, False, True, 0)
        return box

    def start_focus_cycle(self):
        """Move the focus once a second: `watch --focus` needs no human."""
        GLib.timeout_add_seconds(1, self._next_focus)

    def _next_focus(self):
        if self.focus_cycle:
            self.focus_cycle[self.focus_index % len(self.focus_cycle)].grab_focus()
            self.focus_index += 1
        return True

    def warp_to(self, label):
        """Put the pointer on a button, so `watch --hover` has something to
        report without a human moving the mouse (X11 only)."""
        from gi.repository import Gdk

        target = None

        def find(widget):
            nonlocal target
            if target is not None:
                return
            if isinstance(widget, Gtk.Button) and widget.get_label() == label:
                target = widget
            elif isinstance(widget, Gtk.Container):
                for child in widget.get_children():
                    find(child)

        find(self.window)
        if target is None:
            print(f"warp: no button labelled {label!r}", file=sys.stderr)
            return False
        x, y = target.translate_coordinates(self.window, 0, 0)
        allocation = target.get_allocation()
        _, origin_x, origin_y = self.window.get_window().get_origin()
        display = Gdk.Display.get_default()
        # GTK3 warps with the pointer device, not the seat.
        display.get_default_seat().get_pointer().warp(
            display.get_default_screen(),
            origin_x + x + allocation.width // 2,
            origin_y + y + allocation.height // 2,
        )
        return False

    def _on_key(self, button):
        # The entry itself is the state, so `do set_value` and a click on `=`
        # agree on what is being evaluated.
        label = button.get_label()
        shown = self.display.get_text()
        if label == "C":
            self.display.set_text("")
        elif label == "=":
            self.display.set_text(self._evaluate(shown))
        else:
            self.display.set_text(shown + label)
        self.status.push(0, self.display.get_text() or "cleared")

    @staticmethod
    def _evaluate(expression):
        if not expression or not set(expression) <= set("0123456789+-*/."):
            return expression
        try:
            # Only digits and the four operators survive the check above.
            return str(eval(expression, {"__builtins__": {}}, {}))  # noqa: S307
        except Exception:
            return expression

    def _notebook(self):
        notebook = Gtk.Notebook()
        notebook.set_name("notebook")
        notebook.append_page(self._widgets(), Gtk.Label(label="Widgets"))
        notebook.append_page(self._lists(), Gtk.Label(label="Lists"))
        return notebook

    def _widgets(self):
        grid = Gtk.Grid(row_spacing=6, column_spacing=8)
        grid.set_margin_top(6)
        grid.set_margin_start(6)
        grid.set_margin_end(6)

        check = Gtk.CheckButton(label="Full scan")
        grid.attach(check, 0, 0, 1, 1)

        toggle = Gtk.ToggleButton(label="Detailed")
        grid.attach(toggle, 1, 0, 1, 1)

        quick = Gtk.RadioButton.new_with_label_from_widget(None, "Quick")
        thorough = Gtk.RadioButton.new_with_label_from_widget(quick, "Thorough")
        grid.attach(quick, 2, 0, 1, 1)
        grid.attach(thorough, 3, 0, 1, 1)

        combo = Gtk.ComboBoxText()
        combo.set_name("profile")
        for item in ("Home", "Office", "Travel"):
            combo.append_text(item)
        combo.set_active(0)
        grid.attach(combo, 0, 1, 1, 1)

        scale = Gtk.Scale.new_with_range(Gtk.Orientation.HORIZONTAL, 0, 100, 1)
        scale.set_value(40)
        scale.set_size_request(180, -1)
        grid.attach(scale, 1, 1, 3, 1)

        spin = Gtk.SpinButton.new_with_range(1, 10, 1)
        spin.set_value(3)
        grid.attach(spin, 0, 2, 1, 1)

        progress = Gtk.ProgressBar()
        progress.set_fraction(0.25)
        progress.set_text("25%")
        progress.set_show_text(True)
        grid.attach(progress, 1, 2, 3, 1)

        expander = Gtk.Expander(label="Advanced")
        expander.add(Gtk.Label(label="hidden settings"))
        grid.attach(expander, 0, 3, 4, 1)

        link = Gtk.LinkButton(uri="https://example.com", label="Documentation")
        grid.attach(link, 0, 4, 1, 1)

        insensitive = Gtk.Button(label="Details")
        insensitive.set_sensitive(False)
        grid.attach(insensitive, 1, 4, 1, 1)

        return grid

    def _lists(self):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        box.set_margin_top(6)
        box.set_margin_start(6)
        box.set_margin_end(6)

        listbox = Gtk.ListBox()
        listbox.set_name("threats")
        # `--rows` makes the tree deep enough to time a full walk with.
        for index in range(self.rows):
            listbox.add(Gtk.Label(label=f"Threat {index}", xalign=0.0))
        box.pack_start(listbox, False, True, 0)

        store = Gtk.ListStore(str, str)
        for name, state in (("Database", "up to date"), ("License", "expired")):
            store.append([name, state])
        tree = Gtk.TreeView(model=store)
        tree.set_name("details")
        for index, title in enumerate(("Item", "State")):
            renderer = Gtk.CellRendererText()
            column = Gtk.TreeViewColumn(title, renderer, text=index)
            tree.append_column(column)
        scrolled = Gtk.ScrolledWindow()
        scrolled.set_min_content_height(120)
        scrolled.add(tree)
        box.pack_start(scrolled, True, True, 0)
        return box

    def _statusbar(self):
        self.status = Gtk.Statusbar()
        self.status.set_name("status_bar")
        self.status.push(0, "ready")
        return self.status


if __name__ == "__main__":
    sys.exit(main())
