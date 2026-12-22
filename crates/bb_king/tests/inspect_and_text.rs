//! What documents report (mentions, quotes, tags) and their plain text.

mod common;

use bb_king::{Dialect, Document, TextOptions, parse};
use common::source;
use proptest::prelude::*;

fn doc(source: &str) -> Document {
    parse(source, &Dialect::default())
}

fn names(source: &str) -> Vec<String> {
    doc(source).mentions().into_iter().map(|m| m.name).collect()
}

fn text(source: &str) -> String {
    doc(source).to_text(&TextOptions::default())
}

#[test]
fn mention_rule() {
    let none: [&str; 0] = [];
    assert_eq!(names("mail@host &@bob _@bob é@bob @ @- @é"), none);
    assert_eq!(names("@bob- hi"), ["bob"]);
    assert_eq!(names(&format!("@{}", "a".repeat(31))), none);
    assert_eq!(names(&format!("@{}", "a".repeat(30))).len(), 1);
    assert_eq!(names("@al[b]ice[/b]"), ["al"]);
    assert_eq!(names("@Alice @alice @Alice"), ["Alice", "alice"]);
    assert_eq!(names("[img]@bob[/img][anchor]@bob[/anchor]"), none);
    assert_eq!(names("(@a),@b"), ["a", "b"]);
}

#[test]
fn members_are_separate_entries() {
    let mentions =
        doc("@bob [member]bob[/member] [member=7] b\nob [/member] [member=8]bob[/member]")
            .mentions();
    let summary: Vec<_> = mentions
        .iter()
        .map(|m| (m.name.as_str(), m.explicit, m.member_id))
        .collect();
    assert_eq!(summary, [("bob", false, None), ("bob", true, Some(7))]);
    assert_eq!(doc("[member=x]Al B[/member]").mentions()[0].member_id, None);
    assert_eq!(
        doc("[member=7]Bob Smith[/member]").mentions()[0].name,
        "Bob Smith"
    );
}

#[test]
fn mention_places() {
    let one = |source: &str| {
        let mentions = doc(source).mentions();
        assert_eq!(mentions.len(), 1, "{source}");
        let m = &mentions[0];
        [m.in_code, m.in_link, m.in_quote].map(|i| (i.any, i.all))
    };
    let (no, some, all) = ((false, false), (true, false), (true, true));
    assert_eq!(one("@bob"), [no, no, no]);
    assert_eq!(one("[code]@bob[/code] @bob"), [some, no, no]);
    assert_eq!(one("[url=/x]@bob[/url]"), [no, all, no]);
    assert_eq!(one("[email=a@b]@bob[/email]"), [no, all, no]);
    assert_eq!(one("[quote][tt]@bob[/tt][/quote]"), [all, no, all]);
}

#[test]
fn quotes() {
    let quotes = doc("[quote author=Bob link=msg=5 date=1700000000]x[/quote]").quotes();
    let q = &quotes[0];
    assert_eq!((q.author.as_deref(), q.post_id), (Some("Bob"), None));
    assert_eq!(
        (q.link.as_deref(), q.date, q.depth),
        (Some("msg=5"), Some(1_700_000_000), 1)
    );

    let nested = doc("[quote=A][b][quote=B date=x]y[/quote][/b][/quote][quote]z[/quote]").quotes();
    let depths: Vec<_> = nested
        .iter()
        .map(|q| (q.author.as_deref(), q.depth))
        .collect();
    assert_eq!(depths, [(Some("A"), 1), (Some("B date=x"), 2), (None, 1)]);

    let huge = doc(&format!("[quote=Bob post={}]x[/quote]", "9".repeat(30))).quotes();
    assert_eq!(
        (huge[0].author.as_deref(), huge[0].post_id),
        (Some("Bob"), None)
    );
    assert_eq!(doc("[quote date=soon]x[/quote]").quotes()[0].date, None);
    assert!(doc("[code][quote=A]x[/quote][/code]").quotes().is_empty());
}

