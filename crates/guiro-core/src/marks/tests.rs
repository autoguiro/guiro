//! Golden PNGs of the marks over a grey picture (batch 22 task 7). A changed
//! drawing is accepted with `GUIRO_BLESS=1 cargo test -p guiro-core marks`,
//! which rewrites `tests/golden/marks-*.png`; look at them before committing.

use std::path::{Path, PathBuf};

use super::*;
use crate::action::{Action, ActionKind, MouseButton, Via};
use crate::node::Bounds;
use crate::{FixtureProvider, Selector, find_one};

const T: u64 = 1_000_000;

fn grey(width: u32, height: u32) -> Image {
    let pixels = usize::try_from(width * height).unwrap();
    Image::new(width, height, [0xc0, 0xc0, 0xc0, 0xff].repeat(pixels)).unwrap()
}

fn mark(kind: MarkKind, action: ActionKind, via: Via) -> Mark {
    Mark {
        t: T,
        kind,
        at: None,
        bounds: None,
        window_bounds: None,
        pid: None,
        button: None,
        count: None,
        chord: None,
        text: None,
        protected: false,
        action,
        via,
    }
}

fn click_at(x: i32, y: i32) -> Mark {
    Mark {
        at: Some(Point { x, y }),
        button: Some(MouseButton::Left),
        count: Some(1),
        ..mark(MarkKind::Click, ActionKind::Click, Via::Input)
    }
}

fn keys(t: u64, chord: Option<&str>, text: Option<&str>) -> Mark {
    Mark {
        t,
        chord: chord.map(str::to_owned),
        text: text.map(str::to_owned),
        ..mark(
            MarkKind::Keys,
            if chord.is_some() {
                ActionKind::Key
            } else {
                ActionKind::Type
            },
            Via::Input,
        )
    }
}

/// The screen from (100, 100) at 1:1.
fn origin() -> Origin {
    Origin {
        screen: Some((100, 100)),
        ..Origin::default()
    }
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("marks-{name}.png"))
}

fn decode(bytes: &[u8]) -> Image {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    buf.truncate(info.buffer_size());
    Image::new(info.width, info.height, buf).unwrap()
}

fn golden(name: &str, image: &Image) {
    let path = golden_path(name);
    if std::env::var_os("GUIRO_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, image.to_png().unwrap()).unwrap();
        return;
    }
    let bytes = std::fs::read(&path).unwrap_or_else(|err| {
        panic!(
            "{}: {err}; write it with GUIRO_BLESS=1 cargo test -p guiro-core marks",
            path.display()
        )
    });
    let expected = decode(&bytes);
    assert!(
        expected == *image,
        "{name}: the drawing differs from {} (GUIRO_BLESS=1 rewrites it)",
        path.display()
    );
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 3] {
    let at = usize::try_from((y * image.width + x) * 4).unwrap();
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]]
}

const GREY: [u8; 3] = [0xc0, 0xc0, 0xc0];

/// `#FF3B30` at 0.45 over the grey.
fn reddish(p: [u8; 3]) -> bool {
    p[0] > 0xd0 && p[1] < 0xa0 && p[2] < 0xa0
}

#[test]
fn golden_click() {
    let mut image = grey(200, 120);
    draw(&mut image, &[click_at(160, 160)], None, &origin(), 1.0);
    assert!(reddish(pixel(&image, 60, 60)));
    golden("click", &image);
}

#[test]
fn golden_double_click() {
    let mut image = grey(200, 120);
    let double = Mark {
        count: Some(2),
        ..click_at(160, 160)
    };
    draw(&mut image, &[double], None, &origin(), 1.0);
    // The second ring, outside the first.
    assert_ne!(pixel(&image, 60 + 35, 60), GREY);
    golden("double-click", &image);
}

#[test]
fn golden_right_click() {
    let mut image = grey(200, 120);
    let right = Mark {
        button: Some(MouseButton::Right),
        ..click_at(160, 160)
    };
    draw(&mut image, &[right], None, &origin(), 1.0);
    golden("right-click", &image);
}

#[test]
fn golden_frame() {
    let mut image = grey(240, 120);
    let invoke = Mark {
        bounds: Some(Bounds {
            x: 140,
            y: 160,
            w: 80,
            h: 24,
        }),
        ..mark(MarkKind::Element, ActionKind::Invoke, Via::Semantic)
    };
    draw(&mut image, &[invoke], None, &origin(), 1.0);
    // The frame is outside the element, its inside stays as it was.
    assert_eq!(pixel(&image, 60, 72), GREY);
    assert!(reddish(pixel(&image, 38, 72)));
    golden("frame", &image);
}

