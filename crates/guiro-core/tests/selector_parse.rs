//! §3 grammar: what parses, and how precisely a rejection is reported.

use guiro_core::{Attr, Combinator, Error, ErrorCode, Op, ParseError, Pseudo, Role, Selector};

fn parse(input: &str) -> Selector {
    Selector::parse(input).unwrap_or_else(|err| panic!("{input:?} should parse: {err}"))
}

fn rejected(input: &str) -> ParseError {
    match Selector::parse(input) {
        Ok(selector) => panic!("{:?} should not parse", selector.input),
        Err(err) => err,
    }
}

#[test]
fn parses_the_examples_from_the_contract() {
    let selector = parse(r#"application[name="kesl-gui"] >> button[name="Scan"]"#);
    assert_eq!(selector.head.role, Some(Role::Application));
    assert!(selector.head.targets_apps());
    assert_eq!(selector.tail.len(), 1);
    assert_eq!(selector.tail[0].0, Combinator::Descendant);
    assert_eq!(selector.tail[0].1.role, Some(Role::Button));
    assert_eq!(selector.tail[0].1.filters[0].attr, Attr::Name);
    assert_eq!(selector.tail[0].1.filters[0].op, Op::Exact);
    assert_eq!(selector.tail[0].1.filters[0].value, "Scan");

    let selector = parse(r#"window[name~="kaspersky"] >> tab_list > tab:nth(2)"#);
    assert_eq!(selector.head.filters[0].op, Op::Contains);
    assert_eq!(selector.tail[0].0, Combinator::Descendant);
    assert_eq!(selector.tail[1].0, Combinator::Child);
    assert_eq!(selector.tail[1].1.pseudos, vec![Pseudo::Nth(2)]);

    let selector = parse(r#"*[id="scanButton"]"#);
    assert_eq!(selector.head.role, None);
    assert!(!selector.head.targets_apps());
    assert_eq!(selector.head.filters[0].attr, Attr::Id);
}

#[test]
fn parses_every_attribute_and_operator() {
    for attr in [
        "name",
        "id",
        "class",
        "value",
        "description",
        "native_role",
        "app",
        "pid",
        "source",
    ] {
        for op in ["=", "~=", "^=", "$="] {
            let selector = parse(&format!("*[{attr}{op}\"x\"]"));
            assert_eq!(selector.head.filters[0].value, "x", "{attr}{op}");
        }
    }
    assert_eq!(
        parse(r#"*[native_role="push button"]"#).head.filters[0].value,
        "push button"
    );
}

#[test]
fn parses_every_pseudo_class() {
    let selector = parse("*:enabled:focused:visible:checked:selected:nth(3)");
    assert_eq!(
        selector.head.pseudos,
        vec![
            Pseudo::Enabled,
            Pseudo::Focused,
            Pseudo::Visible,
            Pseudo::Checked,
            Pseudo::Selected,
            Pseudo::Nth(3),
        ]
    );
}

#[test]
fn parses_a_long_selector_chain() {
    let selector =
        parse(r#"application[name="a"] > window >> pane > group:nth(1) >> button:enabled"#);
    assert_eq!(selector.tail.len(), 4);
    assert_eq!(
        selector.tail.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        vec![
            Combinator::Child,
            Combinator::Descendant,
            Combinator::Child,
            Combinator::Descendant
        ]
    );
}

#[test]
fn app_and_pid_filters_make_the_head_address_applications() {
    assert!(parse(r#"*[pid="1234"]"#).head.targets_apps());
    assert!(parse(r#"*[app="kesl-gui"] >> button"#).head.targets_apps());
    assert!(parse("application").head.targets_apps());
    assert!(!parse("window").head.targets_apps());
    assert!(!parse(r#"button[name="x"]"#).head.targets_apps());
}

#[test]
fn rejects_with_a_position_and_an_expectation() {
    let cases: &[(&str, usize, &str)] = &[
        ("", 0, "a role or `*`"),
        ("banana", 0, "contracts.md §2"),
        ("button[name=]", 12, "\""),
        ("button[name!=\"x\"]", 11, "=, ~=, ^=, $="),
        ("button[name=\"x]", 12, "closing '\"'"),
        ("button[name=\"x\"", 15, "]"),
        ("button[foo=\"x\"]", 7, "an attribute"),
        ("button:hover", 6, "pseudo-class"),
        ("button:nth()", 11, "a number, counting from 1"),
        ("button:nth(0)", 11, "from 1, not 0"),
        ("button:nth(1", 12, ")"),
        ("button:nth(1):nth(2)", 13, "at most one :nth"),
        ("window >", 8, "a role or `*`"),
        ("window > tab extra", 13, "end of the selector"),
        ("window @ tab", 7, "end of the selector"),
        (r#"button[name="a\nb"]"#, 15, "after a backslash"),
        (r#"button[name="a\"]"#, 12, "closing '\"'"),
    ];
    for (input, position, expected) in cases {
        let err = rejected(input);
        assert_eq!(err.position, *position, "{input:?} position");
        assert!(
            err.expected.contains(expected),
            "{input:?} expected {:?}, got {:?}",
            expected,
            err.expected
        );
    }
}

#[test]
fn a_parse_error_is_a_usage_error_that_names_the_selector() {
    let err: Error = rejected("button[name=]").into();
    assert_eq!(err.code, ErrorCode::Usage);
    assert_eq!(err.exit_code(), 2);
    assert!(err.message.contains(r#""button[name=]""#), "{err}");
    assert!(err.message.contains("position 12"), "{err}");
}

#[test]
fn a_backslash_escapes_a_quote_or_a_backslash() {
    let selector = parse(r#"button[name="say \"hi\""]"#);
    assert_eq!(selector.head.filters[0].value, r#"say "hi""#);
    let selector = parse(r#"*[id="C:\\temp"] >> text[name~="\\"]"#);
    assert_eq!(selector.head.filters[0].value, r"C:\temp");
    assert_eq!(selector.tail[0].1.filters[0].value, r"\");
}

#[test]
fn quote_writes_what_parse_reads() {
    for value in [
        "plain",
        r#"say "hi""#,
        r"C:\temp\",
        r#"\""#,
        "",
        "многострочное\nимя",
    ] {
        let text = format!("*[name={}]", guiro_core::quote(value));
        assert_eq!(parse(&text).head.filters[0].value, value, "{text}");
    }
}

#[test]
fn only_from_filters_the_last_step_by_source() {
    let selector =
        parse(r#"application[name="a"] >> button:nth(2)"#).only_from(guiro_core::Source::Probe);
    let last = &selector.tail[0].1;
    assert_eq!(last.filters.len(), 1);
    assert_eq!(last.filters[0].attr, Attr::Source);
    assert_eq!(last.filters[0].value, "probe");
    assert_eq!(last.pseudos, vec![Pseudo::Nth(2)]);
    assert!(selector.head.filters.iter().all(|f| f.attr != Attr::Source));

    let alone = parse("button").only_from(guiro_core::Source::A11y);
    assert_eq!(alone.head.filters[0].value, "a11y");
}
