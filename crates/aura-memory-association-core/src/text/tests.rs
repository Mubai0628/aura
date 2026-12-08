use super::*;
use std::collections::BTreeMap;
include!("../../resources/text_development_fixture.rs");
fn engine() -> TextEngine {
    TextEngine::bundled(TextConfig::default()).expect("fixture result")
}
#[test]
fn dictionary_dag_is_real_and_not_character_ngrams() {
    let e = engine();
    assert!(e.dictionary_words() > 300_000);
    let f = e.extract("", "南京市长江大桥附近进行自然语言研究。").expect("fixture result");
    let words: BTreeSet<_> = f.tokens.iter().map(|t| t.canonical.as_str()).collect();
    assert!(words.contains("南京市"));
    assert!(words.contains("长江大桥"));
    assert!(!words.contains("京市"));
    assert!(!words.contains("江大"));
}
#[test]
fn nfkc_lowercase_retains_original_utf8_offsets() {
    let e = engine();
    let body = "联系 Ｒｅｌｅａｓｅ 小组；Ｃａｆｅ\u{301} 与 ffi ﬁle；src/Memory.rs 和 crate::cache::reload()。";
    let f = e.extract("", body).expect("fixture result");
    for t in &f.tokens {
        assert_eq!(&body[t.span.start..t.span.end], t.surface);
        assert_eq!(normalize_surface(&t.surface), t.canonical)
    }
    assert!(f.tokens.iter().any(|t| t.canonical == "café"));
    assert!(f.tokens.iter().any(|t| t.canonical == "crate::cache::reload"));
    assert!(f.tokens.iter().any(|t| t.canonical == "src/memory.rs"));
    let special = "İstanbul I\u{0307}stanbul ＭｅｍｏｒｙＣａｃｈｅ";
    let f = e.extract("", special).expect("fixture result");
    for t in &f.tokens {
        assert_eq!(&special[t.span.start..t.span.end], t.surface);
        assert_eq!(normalize_surface(&t.surface), t.canonical)
    }
}
#[test]
fn managed_line_is_excluded_but_narrative_is_not() {
    let e = engine();
    let before = "联系周岚确认预算。\n";
    let after = format!("{before}相关：[[secret/target.md]] [[other.md|另一个]]\n");
    let a = e.extract("", before).expect("fixture result");
    let b = e.extract("", &after).expect("fixture result");
    assert_eq!(a.content_fingerprint, b.content_fingerprint);
    assert_eq!(a.unique_terms(), b.unique_terms());
    let prose = e.extract("", "相关：这里是重要事实，周岚喜欢绘画。\n").expect("fixture result");
    assert!(prose.excluded_ranges.is_empty());
    assert_eq!(b.excluded_ranges.len(), 1);
    let no_newline = e.extract("", "由周岚负责预算。").expect("fixture result");
    let appended = e.extract("", "由周岚负责预算。\n相关：[[x.md]]\n").expect("fixture result");
    assert_eq!(no_newline.content_fingerprint, appended.content_fingerprint);
    let quoted_example = "```markdown\n相关：[[example.md]]\n```\n";
    assert!(strip_managed_wikilink_lines(quoted_example).1.is_empty());
}
#[test]
fn codeblock_only_engineering_never_name_rules() {
    let body = "```rust\n// 由周岚负责星河项目\nlet x = crate::memory::reload();\n```\n";
    let f = engine().extract("", body).expect("fixture result");
    assert!(f.rare_seeds.is_empty());
    assert!(f.tokens.iter().all(|t| t.kind.is_engineering()));
    assert!(f.tokens.iter().any(|t| t.canonical == "crate::memory::reload"));
    let indented =
        engine().extract("", "    由周岚负责星河项目 src/cache.rs\n").expect("fixture result");
    assert!(indented.rare_seeds.is_empty());
    assert!(indented.tokens.iter().all(|t| t.kind.is_engineering()));
    let long_fence =
        engine().extract("", "````rust\n```\n由周岚负责\n````\n").expect("fixture result");
    assert!(long_fence.rare_seeds.is_empty());
}
#[test]
fn rare_names_and_compound_spacing_have_evidence() {
    let e = engine();
    let a = e.extract("", "由周岚负责预算。联系 Release小组讨论上线。").expect("fixture result");
    let b = e.extract("", "周岚喜欢摄影。Release 小组负责文档。").expect("fixture result");
    let mut df = VaultDf::new(4);
    df.upsert(1, &a).expect("fixture result");
    df.upsert(2, &b).expect("fixture result");
    let ra = identify_rare(&a, &df, &RarityConfig::default()).expect("fixture result");
    let rb = identify_rare(&b, &df, &RarityConfig::default()).expect("fixture result");
    for name in ["周岚", "release小组"] {
        assert!(ra.mentions.iter().any(|m| m.canonical == name), "{name}");
        assert!(rb.mentions.iter().any(|m| m.canonical == name), "{name}");
    }
}
#[test]
fn df_is_per_document_idempotent_and_reversible() {
    let e = engine();
    let a = e.extract("", "由周岚负责预算，周岚喜欢摄影。").expect("fixture result");
    let b = e.extract("", "找沈烨讨论花园。").expect("fixture result");
    let mut d = VaultDf::new(1);
    let mut other = VaultDf::new(2);
    d.upsert(7, &a).expect("fixture result");
    assert_eq!(d.frequency("周岚"), 1);
    let epoch = d.epoch();
    assert!(!d.upsert(7, &a).expect("fixture result").documents_changed);
    assert_eq!(d.epoch(), epoch);
    other.upsert(7, &b).expect("fixture result");
    assert_eq!(other.frequency("周岚"), 0);
    d.upsert(7, &b).expect("fixture result");
    assert_eq!(d.frequency("周岚"), 0);
    assert_eq!(d.frequency("沈烨"), 1);
    d.remove(7);
    assert_eq!(d.document_count(), 0);
    assert_eq!(d.term_count(), 0);
    assert!(!d.remove(7).documents_changed);
}
#[test]
fn common_threshold_scales_and_common_names_are_not_rare() {
    assert_eq!(common_df_threshold(1_000), 64);
    assert_eq!(common_df_threshold(10_000), 200);
    let e = engine();
    let f = e.extract("", "由周岚负责服务器配置问题。").expect("fixture result");
    let mut d = VaultDf::new(1);
    for i in 0..100 {
        d.upsert(i, &f).expect("fixture result");
    }
    let r = identify_rare(&f, &d, &RarityConfig::default()).expect("fixture result");
    assert!(r.mentions.is_empty());
    assert!(r.common_terms.iter().any(|x| x.canonical == "周岚"));
    assert!(
        !f.tokens
            .iter()
            .any(|x| ["用户", "服务器", "问题", "配置"].contains(&x.canonical.as_str()))
    );
}
#[test]
fn errors_and_truncation_are_explicit() {
    let cfg = TextConfig { max_tokens: 1, ..Default::default() };
    let e = TextEngine::bundled(cfg).expect("fixture result");
    assert!(e.extract("", "南京市长江大桥自然语言").expect("fixture result").truncated);
    assert_eq!(
        e.extract("", &"x".repeat(1_048_577)).expect_err("invalid fixture input"),
        TextError::InputTooLarge
    );
}
#[test]
#[ignore = "public development diagnostics; labels were visible during development"]
fn development_rare_mention_probe() {
    let e = engine();
    let mut dfs = BTreeMap::new();
    let mut features = vec![];
    for (i, (_, variant, title, body, _)) in DEV_CASES.iter().enumerate() {
        let f = e.extract(title, body).expect("fixture result");
        dfs.entry(*variant)
            .or_insert_with(|| VaultDf::new(*variant as u64))
            .upsert(i as u64, &f)
            .expect("fixture result");
        features.push(f);
    }
    let (mut tp, mut fp, mut fn_) = (0, 0, 0);
    for (i, (id, variant, _, body, gold)) in DEV_CASES.iter().enumerate() {
        let r = identify_rare(&features[i], &dfs[variant], &RarityConfig::default())
            .expect("fixture result");
        let predicted: BTreeSet<_> =
            r.mentions.iter().map(|m| (m.canonical.as_str(), m.span.start, m.span.end)).collect();
        let expected: BTreeSet<_> = gold.iter().copied().collect();
        for m in &r.mentions {
            assert_eq!(&body[m.span.start..m.span.end], m.surface);
            assert_eq!(m.span.field, TextField::Body);
        }
        tp += predicted.intersection(&expected).count();
        fp += predicted.difference(&expected).count();
        fn_ += expected.difference(&predicted).count();
        if *variant == 0 && predicted != expected {
            println!("TEXT_DEV_MISMATCH {id} predicted={predicted:?} gold={expected:?}");
        }
    }
    println!(
        "TEXT_DEVELOPMENT profile={} version={} cases={} TP={tp} FP={fp} FN={fn_} precision={} recall={}",
        e.profile_id(),
        TEXT_ALGORITHM_VERSION,
        DEV_CASES.len(),
        tp as f64 / (tp + fp).max(1) as f64,
        tp as f64 / (tp + fn_).max(1) as f64
    );
}
#[test]
#[ignore = "isolated 1 MiB A0/A1/DF stress probe, not end-to-end latency"]
fn one_mib_text_and_df_probe() {
    use std::time::Instant;
    let start = Instant::now();
    let e = engine();
    let dictionary_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "TEXT_STARTUP dictionary_words={} dictionary_ms={dictionary_ms:.3}",
        e.dictionary_words()
    );
    let limit = 1_048_576;
    let mut engineering = String::new();
    let mut id = 0;
    while engineering.len() < limit {
        engineering.push_str(&format!("module_{id:06}::entry_{id:06} paths/{id:06}.rs "));
        id += 1
    }
    engineering.truncate(limit);
    let mut chinese = "南京市长江大桥自然语言研究由周岚负责。".repeat(limit / 57 + 2);
    while chinese.len() > limit {
        chinese.pop();
    }
    let combining = format!("a{}", "\u{0315}\u{0300}".repeat((limit - 1) / 4));
    for (name, body) in
        [("engineering", engineering), ("han", chinese), ("combining_marks", combining)]
    {
        let mut times = vec![];
        let mut df_times = vec![];
        let mut tokens = 0;
        let mut terms = 0;
        let mut partial = false;
        for _ in 0..3 {
            let begin = Instant::now();
            let f = e.extract("", &body).expect("fixture result");
            times.push(begin.elapsed().as_secs_f64() * 1000.0);
            for t in &f.tokens {
                assert!(body.is_char_boundary(t.span.start) && body.is_char_boundary(t.span.end));
                assert_eq!(&body[t.span.start..t.span.end], t.surface);
            }
            for m in &f.rare_seeds {
                assert_eq!(&body[m.span.start..m.span.end], m.surface);
            }
            tokens = f.tokens.len();
            terms = f.unique_terms().len();
            partial = f.truncated;
            let mut d = VaultDf::new(1);
            let begin = Instant::now();
            d.upsert(1, &f).expect("fixture result");
            let inserted = begin.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(d.term_count(), terms);
            assert!(d.snapshot().frequencies.values().all(|v| *v == 1));
            let begin = Instant::now();
            d.remove(1);
            let removed = begin.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(d.term_count(), 0);
            df_times.push((inserted, removed));
        }
        times.sort_by(f64::total_cmp);
        println!(
            "TEXT_1MIB name={name} bytes={} samples=3 extract_p50_ms={:.3} extract_observed_max_ms={:.3} tokens={tokens} unique_terms={terms} truncated={partial} df_insert_remove_ms={df_times:?}",
            body.len(),
            times[1],
            times[2]
        );
    }
}
