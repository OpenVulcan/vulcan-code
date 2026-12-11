//! Real VMM vector recovery, incremental writes and recall parity tests.
//! 真实 VMM 向量恢复、增量写入及召回一致性测试。

use super::*;

/// Writes one old-format prepared record using `before` and `after` as its exact recovery facts.
/// 使用操作前后快照作为准确恢复事实，写入一条旧格式准备记录。
/// Returns after the journal entry for `operation_id` is durable in `data_plane`.
/// 操作标识对应的恢复账本记录在数据平面耐久后返回。
async fn prepare_legacy_vector_mutation(
    data_plane: &VmmDataPlaneHandle,
    operation_id: &str,
    before: &StorageSnapshot,
    after: &StorageSnapshot,
) {
    data_plane
        .prepare_core_mutation(&NativeVmmCoreMutation {
            operation_id: operation_id.to_owned(),
            mutation_kind: "fixture-vector-write".to_owned(),
            state: VMM_CORE_MUTATION_PREPARED.to_owned(),
            before_snapshot_json: serde_json::to_string(before).expect("before snapshot"),
            after_snapshot_json: serde_json::to_string(after).expect("after snapshot"),
            result_json: "null".to_owned(),
        })
        .await
        .expect("durable prepared mutation");
}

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
        prepare_legacy_vector_mutation(&data_plane, operation_id, &before, &after).await;

        // An earlier physical write for one ID must be replaced by the journaled after-state.
        // 同一 ID 已经落盘的向量须由账本内的操作后状态覆盖。
        let mut records =
            changed_vector_records(&before, &after).expect("normalized physical rows");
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

        // The same legacy record format also covers a small edit to an already oversized committed space.
        // 同一旧记录格式也适用于在已提交的超限向量空间里只修改少量记录。
        let mut updated = hydrated.clone();
        updated.storage_version += 1;
        let mut edited_vector = embedding.clone();
        edited_vector.reverse();
        let changed_id = indexed_memory(1, "recovery-scope").id;
        let changed = updated
            .dataset
            .memories
            .iter_mut()
            .find(|memory| memory.id == changed_id)
            .expect("existing vector to update");
        changed.embedding = Some(edited_vector.clone());
        let changed_ids = [changed_id.to_string()];
        let pending_id = "previous-version-pending-incremental-vector-write";
        prepare_legacy_vector_mutation(&data_plane, pending_id, &hydrated, &updated).await;
        drop(runtime);
        drop(data_plane);
        restarted.local.shutdown();

        // Boot must replay the one edited vector and retain the other committed vectors.
        // 启动须重放唯一被编辑的向量，并保留其余已提交向量。
        let restarted = reopen();
        let data_plane = bootstrap_vmm_data_plane(&restarted)
            .await
            .expect("edited data plane");
        let runtime = NativeVmmCoreRuntime::bootstrap(
            Arc::new(vulcan_ai_contract::test_support::MockHostAiPort::new()),
            data_plane.clone(),
        )
        .await
        .expect("startup recovers the old record on an existing space");
        assert_eq!(
            runtime.storage_snapshot().expect("edited snapshot"),
            updated
        );
        let current = data_plane
            .load_vectors(&binding, &changed_ids)
            .await
            .expect("persisted edited vector");
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].vector, normalize_vector(&edited_vector).unwrap());
        assert_eq!(
            data_plane
                .load_core_mutation(pending_id)
                .await
                .unwrap()
                .unwrap()
                .state,
            VMM_CORE_MUTATION_COMPLETED
        );
    });
}

/// Verifies writes depend on the physical projection and leave metadata-only edits outside it.
/// 验证写入取决于物理投影，纯记忆元数据变更不会进入该投影。
#[test]
fn vector_writes_follow_physical_changes() {
    // Start with durable vectors, then exercise changes to text, embeddings, visibility and space.
    // 从耐久向量出发验证文本、嵌入、可见性和向量空间的变化。
    let mut before = InMemoryStorage::new().snapshot();
    before.dataset.memories = (0..5)
        .map(|index| {
            let mut memory = indexed_memory(index, "write-scope");
            memory.embedding = Some(vec![1.0, 0.0]);
            memory
        })
        .collect();
    let mut after = before.clone();
    let mut memories = after.dataset.memories.drain(..);
    let mut text_edit = memories.next().expect("text fixture");
    let mut vector_edit = memories.next().expect("vector fixture");
    let mut scope_edit = memories.next().expect("scope fixture");
    let mut space_edit = memories.next().expect("space fixture");
    drop(memories);
    text_edit.summary = "Edited text".to_owned();
    vector_edit.embedding = Some(vec![0.0, 1.0]);
    scope_edit.scope_id = ScopeId::new("relocated-scope").expect("scope");
    space_edit.vector_space_id = Some(VectorSpaceId::new("new-generation").expect("space"));
    let mut created = indexed_memory(5, "write-scope");
    created.embedding = Some(vec![1.0, 0.0]);
    let expected_ids =
        [&vector_edit, &scope_edit, &space_edit, &created].map(|memory| memory.id.to_string());
    after.dataset.memories = vec![text_edit, vector_edit, scope_edit, space_edit, created];

    // Re-running the same durable comparison yields identical writes and preserves the deletion set.
    // 重算同一耐久快照差异会得到相同的写入行和删除范围。
    let writes = changed_vector_records(&before, &after).expect("vector changes");
    let ids = writes
        .values()
        .flatten()
        .map(|row| row.memory_id.as_str())
        .collect::<BTreeSet<_>>();
    assert_eq!(ids, expected_ids.iter().map(String::as_str).collect());
    assert_eq!(writes, changed_vector_records(&before, &after).unwrap());
    assert!(changed_vector_records(&after, &after).unwrap().is_empty());
    assert_eq!(
        snapshot_vector_keys(&before)
            .difference(&snapshot_vector_keys(&after))
            .count(),
        2
    );
}

