//! Registered tags, callbacks and the dialect description.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bb_king::{
    ArgType, AttrValue, CallbackVocabulary, Child, Dialect, Element, HtmlOptions, OnInvalid,
    RenderError, Rendered, RenderedChild, TagDef, TextOptions, parse,
};
use common::check_html;
use proptest::prelude::*;
use serde_json::Value;

type Args = BTreeMap<String, String>;

fn html(source: &str, dialect: &Dialect) -> String {
    let options = HtmlOptions {
        mention_links: [("bob".to_owned(), "/u/bob".to_owned())].into(),
    };
    let html = parse(source, dialect).to_html(&options).unwrap();
    check_html(&html, dialect.output_vocabulary()).unwrap();
    html
}

fn with(tag: TagDef) -> Dialect {
    Dialect::smf().tag(tag).build().unwrap()
}

fn nsfw() -> TagDef {
    TagDef::paired("nsfw").block().spoiler().output(
        Element::new("details")
            .class("spoiler")
            .child(Child::Element(
                Element::new("summary").text("Not safe for work"),
            ))
            .child(Child::Element(
                Element::new("div").class("spoiler-content").content(),
            )),
    )
}

#[test]
fn a_spoiler_like_tag_needs_no_callback() {
    let dialect = with(nsfw());
    let spoiler = html(
        "[spoiler=Not safe for work]\n[b]x[/b]\n[/spoiler]",
        &dialect,
    );
    assert_eq!(html("[nsfw]\n[b]x[/b]\n[/nsfw]", &dialect), spoiler);
    let doc = parse("a[nsfw]x[/nsfw]b", &dialect);
    assert_eq!(
        doc.to_text(&TextOptions::default()),
        "a\nNot safe for work\nx\nb"
    );
    let options = TextOptions {
        spoilers: false,
        ..TextOptions::default()
    };
    assert_eq!(doc.to_text(&options), "a\nb");
}

#[test]
fn declared_arguments_are_validated() {
    let see = TagDef::paired("see")
        .arg("to", ArgType::Url)
        .arg("n", ArgType::Integer { min: 1, max: 10 })
        .value_arg("to")
        .output(
            Element::new("a")
                .attr("href", AttrValue::Arg("to".into()))
                .attr("data-n", AttrValue::Arg("n".into()))
                .attr("title", AttrValue::Fixed("see".into()))
                .content()
                .child(Child::Arg {
                    name: "n".into(),
                    default: "?".into(),
                }),
        );
    let dialect = with(see.clone());
    assert_eq!(
        html("[see=/a]x[/see]", &dialect),
        "<a href=\"/a\" title=\"see\">x?</a>"
    );
    assert_eq!(
        html("[see to=/a n=07]x[/see]", &dialect),
        "<a href=\"/a\" data-n=\"7\" title=\"see\">x07</a>"
    );
    assert_eq!(html("[see=javascript:x]x[/see]", &dialect), "x");
    assert_eq!(html("[see to=/a n=11]x[/see]", &dialect), "x");
    // Links do not nest, whichever tag they come from.
    assert_eq!(
        html("[url=/b][see=/a]x[/see][/url]", &dialect)
            .matches("<a ")
            .count(),
        1
    );
    assert_eq!(
        html("[see=/a][url=/b]x[/url]@bob[/see]", &dialect)
            .matches("<a ")
            .count(),
        1
    );
    assert!(
        parse("[see=/a]@bob[/see]", &dialect).mentions()[0]
            .in_link
            .all
    );

    let literal = with(see.on_invalid(OnInvalid::Literal));
    assert_eq!(
        html("[see to=/a n=11]x[/see]", &literal),
        "[see to=/a n=11]x[/see]"
    );
}

