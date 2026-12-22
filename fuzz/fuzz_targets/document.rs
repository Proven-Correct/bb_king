//! Runs everything the library does on arbitrary text. Looks for panics, for work that
//! is not linear, and for broken promises about written BBCode.
#![no_main]

use std::sync::LazyLock;

use bb_king::testing::parse_steps;
use bb_king::{Dialect, HtmlOptions, QuoteFields, TextOptions, escape, parse, quote, rewrite_quotes};
use libfuzzer_sys::fuzz_target;

static DIALECT: LazyLock<Dialect> = LazyLock::new(Dialect::default);

fuzz_target!(|source: &str| {
    let doc = parse(source, &DIALECT);
    assert!(parse_steps(source, &DIALECT) <= 12 * source.len() + 12);

    let links = [("a".to_owned(), "/a".to_owned())].into();
    doc.to_html(&HtmlOptions { mention_links: links }).expect("there are no callbacks");
    let _ = doc.to_text(&TextOptions::default());
    let _ = doc.mentions();
    let _ = doc.quotes();

    assert!(parse(&doc.to_bbcode(), &DIALECT) == doc);
    assert_eq!(rewrite_quotes(source, &DIALECT, |_| None), source);
    let same = rewrite_quotes(source, &DIALECT, |quote| Some(quote.clone().into()));
    assert_eq!(parse(&same, &DIALECT).quotes(), doc.quotes());
    assert!(parse(&escape(source), &DIALECT).nodes().all(|node| node.text().is_some()));
    let quoted = quote(source, &QuoteFields::default(), &DIALECT).expect("the tag exists");
    assert_eq!(parse(&quoted, &DIALECT).nodes().count(), 1);
    let first = parse(&(quoted.clone() + source), &DIALECT);
    let first = first.nodes().next().expect("a quote");
    assert_eq!((first.tag_name(), first.range()), (Some("quote"), 0..quoted.len()));
});
