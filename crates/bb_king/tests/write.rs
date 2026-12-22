//! Writing BBCode: escaping, quoting, canonical form and rewriting quotes in place.

mod common;

use bb_king::{Dialect, Document, QuoteFields, TextOptions, escape, parse, quote, rewrite_quotes};
use common::source;
use proptest::prelude::*;

fn doc(source: &str) -> Document {
    parse(source, &Dialect::default())
}

fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "\u{fffd}")
}

fn by(author: &str, post_id: Option<i64>) -> QuoteFields {
    QuoteFields {
        author: Some(author.into()),
        post_id,
        ..QuoteFields::default()
    }
}

/// The text of a document that must hold no tags.
fn only_text(doc: &Document) -> String {
    let nodes: Vec<_> = doc.nodes().collect();
    assert!(nodes.len() <= 1, "{nodes:?}");
    nodes
        .first()
        .map_or(String::new(), |n| n.text().expect("a text node").to_owned())
}

#[test]
fn escaping() {
    for text in [
        "",
        "hi @bob",
        "a]b",
        "[b]x[/b]",
        "[/nobbc][b]",
        "[NoBBC]",
        "[*]",
        "[code=\"",
        "[",
    ] {
        assert_eq!(only_text(&doc(&escape(text))), text);
    }
    assert_eq!(escape("hi @bob"), "hi @bob");
    assert_eq!(doc(&escape("[x] @bob")).mentions()[0].name, "bob");
}

#[test]
fn an_escaped_quotation_mark_cannot_reach_later_text() {
    let source = format!("{}[b]x[/b]\"]", escape("[code=\""));
    assert_eq!(
        doc(&source).to_text(&TextOptions::default()),
        "[code=\"x\"]"
    );
    assert_eq!(doc(&source).tags_used().collect::<Vec<_>>(), ["b", "nobbc"]);
}

/// Checks that `bbcode` followed by `after` starts with exactly one quote.
fn check_quote(bbcode: &str, after: &str) -> Document {
    let whole = doc(&format!("{bbcode}{after}"));
    let first = whole.nodes().next().expect("a quote");
    assert_eq!(first.tag_name(), Some("quote"), "in {bbcode:?} + {after:?}");
    assert_eq!(first.range(), 0..bbcode.len(), "in {bbcode:?} + {after:?}");
    assert_eq!(doc(bbcode).nodes().count(), 1);
    whole
}

#[test]
fn quoting() {
    let none = QuoteFields::default();
    let dialect = Dialect::default();
    for (body, expected) in [
        ("[/quote] and more", "[/quote] and more"),
        ("x [url=http://e.example", "x [url=http://e.example"),
        ("[b]x[/b]", "x"),
        ("\nx\n", "x"),
        ("[quote", "[quote"),
        ("[", "["),
        ("[1] [foo]", "[1] [foo]"),
        // Each of these holds a quotation mark that text after the quote could complete.
        ("[url=\"x]y[/url]", "y"),
        ("[nobbc a=\"x]y[/nobbc]", "y"),
        ("[code=\"x]y[/code]", "y"),
        ("[quote author=\"", "[quote author=\""),
    ] {
        let bbcode = quote(body, &none, &dialect).unwrap();
        for after in ["", " after]", "\"]", "[/quote]", "[/url]\"][/quote]"] {
            check_quote(&bbcode, after);
        }
        assert_eq!(
            doc(&bbcode).to_text(&TextOptions::default()),
            expected,
            "{body:?}"
        );
    }
    assert_eq!(
        quote("[b]x[/b] [1]", &none, &dialect).unwrap(),
        "[quote][b]x[/b] [1][/quote]"
    );
    assert_eq!(
        doc(&quote("\nx\n", &none, &dialect).unwrap())
            .nodes()
            .next()
            .unwrap()
            .children()
            .next()
            .unwrap()
            .text(),
        Some("\nx\n")
    );
}

#[test]
fn quote_arguments() {
    let dialect = Dialect::default();
    for author in [
        "a]b \"c\"",
        "Bob post=5",
        "\\",
        "a\\\"",
        "[/quote]",
        " x ",
        "12",
        "[code]",
        "é",
    ] {
        let fields = QuoteFields {
            date: Some(-5),
            link: Some("msg=5".into()),
            ..by(author, None)
        };
        let quotes = check_quote(&quote("x", &fields, &dialect).unwrap(), "").quotes();
        assert_eq!(QuoteFields::from(quotes[0].clone()), fields);
    }
    let with_id = doc(&quote("x", &by("Bob", Some(12)), &dialect).unwrap()).quotes();
    assert_eq!(with_id[0].post_id, Some(12));
    let empty = quote("x", &by("", Some(-1)), &dialect).unwrap();
    assert_eq!(empty, "[quote]x[/quote]");
}

