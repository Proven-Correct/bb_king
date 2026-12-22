//! The built-in SMF-compatible dialect, as a table of definitions.
//!
//! Most tags are plain data. The few whose output depends on context name a
//! [`Builtin`], which the renderers handle; `vocabulary` below declares what those emit.

use crate::describe::Form;
use crate::dialect::{
    AttrValue, Builtin, Child, Container, Element, OnInvalid, Output, Settings, TagDef, Vocabulary,
};
use crate::value::ArgType;

/// Values of `[list=...]` and `[list type=...]`, with the `<ol type>` each one means.
/// `None` is an unordered list.
pub(crate) const LIST_TYPES: &[(&str, Option<&str>)] = &[
    ("1", Some("1")),
    ("a", Some("a")),
    ("A", Some("A")),
    ("i", Some("i")),
    ("I", Some("I")),
    ("decimal", Some("1")),
    ("lower-alpha", Some("a")),
    ("upper-alpha", Some("A")),
    ("lower-roman", Some("i")),
    ("upper-roman", Some("I")),
    ("disc", None),
    ("circle", None),
    ("square", None),
];

/// Editor forms of the tags for which those that follow from the arguments would not do:
/// tag, identifier, text before, text after. Identifiers are part of the interface.
const FORMS: &[(&str, &str, &str, &str)] = &[
    ("url", "plain", "[url]", "[/url]"),
    ("url", "labelled", "[url={url}]", "[/url]"),
    ("iurl", "plain", "[iurl]", "[/iurl]"),
    ("iurl", "labelled", "[iurl={url}]", "[/iurl]"),
    ("email", "plain", "[email]", "[/email]"),
    ("email", "labelled", "[email={address}]", "[/email]"),
    ("img", "plain", "[img]", "[/img]"),
    (
        "img",
        "sized",
        "[img width={width} height={height}]",
        "[/img]",
    ),
    ("quote", "plain", "[quote]", "[/quote]"),
    (
        "quote",
        "attributed",
        "[quote author=\"{author}\"]",
        "[/quote]",
    ),
    (
        "quote",
        "post",
        "[quote author=\"{author}\" post={post}]",
        "[/quote]",
    ),
    ("code", "plain", "[code]", "[/code]"),
    ("code", "language", "[code={language}]", "[/code]"),
    ("list", "plain", "[list]\n[*]", "\n[/list]"),
    ("list", "ordered", "[list type={type}]\n[*]", "\n[/list]"),
    (
        "table",
        "plain",
        "[table]\n[tr]\n[td]",
        "[/td]\n[/tr]\n[/table]",
    ),
    ("tr", "plain", "[tr]\n[td]", "[/td]\n[/tr]"),
];

fn ordered_types() -> Vec<String> {
    let ordered = LIST_TYPES
        .iter()
        .filter(|(name, kind)| kind.is_some() && name.len() > 1);
    ordered.map(|(name, _)| (*name).to_owned()).collect()
}

fn wrap(tag: &str, element: &str) -> TagDef {
    TagDef::paired(tag).output(Element::new(element).content())
}

fn styled(tag: &str, property: &str, ty: ArgType) -> TagDef {
    TagDef::paired(tag)
        .required_arg("value", ty)
        .value_arg("value")
        .output(Element::new("span").style(property, "value").content())
}

fn builtin(mut tag: TagDef, kind: Builtin) -> TagDef {
    tag.output = Output::Builtin(kind);
    tag
}

fn container(mut tag: TagDef, kind: Container) -> TagDef {
    tag.container = kind;
    tag
}

fn words(values: &[&str]) -> ArgType {
    ArgType::OneOf(values.iter().map(|v| (*v).to_owned()).collect())
}

/// The escape tag. It becomes ordinary text and has no output of its own.
pub(crate) fn nobbc() -> TagDef {
    let mut tag = builtin(TagDef::paired("nobbc").verbatim(), Builtin::Nobbc);
    tag.built_in = true;
    tag
}

