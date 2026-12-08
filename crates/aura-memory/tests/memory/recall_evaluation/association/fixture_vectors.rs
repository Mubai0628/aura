use aura_memory_embedding::{
    EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::Arc;

pub(super) fn source() -> Arc<dyn EmbeddingSource> {
    Arc::new(
        DeterministicSource::new("association-fixture", 8, 2048, |input: EmbeddingInput<'_>| {
            let topics = [
                ("# 称呼偏好", ["名字", "称呼", "怎么叫我"]),
                ("sealed artifact digest", ["部署", "deploy", "部署"]),
                ("霁榆栈", ["导出", "PDF", "页眉"]),
                ("首列保留批次编号", ["opalfinch-ledger.tsv", "UTF-8", "opalfinch-ledger.tsv"]),
                ("# 文档样式", ["Document style", "文档样式", "Document style"]),
                ("明确更正 B", ["题名规范", "更正 B", "题名规范"]),
                ("Quartz", ["Quartz", "交接码", "Quartz"]),
            ];
            let topic = topics.iter().position(|(note, queries)| match input.kind {
                EmbeddingKind::Note => input.text.contains(note),
                EmbeddingKind::Query => queries.iter().any(|word| input.text.contains(word)),
            });
            let mut vector = vec![0.0; 8];
            if let Some(topic) = topic {
                vector[topic] = 1.0;
            } else {
                vector[7] = if matches!(input.kind, EmbeddingKind::Note) { 1.0 } else { -1.0 };
            }
            Ok(vector)
        })
        .expect("fixture embedding space"),
    )
}
