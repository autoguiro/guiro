//! `hangui tui` — the inspector for a person (batch 09, D12): the tree on the
//! left, every property of the selected node and its selector on the right.
//! This file only draws and reads keys; what they do lives in `state`.

mod osc52;
mod state;

use std::io::{IsTerminal, Write};
use std::time::Duration;

use hangui_core::{ActionKind, Error, Provider, Result, node_line};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};

use state::{Effect, Inspector, Key, Mode, Prompt};

/// How often the focus / cursor mode looks again while no key is pressed;
/// `watch --hover` polls at the same rate (batch 03).
const TICK: Duration = Duration::from_millis(200);

/// Width of the name column of the properties panel: `window_bounds` and a space.
const NAME_WIDTH: usize = 14;

pub fn run(provider: &dyn Provider) -> Result<()> {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err(
            Error::usage("`hangui tui` needs a terminal on stdin and stdout")
                .with_fix("for scripts, use `hangui tree`, `hangui find` and `hangui inspect`"),
        );
    }
    // The applications are read before the screen switches, so a provider
    // that cannot start reports as every other command does.
    let mut inspector = Inspector::new(provider)?;
    let mut terminal = ratatui::try_init().map_err(io_error)?;
    let result = event_loop(&mut terminal, provider, &mut inspector);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    provider: &dyn Provider,
    inspector: &mut Inspector,
) -> Result<()> {
    let mut list = ListState::default();
    loop {
        terminal
            .draw(|frame| draw(frame, inspector, &mut list))
            .map_err(io_error)?;
        if event::poll(TICK).map_err(io_error)? {
            if let Event::Key(key) = event::read().map_err(io_error)?
                && key.kind != KeyEventKind::Release
                && let Some(key) = translate(key)
            {
                match inspector.handle_key(provider, key) {
                    Effect::Quit => return Ok(()),
                    Effect::Copy(text) => copy(&text)?,
                    Effect::None => {}
                }
            }
            // Keys already queued (an arrow held down) go first: the work
            // below reads the tree and would make them lag.
            if event::poll(Duration::ZERO).map_err(io_error)? {
                continue;
            }
        } else {
            inspector.track(provider);
        }
        inspector.resolve_selector(provider);
    }
}

fn translate(key: KeyEvent) -> Option<Key> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return matches!(key.code, KeyCode::Char('c' | 'q')).then_some(Key::Interrupt);
    }
    Some(match key.code {
        KeyCode::Char(ch) => Key::Char(ch),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        _ => return None,
    })
}

/// The terminal puts the text on the clipboard (OSC 52).
fn copy(text: &str) -> Result<()> {
    let mut out = std::io::stdout();
    out.write_all(osc52::sequence(text).as_bytes())
        .and_then(|()| out.flush())
        .map_err(io_error)
}

fn io_error(err: std::io::Error) -> Error {
    Error::internal(format!("terminal: {err}"))
}

fn draw(frame: &mut Frame, inspector: &mut Inspector, list: &mut ListState) {
    let [main, status, help] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(main);

    inspector.page = usize::from(left.height.saturating_sub(2)).max(1);
    let items: Vec<ListItem> = inspector
        .tree_lines()
        .into_iter()
        .map(ListItem::new)
        .collect();
    let follow = match inspector.mode {
        Mode::Manual => String::new(),
        mode => format!(
            "— following {} ",
            if mode == Mode::Focus {
                "focus"
            } else {
                "cursor"
            }
        ),
    };
    let all = if inspector.show_all { "— all " } else { "" };
    let tree = List::new(items)
        .block(Block::bordered().title(format!(" tree {follow}{all}")))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    list.select((!inspector.rows().is_empty()).then(|| inspector.selected()));
    frame.render_stateful_widget(tree, left, list);

    let bold = Style::default().add_modifier(Modifier::BOLD);
    let details: Vec<Line> = inspector
        .detail_lines()
        .into_iter()
        .map(|(name, value)| {
            Line::from(vec![
                Span::styled(format!("{name:<NAME_WIDTH$}"), bold),
                Span::raw(value),
            ])
        })
        .collect();
    frame.render_widget(
        Paragraph::new(details)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(" properties ")),
        right,
    );

    let (line, keys) = match &inspector.prompt {
        Prompt::Search(text) => {
            let line = format!("/{text}");
            place_cursor(frame, status, &line);
            (
                line,
                "Enter find   Esc cancel   selector syntax: contracts §3",
            )
        }
        Prompt::Value { kind, text } => {
            let line = format!("{kind}: {text}");
            place_cursor(frame, status, &line);
            (line, "Enter confirm   Esc cancel")
        }
        Prompt::Menu { actions, index } => {
            draw_menu(frame, main, actions, *index);
            (
                inspector.status.clone(),
                "↑↓ choose   Enter perform   Esc cancel",
            )
        }
        Prompt::Confirm { action, plan } => {
            draw_confirm(frame, main, inspector, &action.kind.to_string(), plan);
            (inspector.status.clone(), "y perform   n cancel")
        }
        Prompt::None => (
            inspector.status.clone(),
            "↑↓ move  Enter/→ open  ← close  f focus  c cursor  / find  n next  \
             r refresh  . all  y copy  a act  q quit",
        ),
    };
    frame.render_widget(Paragraph::new(line), status);
    frame.render_widget(
        Paragraph::new(keys).style(Style::default().add_modifier(Modifier::DIM)),
        help,
    );
}