#[test]
fn golden_chord_plaque() {
    let mut image = grey(320, 100);
    let marks = [
        keys(T, Some("ctrl+a"), None),
        keys(T + 200, Some("delete"), None),
    ];
    draw(&mut image, &marks, None, &origin(), 1.0);
    golden("chord", &image);
}

#[test]
fn golden_protected_plaque() {
    let mut image = grey(320, 100);
    let secret = Mark {
        protected: true,
        ..keys(T, None, Some("••••••"))
    };
    draw(&mut image, &[secret], None, &origin(), 1.0);
    golden("protected", &image);
}

#[test]
fn golden_text_plaque_doubles_on_wide_pictures() {
    let mut image = grey(1280, 90);
    let marks: Vec<Mark> = "Привет, guiro"
        .chars()
        .enumerate()
        .map(|(i, ch)| {
            keys(
                T + 100 * u64::try_from(i).unwrap(),
                None,
                Some(&ch.to_string()),
            )
        })
        .collect();
    draw(&mut image, &marks, None, &Origin::default(), 1.0);
    golden("text-x2", &image);
}

#[test]
fn golden_fading_click_halfway_through_its_fade() {
    // Visible 600 ms, fading over the last 200: at 500 ms half the alpha.
    let mut image = grey(200, 120);
    draw(
        &mut image,
        &[click_at(160, 160)],
        Some(T + 500),
        &origin(),
        1.0,
    );
    let faded = pixel(&image, 60, 60);
    let mut full = grey(200, 120);
    draw(
        &mut full,
        &[click_at(160, 160)],
        Some(T + 100),
        &origin(),
        1.0,
    );
    assert!(
        faded[0] < pixel(&full, 60, 60)[0] && faded[0] > GREY[0],
        "{faded:?}"
    );
    golden("click-fading", &image);
}

#[test]
fn marks_end_and_have_not_begun_at_their_times() {
    let mut image = grey(200, 120);
    draw(
        &mut image,
        &[click_at(160, 160)],
        Some(T + 600),
        &origin(),
        1.0,
    );
    draw(
        &mut image,
        &[click_at(160, 160)],
        Some(T - 1),
        &origin(),
        1.0,
    );
    let marks = [keys(T, None, Some("x"))];
    draw(&mut image, &marks, Some(T + 1500), &origin(), 1.0);
    assert_eq!(image, grey(200, 120));
    draw(&mut image, &marks, Some(T + 1400), &origin(), 1.0);
    assert_ne!(image, grey(200, 120));
}

#[test]
fn screen_points_go_through_the_origin_and_the_scale() {
    // The picture is the screen from (200, 200) at 2 pixels per unit.
    let mut image = grey(400, 300);
    let origin = Origin {
        screen: Some((200, 200)),
        ..Origin::default()
    };
    draw(&mut image, &[click_at(300, 250)], None, &origin, 2.0);
    assert!(reddish(pixel(&image, 200, 100)));
    assert_eq!(pixel(&image, 100, 50), GREY);
}

#[test]
fn window_rectangles_need_the_same_window() {
    let element = Mark {
        window_bounds: Some(Bounds {
            x: 40,
            y: 40,
            w: 60,
            h: 20,
        }),
        pid: Some(7),
        ..mark(MarkKind::Click, ActionKind::Click, Via::Input)
    };
    let mut ours = grey(200, 120);
    let window = |pid| Origin {
        window: Some((0, 0)),
        pid: Some(pid),
        ..Origin::default()
    };
    draw(
        &mut ours,
        std::slice::from_ref(&element),
        None,
        &window(7),
        1.0,
    );
    assert!(reddish(pixel(&ours, 70, 50)));
    let mut other = grey(200, 120);
    draw(&mut other, &[element], None, &window(8), 1.0);
    assert_eq!(other, grey(200, 120));
}

#[test]
fn a_mark_outside_the_picture_is_not_drawn() {
    let mut image = grey(200, 120);
    draw(&mut image, &[click_at(50, 50)], None, &origin(), 1.0);
    draw(
        &mut image,
        &[click_at(160, 160)],
        None,
        &Origin::default(),
        1.0,
    );
    assert_eq!(image, grey(200, 120));
}

