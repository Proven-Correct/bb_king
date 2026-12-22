# Theory of operation

For an engineer about to change this library. It explains why the code has its shape. The map and the list of invariants are in [ARCHITECTURE.md](ARCHITECTURE.md), and "ADR" numbers name decision records, which are kept in the maintainers' repository.

## Orientation

Forum posts are written by strangers and shown to everybody. The usual way to translate BBCode, replacing patterns in a string that slowly turns into HTML, mixes what the author typed with what the program wrote, and every later step must guess which is which. Escaping twice and scanning finished HTML for mentions both come from that.

This library has two ideas against it. First, **the source is read once, into a tree, and everything else is computed from the tree**: HTML, plain text, mentions, quotes, canonical BBCode. Second, **no part of the program can write markup**. The renderer has a writer that takes element names, attributes and text, never a piece of HTML. A tag definition is data that names elements. So escaping is done in one place and cannot be forgotten.

A third concern shapes the details: an author must not be able to make parsing slow. The work is linear in the length of the source, and a test counts it.

## How the parts fit

A *dialect* is the set of tags and settings. It is checked once, when it is built, and never changes. Everything that could go wrong with a definition is found there, so parsing cannot fail and rendering fails only through a callback. The built-in SMF tags are definitions like any other, except for a few whose output depends on where they stand (links, images, quotes, lists, members, anchors). Those have code in the renderer.

The parser knows nothing about HTML, and the renderers know nothing about brackets. What connects them is the tree. Its promise is that it is already regular: a list holds only items, a table only rows, nothing is deeper than the limit. Whatever the author left out was added, and whatever did not fit became text. That is why renderers have no special cases for malformed input.

The Python layer only converts. Any behaviour put there would be missing from Rust and from the Rust tests (ADR 0001).

## Core ideas

### Malformed markup is text

There is no error and no repair. A tag that does not work out is shown as it was typed. Authors see their mistake, and nothing disappears. It also means that "is this a tag?" must be answered before a node is made, and most of the parser is about answering it cheaply.

### Pairing before building

The rule for matching tags comes from Agora: an opening tag belongs to the closing tag of its name at the same nesting count. Agora finds it by searching ahead from every opening tag, which is quadratic. But the partner of a tag depends only on later tags *of the same name*. So one stack per name finds all partners in one pass, and building the tree then only asks whether the partner lies inside the enclosing tag. One stack for all names, the textbook method, gives other results (ADR 0002). A property test compares the parser with a slow copy of Agora's rule.

### Readings that fail once

Quotation marks make tags hard to read in linear time: `[quote author="` may or may not find its closing mark a long way off. When a reading with quotation marks fails, the tag is read again with the marks as plain characters. If every tag could start its own long search, a page of unfinished tags would be quadratic. The lexer remembers the places from which a reading failed, and no reading passes one twice.

### Text that later text can change

An unfinished `"` or `[code]` is harmless until something after it completes it. That matters whenever programs put BBCode together. A quote around someone's post must close where it should, whatever the post holds and whatever is typed after it. Hence the canonical opening tag, which is read the same everywhere, and hence `quote`, which seals every loose bracket and mark in the body. `rewrite_quotes` cannot do that, because it promises to leave the other bytes alone. It checks its result instead, and returns the source when the check fails (ADR 0009).

### The vocabulary

Because definitions are data, the set of everything the output can contain is known when the dialect is built. A host gives it to its sanitizer. The strongest test of the output follows from this: parse the HTML as a browser would, write it again, and compare. If a browser would move or close anything, the test fails.

## Why the invariants hold

They are listed in [ARCHITECTURE.md](ARCHITECTURE.md#invariants-and-the-tests-that-hold-them).

- **Linear work** holds because each step can be charged to a byte or a token once. The dangerous changes are those that look ahead: a search from every tag for "the next something". Use the forward-only positions in the lexer, or compute the answer for all tokens in one pass, as the starts of list items are.
- **It must hold for rendering too.** The step counter covers only parsing. A `[url]` without an argument needs the text below it, and doing that at every level of nested `[url]` multiplied the work by the depth. Now a refused one settles the matter for those inside it.
- **Bounded depth** is what makes recursion safe in everything that reads the tree. Running out of stack ends the process, and no handler can catch it. For the same reason the elements one tag may output nest at most eight deep.
- **The same HTML in every parser** holds because the usable elements are limited. A `div` in a table row is well formed and still ends up in front of the table.

## Design decisions

| Question | Choice | Record |
|---|---|---|
| Tags that cross | The inner one stays text, as in Agora | ADR 0003 |
| `[size=12]` | Points above 7, SMF's scale up to 7 | ADR 0004 |
| `glow`, `shadow`, `move` | A span with a class, for themes to style | ADR 0005 |
| Writing a literal bracket | `[nobbc]`, with backslashes only inside quotation marks | ADR 0006, 0007 |
| Custom output | Declared elements, never templates | ADR 0008 |
| A bad result from a callback | `DialectError` when rendering, no output | specification, *dialect-extension* |

Addresses are checked with the `url` crate because nh3 uses the same parser. A laxer check would write links that nh3 then removes, and the promise about nh3 would be false.

## Where the bodies are buried

- **Offsets in the tree are bytes of the raw source.** Line endings and NUL are cleaned only when text is taken out, so that `rewrite_quotes` can cut the original. Do not clean the source first.
- **`nobbc` counts as a used tag but has no node.** Its content is ordinary text.
- **`in_link` follows the renderer.** A refused address leaves the label unlinked, and a mention in it is then linked. Both sides ask `link_target`. If they ever disagree, people are notified of mentions that do not show, or the reverse.
- **nh3 drops one blank line at the start of `<pre>`** when it writes the element again. The library's own output is right.
- **A callback that refers to its own dialect is never freed in Python.** Several dialects and documents may share one callback, and the garbage collector needs each reference to be counted exactly once.
- **`max_depth` of 256** needs up to 1 MiB of stack. The default of 64 is safe on small threads.
- **`quote` adds a level of nesting.** A body that already uses all of them loses its innermost tag to text.

## Making common changes

**Add a built-in tag.** Add a definition to `smf.rs`, and a line to `FORMS` if the forms that follow from its arguments are not what an editor should insert. Prefer declared output. A `Builtin` kind is only for output that depends on context, and must also be declared in `smf::vocabulary`. Then add golden cases, a row in the README's table (a test asks for it) and raise `RENDER_VERSION`.

**Change existing output.** Raise `RENDER_VERSION`, run the golden tests with `UPDATE_GOLDEN=1` and read the difference. The maintainers then run it over real posts, to see what happens to them.

**Add an argument type.** Add it to `ArgType`, to `accept` in `value.rs`, to `describe_arg` and `sample` in `describe.rs`, to `arg_type` in `python/src/tags.rs`, and to the `ArgType` alias in `_tags.py`. Say in `check_attr` whether it may be used in a style.

**Change the grammar.** Change the lexer, then look at `write.rs`: everything it writes must still be read as intended. The fuzz target checks both and finds mistakes faster than reasoning does.