pub(crate) fn tags(settings: &Settings) -> Vec<TagDef> {
    let max = i64::from(settings.max_image_size);
    let mut tags = vec![
        wrap("b", "strong"),
        wrap("i", "em"),
        wrap("u", "u"),
        wrap("s", "del"),
        wrap("sub", "sub"),
        wrap("sup", "sup"),
        wrap("tt", "code").code(),
        styled("color", "color", ArgType::Color),
        styled("size", "font-size", ArgType::Size),
        styled("font", "font-family", ArgType::Font),
        TagDef::singleton("br").output(Element::new("br")),
        TagDef::singleton("hr").block().output(Element::new("hr")),
    ];
    for name in ["glow", "shadow", "move"] {
        tags.push(TagDef::paired(name).output(Element::new("span").class(name).content()));
    }
    for name in ["abbr", "acronym"] {
        tags.push(
            TagDef::paired(name)
                .required_arg("title", ArgType::Text)
                .value_arg("title")
                .output(
                    Element::new("abbr")
                        .attr("title", AttrValue::Arg("title".into()))
                        .content(),
                ),
        );
    }
    for name in ["url", "iurl"] {
        let tag = TagDef::paired(name)
            .arg("url", ArgType::Url)
            .value_arg("url");
        tags.push(builtin(tag, Builtin::Link));
    }
    tags.push(builtin(
        TagDef::paired("email")
            .verbatim()
            .arg("address", ArgType::Text)
            .value_arg("address"),
        Builtin::Email,
    ));
    tags.push(builtin(
        TagDef::paired("img")
            .verbatim()
            .arg("width", ArgType::Integer { min: 1, max })
            .arg("height", ArgType::Integer { min: 1, max }),
        Builtin::Image,
    ));
    tags.push(nobbc());
    tags.push(builtin(
        TagDef::paired("anchor").verbatim(),
        Builtin::Anchor,
    ));
    let id = ArgType::Integer {
        min: i64::MIN,
        max: i64::MAX,
    };
    tags.push(builtin(
        TagDef::paired("member")
            .verbatim()
            .arg("id", id)
            .value_arg("id"),
        Builtin::Member,
    ));

    let number = || ArgType::Integer {
        min: 0,
        max: i64::MAX,
    };
    let mut quote = TagDef::paired("quote")
        .block()
        .arg("author", ArgType::Text)
        .arg("post", number())
        .arg("link", ArgType::Text)
        .arg("date", number())
        .value_arg("author");
    quote.trailing_arg = Some("post".into());
    tags.push(builtin(quote, Builtin::Quote));
    let mut code = TagDef::paired("code").block().verbatim().code();
    code.preformatted = true;
    tags.push(builtin(
        code.arg("language", ArgType::Text).value_arg("language"),
        Builtin::Code,
    ));
    let mut pre = wrap("pre", "pre").block().code();
    pre.preformatted = true;
    tags.push(pre);

    let types: Vec<&str> = LIST_TYPES.iter().map(|(name, _)| *name).collect();
    let list = TagDef::paired("list")
        .block()
        .arg("type", words(&types))
        .value_arg("type");
    tags.push(container(builtin(list, Builtin::List), Container::List));
    let item = TagDef::paired("li").block().only_inside(["list"]);
    tags.push(builtin(item, Builtin::Item));

    let table = TagDef::paired("table")
        .block()
        .output(Element::new("table").class("table").content());
    tags.push(container(table, Container::Table));
    let row = wrap("tr", "tr").block().only_inside(["table"]);
    tags.push(container(row, Container::Row));
    tags.push(wrap("td", "td").block().only_inside(["tr"]));
    tags.push(wrap("th", "th").block().only_inside(["tr"]));

    let sides = ["left", "center", "right", "justify"];
    tags.push(
        TagDef::paired("align")
            .block()
            .required_arg("side", words(&sides))
            .value_arg("side")
            .output(Element::new("div").style("text-align", "side").content()),
    );
    for side in &sides[..3] {
        let style = AttrValue::FixedStyle {
            property: "text-align".into(),
            value: (*side).into(),
        };
        tags.push(
            TagDef::paired(*side)
                .block()
                .output(Element::new("div").attr("style", style).content()),
        );
    }
    let title = Child::Arg {
        name: "title".into(),
        default: settings.spoiler_title.clone(),
    };
    tags.push(
        TagDef::paired("spoiler")
            .block()
            .spoiler()
            .arg("title", ArgType::Text)
            .value_arg("title")
            .output(
                Element::new("details")
                    .class("spoiler")
                    .child(Child::Element(Element::new("summary").child(title)))
                    .child(Child::Element(
                        Element::new("div").class("spoiler-content").content(),
                    )),
            ),
    );
    let name = Child::Arg {
        name: "name".into(),
        default: String::new(),
    };
    tags.push(
        TagDef::paired("me")
            .block()
            .required_arg("name", ArgType::Text)
            .value_arg("name")
            .on_invalid(OnInvalid::Literal)
            .output(
                Element::new("div")
                    .class("me")
                    .text("* ")
                    .child(name)
                    .text(" ")
                    .content(),
            ),
    );
    for tag in &mut tags {
        tag.built_in = true;
        let forms = FORMS.iter().filter(|(name, ..)| *name == tag.name);
        tag.forms = forms
            .map(|(_, id, before, after)| Form {
                id: (*id).into(),
                before: (*before).into(),
                after: (*after).into(),
                values: (*id == "ordered").then(ordered_types),
            })
            .collect();
    }
    tags
}

/// Declares what the context-dependent tags can emit.
pub(crate) fn vocabulary(vocab: &mut Vocabulary, kind: Builtin, settings: &Settings) {
    let class = |name: &str| format!("{}{name}", settings.class_prefix);
    match kind {
        Builtin::Link | Builtin::Email => {
            vocab.element("a", &["href"]);
            if !settings.link_rel.is_empty() && kind == Builtin::Link {
                vocab.element("a", &["rel"]);
            }
        }
        Builtin::Image => {
            vocab.element("img", &["alt", "height", "src", "width"]);
            if settings.image_loading.is_some() {
                vocab.element("img", &["loading"]);
            }
        }
        Builtin::Quote => {
            vocab.element("blockquote", &["class", "data-author", "data-post-id"]);
            vocab.element("cite", &[]);
            vocab.classes.insert(class("quote"));
        }
        Builtin::Code => {
            vocab.element("pre", &[]);
            vocab.element("code", &["class"]);
            vocab.class_patterns.insert("language-*".into());
        }
        Builtin::List => {
            vocab.element("ul", &[]);
            vocab.element("ol", &["type"]);
        }
        Builtin::Item => vocab.element("li", &[]),
        Builtin::Member => {
            vocab.element("a", &["class", "href"]);
            vocab.classes.insert(class("member-link"));
        }
        Builtin::Anchor => {
            vocab.element("a", &["id"]);
            vocab.id_prefixes.insert(settings.anchor_prefix.clone());
        }
        Builtin::Nobbc => {}
    }
}
