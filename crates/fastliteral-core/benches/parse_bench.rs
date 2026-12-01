use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use fastliteral_core::parse_to_value;

fn make_nested_payload(depth_items: usize) -> String {
    let mut s = String::from("{");
    for i in 0..depth_items {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&format!(
            "'layer_{i}': {{'units': {}, 'lr': 0.0015, 'dropout': 0.1, 'active': True, 'shape': (None, {}, 512), 'tags': ['encoder', 'fp16']}}",
            64 + i * 8,
            128 + i
        ));
    }
    s.push('}');
    s
}

fn bench_parse_core(c: &mut Criterion) {
    let small = "(1, 'hello', True)";
    let nested = make_nested_payload(80);
    let strings = format!(
        "[{}]",
        (0..200)
            .map(|i| format!("'item_{i}_with_\\n_escape_and_unicode_\\u2014_payload'"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let numbers = format!(
        "[{}]",
        (0..400)
            .map(|i| format!("{}, {}.25, 1e-5, 0xdeadbeef", i * 1337 - 50000, i))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let cases = [
        ("small", small),
        ("nested", nested.as_str()),
        ("strings", strings.as_str()),
        ("numbers", numbers.as_str()),
    ];

    let mut group = c.benchmark_group("fastliteral_core");
    for (name, payload) in cases {
        group.throughput(Throughput::Bytes(payload.len() as u64));
        group.bench_function(name, |b| {
            b.iter(|| parse_to_value(black_box(payload)).expect("valid payload"))
        });
    }
    group.finish();
}

criterion_group!(benches, bench_parse_core);
criterion_main!(benches);
