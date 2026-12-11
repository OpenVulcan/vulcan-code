//! Restart acceptance against a persisted oversized VMM vector mutation.
//! 使用已持久化的超限 VMM 向量变更验证重启恢复。

use super::*;

/// Verifies that startup can recover a prepared multi-batch snapshot and reopen its committed result.
/// 验证启动能够恢复处于准备状态的多批次快照，并重新加载其提交结果。
#[test]
fn restart_recovers_prepared_oversized_vector_write() {
    run_on_engine_stack("vmm-vector-batch-recovery", || async {
        // Both restarts open independent controllers against the same isolated SQLite and LanceDB files.
        // 两次重启均使用独立控制器打开同一组隔离的 SQLite 和 LanceDB 文件。
        let (_temporary, controller) = isolated_controller().await;
        let reopen = || {
            HostRuntimeHandle::new_for_test(HostRuntimeMetadata {
                data_root: controller.data_root.clone(),
                sqlite_path: controller.sqlite_path.clone(),
                sqlite_binding_id: controller.sqlite_binding_id.clone(),
                system_statistics_sqlite_path: controller.system_statistics_sqlite_path.clone(),
                system_statistics_sqlite_binding_id: controller
                    .system_statistics_sqlite_binding_id
                    .clone(),
            })
        };
        let data_plane = bootstrap_vmm_data_plane(&controller)
            .await
            .expect("initial data plane");

        // Generate realistic dense rows whose legacy single JSON array exceeds the production limit.
        // 生成与真实稠密向量形态一致的记录，使旧版单一 JSON 数组超过生产上限。
        let dimension = 3072_u32;
        let embedding = (1..=dimension)
            .map(|coordinate| coordinate as f32 / dimension as f32)
            .collect::<Vec<_>>();
        let before = InMemoryStorage::new().snapshot();
        let mut after = before.clone();
        after.storage_version += 1;
        after.dataset.memories = (0..288)
            .map(|index| {
                let mut memory = indexed_memory(index, "recovery-scope");
                memory.embedding = Some(embedding.clone());
                memory
            })
            .collect();

        // Persist the same vector binding and journal shape written before the old single upsert.
        // 持久化旧版单次写入前创建的同一向量绑定和账本结构。
        let binding = data_plane
            .ensure_vector_space(
                "test-generation",
                dimension,
                r#"{"fixture":"batch-recovery"}"#,
            )
            .await
            .expect("durable vector binding");
        let operation_id = "previous-version-pending-vector-write";
        data_plane
            .prepare_core_mutation(&NativeVmmCoreMutation {
                operation_id: operation_id.to_owned(),
                mutation_kind: "fixture-vector-write".to_owned(),
                state: VMM_CORE_MUTATION_PREPARED.to_owned(),
                before_snapshot_json: serde_json::to_string(&before).expect("before snapshot"),
                after_snapshot_json: serde_json::to_string(&after).expect("after snapshot"),
                result_json: "null".to_owned(),
            })
            .await
            .expect("durable prepared mutation");

        // An earlier physical write for one ID must be replaced by the journaled after-state.
        // 同一 ID 已经落盘的向量须由账本内的操作后状态覆盖。
        let mut records = vector_records(&after).expect("normalized physical rows");
        let mut existing = records
            .get_mut(&(binding.vector_space_id.clone(), dimension))
            .expect("single physical space")
            .swap_remove(0);
        existing.vector.fill(0.0);
        existing.vector[0] = 1.0;
        data_plane
            .upsert_vectors(&binding, &[existing])
            .await
            .expect("partly applied physical state");
        drop(records);
        drop(data_plane);
        controller.local.shutdown();

        // Verify forward recovery reads through the same boot entry point as the service.
        // 通过服务使用的同一启动入口验证向前恢复。
        let restarted = reopen();
        let data_plane = bootstrap_vmm_data_plane(&restarted)
            .await
            .expect("reopened data plane");
        let runtime = NativeVmmCoreRuntime::bootstrap(
            Arc::new(vulcan_ai_contract::test_support::MockHostAiPort::new()),
            data_plane.clone(),
        )
        .await
        .expect("startup recovers the prepared operation");
        assert_eq!(
            runtime.storage_snapshot().expect("recovered snapshot"),
            after
        );
        let completed = data_plane
            .load_core_mutation(operation_id)
            .await
            .expect("read recovered mutation")
            .expect("durable completed entry");
        assert_eq!(completed.state, VMM_CORE_MUTATION_COMPLETED);
        assert!(completed.before_snapshot_json.is_empty());
        assert!(completed.after_snapshot_json.is_empty());
        drop(runtime);
        drop(data_plane);
        restarted.local.shutdown();

        // A second boot hydrates all vector IDs from LanceDB and has no unfinished mutation to replay.
        // 第二次启动从 LanceDB 读取全部向量 ID，账本已经完成。
        let restarted = reopen();
        let data_plane = bootstrap_vmm_data_plane(&restarted)
            .await
            .expect("completed data plane");
        let runtime = NativeVmmCoreRuntime::bootstrap(
            Arc::new(vulcan_ai_contract::test_support::MockHostAiPort::new()),
            data_plane.clone(),
        )
        .await
        .expect("startup hydrates the committed vectors");
        let expected_vector = normalize_vector(&embedding).expect("expected physical vector");
        let hydrated = runtime.storage_snapshot().expect("hydrated snapshot");
        assert_eq!(hydrated.without_embeddings(), after.without_embeddings());
        assert!(
            hydrated
                .dataset
                .memories
                .iter()
                .all(|memory| { memory.embedding.as_deref() == Some(expected_vector.as_slice()) })
        );
        assert!(
            data_plane
                .list_unfinished_core_mutations()
                .await
                .unwrap()
                .is_empty()
        );
    });
}
