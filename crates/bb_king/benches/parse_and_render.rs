//! Speed of parsing and of parsing plus rendering, for the shapes of input that matter.
//! CI records the results to show trends; they never fail a build.

use bb_king::{Dialect, HtmlOptions, parse};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use std::hint::black_box;

fn inputs() -> [(&'static str, String); 4] {
    [
        (
            "plain text",
            "The quick brown fox jumps over the lazy dog.\n".repeat(1400),
        ),
        (
            "tag-dense",
            "[quote=Al post=7][b]x[/b] [url=http://e.example/?a=1&b=2]y[/url]\n\
             [list][*]a[*][i]b[/i][/list][/quote] @bob [size=3]z[/size]\n"
                .repeat(450),
        ),
        (
            "deep nesting",
            "[b]".repeat(9000) + "x" + &"[/b]".repeat(9000),
        ),
        ("unclosed tags", "[b]".repeat(21000)),
    ]
}

fn bench(c: &mut Criterion) {
    let dialect = Dialect::default();
    for (name, source) in inputs() {
        let mut group = c.benchmark_group(name);
        group.throughput(Throughput::Bytes(source.len() as u64));
        group.bench_function("parse", |b| b.iter(|| parse(black_box(&source), &dialect)));
        group.bench_function("parse and render", |b| {
            b.iter(|| parse(black_box(&source), &dialect).to_html(&HtmlOptions::default()));
        });
        group.finish();
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
