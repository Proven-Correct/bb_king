//! Checks shared by the property tests: what any HTML this library writes must satisfy.

// Each test file compiles this module for itself and uses only part of it.
#![allow(dead_code, unreachable_pub)]

use std::collections::BTreeSet;

use bb_king::Vocabulary;
use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, QualName, local_name, ns, parse_fragment};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use proptest::prelude::*;

/// Parses `html` as a browser would and checks that:
///
/// - writing the resulting tree again gives the same text, so that everything closes in
///   order and the parser added, moved and dropped nothing;
/// - every element, attribute, class, id, CSS property and URL scheme is declared.
pub fn check_html(html: &str, vocabulary: &Vocabulary) -> Result<(), String> {
    let context = QualName::new(None, ns!(html), local_name!("body"));
    let sink = RcDom::default();
    let dom = parse_fragment(sink, ParseOpts::default(), context, vec![], false).one(html);
    let mut again = String::new();
    // The fragment sits inside an `html` element that the parser adds.
    for node in dom.document.children.borrow()[0].children.borrow().iter() {
        write(node, vocabulary, &mut again)?;
    }
    if again == html {
        Ok(())
    } else {
        Err(format!(
            "parsing changed the output\n wrote  {html:?}\n parsed {again:?}"
        ))
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn write(node: &Handle, vocabulary: &Vocabulary, out: &mut String) -> Result<(), String> {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&escape(&contents.borrow())),
        NodeData::Element { name, attrs, .. } => {
            let name = &*name.local;
            // Parsers add a `tbody` around rows. The library leaves that to them.
            let implied = name == "tbody";
            if !implied {
                let allowed = vocabulary.elements.get(name);
                let allowed = allowed.ok_or_else(|| format!("<{name}> is not declared"))?;
                out.push_str(&format!("<{name}"));
                for attr in attrs.borrow().iter() {
                    let (key, value) = (&*attr.name.local, &*attr.value);
                    check_attr(allowed, key, value, vocabulary)?;
                    out.push_str(&format!(" {key}=\"{}\"", escape(value)));
                }
                out.push('>');
            }
            let start = out.len();
            for child in node.children.borrow().iter() {
                write(child, vocabulary, out)?;
            }
            if name == "pre" && out[start..].starts_with('\n') {
                out.insert(start, '\n');
            }
            if !implied && !["br", "hr", "img"].contains(&name) {
                out.push_str(&format!("</{name}>"));
            }
        }
        _ => return Err("the output holds something other than elements and text".into()),
    }
    Ok(())
}

fn check_attr(
    allowed: &BTreeSet<String>,
    name: &str,
    value: &str,
    vocabulary: &Vocabulary,
) -> Result<(), String> {
    let declared = allowed.contains(name)
        && !value.contains(['\n', '\r'])
        && match name {
            "class" => {
                let pattern = |p: &String| value.starts_with(p.trim_end_matches('*'));
                !value.contains(char::is_whitespace)
                    && (vocabulary.classes.contains(value)
                        || vocabulary.class_patterns.iter().any(pattern))
            }
            "id" => vocabulary.id_prefixes.iter().any(|p| value.starts_with(p)),
            "style" => value.split_once(": ").is_some_and(|(property, rest)| {
                vocabulary.css_properties.contains(property) && !rest.contains([';', ':', '('])
            }),
            "href" | "src" | "cite" => match url::Url::parse(value) {
                Ok(url) => vocabulary.url_schemes.contains(url.scheme()),
                Err(_) => !value.starts_with("//"),
            },
            _ => true,
        };
    if declared {
        Ok(())
    } else {
        Err(format!("{name}={value:?} is not declared"))
    }
}

/// Pieces that make up interesting sources when joined at random.
pub const PARTS: &[&str] = &[
    "a",
    " ",
    "\n",
    "\r\n",
    "\0",
    "<",
    ">",
    "&",
    "\"",
    "'",
    "\\",
    "é",
    "@bob",
    "@",
    "[",
    "]",
    "=",
    "[/",
    "<b>",
    "&amp;",
    "\t",
    "\u{b}",
    "\u{202e}",
    "[b]",
    "[/b]",
    "[i]",
    "[/i]",
    "[url]",
    "[url=/x]",
    "[url=#t]",
    "[url=javascript:x]",
    "[url=\"/a]\"]",
    "[/url]",
    "[email]",
    "[email=a@b]",
    "[/email]",
    "[img]",
    "[img width=10 height=x]",
    "[/img]",
    "http://e.example/?a=1&b",
    "/p",
    "[quote]",
    "[quote=Bob post=4]",
    "[quote author=\"a]\\\"\" date=5]",
    "[quote author=\"",
    "[/quote]",
    "[code]",
    "[code=c++]",
    "[/code]",
    "[nobbc]",
    "[/nobbc]",
    "[list]",
    "[list=a]",
    "[list type=decimal]",
    "[/list]",
    "[*]",
    "[li]",
    "[/li]",
    "[table]",
    "[/table]",
    "[tr]",
    "[/tr]",
    "[td]",
    "[/td]",
    "[th]",
    "[/th]",
    "[align=left]",
    "[/align]",
    "[center]",
    "[/center]",
    "[spoiler]",
    "[spoiler=T]",
    "[/spoiler]",
    "[anchor]",
    "[/anchor]",
    "[member]",
    "[member=3]",
    "[/member]",
    "[pre]",
    "[/pre]",
    "[tt]",
    "[/tt]",
    "[me=Al]",
    "[me]",
    "[/me]",
    "[abbr=x\"y]",
    "[abbr]",
    "[/abbr]",
    "[hr]",
    "[br]",
    "[glow=red,2]",
    "[/glow]",
    "[size=3]",
    "[size=x]",
    "[/size]",
    "[color=red]",
    "[/color]",
    "[font=a b]",
    "[/font]",
    "[foo]",
    "[/foo]",
];

/// Sources made of [`PARTS`], with some that are likely to nest properly.
pub fn source() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => prop::sample::select(PARTS.to_vec()).prop_map(String::from),
        1 => any::<String>(),
    ];
    let flat = prop::collection::vec(piece, 0..12).prop_map(|parts| parts.concat());
    flat.prop_recursive(5, 60, 4, |inner| {
        let opens: Vec<&str> = PARTS
            .iter()
            .copied()
            .filter(|p| {
                p.len() > 2 && p.starts_with('[') && !p.starts_with("[/") && p.ends_with(']')
            })
            .collect();
        prop::collection::vec((prop::sample::select(opens), inner), 1..4).prop_map(|nodes| {
            let wrap = |(open, content): (&str, String)| {
                let name: String = open[1..]
                    .chars()
                    .take_while(char::is_ascii_alphabetic)
                    .collect();
                format!("{open}{content}[/{name}]")
            };
            nodes.into_iter().map(wrap).collect()
        })
    })
}