/// Compares the complete former recall pipeline with native scoring over multiple batches and query vectors.
/// 比较原完整召回流程与跨多批次、多查询向量的原生评分流程。
#[test]
fn batched_recall_preserves_candidates_order_and_exact_scores() {
    run_on_engine_stack("vmm-recall-score-parity", || async {
        // One vector space has enough candidates for several native batches and includes an excluded scope.
        // 同一向量空间包含足够多的候选以跨多个原生批次，以及一个须排除的作用域。
        let (_temporary, controller) = isolated_controller().await;
        let data_plane = bootstrap_vmm_data_plane(&controller)
            .await
            .expect("data plane");
        let runtime = NativeVmmCoreRuntime::bootstrap(
            Arc::new(vulcan_ai_contract::test_support::MockHostAiPort::new()),
            data_plane.clone(),
        )
        .await
        .expect("native runtime");
        let visible = "recall-visible";
        let before = runtime.storage_snapshot().expect("empty snapshot");
        let mut after = before.clone();
        after.dataset.memories = (0..270)
            .map(|index| {
                let scope = if index < 250 {
                    visible
                } else {
                    "recall-hidden"
                };
                let mut memory = indexed_memory(index, scope);
                memory.embedding = Some(vec![
                    (index % 17) as f32 - 8.0,
                    (index % 13) as f32 - 6.0,
                    1.0,
                ]);
                memory
            })
            .collect();
        let binding = data_plane
            .ensure_vector_space("test-generation", 3, r#"{"fixture":"recall-parity"}"#)
            .await
            .expect("recall vector binding");
        runtime
            .host
            .persist_prepared_storage_transition("recall-fixture", "test", &before, &after, &())
            .await
            .expect("persist recall fixture");

        // The original full-vector query supplies the score oracle for each physical candidate.
        // 原始完整向量查询为每个物理候选项提供评分对照。
        let queries = vec![vec![0.6, 0.9, 1.3], vec![-0.25, 1.0, 0.4]];
        let filter = VmmVectorSearchFilter {
            subject_id: "subject".to_owned(),
            visible_scope_ids: vec![visible.to_owned()],
            candidate_scope_ids: None,
            origin_session_source_id: None,
        };
        let mut legacy = BTreeMap::<String, f64>::new();
        for query in &queries {
            let rows = data_plane
                .search_vectors(&binding, normalize_vector(query).unwrap(), &filter)
                .await
                .expect("legacy full-vector results");
            assert_eq!(rows.len(), after.dataset.memories.len());
            for row in rows {
                let score = cosine_similarity(query, &row.vector).unwrap();
                let previous = legacy.entry(row.memory_id).or_insert(score);
                if score > *previous {
                    *previous = score;
                }
            }
        }
        let mut ranked = legacy.into_iter().collect::<Vec<_>>();
        ranked.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        let visible_ids = after
            .dataset
            .memories
            .iter()
            .filter(|memory| memory.scope_id.as_str() == visible)
            .map(|memory| memory.id.as_str())
            .collect::<BTreeSet<_>>();
        let expected = ranked
            .iter()
            .enumerate()
            .filter(|(_, (id, _))| visible_ids.contains(id.as_str()))
            .map(|(rank, (id, score))| (id.as_str(), score.to_bits(), rank as u32))
            .collect::<Vec<_>>();

        // The real recall path still applies authoritative visibility and merges exact scores across queries.
        // 真实召回路径继续应用权威可见性，并合并各个查询的精确分数。
        let scope = ScopeId::new(visible).unwrap();
        let query = StorageQuery::VectorCandidates {
            subject_id: SubjectId::new("subject").unwrap(),
            scope_access: ScopeAccess {
                write_scope: scope.clone(),
                visible_scopes: vec![scope],
            },
            queries: vec!["first".to_owned(), "second".to_owned()],
            query_embeddings: queries,
            vector_space_id: VectorSpaceId::new("test-generation").unwrap(),
            boundary: CandidateQueryBoundary {
                candidate_scope: None,
                session_recall_boundary: None,
            },
            limit: u32::try_from(expected.len()).unwrap(),
            expected_contract: vulcan_memorymesh_core::RetrievalPolicy::v1()
                .vector_contract
                .contract,
            now_ns: 10,
        };
        let HostEffectResult::StorageQuery(StorageQueryResult::VectorCandidates(result)) = runtime
            .host
            .execute_storage_query(&query)
            .await
            .expect("batched vector recall")
        else {
            panic!("expected vector candidates");
        };
        let actual = result
            .candidates
            .iter()
            .map(|candidate| {
                (
                    candidate.memory_id.as_str(),
                    candidate.score.raw_value.to_bits(),
                    candidate.physical_rank,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    });
}
