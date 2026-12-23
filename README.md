# bb_king

A library that converts BBCode to HTML and plain text, written in Rust with a Python 3.12+ binding. Source text is parsed once into a tree, and every output comes from that tree. The HTML is defanged: nothing a post's author types can become markup.

## Installing

```sh
pip install bb-code-king    # CPython 3.12 and later; wheels for Linux and macOS
cargo add bb_king           # Rust 1.88 and later
```

The name on PyPI is `bb-code-king`; the module is `bb_king`.

## Python

```python
import bb_king

dialect = bb_king.Dialect.smf(class_prefix="agora-")
doc = bb_king.parse("[quote=Bob post=3]hi @alice[/quote][b]yes[/b]", dialect)

assert [m.name for m in doc.mentions] == ["alice"]
assert (doc.quotes[0].author, doc.quotes[0].post_id) == ("Bob", 3)
html = doc.to_html(mention_links={"alice": "/profile/alice/"})
assert '<a href="/profile/alice/" class="agora-mention">@alice</a>' in html
assert doc.to_text(quotes=False) == "yes"
```

Parsing and rendering are separate so that you can look up the mentioned names in between. `bb_king.to_html(source, dialect)` does both. Without a dialect, the built-in one is used, with the class prefix `bb-`.

| Call | Result |
|---|---|
| `doc.mentions` | Each name once, with whether some or all uses are in code, in a link or in a quote |
| `doc.quotes` | Author, post id, link, date and depth of each quote. All of it is what the author typed |
| `doc.tags_used`, `doc.has_unbalanced` | Tags that were recognised; whether any tag fell back to text |
| `doc.to_html(mention_links=...)` | HTML |
| `doc.to_text(spoilers=..., quotes=..., image_placeholder=..., max_length=...)` | Readable text, not escaped |
| `doc.to_bbcode()` | Canonical BBCode that parses to an equal document |
| `dialect.find_mentions(text)` | Mentions in a plain string, with positions |
| `dialect.output_vocabulary()` | Everything the HTML can contain, for a sanitizer's allowlist |
| `dialect.describe()` | JSON for an editor toolbar: each tag and what to insert for it |

Malformed markup never raises. These do: a source that is not a `str` (`TypeError`), an invalid dialect or a callback that breaks its declaration (`DialectError`), whatever your callback raises, and a fault in the library (`InternalError`).

`RENDER_VERSION` changes when the built-in HTML does. Store it beside saved HTML to know what to render again.

### Writing BBCode

```python
import bb_king

# Text that must not be read as markup.
assert bb_king.escape("[b]") == "[nobbc][[/nobbc]b]"

# A quote that closes where it should, whatever the body holds.
quoted = bb_king.quote("[b]hi[/b] [/quote]", author='a "b"', post_id=12)
assert quoted == r'[quote author="a \"b\"" post=12][b]hi[/b] [nobbc][[/nobbc]/quote][/quote]'


# New arguments for the quotes in a post. Nothing else in it changes.
def renumber(quote: bb_king.Quote) -> bb_king.QuoteArgs | None:
    return bb_king.QuoteArgs(quote.author, post_id=9001) if quote.link == "msg=5" else None


post = "[quote author=Bob link=msg=5]x[/quote]"
assert bb_king.rewrite_quotes(post, renumber) == '[quote author="Bob" post=9001]x[/quote]'
```

Two rules make this possible. Inside `[nobbc]` everything is text. Inside a value in double quotes, `\"` means `"` and `\\` means `\`; a backslash means nothing anywhere else.

The canonical form writes arguments as `name="value"` (numbers without quotation marks), items as `[li]`, and literal brackets inside `[nobbc]`.

### Adding tags

```python
import bb_king
from bb_king import CONTENT, Class, Element, Tag

nsfw = Tag(
    "nsfw",
    block=True,
    spoiler=True,
    output=Element(
        "details",
        {"class": Class("spoiler")},
        [
            Element("summary", {}, ["Not safe for work"]),
            Element("div", {"class": Class("spoiler-content")}, [CONTENT]),
        ],
    ),
)
dialect = bb_king.Dialect.smf(tags=[nsfw])
html = bb_king.to_html("[nsfw]x[/nsfw]", dialect)
assert html == bb_king.to_html("[spoiler=Not safe for work]x[/spoiler]")
```

A definition is data, never markup, so what a tag writes is always escaped and always in the vocabulary. Arguments are declared with `Arg(name, type)`. The types are `"color"`, `"size"`, `"font"`, `"url"`, `"text"`, `"identifier"`, `Integer(min, max)` and `OneOf([...])`. `ArgValue(name)` and `Style(property, name)` place a value in the output. `on_invalid` says whether a tag with an invalid argument gives its content alone or stays as text.

When that is not enough, give a `callback` in place of `output`. It gets the arguments and returns an `Element`. The elements, attributes and class names it may use are declared in `elements` and `classes`.

Not every element can be used: `script` and `style` are refused, and so are elements that browsers move or close on their own, such as `p` and `td`.

### Sanitizing

The guarantee covers output of built-in and declared tags. It does not cover what a callback chooses to say, HTML you join to the output, or a URL scheme you allow. Keep a sanitizer as the last step, configured from `output_vocabulary()`: nh3 then changes only how characters are spelled. One exception: it drops a blank first line inside `[pre]`.

## Rust

```rust
use bb_king::{Dialect, HtmlOptions, parse};

