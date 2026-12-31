use super::*;

impl PersistenceCoordinator {
    /// An interrupted embedding attempt is never resumed. A subsequent call uses a fresh
    /// settings selection and receives its own audit record.
    pub fn cancel_interrupted_memory_embedding_attempts(&self) -> Result<(), PersistenceError> {
        let records = self.dispatch(|connection| {
            let mut statement = connection.prepare(
                "SELECT record_json FROM transport_attempts
                 WHERE state NOT IN ('completed', 'cancelled', 'failed')
                 AND json_extract(record_json, '$.request_evidence.operation_context.type') IN ('memory_embedding', 'memory_embedding_target', 'memory_import')",
            )?;
            Ok(statement.query_map([], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?)
        })?;
        for json in records {
            let mut attempt: TransportAttemptRecord = serde_json::from_str(&json)?;
            let (TransportOperationContext::MemoryEmbedding { correlation_id, .. }
            | TransportOperationContext::MemoryEmbeddingTarget { correlation_id, .. }
            | TransportOperationContext::MemoryImport { correlation_id, .. }) =
                &attempt.request_evidence.operation_context
            else {
                return Err(PersistenceError::InvalidRequest(
                    "memory embedding attempt context".into(),
                ));
            };
            attempt.state = TransportAttemptState::Cancelled;
            attempt.finished_at = Some(UtcTimestamp::now());
            self.cancel_transport_attempt(
                *correlation_id,
                &attempt,
                CancellationSource::CoreShutdown,
            )?;
        }
        Ok(())
    }
}
