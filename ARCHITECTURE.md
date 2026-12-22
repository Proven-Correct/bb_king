# Architecture

A pickup guide for someone new to this code. How to use the library is in the [README](README.md), and the reasons for its shape are in [THEORY.md](THEORY.md). The interface contract, the requirements and the decision records are kept in the maintainers' repository.

## Map

| Path | Role |
|---|---|
| `crates/bb_king/src/dialect.rs` | Tag definitions as data, all checks on them, the output vocabulary |
| `.../smf.rs` | The built-in tags, as a table of definitions |
| `.../value.rs` | Argument types and the URL policy: what an author's value may be |
| `.../lex.rs` | Passes 1 and 2: verbatim regions, then tokens |
| `.../parse.rs` | Passes 3 and 4: pairing, then the tree |
| `.../tree.rs` | The document and its nodes |
| `.../html.rs` | HTML, through a writer that cannot be given markup |
| `.../callback.rs` | Tags rendered by host code, held to what they declared |
| `.../text.rs` | Plain text |
| `.../inspect.rs`, `mention.rs` | Mentions and quotes; the one rule for `@name` |
| `.../write.rs` | `escape`, `quote`, `to_bbcode`, `rewrite_quotes` |
| `.../describe.rs` | The JSON description for editors |
| `crates/bb_king/tests/golden/` | Exact outputs, read by the Rust and the Python suite |
| `python/src/` | `bb_king._native`, the PyO3 module. Converts types only |
| `python/bb_king/` | The importable package: tag classes, stubs, `py.typed` |
| `fuzz/` | The fuzz target. Outside the workspace: it needs nightly |
| `scripts/check.sh` | Every gating check, in the form CI runs it |

## How a post is parsed

1. **Verbatim index.** For each verbatim tag name, find every opening and closing tag and work out where content starting at each would end.
2. **Lex.** Left to right, turn the source into tokens. A verbatim tag is one token, content included.
3. **Pair.** One stack per tag name gives each opening tag its partner.
4. **Build.** An explicit stack of open nodes. A tag becomes a node only if its partner lies in the same enclosing node, its parent allows it and there is room below the nesting limit. Otherwise it is text.

Lists, tables and rows find where their parts start when they open. Content outside a part gets an implied one, so renderers never see a bare list or row.

## Invariants, and the tests that hold them

| Invariant | Test |
|---|---|
| Pairing is the rule Agora has: nearest closing tag at the same nesting count | `tests/parse.rs` `pairs_tags_as_agora_does` |
| Work is linear. A failed reading of a tag is never repeated from the same key, each token is visited once for its nearest block, and verbatim content is never scanned for the tag around it | `tests/parse.rs` `work_grows_with_the_input_and_no_faster`, `steps_are_bounded_for_any_input` |
| The tree is never deeper than the limit, so code that reads it may recurse; the parser itself does not | `nesting_limit`, `deep_nesting_does_not_use_the_thread_stack` |
| Parsing the HTML again gives the tree that was written, inside the vocabulary | `tests/html.rs` `output_is_well_formed_and_in_the_vocabulary`, and for registered tags `tests/extend.rs` `generated_dialects_keep_every_promise` |
| nh3 configured from the vocabulary keeps everything | `python/tests/test_properties.py` |
| Canonical BBCode parses to an equal document | `tests/write.rs` `canonical_form_round_trips` |
| A built quote is one quote, whatever is in it or after it | `tests/write.rs` `a_quote_is_one_quote` |
| Built-in output changes only with `RENDER_VERSION` | `tests/golden.rs` |

## Landmines

- A tag as typed may be read differently when text is added after it: an unfinished `"` can find a partner. Code that puts BBCode together must use canonical opening tags (`write.rs`).
- An HTML element that hosts may use must stay where it is written in every parser. That is why `p` and table parts are not in `HOST_ELEMENTS`.
- After changing built-in output, raise `RENDER_VERSION` and run the golden tests with `UPDATE_GOLDEN=1`. Form identifiers in `tests/golden/describe.json` are part of the interface.
- `panic = "unwind"` in the release profile is required: the binding turns panics into `InternalError`.
- `.cargo/config.toml` sets `PYO3_BUILD_EXTENSION_MODULE`. Without it, a plain `cargo build --workspace` tries to link libpython.
- uv may pick an x86_64 Python on an Apple silicon machine. `.python-version` names a version whose installed build is arm64 on the development machine.
- The SMF dumps contain real people's posts. They are read from outside the repository, and no text from them is committed or printed.
