//! A description of a dialect for editors, so that a toolbar needs no list of its own.

use serde_json::{Value, json};

use crate::dialect::{Dialect, TagDef};
use crate::value::ArgType;

/// One way to insert a tag around a selection.
#[derive(Debug, Clone)]
pub(crate) struct Form {
    pub(crate) id: String,
    pub(crate) before: String,
    pub(crate) after: String,
    /// The only values that make sense in this form, if fewer than the argument allows.
    pub(crate) values: Option<Vec<String>>,
}

impl Form {
    /// The names in braces in `before`.
    pub(crate) fn placeholders(&self) -> impl Iterator<Item = &str> {
        self.before
            .split('{')
            .skip(1)
            .filter_map(|rest| Some(rest.split_once('}')?.0))
    }
}

impl Form {
    /// The form around some text, with valid values for its placeholders. Each value of an
    /// argument that has a fixed set is in one of them.
    pub(crate) fn examples(&self, tag: &TagDef) -> Vec<String> {
        let used: Vec<&str> = self.placeholders().collect();
        let fixed = |name: &str| match tag.arg_def(name).map(|a| &a.ty) {
            Some(ArgType::OneOf(values)) => values.len(),
            _ => 1,
        };
        let example = |varied: &str, n: usize| {
            let after = if tag.singleton { "" } else { "x" };
            let value = |name: &str| {
                let n = if name == varied { n } else { 0 };
                Some(sample(&tag.arg_def(name)?.ty, n))
            };
            self.fill(value) + after + &self.after
        };
        let mut out = vec![example("", 0)];
        for name in used {
            out.extend((1..fixed(name)).map(|n| example(name, n)));
        }
        out
    }

    /// `before` with its placeholders replaced. A value between quotation marks is escaped.
    fn fill(&self, value: impl Fn(&str) -> Option<String>) -> String {
        let mut parts = self.before.split('{');
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let found = part.split_once('}');
            match found.and_then(|(name, rest)| Some((value(name)?, rest))) {
                Some((value, rest)) if out.ends_with('"') && rest.starts_with('"') => {
                    out += &value.replace('\\', "\\\\").replace('"', "\\\"");
                    out += rest;
                }
                Some((value, rest)) => {
                    out += &value;
                    out += rest;
                }
                None => {
                    out.push('{');
                    out += part;
                }
            }
        }
        out
    }
}

/// A valid value of a type: the `n`th if it has a fixed set.
fn sample(ty: &ArgType, n: usize) -> String {
    match ty {
        ArgType::Integer { min, max } => 1.clamp(*min, *max).to_string(),
        ArgType::OneOf(values) => values[n].clone(),
        ArgType::Color => "red".into(),
        ArgType::Url => "/a".into(),
        ArgType::Font => "a".into(),
        ArgType::Size | ArgType::Text | ArgType::Identifier => "1".into(),
    }
}

/// The forms that follow from the arguments of a tag that lists none.
fn derived(tag: &TagDef) -> Vec<Form> {
    let name = &tag.name;
    let form = |id: &str, args: String| Form {
        id: id.into(),
        before: format!("[{name}{args}]"),
        after: if tag.singleton {
            String::new()
        } else {
            format!("[/{name}]")
        },
        values: None,
    };
    // Numbers need no quotation marks; anything else may hold a space or a bracket.
    let placeholder = |arg: &str, ty: &ArgType| match ty {
        ArgType::Integer { .. } => format!("{{{arg}}}"),
        _ => format!("\"{{{arg}}}\""),
    };
    let mut forms = Vec::new();
    let required = tag.args.iter().filter(|a| a.required).count();
    if required == 0 {
        forms.push(form("plain", String::new()));
    }
    if let Some(arg) = tag.value_arg.as_deref().and_then(|name| tag.arg_def(name))
        && required <= usize::from(arg.required)
    {
        forms.push(form(
            "value",
            format!("={}", placeholder(&arg.name, &arg.ty)),
        ));
    }
    if tag.args.len() > usize::from(tag.value_arg.is_some()) {
        let args = tag.args.iter();
        let args = args.map(|a| format!(" {}={}", a.name, placeholder(&a.name, &a.ty)));
        forms.push(form("keyed", args.collect()));
    }
    forms
}

fn describe_arg(name: &str, ty: &ArgType, values: Option<&Vec<String>>) -> Value {
    match ty {
        ArgType::Integer { min, max } => {
            json!({ "name": name, "type": "integer", "min": min, "max": max })
        }
        ArgType::OneOf(all) => {
            json!({ "name": name, "type": "one_of", "values": values.unwrap_or(all) })
        }
        ArgType::Color => json!({ "name": name, "type": "color" }),
        ArgType::Size => json!({ "name": name, "type": "size" }),
        ArgType::Font => json!({ "name": name, "type": "font" }),
        ArgType::Url => json!({ "name": name, "type": "url" }),
        ArgType::Text => json!({ "name": name, "type": "text" }),
        ArgType::Identifier => json!({ "name": name, "type": "identifier" }),
    }
}

impl Dialect {
    /// Describes the dialect as JSON:
    ///
    /// ```json
    /// {"version": 1, "tags": [{
    ///   "name": "url", "block": false, "inside": [],
    ///   "forms": [{
    ///     "id": "labelled", "args": [{"name": "url", "type": "url"}],
    ///     "before": "[url={url}]", "after": "[/url]"
    ///   }]
    /// }]}
    /// ```
    ///
    /// `inside` lists the tags that this one must be directly inside of. Placeholders stand
    /// for values; in one between quotation marks, `"` and `\` need a `\` before them.
    #[must_use]
    pub fn describe(&self) -> String {
        let tags = self.0.tags.iter().map(|tag| {
            let forms = if tag.forms.is_empty() {
                derived(tag)
            } else {
                tag.forms.clone()
            };
            let forms = forms.iter().map(|form| {
                let args = form.placeholders().filter_map(|name| {
                    Some(describe_arg(
                        name,
                        &tag.arg_def(name)?.ty,
                        form.values.as_ref(),
                    ))
                });
                json!({
                    "id": form.id,
                    "args": args.collect::<Vec<_>>(),
                    "before": form.before,
                    "after": form.after,
                })
            });
            json!({
                "name": tag.name,
                "block": tag.block,
                "inside": tag.parents,
                "forms": forms.collect::<Vec<_>>(),
            })
        });
        json!({ "version": 1, "tags": tags.collect::<Vec<_>>() }).to_string()
    }
}
