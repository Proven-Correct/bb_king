//! Parser tests: every scenario of the bbcode-parsing spec, the comparison with Agora's
//! pairing rule, and the linearity checks.

use bb_king::testing::parse_steps;
use bb_king::{ArgType, Dialect, Document, Element, Node, OnInvalid, TagDef, parse};
use proptest::prelude::*;

/// Writes a tree compactly: text in quotes, tags as `(name arg=value children)`.
fn show<'a>(nodes: impl Iterator<Item = Node<'a>>) -> String {
    let one = |node: Node<'_>| match node.tag_name() {
        None => format!("{:?}", node.text().unwrap()),
        Some(name) => {
            let mut out = format!("({name}");
            for (key, value) in node.args() {
                out += &format!(" {key}={value:?}");
            }
            let children = show(node.children());
            if !children.is_empty() {
                out += " ";
            }
            out + &children + ")"
        }
    };
    nodes.map(one).collect::<Vec<_>>().join(" ")
}

fn tree(source: &str) -> String {
    show(parse(source, &Dialect::default()).nodes())
}

fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(tree(source), *expected, "for {source:?}");
    }
}

fn literal(sources: &[&str]) {
    for source in sources {
        assert_eq!(tree(source), format!("{source:?}"));
    }
}

#[test]
fn tag_forms() {
    check(&[
        ("[B]x[/b]", r#"(b "x")"#),
        ("a[hr]b", r#""a" (hr) "b""#),
        ("[foo][b]x[/b][/foo]", r#""[foo]" (b "x") "[/foo]""#),
        ("[b][b x]y[/b]", r#"(b "[b x]y")"#),
        ("[[b]x[/b]]", r#""[" (b "x") "]""#),
    ]);
    literal(
        &[
            "",
            "[b]x[/b=1]",
            "[b is a letter",
            "[b is a letter]",
            "[b]no closing",
            "[/b]",
            "[/hr]",
            "[",
            "[]",
            "[/",
            "[/]",
            "[b",
            "[b=",
            "[b a=",
            "[abcdefghijklmnopqrstu]x",
            "[b1]x[/b1]",
            "[b ]x[/b ]",
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>(),
    );
    assert_eq!(tree(""), "");
}

#[test]
fn single_values() {
    check(&[
        (
            "[quote=Bob Smith]x[/quote]",
            r#"(quote author="Bob Smith" "x")"#,
        ),
        ("[quote=\"Bob\"]x[/quote]", r#"(quote author="Bob" "x")"#),
        ("[quote=\"a]b\"]x[/quote]", r#"(quote author="a]b" "x")"#),
        (
            "[quote=\"a\"b\"]x[/quote]",
            r#"(quote author="\"a\"b\"" "x")"#,
        ),
        ("[quote=\"a]x[/quote]", r#"(quote author="\"a" "x")"#),
        ("[b][url=foo[/b]", r#"(b "[url=foo")"#),
        ("[url=a[/]x[/url]", r#"(url url="a[/" "x")"#),
        (
            "[quote=Bob Smith post=123]x[/quote]",
            r#"(quote author="Bob Smith" post="123" "x")"#,
        ),
        (
            "[quote=Bob post=abc]x[/quote]",
            r#"(quote author="Bob post=abc" "x")"#,
        ),
        (
            "[quote=Bob post=]x[/quote]",
            r#"(quote author="Bob post=" "x")"#,
        ),
        (
            "[quote=\"Bob post=1\"]x[/quote]",
            r#"(quote author="Bob post=1" "x")"#,
        ),
        ("[glow=red,2,300]x[/glow]", r#"(glow "x")"#),
    ]);
}

#[test]
fn keyed_values() {
    check(&[
        (
            "[quote author=Bob Smith link=msg=5 date=1700000000]x[/quote]",
            r#"(quote author="Bob Smith" link="msg=5" date="1700000000" "x")"#,
        ),
        (
            "[quote author=\"Bob\" post=12]x[/quote]",
            r#"(quote author="Bob" post="12" "x")"#,
        ),
        (
            "[quote POST=12  Author=\"Bob\" ]x[/quote]",
            r#"(quote author="Bob" post="12" "x")"#,
        ),
        ("[img width=100 foo=1]/a[/img]", r#"(img width="100" "/a")"#),
        (
            "[quote author=A author=B]x[/quote]",
            r#"(quote author="A" "x")"#,
        ),
        (
            "[quote author=\"a]b \\\"c\\\"\"]x[/quote]",
            r#"(quote author="a]b \"c\"" "x")"#,
        ),
        (
            "[quote author=\"a\\\\\\n\"]x[/quote]",
            r#"(quote author="a\\\\n" "x")"#,
        ),
        (
            "[quote author=\"a\"b]x[/quote]",
            r#"(quote author="\"a\"b" "x")"#,
        ),
        (
            "[quote author=x link=\"a]b\"]y[/quote]",
            r#"(quote author="x" link="a]b" "y")"#,
        ),
        ("\\[b]x[/b]", r#""\\" (b "x")"#),
    ]);
    literal(&["[b][quote author=x[/b", "[quote author=\"x[/quote]"]);
}

#[test]
fn an_attempt_at_a_quoted_value_does_not_hide_later_tags() {
    check(&[
        // Without quotation marks the first bracket ends the tag, as it does in Agora.
        ("[quote author=\"[b]x[/b]", r#""[quote author=\"[b]x[/b]""#),
        (
            "[quote author=\"[b][i]x[/i]",
            r#""[quote author=\"[b]" (i "x")"#,
        ),
        (
            "[quote author=\"a\" [quote author=\"b]c\"]x[/quote]",
            r#"(quote author="\"a\" [quote" "c\"]x")"#,
        ),
    ]);
}

#[test]
fn a_stray_quotation_mark_does_not_spoil_later_quoted_values() {
    check(&[(
        "[b][quote author=\"[/b][quote author=\"Bob\" post=4]x[/quote]",
        r#"(b "[quote author=\"") (quote author="Bob" post="4" "x")"#,
    )]);
}

#[test]
fn pairing() {
    check(&[
        (
            "[quote]a[quote]b[/quote]c[/quote]",
            r#"(quote "a" (quote "b") "c")"#,
        ),
        ("[b][i]x[/b][/i]", r#"(b "[i]x") "[/i]""#),
        ("[b][i][b][/i]x[/b]", r#""[b]" (i "[b]") "x[/b]""#),
        ("[b][b]x[/b]", r#""[b]" (b "x")"#),
        ("[b]x[/b][/b]", r#"(b "x") "[/b]""#),
    ]);
}

#[test]
fn verbatim() {
    check(&[
        ("[code][b]x[/b][/code]", r#"(code "[b]x[/b]")"#),
        (
            "[code]a[code]b[/code]c[/code]",
            r#"(code "a[code]b[/code]c")"#,
        ),
        ("[b][code][/b][/code]y[/b]", r#"(b (code "[/b]") "y")"#),
        (
            "[code][nobbc][/code][/nobbc]",
            r#"(code "[nobbc]") "[/nobbc]""#,
        ),
        ("[code]a[code]b[/code]", r#""[code]a" (code "b")"#),
        ("a[nobbc][b]x[/b][/nobbc]c", r#""a[b]x[/b]c""#),
        ("[nobbc][/nobbc]", ""),
        ("[code]\na\n\nb\n[/code]", r#"(code "a\n\nb")"#),
        ("[code]\n[/code]", "(code)"),
        ("[code]\n\n\n[/code]", r#"(code "\n")"#),
        (
            "[member=7]Bob Smith[/member]",
            r#"(member id="7" "Bob Smith")"#,
        ),
    ]);
    literal(&["[code]x", "[/code]", "[member] [/member]"]);
}

#[test]
fn lists() {
    check(&[
        (
            "[list][*]one[*]two[/list]",
            r#"(list (li "one") (li "two"))"#,
        ),
        (
            "[list]\n[*] one\n[*] two\n[/list]",
            r#"(list (li "one") (li "two"))"#,
        ),
        (
            "[list][*]a [code]x[*]y[/code][*]b[/list]",
            r#"(list (li "a " (code "x[*]y")) (li "b"))"#,
        ),
        (
            "[list][*][b]one[*]two[/b][/list]",
            r#"(list (li "[b]one") (li "two[/b]"))"#,
        ),
        (
            "[list]\n[li]a[/li]\n[li]b[/li]\n[/list]",
            r#"(list (li "a") (li "b"))"#,
        ),
        (
            "[list][*]a[li]b[/li]c[/list]",
            r#"(list (li "a") (li "b") (li "c"))"#,
        ),
        (
            "[list]\none\n\ntwo\n[/list]",
            r#"(list (li "one") (li "two"))"#,
        ),
        (
            "[list]\r\none\r\n\r\ntwo\r\n[/list]",
            r#"(list (li "one") (li "two"))"#,
        ),
        (
            "[list]a [b]x\ny[/b] c\nd[/list]",
            r#"(list (li "a " (b "x\ny") " c") (li "d"))"#,
        ),
        (
            "[list]intro[*]one[/list]",
            r#"(list (li "intro") (li "one"))"#,
        ),
        (
            "[list][b][*]x[/b][/list]",
            r#"(list (li "[b]") (li "x[/b]"))"#,
        ),
        ("[list][/list]", "(list)"),
        ("[list]\n[/list]", "(list)"),
        ("[list][*][/list]", "(list (li))"),
        (
            "[list][*]a[list][*]b[*]c[/list][*]d[/list]",
            r#"(list (li "a" (list (li "b") (li "c"))) (li "d"))"#,
        ),
        (
            "[list][*]a[quote]b[*]c[/quote][/list]",
            r#"(list (li "a" (quote "b[*]c")))"#,
        ),
        ("[list=1][*]a[/list]", r#"(list type="1" (li "a"))"#),
    ]);
    literal(&["[*]x", "[li]x[/li]", "[b][*]x"]);
}

#[test]
fn tables() {
    check(&[
        (
            "[table]\n[tr]\n[td]x[/td]\n[th]y[/th]\n[/tr]\n[/table]",
            r#"(table (tr (td "x") (th "y")))"#,
        ),
        (
            "[table][tr]stray[td]x[/td][/tr][/table]",
            r#"(table (tr (td "stray") (td "x")))"#,
        ),
        (
            "[table]a[tr][td]x[/td][/tr]b[/table]",
            r#"(table (tr (td "a")) (tr (td "x")) (tr (td "b")))"#,
        ),
        (
            "[table][td]x[/td][/table]",
            r#"(table (tr (td "[td]x[/td]")))"#,
        ),
        ("[table][/table]", "(table)"),
    ]);
    literal(&["[td]x[/td]", "[tr]x[/tr]"]);
}

#[test]
fn block_edges_and_line_endings() {
    check(&[
        ("[quote]\n\na[/quote]", r#"(quote "\na")"#),
        ("[quote]\r\na\r\n[/quote]", r#"(quote "a")"#),
        ("[quote]\n[/quote]", "(quote)"),
        ("[quote]a[b]b[/b]\n[/quote]", r#"(quote "a" (b "b"))"#),
        ("[b]\na\n[/b]", r#"(b "\na\n")"#),
        ("a\r\nb\rc\n", r#""a\nb\nc\n""#),
        ("a\0b", "\"a\u{fffd}b\""),
        ("[code]a\r\nb[/code]", r#"(code "a\nb")"#),
    ]);
}

#[test]
fn invalid_arguments_can_make_a_tag_text() {
    check(&[("[me=Bob]x[/me]", r#"(me name="Bob" "x")"#)]);
    literal(&["[me]x[/me]"]);
    let tag = TagDef::paired("n")
        .required_arg("v", ArgType::Integer { min: 1, max: 3 })
        .value_arg("v")
        .on_invalid(OnInvalid::Literal)
        .output(Element::new("span").content());
    let only = TagDef::paired("o")
        .only_children(["n"])
        .output(Element::new("div").content());
    let dialect = Dialect::smf().tag(tag).tag(only).build().unwrap();
    let show = |s: &str| show(parse(s, &dialect).nodes());
    assert_eq!(
        show("[n=2]x[/n][n=4]x[/n]"),
        r#"(n v="2" "x") "[n=4]x[/n]""#
    );
    assert_eq!(
        show("[o][n=1]x[/n][b]y[/b][hr][/o]"),
        r#"(o (n v="1" "x") "[b]y[/b][hr]")"#
    );
}

fn nested(tag: &str, n: usize) -> String {
    format!("[{tag}]").repeat(n) + "x" + &format!("[/{tag}]").repeat(n)
}

fn depth(doc: &Document) -> usize {
    fn below(node: Node<'_>) -> usize {
        usize::from(node.tag_name().is_some()) + node.children().map(below).max().unwrap_or(0)
    }
    doc.nodes().map(below).max().unwrap_or(0)
}

#[test]
fn nesting_limit() {
    let dialect = Dialect::default();
    let at_limit = parse(&nested("b", 64), &dialect);
    assert_eq!(depth(&at_limit), 64);
    assert!(!show(at_limit.nodes()).contains('['));

    let beyond = parse(&nested("b", 5000), &dialect);
    assert_eq!(depth(&beyond), 64);
    assert!(show(beyond.nodes()).contains(&nested("b", 5000 - 64)));

    let unclosed = "[b]".repeat(1000) + "[i]x[/i]";
    assert_eq!(depth(&parse(&unclosed, &dialect)), 1);

    let shallow = Dialect::smf().max_depth(2).build().unwrap();
    let show = |s: &str| show(parse(s, &shallow).nodes());
    assert_eq!(show("[b][i][nobbc][u][/nobbc][/i][/b]"), r#"(b (i "[u]"))"#);
    assert_eq!(
        show("[b][i][code]x[/code][hr][/i][/b]"),
        r#"(b (i "[code]x[/code][hr]"))"#
    );
    // A container that has no room for its parts is text as a whole.
    assert_eq!(
        show("[b][list][*]x[/list][/b]"),
        r#"(b "[list][*]x[/list]")"#
    );
    assert_eq!(show("[list][*]x[/list]"), r#"(list (li "x"))"#);
    assert_eq!(show("[table]x[/table]"), r#""[table]x[/table]""#);
}

#[test]
fn deep_nesting_does_not_use_the_thread_stack() {
    let source = nested("b", 100_000) + &nested("list", 100_000) + &nested("code", 100_000);
    let run = move || parse(&source, &Dialect::default());
    let doc = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(run)
        .unwrap();
    assert_eq!(depth(&doc.join().unwrap()), 64);
}

#[test]
fn documents_are_shared_and_compared_by_tree() {
    fn shareable<T: Send + Sync>(_: &T) {}
    let dialect = Dialect::default();
    let doc = parse("[b]x[/b]", &dialect);
    shareable(&doc);
    assert_eq!(doc.source(), "[b]x[/b]");
    assert_eq!(doc.nodes().next().unwrap().range(), 0..8);
    assert_eq!(doc, parse("[B]x[/B]", &dialect));
    for other in [
        "[b]y[/b]",
        "[i]x[/i]",
        "[b]x[/b]z",
        "[quote=a]x[/quote]",
        "",
    ] {
        assert_ne!(doc, parse(other, &dialect), "{other:?}");
    }
    assert_ne!(
        parse("[quote=a]x[/quote]", &dialect),
        parse("[quote=b]x[/quote]", &dialect)
    );
}

/// Agora's rule, written the obvious way: take the first opening tag, count forward to
/// its partner inside the current span, and repeat in what is inside and after it.
fn reference(tokens: &[&str]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < tokens.len() {
        let name = tokens[i]
            .strip_prefix('[')
            .and_then(|t| t.strip_suffix(']'));
        let partner = name.filter(|n| !n.starts_with('/')).and_then(|name| {
            let mut count = 0;
            tokens[i..].iter().position(|t| {
                if *t == format!("[{name}]") {
                    count += 1;
                } else if *t == format!("[/{name}]") {
                    count -= 1;
                }
                count == 0
            })
        });
        if let (Some(name), Some(n)) = (name, partner) {
            if !text.is_empty() {
                out.push(format!("{:?}", std::mem::take(&mut text)));
            }
            let inner = reference(&tokens[i + 1..i + n]);
            let gap = if inner.is_empty() { "" } else { " " };
            out.push(format!("({name}{gap}{inner})"));
            i += n + 1;
        } else {
            text += tokens[i];
            i += 1;
        }
    }
    if !text.is_empty() {
        out.push(format!("{text:?}"));
    }
    out.join(" ")
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 10_000, ..ProptestConfig::default() })]

    #[test]
    fn pairs_tags_as_agora_does(
        tokens in prop::collection::vec(
            prop::sample::select(vec![
                "[b]", "[/b]", "[i]", "[/i]", "[u]", "[/u]", "[quote]", "[/quote]", "x", " ",
            ]),
            0..40,
        )
    ) {
        prop_assert_eq!(tree(&tokens.concat()), reference(&tokens));
    }

    #[test]
    fn steps_are_bounded_for_any_input(
        parts in prop::collection::vec(prop::sample::select(PARTS.to_vec()), 0..200)
    ) {
        let source = parts.concat();
        let steps = parse_steps(&source, &Dialect::default());
        prop_assert!(steps <= 12 * source.len() + 12, "{} steps for {} bytes", steps, source.len());
    }
}

const PARTS: &[&str] = &[
    "[",
    "]",
    "\"",
    "=",
    " ",
    "\n",
    "\\",
    "a",
    "é",
    "[/",
    "[*]",
    "[b]",
    "[/b]",
    "[b a=",
    "[list]",
    "[/list]",
    "[li]",
    "[/li]",
    "[table]",
    "[/table]",
    "[tr]",
    "[/tr]",
    "[td]",
    "[/td]",
    "[code]",
    "[/code]",
    "[code=",
    "[quote author=\"",
    "[quote=\"",
    "[quote a=\"q\" b=",
    "[/quote]",
    "[url=",
    "[/url]",
    "[nobbc]",
    "[/nobbc]",
    "[hr]",
    " c=\"",
    " d=",
];

#[test]
fn work_grows_with_the_input_and_no_faster() {
    let dialect = Dialect::default();
    type Family = (&'static str, fn(usize) -> String);
    let families: &[Family] = &[
        ("unclosed", |n| "[b]".repeat(n)),
        ("unclosed, one close", |n| "[b]".repeat(n) + "[/b]"),
        ("nested pairs", |n| "[b]".repeat(n) + &"[/b]".repeat(n)),
        ("unclosed code", |n| "[code]".repeat(n)),
        ("nested code, one close", |n| "[code]".repeat(n) + "[/code]"),
        ("url values", |n| "[url=".repeat(n)),
        ("url values before a close", |n| "[url=".repeat(n) + "[/b]"),
        ("keyed, then a quoted value", |n| {
            "[b a=x".repeat(n) + " c=\"q\"z"
        }),
        ("keyed inside a quoted value", |n| {
            format!("[b a=\"{}\"z]", "[b a=x ".repeat(n))
        }),
        ("keyed values before a close", |n| {
            "[b a=".repeat(n) + "x\"[/b]"
        }),
        ("quoted then unquoted", |n| {
            "[b a=".repeat(n) + "\"q\" c=z[/b]"
        }),
        ("quoted, odd", |n| "[quote author=\"".repeat(n | 1)),
        ("quoted, even", |n| "[quote author=\"".repeat(n & !1)),
        ("quoted, odd, bracket", |n| {
            "[quote author=\"".repeat(n | 1) + "]"
        }),
        ("quoted, even, bracket", |n| {
            "[quote author=\"".repeat(n & !1) + "]"
        }),
        ("quoted single", |n| "[quote=\"".repeat(n) + "]"),
        ("items in nested lists", |n| {
            "[list][*]".repeat(n) + &"[/list]".repeat(n)
        }),
        ("nested lists without markers", |n| {
            "[list]".repeat(n) + &"[/list]".repeat(n)
        }),
        ("items in one list", |n| {
            format!("[list]{}[/list]", "[*]".repeat(n))
        }),
        ("lines in one list", |n| {
            format!("[list]{}[/list]", "a\n".repeat(n))
        }),
        ("tables", |n| {
            "[table][tr][td]".repeat(n) + &"[/td][/tr][/table]".repeat(n)
        }),
        ("stray closes", |n| "[/b]".repeat(n)),
        ("spaces in a value", |n| {
            format!("[b a={}[/b]", " a".repeat(n))
        }),
        ("plain text", |n| "a".repeat(n)),
    ];
    for (name, make) in families {
        let steps = [2000, 4000, 8000].map(|n| parse_steps(&make(n), &dialect));
        for pair in steps.windows(2) {
            assert!(pair[1] * 10 <= pair[0] * 21, "{name}: {steps:?}");
        }
    }
}