#[test]
fn rewriting() {
    let dialect = Dialect::default();
    let source = "a\r\n[QUOTE=A][quote author=Bob link=msg=5]x[/quote]\r\n[/quote] [b]\
                  [code][quote=C]y[/quote][/code]";
    let mut seen = Vec::new();
    let result = rewrite_quotes(source, &dialect, |quote| {
        seen.push((quote.author.clone().unwrap(), quote.depth));
        quote.link.as_ref().map(|_| by("Bob", Some(9001)))
    });
    assert_eq!(seen, [("A".into(), 1), ("Bob".into(), 2)]);
    let expected = source.replace(
        "[quote author=Bob link=msg=5]",
        "[quote author=\"Bob\" post=9001]",
    );
    assert_eq!(result, expected);
    let failed = bb_king::try_rewrite_quotes(source, &dialect, |_| Err("no"));
    assert_eq!(failed, Err("no"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5_000, ..ProptestConfig::default() })]

    #[test]
    fn escaped_text_is_text(source in source()) {
        prop_assert_eq!(only_text(&doc(&escape(&source))), normalized(&source));
    }

    #[test]
    fn canonical_form_round_trips(source in source()) {
        let first = doc(&source);
        let written = first.to_bbcode();
        let second = doc(&written);
        prop_assert!(first == second, "{:?} was written as {:?}", source, written);
        prop_assert_eq!(second.to_bbcode(), written);
    }

    #[test]
    fn a_quote_is_one_quote(
        body in source(),
        after in source(),
        author in prop::option::of(source()),
        post_id in prop::option::of(0..i64::MAX),
        date in prop::option::of(any::<i64>()),
    ) {
        let fields = QuoteFields { author, post_id, date, link: None };
        let whole = check_quote(&quote(&body, &fields, &Dialect::default()).unwrap(), &after);
        let expected = QuoteFields {
            author: fields.author.filter(|a| !a.is_empty()).map(|a| normalized(&a)),
            ..fields
        };
        prop_assert_eq!(QuoteFields::from(whole.quotes()[0].clone()), expected);
    }

    #[test]
    fn quoting_keeps_the_body(body in source()) {
        // One level of nesting is used up, so compare where that cannot matter.
        let deep = Dialect::smf().max_depth(256).build().unwrap();
        let quoted = parse(&quote(&body, &QuoteFields::default(), &deep).unwrap(), &deep);
        let quote = quoted.nodes().next().unwrap();
        prop_assert!(quote.children().eq(parse(&body, &deep).nodes()), "{:?}", body);
    }

    #[test]
    fn rewriting_nothing_changes_nothing(source in source()) {
        let same = rewrite_quotes(&source, &Dialect::default(), |_| None);
        prop_assert_eq!(same, source);
    }

    #[test]
    fn rewriting_changes_only_opening_tags(source in source(), author in "[]\\[\"/a-c ]{0,8}") {
        // Either all quotes get what was asked, or nothing changes.
        let result = rewrite_quotes(&source, &Dialect::default(), |q| {
            Some(QuoteFields { author: Some(author.clone()), ..q.clone().into() })
        });
        let (before, after) = (doc(&source).quotes(), doc(&result).quotes());
        prop_assert_eq!(before.len(), after.len());
        if result != source {
            let author = Some(author).filter(|a| !a.is_empty());
            for (before, after) in before.iter().zip(&after) {
                prop_assert_eq!(&after.author, &author);
                prop_assert_eq!(
                    (after.post_id, &after.link, after.date, after.depth),
                    (before.post_id, &before.link, before.date, before.depth)
                );
            }
        }
    }
}

#[test]
fn a_rewrite_that_would_change_other_markup_is_not_made() {
    let fields = |author: &str, post_id| Some(by(author, post_id));
    for (source, new) in [
        ("[code][quote=[code]x[/quote][/code]", fields("[code", None)),
        (
            "[url=\"x] [quote author=\"A\"]q[/quote] \"]",
            Some(QuoteFields::default()),
        ),
        ("[code] [quote=Bob]x[/quote]", fields("[/code]", None)),
        ("[url=\"x] [quote=Bob]x[/quote]", fields("] evil", None)),
    ] {
        let result = rewrite_quotes(source, &Dialect::default(), |_| new.clone());
        assert_eq!(result, source);
    }
}

#[test]
fn a_quote_keeps_every_kind_of_line_ending_at_its_edges() {
    for body in ["x\r", "x\n", "x\r\n", "\rx", "\nx", "\r\nx", "\r", "\n\r"] {
        let quoted = quote(body, &QuoteFields::default(), &Dialect::default()).unwrap();
        let document = doc(&quoted);
        let inside = document.nodes().next().unwrap().children().next().unwrap();
        assert_eq!(inside.text(), Some(&*normalized(body)), "{body:?}");
    }
}

#[test]
fn quoting_needs_the_built_in_tag() {
    for dialect in [Dialect::smf().without("quote"), Dialect::empty()] {
        let dialect = dialect.build().unwrap();
        assert!(quote("x", &QuoteFields::default(), &dialect).is_err());
    }
}