fn place_cursor(frame: &mut Frame, area: Rect, line: &str) {
    let width = u16::try_from(line.chars().count()).unwrap_or(u16::MAX);
    frame.set_cursor_position((area.x.saturating_add(width).min(area.right()), area.y));
}

/// The `a` menu: the actions the node lists (§4), one per line.
fn draw_menu(frame: &mut Frame, over: Rect, actions: &[ActionKind], index: usize) {
    let names: Vec<String> = actions.iter().map(ToString::to_string).collect();
    let width = names.iter().map(String::len).max().unwrap_or(0).max(10) + 6;
    let height = names.len() + 2;
    let area = centered(
        over,
        u16::try_from(width).unwrap_or(u16::MAX),
        u16::try_from(height).unwrap_or(u16::MAX),
    );
    let mut state = ListState::default().with_selected(Some(index));
    frame.render_widget(Clear, area);
    frame.render_stateful_widget(
        List::new(names)
            .block(Block::bordered().title(" action "))
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
            .highlight_symbol("> "),
        area,
        &mut state,
    );
}

fn draw_confirm(frame: &mut Frame, over: Rect, inspector: &Inspector, kind: &str, plan: &str) {
    let target = inspector
        .selected_row()
        .map(|row| node_line(&row.node, 0))
        .unwrap_or_default();
    let lines = vec![
        Line::from(format!("Perform `{kind}` on")),
        Line::from(target),
        Line::from(""),
        Line::from(format!("call: {plan}")),
        Line::from(""),
        Line::from("y — perform    n — cancel"),
    ];
    let width = lines
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .saturating_add(4);
    let area = centered(over, u16::try_from(width).unwrap_or(u16::MAX), 8);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title(" confirm ")),
        area,
    );
}

/// A `width`×`height` box in the middle of `over`, clipped to it.
fn centered(over: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(over.width);
    let height = height.min(over.height);
    Rect {
        x: over.x + (over.width - width) / 2,
        y: over.y + (over.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use hangui_core::FixtureProvider;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn screen(inspector: &mut Inspector, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut list = ListState::default();
        terminal
            .draw(|frame| draw(frame, inspector, &mut list))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_screen_shows_tree_properties_prompts_and_popups() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
        let provider = FixtureProvider::from_file(&path).unwrap();
        let mut inspector = Inspector::new(&provider).unwrap();
        inspector.search(&provider, "check_box");
        inspector.resolve_selector(&provider);

        let text = screen(&mut inspector, 200, 30);
        assert!(
            text.contains(r#"check_box "Enable proxy" #proxyCheck"#),
            "{text}"
        );
        assert!(text.contains("native_id     proxyCheck"), "{text}");
        assert!(
            text.contains(r#"application[name="sample-app"] >> *[id="proxyCheck"]"#),
            "{text}"
        );
        assert!(text.contains("q quit"), "{text}");
        assert_eq!(inspector.page, 30 - 2 - 2);

        inspector.handle_key(&provider, Key::Char('a'));
        let text = screen(&mut inspector, 200, 30);
        assert!(text.contains(" action "), "{text}");
        assert!(text.contains("> toggle"), "{text}");

        inspector.handle_key(&provider, Key::Enter);
        let text = screen(&mut inspector, 200, 30);
        assert!(text.contains("Perform `toggle` on"), "{text}");

        inspector.handle_key(&provider, Key::Esc);
        for key in "/check_box".chars() {
            inspector.handle_key(&provider, Key::Char(key));
        }
        let text = screen(&mut inspector, 200, 30);
        assert!(text.contains("/check_box"), "{text}");

        // A terminal far too small for the layout must not panic.
        screen(&mut inspector, 8, 3);
        screen(&mut inspector, 1, 1);
    }

    #[test]
    fn ctrl_c_leaves_and_other_chords_are_ignored() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(translate(ctrl_c), Some(Key::Interrupt));
        let ctrl_x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
        assert_eq!(translate(ctrl_x), None);
        let shift_n = KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT);
        assert_eq!(translate(shift_n), Some(Key::Char('N')));
    }
}
