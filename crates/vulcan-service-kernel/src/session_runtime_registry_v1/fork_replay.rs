//! Request-time recovery for legacy fork checkpoints.
//! 旧版分叉检查点的请求时恢复。

use super::*;
use vulcan_workspace_store::workspace_store::publish_fork_replay_session_v1;

impl SessionHandle {
    /// Returns the indexed source identity for an idle and unchecked fork generation.
    /// 返回空闲且未检查的分叉代次所对应的索引来源身份。
    pub(crate) fn unchecked_fork_replay_origin(
        &self,
    ) -> Result<Option<String>, SessionRuntimeError> {
        self.read(|document| {
            if document.active_turn().is_some_and(|turn| !turn.closed)
                || self.checked_fork_replay_generation.load(Ordering::Relaxed)
                    == document.segment_generation()
            {
                return None;
            }
            document
                .metadata
                .fork_origin
                .as_ref()
                .map(|origin| origin.source_session_id.clone())
        })
    }

    /// Repairs the legacy prefix from the optional indexed `source` before opening a new Turn.
    /// 在开启新回合之前，从可选的索引 `source` 修复旧版前缀。
    /// Returns after durable publication and strict reload, or keeps the current generation when no exact source is usable.
    /// 可靠发布并严格重载后返回。没有可用的精确来源时沿用当前代次。
    pub(crate) fn recover_fork_replay(
        &self,
        source: Option<&SessionV1StorageLocator>,
    ) -> Result<(), SessionRuntimeError> {
        let _writer = self
            .writer
            .lock()
            .map_err(|_| SessionRuntimeError::WriterLockPoisoned)?;
        let _publisher = self
            .mutation_publisher
            .lock()
            .map_err(|_| SessionRuntimeError::MutationPublisherLockPoisoned)?;
        self.ensure_admitted(SessionMutationAdmission::RootTurn)?;
        let Some(origin) = self.unchecked_fork_replay_origin()? else {
            return Ok(());
        };
        let (revision, generation) =
            self.read(|document| (document.memory_revision(), document.segment_generation()))?;
        let Some(source) = source.filter(|source| source.session_id() == origin) else {
            // A fork remains independently readable when its source has been removed.
            // 来源已移除时，分叉仍可独立读取。
            self.checked_fork_replay_generation
                .store(generation, Ordering::Relaxed);
            return Ok(());
        };

        // Recover only from a current full snapshot while this process owns child publication.
        // 仅从当前完整快照恢复，并由本进程持有分叉的发布权。
        self.flush_through_with_writer_and_publisher_locked(revision)?;
        self.ensure_not_quarantined()?;
        let locator = self.storage_locator()?;
        // Reading the full prefix is required for repair. Requests still validate their own retained window.
        // 修复需要读取完整前缀。请求继续按自身保留窗口执行校验。
        let current = match load_session_v1_full(&locator) {
            Ok(current) => current,
            Err(error) => {
                tracing::warn!(session_id = %self.session_id(), %error, "Cannot read legacy fork replay history");
                return Ok(());
            }
        };
        if current.document.memory_revision() != revision
            || current.metadata.segment_generation != generation
        {
            return Err(SessionRuntimeError::GenerationResidentMismatch {
                resident_revision: revision,
                durable_revision: current.document.memory_revision(),
                resident_generation: generation,
                durable_generation: current.metadata.segment_generation,
            });
        }
        if !current.document.fork_needs_replay_recovery()? {
            self.checked_fork_replay_generation
                .store(generation, Ordering::Relaxed);
            return Ok(());
        }

        // A source failure affects recovery eligibility only. A route that can use this fork remains available.
        // 来源失败只影响恢复资格。能够使用当前分叉的路由仍然可用。
        let restored = load_session_v1_full(source)
            .map_err(SessionRuntimeError::from)
            .and_then(|loaded| {
                current
                    .document
                    .build_fork_replay_recovery(&loaded.document)
                    .map_err(SessionRuntimeError::from)
            });
        let output = match restored {
            Ok(Some(output)) => output,
            Ok(None) => {
                self.checked_fork_replay_generation
                    .store(generation, Ordering::Relaxed);
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(session_id = %self.session_id(), %error, "Cannot prove legacy fork replay recovery");
                // A failed source read can be transient. Leave the generation eligible for a later attempt.
                // 读取来源可能瞬态失败。保留此代次后续重试资格。
                return Ok(());
            }
        };
        let published = publish_fork_replay_session_v1(&locator, &current.metadata, &output)?;
        let reloaded = load_session_v1_full(&locator);
        let document = match reloaded {
            Ok(reloaded)
                if reloaded.metadata == published
                    && reloaded.document.events() == output.events.as_slice() =>
            {
                reloaded.document
            }
            result => {
                let detail = match result {
                    Ok(_) => String::from(
                        "fork replay recovery reload disagrees with the verified publication",
                    ),
                    Err(error) => error.to_string(),
                };
                let reason = SessionQuarantineReason::GenerationReloadRejected { detail };
                self.enter_quarantine(reason.clone())?;
                return Err(SessionRuntimeError::SessionQuarantined {
                    session_id: self.session_id(),
                    reason,
                });
            }
        };
        // The restored checkpoints preserve revision, event IDs, and the continuation frontier.
        // 恢复的检查点保留修订、事件 ID 和续接前沿。
        *self
            .document
            .lock()
            .map_err(|_| SessionRuntimeError::DocumentLockPoisoned)? = document;
        self.checked_fork_replay_generation
            .store(published.segment_generation, Ordering::Relaxed);
        Ok(())
    }
}