#[test]
fn keys_glue_into_one_plaque() {
    let typed: Vec<Mark> = "Hello"
        .chars()
        .enumerate()
        .map(|(i, ch)| {
            keys(
                T + 300 * u64::try_from(i).unwrap(),
                None,
                Some(&ch.to_string()),
            )
        })
        .collect();
    assert_eq!(keys_text(&typed), "Hello");
    assert_eq!(last_action(&typed).len(), 5);
    let chords = [
        keys(T, Some("ctrl+a"), None),
        keys(T + 100, Some("delete"), None),
    ];
    assert_eq!(keys_text(&chords), "Ctrl+A Del");
    let mixed = [
        keys(T, None, Some("ab")),
        keys(T + 1, Some("enter"), None),
        keys(T + 2, None, Some("c")),
    ];
    assert_eq!(keys_text(&mixed), "ab Enter c");
    let long = [keys(T, None, Some(&"x".repeat(50)))];
    assert_eq!(keys_text(&long).chars().count(), KEYS_TAIL);
    // A pause longer than the glue time starts a new plaque.
    let apart = [keys(T, None, Some("a")), keys(T + 2000, None, Some("b"))];
    assert_eq!(last_action(&apart).len(), 1);
    let after_click = [click_at(1, 1), keys(T, None, Some("a"))];
    assert_eq!(last_action(&after_click).len(), 1);
    assert_eq!(pretty_chord("ctrl+shift+s"), "Ctrl+Shift+S");
    assert_eq!(pretty_chord("alt+f4"), "Alt+F4");
}

fn sample() -> FixtureProvider {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
    FixtureProvider::from_file(&path).unwrap()
}

#[test]
fn the_journal_keeps_only_the_length_of_protected_text() {
    let provider = sample();
    let password = find_one(
        &provider,
        &Selector::parse(r#"edit[name="Password"]"#).unwrap(),
    )
    .unwrap()
    .handle;
    let typed = Action {
        text: Some("hunter2".into()),
        ..Action::new(ActionKind::Type)
    };
    let before = position();
    perform(&provider, &password, &typed).unwrap();
    let marks = since(before);
    let mark = marks.iter().find(|mark| mark.protected).unwrap();
    assert_eq!(mark.text.as_deref(), Some("•••••••"));
    assert!(!serde_json::to_string(&marks).unwrap().contains("hunter2"));

    // Input into a focused password field, without an element.
    let node = provider.node(&password).unwrap();
    let mark = Mark::for_input(&typed, None, Some(&node));
    assert_eq!(mark.text.as_deref(), Some("•••••••"));
    let plain = Mark::for_input(&typed, None, None);
    assert_eq!(plain.text.as_deref(), Some("hunter2"));
}

#[test]
fn an_action_leaves_a_mark_where_its_element_is() {
    let provider = sample();
    let scan = find_one(
        &provider,
        &Selector::parse(r#"button[name="Scan"]"#).unwrap(),
    )
    .unwrap()
    .handle;
    let before = position();
    perform(&provider, &scan, &Action::new(ActionKind::Click)).unwrap();
    let marks = since(before);
    let click = marks
        .iter()
        .find(|mark| mark.kind == MarkKind::Click)
        .unwrap();
    assert_eq!(click.point(), Some(Point { x: 160, y: 492 }));
    assert_eq!(click.pid, Some(4242));

    // The application's picture starts at its window (100, 100): the circle
    // stands on the button's centre.
    let image = screenshot(
        &provider,
        &Shot::App("sample-app".into()),
        std::slice::from_ref(click),
    )
    .unwrap();
    assert_eq!((image.width, image.height), (800, 600));
    assert!(reddish(pixel(&image, 60, 392)));
    assert!(
        screenshot(&provider, &Shot::App("sample-app".into()), &[])
            .unwrap()
            .rgba
            .chunks(4)
            .all(|p| p[..3] == GREY)
    );
}

#[test]
fn the_journal_keeps_the_last_256() {
    let before = position();
    for i in 0..300 {
        record(keys(T + i, None, Some("j")));
    }
    assert!(position() >= before + 300);
    assert!(recent().len() <= JOURNAL_LEN);
    assert_eq!(since(position()).len(), 0);
    let mark = Mark::for_input(&Action::new(ActionKind::Click), Some((5, 6)), None);
    assert!(mark.t >= now_ms().saturating_sub(1000));
    let json = serde_json::to_value(&mark).unwrap();
    assert_eq!(json["kind"], "click");
    assert_eq!(json["at"], serde_json::json!({"x": 5, "y": 6}));
    assert!(json.get("text").is_none());
}

#[test]
fn where_the_capture_put_the_picture_wins_over_the_tree() {
    let provider = sample();
    let image = grey(800, 600);
    let shot = Shot::App("sample-app".into());
    let (origin, scale) = origin_of(&provider, &shot, &image, None);
    assert_eq!(
        (origin.screen, origin.pid, scale),
        (Some((100, 100)), Some(4242), 1.0)
    );
    // GTK under XWayland: the window's accessibility rectangle is not the
    // captured X11 window.
    let (origin, scale) = origin_of(&provider, &shot, &image, Some((131, 140)));
    assert_eq!((origin.screen, scale), (Some((131, 140)), 1.0));
}
