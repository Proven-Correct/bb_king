//! Properties of the HTML output that must hold for every source, and rendering options.

mod common;

use bb_king::{Dialect, HtmlOptions, parse};
use common::{check_html, source};
use proptest::prelude::*;

fn links() -> HtmlOptions {
    HtmlOptions {
        mention_links: [("bob".to_owned(), "/u/bob/?a=1&b".to_owned())].into(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 10_000, ..ProptestConfig::default() })]

    #[test]
    fn output_is_well_formed_and_in_the_vocabulary(source in source()) {
        let dialect = Dialect::default();
        let html = parse(&source, &dialect).to_html(&links()).unwrap();
        if let Err(why) = check_html(&html, dialect.output_vocabulary()) {
            prop_assert!(false, "{}", why);
        }
        prop_assert_eq!(parse(&source, &dialect).to_html(&links()).unwrap(), html);
    }
}

#[test]
fn the_checker_notices_broken_output() {
    let dialect = Dialect::default();
    for bad in [
        "<b>x</b>",
        "<strong>x",
        "<a href=\"/a\">x<a href=\"/b\">y</a></a>",
        "<a href=\"javascript:x\">x</a>",
        "<a id=\"top\"></a>",
        "<div class=\"page-header\">x</div>",
        "<span style=\"color: red; top: 0\">x</span>",
        "<pre>\nx</pre>",
        "a < b",
        "<!-- x -->",
    ] {
        assert!(
            check_html(bad, dialect.output_vocabulary()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn vocabulary_of_the_built_in_dialect() {
    let dialect = Dialect::smf().class_prefix("x-").build().unwrap();
    let vocabulary = dialect.output_vocabulary();
    let quote: Vec<&str> = vocabulary.elements["blockquote"]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(quote, ["class", "data-author", "data-post-id"]);
    assert!(!vocabulary.elements.contains_key("tbody"));
    assert!(vocabulary.class_patterns.contains("language-*"));
    assert!(vocabulary.classes.contains("x-quote"));
    let html = parse("[quote]a[/quote]", &dialect)
        .to_html(&HtmlOptions::default())
        .unwrap();
    assert_eq!(html, "<blockquote class=\"x-quote\">a</blockquote>");
}

#[test]
fn settings_change_the_output() {
    let dialect = Dialect::smf()
        .link_rel("")
        .image_loading(None)
        .max_image_size(50)
        .url_schemes(["https", "ftp"])
        .spoiler_title("Hidden <1>")
        .anchor_prefix("p-")
        .mention_pattern("[a-z.]+")
        .build()
        .unwrap();
    let html = |s: &str| {
        let html = parse(s, &dialect)
            .to_html(&HtmlOptions {
                mention_links: [("a.b".to_owned(), "/ab".to_owned())].into(),
            })
            .unwrap();
        check_html(&html, dialect.output_vocabulary()).unwrap();
        html
    };
    assert_eq!(
        html("[url=ftp://e.example/]x[/url]"),
        "<a href=\"ftp://e.example/\">x</a>"
    );
    assert_eq!(html("[url=http://e.example/]x[/url]"), "x");
    // `mailto` is a scheme like any other: without it there are no email links.
    assert_eq!(html("[email]a@b[/email]"), "a@b");
    assert_eq!(
        html("[img width=90]/a[/img]"),
        "<img src=\"/a\" alt=\"\" width=\"50\">"
    );
    assert!(html("[spoiler]x[/spoiler]").contains("<summary>Hidden &lt;1&gt;</summary>"));
    assert_eq!(html("[anchor]a[/anchor]"), "<a id=\"p-a\"></a>");
    assert_eq!(
        html("@a.b"),
        "<a href=\"/ab\" class=\"bb-mention\">@a.b</a>"
    );
}

#[test]
fn a_document_renders_the_same_from_many_threads() {
    let doc = parse("[quote=A][b]x[/b]\n@bob[/quote]", &Dialect::default());
    let expected = doc.to_html(&links()).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| assert_eq!(doc.to_html(&links()).unwrap(), expected));
        }
    });
}

#[test]
fn nested_links_without_a_target_read_their_text_once() {
    // Only the outermost is tried, so 60 levels cost what one does.
    let source = "[url]".repeat(60) + "x:" + &"a".repeat(100) + &"[/url]".repeat(60);
    let html = parse(&source, &Dialect::default())
        .to_html(&HtmlOptions::default())
        .unwrap();
    assert_eq!(html, "x:".to_owned() + &"a".repeat(100));
    let html = |source: &str| {
        parse(source, &Dialect::default())
            .to_html(&HtmlOptions::default())
            .unwrap()
    };
    assert_eq!(html("[url]x:[url]/a[/url][/url]"), "x:/a");
    assert!(html("[url]x:[url=/a]b[/url][/url]").contains("href=\"/a\""));
}

#[test]
fn empty_required_text_counts_as_missing() {
    let html = |source: &str| {
        parse(source, &Dialect::default())
            .to_html(&HtmlOptions::default())
            .unwrap()
    };
    assert_eq!(html("[me=]x[/me]"), "[me=]x[/me]");
    assert_eq!(html("[me=\"\"]x[/me]"), "[me=&quot;&quot;]x[/me]");
    assert_eq!(html("[abbr=]x[/abbr]"), "x");
}

#[test]
fn undeclared_keys_may_hold_digits() {
    let html = parse("[img width=100 key2=1]/a.png[/img]", &Dialect::default())
        .to_html(&HtmlOptions::default())
        .unwrap();
    assert!(html.contains("width=\"100\""));
}