#[test]
fn tags_used_and_balance() {
    let used = |source: &str| {
        doc(source)
            .tags_used()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    assert_eq!(used("[b]x[/b][i]y"), ["b"]);
    assert_eq!(
        used("[list][*]a[/list][nobbc][b][/nobbc]"),
        ["*", "list", "nobbc"]
    );
    assert_eq!(used("[table]x[/table]"), ["table"]);
    assert_eq!(used("[LI]x[/LI]"), [""; 0]);
    for (source, unbalanced) in [
        ("x[/quote]", true),
        ("[b]x", true),
        ("[td]x[/td]", true),
        ("[me]x[/me]", true),
        ("[*]", true),
        ("[code]", true),
        ("[foo]x", false),
        ("[code][b][/code]", false),
        ("[b]x[/b] [1]", false),
    ] {
        assert_eq!(doc(source).has_unbalanced(), unbalanced, "{source}");
    }
    let deep = "[b]".repeat(65) + &"[/b]".repeat(65);
    assert!(doc(&deep).has_unbalanced());
}

#[test]
fn plain_text() {
    for (source, expected) in [
        (
            "[b]bold[/b] and [url=http://e.example]a link[/url]",
            "bold and a link",
        ),
        ("1 < 2 & [foo]", "1 < 2 & [foo]"),
        ("a[quote]b[/quote]c", "a\nb\nc"),
        ("a\n[quote]b[/quote]\nc", "a\nb\nc"),
        ("a\n\n\nb", "a\n\n\nb"),
        ("[list][*]one[*]two[/list]", "one\ntwo"),
        ("a[hr]b[br]c", "a\nb\nc"),
        (
            "[table][tr][td]a[/td][td]b[/td][/tr][tr][td][/td][td]c[/td][/tr][/table]",
            "a\tb\n\tc",
        ),
        (
            "[table][tr][td][quote]a[/quote][/td][td]b[/td][/tr][/table]",
            "a\tb",
        ),
        ("[quote=Bob]hi[/quote]", "Bob:\nhi"),
        ("[spoiler=T]x[/spoiler]y", "T\nx\ny"),
        ("[spoiler]x[/spoiler]", "Spoiler\nx"),
        ("@bob [member]Al B[/member]", "@bob @Al B"),
        ("[me=Bob]waves[/me]", "* Bob waves"),
        ("[email=a@b][/email] [email]c@d[/email]", "a@b c@d"),
        ("a [img]/x.png[/img][anchor]q[/anchor]b", "a b"),
        ("[code]\n  x\n[/code]", "  x"),
        ("\n \n  a\n \n", "  a"),
        ("[color=;]x[/color]", "x"),
        ("", ""),
        (" \n ", ""),
    ] {
        assert_eq!(text(source), expected, "for {source:?}");
    }
}

#[test]
fn plain_text_options() {
    let with = |source: &str, options: TextOptions| doc(source).to_text(&options);
    let no_spoilers = || TextOptions {
        spoilers: false,
        ..TextOptions::default()
    };
    assert_eq!(
        with("intro [spoiler=T]secret[/spoiler] end", no_spoilers()),
        "intro \n end"
    );
    assert_eq!(
        with("[quote]a[spoiler]b[/spoiler][/quote]", no_spoilers()),
        "a"
    );
    let no_quotes = TextOptions {
        quotes: false,
        ..TextOptions::default()
    };
    assert_eq!(with("a[quote=Bob]b[/quote]c", no_quotes), "a\nc");
    let image = TextOptions {
        image_placeholder: "[image]".into(),
        ..TextOptions::default()
    };
    assert_eq!(with("a [img]/x.png[/img] b", image), "a [image] b");
    let max = |n| TextOptions {
        max_length: Some(n),
        ..TextOptions::default()
    };
    assert_eq!(with(&"😀".repeat(10), max(3)), "😀😀😀");
    assert_eq!(with("abc", max(0)), "");
    assert_eq!(with("abc", max(3)), "abc");
}

proptest! {
    #[test]
    fn a_limited_text_is_a_prefix(source in source(), max in 0_usize..60) {
        let doc = doc(&source);
        let full = doc.to_text(&TextOptions::default());
        let cut = doc.to_text(&TextOptions { max_length: Some(max), ..TextOptions::default() });
        prop_assert!(full.starts_with(&cut));
        prop_assert_eq!(cut.chars().count(), max.min(full.chars().count()));
    }

    #[test]
    fn plain_strings_and_documents_agree_on_mentions(
        source in "([@a-z_&é \n-]|@bob){0,30}"
    ) {
        let mut seen = Vec::new();
        for found in Dialect::default().find_mentions(&source) {
            prop_assert_eq!(&source[found.range.clone()], format!("@{}", found.name));
            if !seen.contains(&found.name) {
                seen.push(found.name);
            }
        }
        prop_assert_eq!(names(&source), seen);
    }
}

#[test]
fn a_mention_is_in_a_link_exactly_when_the_renderer_leaves_it_unlinked() {
    let options = bb_king::HtmlOptions {
        mention_links: [("bob".to_owned(), "/u/bob".to_owned())].into(),
    };
    for (source, in_link) in [
        ("[url=/a]@bob[/url]", true),
        ("[url]@bob[/url]", true),
        ("[url=javascript:x]@bob[/url]", false),
        ("[url]x:@bob[/url]", false),
        ("[url]x:[url]@bob[/url][/url]", false),
        ("[url]x:[url=/a]@bob[/url][/url]", true),
        ("[url=/a][url=x:]@bob[/url][/url]", true),
    ] {
        let doc = parse(source, &Dialect::default());
        assert_eq!(doc.mentions()[0].in_link.all, in_link, "{source}");
        let html = doc.to_html(&options).unwrap();
        assert_eq!(html.contains("bb-mention"), !in_link, "{source}");
    }
}

#[test]
fn a_tab_separates_cells_whatever_they_hold() {
    for (cell, expected) in [
        ("[quote]b[/quote]", "a\tb"),
        ("[table][tr][td][/td][/tr][/table]b", "a\tb"),
        ("[list][*]b[*]c[/list]", "a\tb\nc"),
    ] {
        let source = format!("[table][tr][td]a[/td][td]{cell}[/td][/tr][/table]");
        let text = parse(&source, &Dialect::default()).to_text(&TextOptions::default());
        assert_eq!(text, expected, "{source}");
    }
}

#[test]
fn an_address_that_is_refused_is_not_a_link() {
    let web_only = Dialect::smf().url_schemes(["https"]).build().unwrap();
    for (source, dialect, in_link) in [
        ("[email=a@b.example]@bob[/email]", Dialect::default(), true),
        ("[email= ]@bob[/email]", Dialect::default(), false),
        ("[email=a@b.example]@bob[/email]", web_only, false),
    ] {
        let doc = parse(source, &dialect);
        assert_eq!(doc.mentions()[0].in_link.any, in_link, "{source}");
        let html = doc.to_html(&bb_king::HtmlOptions::default()).unwrap();
        assert_eq!(html.contains("<a"), in_link, "{source}");
    }
}

#[test]
fn text_from_the_host_is_cleaned() {
    let dialect = Dialect::smf().spoiler_title("a\0b").build().unwrap();
    let text = parse("[spoiler]x[/spoiler]", &dialect).to_text(&TextOptions::default());
    assert_eq!(text, format!("a{}b\nx", char::REPLACEMENT_CHARACTER));
}