#[test]
fn singletons_and_identifiers() {
    let mark = TagDef::singleton("mark")
        .arg("id", ArgType::Identifier)
        .value_arg("id")
        .output(
            Element::new("span")
                .attr("data-id", AttrValue::Arg("id".into()))
                .text("*")
                .child(Child::Element(Element::new("br"))),
        );
    let dialect = with(mark);
    assert_eq!(
        html("a[mark=x-1]b", &dialect),
        "a<span data-id=\"x-1\">*<br></span>b"
    );
    assert_eq!(html("a[mark=x y]b", &dialect), "ab");
    let doc = parse("a[mark]b", &dialect);
    assert_eq!(doc.to_text(&TextOptions::default()), "a*\nb");
    assert_eq!(parse(&doc.to_bbcode(), &dialect), doc);
}

fn failing(rendered: Rendered) -> String {
    let vocabulary = CallbackVocabulary::new()
        .element("div", ["class", "title"])
        .element("hr", [""; 0])
        .class("box");
    let tag = TagDef::paired("cb").callback(vocabulary, move |_: &Args| Ok(rendered.clone()));
    match parse("a[cb]x[/cb]", &with(tag)).to_html(&HtmlOptions::default()) {
        Err(RenderError::Undeclared(why)) => why.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn callbacks_stay_within_what_they_declared() {
    let div = || Rendered::new("div");
    for (rendered, expected) in [
        (Rendered::new("span"), "undeclared <span>"),
        (div().attr("id", "x"), "undeclared attribute \"id\""),
        (div().attr("class", "page"), "undeclared class \"page\""),
        (div().attr("title", "a").attr("title", "b"), "twice"),
        (div().content().content(), "more than once"),
        (
            div().child(RenderedChild::Element(Rendered::new("hr").text("x"))),
            "content in <hr>",
        ),
        (
            div().child(RenderedChild::Element(Rendered::new("b"))),
            "undeclared <b>",
        ),
    ] {
        let why = failing(rendered);
        assert!(why.contains(expected), "{why}");
    }
}

#[test]
fn callback_vocabularies_are_checked_when_the_dialect_is_built() {
    let build = |vocabulary| {
        let tag = TagDef::paired("cb").callback(vocabulary, |_: &Args| Ok(Rendered::new("div")));
        Dialect::smf().tag(tag).build()
    };
    let new = CallbackVocabulary::new;
    assert!(build(new().element("div", ["onclick"])).is_err());
    assert!(build(new().element("div", ["style"])).is_err());
    assert!(build(new().element("script", [""; 0])).is_err());
    assert!(build(new().class("a b")).is_err());
    let built = build(new().element("div", ["title"]).class("box")).unwrap();
    assert!(built.output_vocabulary().elements["div"].contains("title"));
    assert!(built.output_vocabulary().classes.contains("box"));
}

#[test]
fn callback_output_is_escaped_and_cleaned() {
    let vocabulary = CallbackVocabulary::new()
        .element("a", ["href", "title"])
        .element("hr", [""; 0])
        .element("div", ["class"])
        .class("box");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let tag = TagDef::paired("cb")
        .arg("to", ArgType::Text)
        .arg("n", ArgType::Integer { min: 0, max: 9 })
        .callback(vocabulary, move |args: &Args| {
            counter.fetch_add(1, Ordering::Relaxed);
            let link = Rendered::new("a")
                .attr("href", &args["to"])
                .attr("title", "\"<\n>")
                .content();
            Ok(Rendered::new("div")
                .attr("class", "box")
                .text("<b>\n")
                .child(RenderedChild::Element(Rendered::new("hr")))
                .child(RenderedChild::Element(link)))
        });
    let dialect = with(tag);
    assert_eq!(
        html("[cb to=/x][url=/y]z[/url][/cb]", &dialect),
        "<div class=\"box\">&lt;b&gt;<br>\n<hr><a href=\"/x\" title=\"&quot;&lt;&gt;\">z</a></div>"
    );
    assert!(!html("[cb to=javascript:x]z[/cb]", &dialect).contains("href"));
    assert_eq!(
        html("[url=/y][cb to=/x]z[/cb][/url]", &dialect)
            .matches("<a ")
            .count(),
        1
    );
    let before = calls.load(Ordering::Relaxed);
    assert_eq!(html("[cb to=/x n=10]z[/cb]", &dialect), "z");
    assert_eq!(
        calls.load(Ordering::Relaxed),
        before,
        "not called with invalid arguments"
    );
    let doc = parse("[cb to=/x]@bob[/cb]", &dialect);
    assert_eq!(doc.to_text(&TextOptions::default()), "@bob");
    assert!(doc.mentions()[0].in_link.all);
}

#[test]
fn a_failing_callback_stops_the_rendering() {
    let tag = TagDef::paired("cb").callback(CallbackVocabulary::new(), |_: &Args| {
        Err("out of order".into())
    });
    let error = parse("a[cb]x[/cb]", &with(tag))
        .to_html(&HtmlOptions::default())
        .unwrap_err();
    assert!(matches!(error, RenderError::Callback(_)));
    assert_eq!(error.to_string(), "out of order");
    assert!(std::error::Error::source(&error).is_some());
}

/// A value each kind of argument accepts.
fn sample(arg: &Value) -> Vec<String> {
    match arg["type"].as_str().unwrap() {
        "integer" => vec![arg["min"].to_string()],
        "one_of" => arg["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().into())
            .collect(),
        "color" => vec!["red".into(), "#abc".into()],
        "size" => vec!["3".into(), "12px".into()],
        "font" => vec!["Arial".into()],
        "url" => vec!["http://e.example/".into()],
        "text" | "identifier" => vec!["Bob".into()],
        other => panic!("unknown type {other}"),
    }
}

/// Applies every form of every tag and returns the ones that do not work.
fn broken_forms(dialect: &Dialect) -> Vec<String> {
    let description: Value = serde_json::from_str(&dialect.describe()).unwrap();
    let mut broken = Vec::new();
    for tag in description["tags"].as_array().unwrap() {
        let name = tag["name"].as_str().unwrap();
        assert!(
            !tag["forms"].as_array().unwrap().is_empty(),
            "{name} has no form"
        );
        for form in tag["forms"].as_array().unwrap() {
            let args = form["args"].as_array().unwrap();
            let samples: Vec<_> = args.iter().map(sample).collect();
            for round in 0..samples.iter().map(Vec::len).max().unwrap_or(1) {
                let mut before = form["before"].as_str().unwrap().to_owned();
                for (arg, values) in args.iter().zip(&samples) {
                    let place = format!("{{{}}}", arg["name"].as_str().unwrap());
                    before = before.replace(&place, &values[round % values.len()]);
                }
                let mut source = format!("{before}x{}", form["after"].as_str().unwrap());
                let mut parents = tag["inside"].as_array().unwrap().clone();
                while let Some(parent) = parents.first().map(|p| p.as_str().unwrap().to_owned()) {
                    source = format!("[{parent}]{source}[/{parent}]");
                    let tags = description["tags"].as_array().unwrap();
                    let parent = tags.iter().find(|t| t["name"] == parent.as_str()).unwrap();
                    parents = parent["inside"].as_array().unwrap().clone();
                }
                let doc = parse(&source, dialect);
                let html = doc.to_html(&HtmlOptions::default()).unwrap();
                let plain = html == "x" && name != "nobbc";
                if doc.has_unbalanced() || !doc.tags_used().any(|t| t == name) || plain {
                    broken.push(source);
                }
            }
        }
    }
    broken
}

#[test]
fn every_described_form_works() {
    assert_eq!(broken_forms(&Dialect::default()), [""; 0]);
    let extended = with(nsfw())
        .extend()
        .tag(TagDef::singleton("dot").output(Element::new("hr")))
        .tag(
            TagDef::paired("box")
                .required_arg("color", ArgType::Color)
                .arg("note", ArgType::Text)
                .value_arg("color")
                .output(Element::new("div").style("color", "color").content()),
        )
        .build()
        .unwrap();
    assert_eq!(broken_forms(&extended), [""; 0]);
}

#[test]
fn a_form_that_does_not_work_is_noticed() {
    let kinds = ArgType::OneOf(vec!["decimal".into()]);
    let bad = TagDef::paired("numbers")
        .required_arg("type", kinds)
        .form("ordered", "[numbers type=bogus]", "[/numbers]")
        .output(Element::new("div").content());
    assert!(Dialect::smf().tag(bad).build().is_err());
    let undeclared = TagDef::paired("n").form("a", "[n={x}]", "[/n]");
    let undeclared = undeclared.output(Element::new("div").content());
    assert!(Dialect::smf().tag(undeclared).build().is_err());
}

#[test]
fn description_of_the_built_in_dialect() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/describe.json");
    let current: Value = serde_json::from_str(&Dialect::default().describe()).unwrap();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(path, serde_json::to_string_pretty(&current).unwrap() + "\n").unwrap();
    }
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        current, expected,
        "form identifiers are part of the interface"
    );
    let tags = current["tags"].as_array().unwrap();
    let forms = |name: &str| {
        let tag = tags.iter().find(|t| t["name"] == name).unwrap();
        tag["forms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(forms("list"), ["plain", "ordered"]);
    assert_eq!(forms("url"), ["plain", "labelled"]);
}

/// An output of one to three nested elements, chosen from those hosts may use.
fn output() -> impl Strategy<Value = Element> {
    let names = [
        "a",
        "b",
        "blockquote",
        "cite",
        "code",
        "div",
        "details",
        "em",
        "kbd",
        "section",
        "small",
        "span",
        "strong",
        "u",
    ];
    let attr = prop_oneof![
        Just(("title".to_owned(), AttrValue::Arg("t".into()))),
        Just(("title".to_owned(), AttrValue::Fixed("a\"<&'".into()))),
        Just(("class".to_owned(), AttrValue::Class("k".into()))),
        Just(("href".to_owned(), AttrValue::Arg("u".into()))),
        Just(("data-n".to_owned(), AttrValue::Arg("n".into()))),
        Just((
            "style".to_owned(),
            AttrValue::Style {
                property: "color".into(),
                arg: "c".into()
            }
        )),
    ];
    let level = (
        prop::sample::select(names.to_vec()),
        prop::option::of(attr),
        any::<bool>(),
    );
    prop::collection::vec(level, 1..4).prop_map(|levels| {
        let mut inner: Option<Element> = None;
        for (name, attr, text) in levels {
            let mut element = Element::new(name);
            if let Some((attr, value)) = attr {
                element = element.attr(attr, value);
            }
            if text {
                element = element
                    .text("<t>\n")
                    .child(Child::Element(Element::new("hr")));
            }
            element = match inner.take() {
                Some(inner) => element.child(Child::Element(inner)),
                None => element.content(),
            };
            inner = Some(element);
        }
        inner.unwrap()
    })
}

fn definition(name: &'static str) -> impl Strategy<Value = TagDef> {
    (output(), any::<(bool, bool, bool, bool)>()).prop_map(
        move |(output, (block, verbatim, code, literal))| {
            let mut tag = TagDef::paired(name)
                .arg("t", ArgType::Text)
                .arg("u", ArgType::Url)
                .arg("n", ArgType::Integer { min: 0, max: 99 })
                .arg("c", ArgType::Color)
                .value_arg("t")
                .output(output);
            if block {
                tag = tag.block();
            }
            if verbatim {
                tag = tag.verbatim();
            }
            if code {
                tag = tag.code();
            }
            if literal {
                tag = tag.on_invalid(OnInvalid::Literal);
            }
            tag
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5_000, ..ProptestConfig::default() })]

    #[test]
    fn generated_dialects_keep_every_promise(
        first in definition("x"),
        second in definition("y"),
        parts in prop::collection::vec(
            prop::sample::select(vec![
                "[x]", "[/x]", "[y]", "[/y]", "[x=\"<'\"]", "[y u=/p n=5]", "[x c=red u=//e]", "[url=/a]",
                "[/url]", "[y t=\"a\nb\" c=#fff]", "[quote]", "[/quote]", "[list][*]", "[/list]", "@bob",
                "<", "\n", "[pre]", "[/pre]", "[code]", "[/code]", "z",
            ]),
            0..30,
        ),
    ) {
        let dialect = Dialect::smf().tag(first).tag(second).build().unwrap();
        let source = parts.concat();
        let doc = parse(&source, &dialect);
        html(&source, &dialect);
        prop_assert!(parse(&doc.to_bbcode(), &dialect) == doc);
    }
}

fn block(name: &str) -> TagDef {
    TagDef::paired(name).output(Element::new("div").content())
}

#[test]
fn tables_and_lists_hold_only_what_parsers_leave_there() {
    let smf = Dialect::smf;
    for builder in [
        smf().tag(block("cell").only_inside(["tr"])),
        smf().tag(block("caption").only_inside(["table"])),
        smf().without("th").tag(block("th").only_inside(["tr"])),
        smf().without("tr"),
        smf().tag(block("x").only_inside(["nonesuch"])),
    ] {
        assert!(builder.build().is_err());
    }
    // The parts of a tag that is left out go with it, so a host can replace it.
    for name in ["list", "table"] {
        let own = smf().without(name).tag(block(name)).build().unwrap();
        let part = if name == "list" { "li" } else { "td" };
        assert!(!own.has_tag(part));
        let source = format!("[{name}]x[/{name}]");
        assert_eq!(html(&source, &own), "<div>x</div>");
    }
}

fn nested(depth: usize) -> Element {
    (1..depth).fold(Element::new("b").content(), |inner, _| {
        Element::new("b").child(Child::Element(inner))
    })
}

#[test]
fn elements_nest_only_so_deep() {
    let tag = |depth| TagDef::paired("n").output(nested(depth));
    assert!(Dialect::smf().tag(tag(9)).build().is_err());
    // Both limits at once. A release build needs less than 1 MiB of stack for this, and a
    // debug build more than the 2 MiB of a test thread.
    let deepest = || {
        let dialect = Dialect::smf().max_depth(256).tag(tag(8)).build().unwrap();
        let source = "[n]".repeat(256) + "x" + &"[/n]".repeat(256);
        let doc = parse(&source, &dialect);
        doc.to_html(&HtmlOptions::default()).unwrap()
    };
    let thread = std::thread::Builder::new().stack_size(4 << 20);
    let html = std::thread::scope(|s| thread.spawn_scoped(s, deepest).unwrap().join().unwrap());
    assert_eq!(html.matches("<b>").count(), 256 * 8);

    let vocabulary = CallbackVocabulary::new().element("b", [""; 0]);
    let deep = TagDef::paired("n").callback(vocabulary, |_: &Args| {
        Ok((0..8).fold(Rendered::new("b"), |inner, _| {
            Rendered::new("b").child(RenderedChild::Element(inner))
        }))
    });
    let result = parse("[n]x[/n]", &with(deep)).to_html(&HtmlOptions::default());
    assert!(matches!(result, Err(RenderError::Undeclared(_))));
}

#[test]
fn settings_of_an_extended_dialect_reach_its_built_in_tags() {
    let dialect = Dialect::default()
        .extend()
        .spoiler_title("Hidden")
        .max_image_size(10)
        .build()
        .unwrap();
    assert!(html("[spoiler]x[/spoiler]", &dialect).contains("<summary>Hidden</summary>"));
    assert!(!dialect.describe().contains("2000"));
    assert!(Dialect::default().extend().without("nope").build().is_err());
}

#[test]
fn a_registered_link_can_point_at_an_anchor() {
    let link = || AttrValue::Arg("u".into());
    let tag = TagDef::paired("go").arg("u", ArgType::Url).value_arg("u");
    let declared = with(
        tag.clone()
            .output(Element::new("a").attr("href", link()).content()),
    );
    let vocabulary = CallbackVocabulary::new().element("a", ["href"]);
    let called = with(tag.callback(vocabulary, |args: &Args| {
        Ok(Rendered::new("a").attr("href", &args["u"]).content())
    }));
    for dialect in [declared, called] {
        assert_eq!(
            html("[go=#top]x[/go][anchor]top[/anchor]", &dialect),
            "<a href=\"#anchor-top\">x</a><a id=\"anchor-top\"></a>"
        );
    }
}

#[test]
fn text_from_the_host_is_cleaned_too() {
    let dialect = Dialect::smf().spoiler_title("a\0b").build().unwrap();
    assert!(html("[spoiler]x[/spoiler]", &dialect).contains("a\u{fffd}b"));
}

#[test]
fn css_that_sanitizers_empty_or_change_is_refused() {
    let styled = |property: &str, value: &str| {
        let tag = TagDef::paired("z").required_arg("v", ArgType::OneOf(vec![value.into()]));
        let output = Element::new("span").style(property, "v").content();
        Dialect::smf().tag(tag.output(output)).build()
    };
    assert!(styled("color", "red").is_ok());
    assert!(styled("width", "10px").is_ok());
    for value in ["0", "50vh", "90deg", "-webkit-box"] {
        assert!(styled("order", value).is_ok(), "{value}");
    }
    for (property, value) in [
        ("-", "red"),
        ("color", ""),
        ("color", "-"),
        ("width", "010px"),
        ("width", "1e5"),
        ("width", "010vh"),
        ("color", "--x"),
    ] {
        assert!(styled(property, value).is_err(), "{property}: {value}");
    }
}

#[test]
fn forms_are_tried_when_the_dialect_is_built() {
    let tag = || {
        block("n")
            .required_arg("k", ArgType::OneOf(vec!["a \"b\"".into()]))
            .value_arg("k")
            .on_invalid(OnInvalid::Literal)
            .only_inside(["quote"])
    };
    let build = |before: &str, after: &str| {
        let tag = tag().form("f", before, after);
        Dialect::smf().tag(tag).build()
    };
    assert!(build("[n=\"{k}\"]\n", "\n[/n]").is_ok());
    for (before, after) in [
        ("[n]", "[/n]"),
        ("[zzz]", "<b>"),
        ("[n=\"{k}\"]", ""),
        ("x", ""),
    ] {
        assert!(build(before, after).is_err(), "{before} {after}");
    }
    let unreachable = block("n").arg("k", ArgType::OneOf(vec![" a".into()]));
    assert!(Dialect::smf().tag(unreachable).build().is_err());
}

#[test]
fn forms_may_bring_their_parent_or_other_text() {
    let with_form = |tag: TagDef, before: &str, after: &str| {
        let tabs = block("tabs").only_children(["tab"]);
        let tag = tag.form("f", before, after);
        Dialect::smf().tag(tabs).tag(tag).build().map(|_| ())
    };
    let tab = || block("tab").only_inside(["tabs"]);
    assert_eq!(with_form(tab(), "[tabs][tab]", "[/tab][/tabs]"), Ok(()));
    assert_eq!(with_form(tab(), "[tab]", "[/tab]"), Ok(()));
    assert_eq!(with_form(block("x"), "See: [x]", "[/x][x][/x]"), Ok(()));
}

#[test]
fn forms_are_tried_with_every_value() {
    let build = |values: [&str; 2], before: &str| {
        let values = values.map(String::from).to_vec();
        let tag = block("x")
            .required_arg("v", ArgType::OneOf(values))
            .arg("w2", ArgType::Text)
            .value_arg("v")
            .form("f", before, "[/x]");
        Dialect::smf().tag(tag).build()
    };
    assert!(build(["a", "b]c"], "[x={v}]").is_err());
    assert!(build(["a", "b]c"], "[x=\"{v}\"]").is_ok());
    assert!(build(["a", "b w2=c"], "[x v={v}]").is_err());
    assert!(build(["a", "{w2}"], "[x v={v} w2={w2}]").is_ok());
}

#[test]
fn leaving_out_applies_to_the_tags_a_builder_started_from() {
    for builder in [Dialect::smf(), Dialect::default().extend()] {
        let dialect = builder.tag(block("own")).without("b").without("B");
        let dialect = dialect.build().unwrap();
        assert!(dialect.has_tag("own") && !dialect.has_tag("b"));
    }
    let replaced = Dialect::default().extend().tag(block("b")).without("b");
    assert_eq!(html("[b]x[/b]", &replaced.build().unwrap()), "<div>x</div>");
}