let doc = parse("[b]a < b[/b]", &Dialect::default());
assert_eq!(doc.to_html(&HtmlOptions::default())?, "<strong>a &lt; b</strong>");
# Ok::<(), bb_king::RenderError>(())
```

The crate has the same model as the Python package, plus the tree itself (`Document::nodes`). Run `cargo doc --open` for its documentation.

## The built-in tags

With the class prefix `agora-`. Each row is tested as written.

| BBCode | HTML |
|---|---|
| `[b]x[/b]` | `<strong>x</strong>` |
| `[i]x[/i]` | `<em>x</em>` |
| `[u]x[/u]` | `<u>x</u>` |
| `[s]x[/s]` | `<del>x</del>` |
| `[sub]x[/sub]` | `<sub>x</sub>` |
| `[sup]x[/sup]` | `<sup>x</sup>` |
| `[tt]x[/tt]` | `<code>x</code>` |
| `[color=#abc]x[/color]` | `<span style="color: #abc">x</span>` |
| `[size=12px]x[/size]` | `<span style="font-size: 12px">x</span>` |
| `[size=3]x[/size]` | `<span style="font-size: 1.35em">x</span>` |
| `[size=12]x[/size]` | `<span style="font-size: 12pt">x</span>` |
| `[font=Arial, serif]x[/font]` | `<span style="font-family: Arial, serif">x</span>` |
| `[url]/a[/url]` | `<a href="/a" rel="nofollow noopener">/a</a>` |
| `[url=/a]x[/url]` | `<a href="/a" rel="nofollow noopener">x</a>` |
| `[iurl=/a]x[/iurl]` | `<a href="/a" rel="nofollow noopener">x</a>` |
| `[email]a@b.example[/email]` | `<a href="mailto:a@b.example">a@b.example</a>` |
| `[email=a@b.example]x[/email]` | `<a href="mailto:a@b.example">x</a>` |
| `[img]/a.png[/img]` | `<img src="/a.png" alt="" loading="lazy">` |
| `[img width=9 height=8]/a.png[/img]` | `<img src="/a.png" alt="" loading="lazy" width="9" height="8">` |
| `[quote]x[/quote]` | `<blockquote class="agora-quote">x</blockquote>` |
| `[quote=Al post=5]x[/quote]` | `<blockquote class="agora-quote" data-author="Al" data-post-id="5"><cite>Al</cite>x</blockquote>` |
| `[quote author=Al link=msg=5 date=9]x[/quote]` | `<blockquote class="agora-quote" data-author="Al"><cite>Al</cite>x</blockquote>` |
| `[code][b][/code]` | `<pre><code>[b]</code></pre>` |
| `[code=py]x[/code]` | `<pre><code class="language-py">x</code></pre>` |
| `[pre]x[/pre]` | `<pre>x</pre>` |
| `[list][*]x[*]y[/list]` | `<ul><li>x</li><li>y</li></ul>` |
| `[list][li]x[/li][/list]` | `<ul><li>x</li></ul>` |
| `[list=a][*]x[/list]` | `<ol type="a"><li>x</li></ol>` |
| `[list type=upper-roman][*]x[/list]` | `<ol type="I"><li>x</li></ol>` |
| `[table][tr][th]x[/th][td]y[/td][/tr][/table]` | `<table class="agora-table"><tr><th>x</th><td>y</td></tr></table>` |
| `[align=justify]x[/align]` | `<div style="text-align: justify">x</div>` |
| `[left]x[/left]` | `<div style="text-align: left">x</div>` |
| `[center]x[/center]` | `<div style="text-align: center">x</div>` |
| `[right]x[/right]` | `<div style="text-align: right">x</div>` |
| `[spoiler=T]x[/spoiler]` | `<details class="agora-spoiler"><summary>T</summary><div class="agora-spoiler-content">x</div></details>` |
| `[anchor]x[/anchor]` | `<a id="anchor-x"></a>` |
| `[member=7]Al B[/member]` | `@Al B` |
| `[me=Al]waves[/me]` | `<div class="agora-me">* Al waves</div>` |
| `[abbr=Long]L[/abbr]` | `<abbr title="Long">L</abbr>` |
| `[acronym=Long]L[/acronym]` | `<abbr title="Long">L</abbr>` |
| `[glow=red,2]x[/glow]` | `<span class="agora-glow">x</span>` |
| `[shadow=red]x[/shadow]` | `<span class="agora-shadow">x</span>` |
| `[move]x[/move]` | `<span class="agora-move">x</span>` |
| `[hr]` | `<hr>` |
| `[br]` | `<br>` |
| `[nobbc][b][/nobbc]` | `[b]` |

`@name` and `[member]` become links when `mention_links` has the name. A URL must be relative or use `http`, `https` or `mailto`. Tags that are unknown, unmatched or crossed stay as text. A bare size of 1 to 7 is a step on SMF's scale, and any other is in points.

How the library works inside is described in [THEORY.md](https://github.com/Proven-Correct/bb_king/blob/main/THEORY.md), and the map of the code is in [ARCHITECTURE.md](https://github.com/Proven-Correct/bb_king/blob/main/ARCHITECTURE.md).

## Building

You need [rustup](https://rustup.rs), [uv](https://docs.astral.sh/uv/), and `cargo-nextest` and `cargo-deny`.

```sh
cargo build --workspace          # the Rust crate and the extension module
uv sync                          # the Python tools
uv run maturin develop           # build and install the Python package in .venv
```

## Testing

```sh
cargo nextest run --workspace    # Rust tests
uv run pytest                    # Python tests, after maturin develop
scripts/check.sh                 # everything CI gates on
cargo bench -p bb_king           # speed; reported by CI, never a gate
```

The fuzz target needs nightly Rust and `cargo-fuzz`:

```sh
cd fuzz && cargo +nightly fuzz run document -- -dict=bbcode.dict -max_total_time=600
```

## License

MIT. See [LICENSE](https://github.com/Proven-Correct/bb_king/blob/main/LICENSE).
