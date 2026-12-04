use super::*;
use crate::{ExecutionKnowledgeAccessContext, ExecutionSessionGoalContext};
use vulcan_workspace_store::data_plane::{HostRuntimeHandle, HostRuntimeMetadata};

/// Uses the enabled in-memory route for tests that prepare real child model settings.
fn test_preparation_controller_config(system_prompt: &str) -> CoreControllerConfig {
    let mut config = build_test_controller_config(system_prompt);
    config.provider_id = String::from("openrouter");
    config.model_id = String::from("openai/gpt-5.6-sol");
    config
}

/// Builds a resolved TaskSession configuration for controller-config tests.
/// 为控制器配置测试构建已解析 TaskSession 配置。
fn test_resolved_config(
    base: &CoreControllerConfig,
    invocation: &TaskInvocationConfig,
) -> TaskSessionResolvedConfig {
    TaskSessionConfigResolver::resolve(TaskSessionConfigResolutionInput {
        global_default_config: SessionEffectiveConfig::default(),
        parent_config: Some(core_controller_config_to_effective_config(base)),
        profile: None,
        invocation: invocation.clone(),
    })
}

/// Builds one minimal parent execution request for task-session request tests.
/// 为 TaskSession 请求测试构建一份最小父级执行请求。
fn test_parent_execution_request(session_id: SessionId) -> ExecutionPreparationRequest {
    ExecutionPreparationRequest {
        session_id,
        session_storage_directory: None,
        execution_scope: ExecutionScope::MainSession {
            session_id: SessionNodeId::from(session_id),
        },
        runtime_policy: vulcan_session_core::ExecutionRuntimePolicy::main_session(),
        conversation_hook_turn_id: Some(String::from("test-hook-turn")),
        continuation_action_id: None,
        provider_request_continuation: None,
        execution_agent_id: Some(String::from("main")),
        agent_prompt_snapshot: None,
        dedicated_session: None,
        // Running parents carry their active route, matching the controller config fixture.
        // 运行中的父请求携带其当前路由，与控制器配置夹具一致。
        provider_id_override: Some(String::from("provider")),
        model_id_override: Some(String::from("model")),
        connection_id_override: None,
        subagent_model_policy: None,
        provider_route_lease_identity: None,
        provider_tool_selections_override: Default::default(),
        provider_tool_media_understanding_selections_override: Default::default(),
        provider_tool_enabled_capabilities_override: Default::default(),
        provider_extension_target_sets_override: None,
        provider_extension_modes_override: None,
        subagent_prompt_context: None,
        session_title: String::from("Parent session"),
        workspace_path: String::from("D:\\openvulcan\\test-project"),
        project_id: None,
        project_shell_guard: None,
        prompt: String::from("parent prompt"),
        output_style_snapshot: None,
        provider_visible_agent_messages: Vec::new(),
        turn_start_mode: None,
        conversation_state: SessionConversationState::default(),
        context_compaction_policy: None,
        context_window_selection: None,
        context_budget_override: None,
        context_window_prefill_input_tokens: None,
        execution_mode: String::from("build"),
        temperature: None,
        session_request_options: Default::default(),
        reasoning_effort: ReasoningEffortLevel::High,
        tool_exposure_override: ToolExposureSnapshot::default(),
        captured_child_tool_admission: None,
        tool_request_rejection_reason: None,
        tool_request_rejection_all_tools: false,
        tool_request_rejection_tool_ids: Vec::new(),
        tool_request_hidden_tool_ids: Vec::new(),
        prompt_purpose: ExecutionPromptPurpose::UserTurn,
        prompt_skill_policy_override: Default::default(),
        project_prompt_skills: ProjectPromptSkillsConfiguration::default(),
        session_prompt_skill_overrides: BTreeMap::new(),
        context_injection: None,
        system_prompt_hook_blocks: Vec::new(),
        project_vmm: Default::default(),
        session_vmm: Default::default(),
        vmm_runtime_ready: true,
        boundary_events: Vec::new(),
        runtime_system_updates: Vec::new(),
        controller_runtime: None,
        native_goal_runtime: None,
        native_browser_runtime: None,
        native_agent_collaboration_runtime: None,
        supplemental_mcp_tools: Vec::new(),
        media_resource_runtime: None,
        knowledge_access: None,
        session_goal_context: None,
        session_plan_context: None,
        embedded_turn_usage_segments: Vec::new(),
    }
}

/// Returns the child-agent hard-disabled public tool ids expected by preparation tests.
/// 返回准备阶段测试期望的智能体硬禁用公开工具标识。
fn expected_child_forbidden_tool_ids() -> Vec<String> {
    vulcan_session_core::child_agent_forbidden_tool_ids()
        .iter()
        .map(|tool_id| (*tool_id).to_string())
        .collect()
}

/// Captured child settings preserve actual inheritance and normalized routing through serialization.
/// 捕获的子设置在序列化后保留真实继承结果和规范化路由。
#[test]
fn child_profile_capture_freezes_actual_request_settings() {
    // Policy inputs deliberately differ from the constructed request's inherited settings.
    // 策略输入故意与构造完成请求的继承设置不同。
    let mut resolved = SessionEffectiveConfig::default();
    resolved.provider_model.model_id = Some(String::from("qualified-provider/model"));
    resolved.prompt_skills.enabled = vec![String::from("stale-skill")];
    resolved.context_compaction.context_budget = Some(32_000);
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.provider_id_override = Some(String::from("qualified-provider"));
    request.model_id_override = Some(String::from("model"));
    request.execution_mode = String::from("review");
    request.reasoning_effort = ReasoningEffortLevel::XHigh;
    request.session_prompt_skill_overrides.insert(
        String::from("inherited"),
        PersistedPromptSkillState::Enabled,
    );
    request.session_prompt_skill_overrides.insert(
        String::from("disabled"),
        PersistedPromptSkillState::Disabled,
    );
    request.prompt_skill_policy_override = CapabilityPolicySnapshot {
        mode: CapabilityPolicyMode::AllowOnly,
        selectors: vec![String::from("inherited")],
    };
    // The stored representation must restore exactly the settings supplied to request preparation.
    // 存储表示必须精确恢复传给请求准备的设置。
    let captured = capture_child_effective_config(&resolved, &request).unwrap();
    let reloaded: SessionEffectiveConfig =
        serde_json::from_str(&serde_json::to_string(&captured).unwrap()).unwrap();
    assert_eq!(captured, reloaded);
    assert_eq!(
        captured.provider_model.provider_id.as_deref(),
        Some("qualified-provider")
    );
    assert_eq!(captured.provider_model.model_id.as_deref(), Some("model"));
    assert_eq!(
        captured.provider_model.reasoning_effort.as_deref(),
        Some("x-high")
    );
    assert_eq!(
        captured.provider_model.execution_mode.as_deref(),
        Some("review")
    );
    assert_eq!(
        captured.prompt_skills.policy,
        request.prompt_skill_policy_override
    );
    assert_eq!(
        captured.prompt_skills.enabled,
        vec![String::from("inherited")]
    );
    assert_eq!(
        captured.prompt_skills.disabled,
        vec![String::from("disabled")]
    );
    assert_eq!(captured.context_compaction.context_budget, Some(32_000));
    request.model_id_override = None;
    assert!(capture_child_effective_config(&resolved, &request).is_err());
}

/// Source identity survives name collisions, and capture follows the executor's rejection semantics.
/// 来源身份不受名称冲突影响，捕获遵循执行器的拒绝语义。
#[test]
fn child_profile_capture_preserves_tool_origins_and_rejections() {
    // Distinct sources can acquire the same public name in different runtime generations.
    // 不同来源可能在不同运行时代际取得同一个公开名称。
    let first = VulcanToolDescriptor::new(
        "read",
        "read",
        "Read",
        None,
        VulcanToolOrigin::new(VulcanToolSourceKind::Mcp, "server-a", "read-file"),
    );
    let replacement = VulcanToolDescriptor::new(
        "read",
        "read",
        "Read",
        None,
        VulcanToolOrigin::new(VulcanToolSourceKind::Mcp, "server-b", "read-file"),
    );
    let admitted = capture_child_admitted_tools(std::slice::from_ref(&first), None, false, &[]);
    let replaced = capture_child_admitted_tools(&[replacement], None, false, &[]);
    assert_ne!(admitted, replaced);
    assert_eq!(admitted["read"].namespace, "server-a");
    assert_eq!(admitted["read"].original_name, "read-file");
    assert!(
        capture_child_admitted_tools(
            std::slice::from_ref(&first),
            Some("Denied"),
            false,
            &[String::from("read")]
        )
        .is_empty()
    );
    assert!(
        capture_child_admitted_tools(std::slice::from_ref(&first), Some("Denied"), true, &[])
            .is_empty()
    );
    // A rejection list without a reason does not reject calls in the real executor.
    // 真实执行器不会因没有拒绝原因的列表而拒绝调用。
    assert_eq!(
        capture_child_admitted_tools(&[first], None, true, &[String::from("read")]),
        admitted
    );
}

/// Builds a captured child profile with explicit settings for auxiliary request restoration.
/// 构造带显式设置的已捕获子配置，用于辅助请求恢复。
/// `task_id` is the exact child owner; the returned profile has a distinct root and one admitted tool.
/// `task_id` 是精确子所有者；返回配置具有独立根及一个已准入工具。
fn question_request_profile(
    task_id: SessionId,
) -> vulcan_session_core::v1::child_execution::ChildExecutionProfile {
    use vulcan_session_core::v1::child_execution::{
        ChildExecutionProfile, ChildExecutionPromptContext, ChildToolOrigin, ChildToolSourceKind,
    };
    use vulcan_session_core::v1::{SubagentTaskId, TurnId};
    // Profile settings deliberately differ from the request template's defaults.
    // 配置设置故意与请求模板默认值不同。
    let root = Uuid::new_v4();
    let mut effective = SessionEffectiveConfig {
        provider_model: ProviderModelSnapshot {
            provider_id: Some(String::from("child-provider")),
            model_id: Some(String::from("child-model")),
            reasoning_effort: Some(String::from("low")),
            execution_mode: Some(String::from("plan")),
        },
        ..SessionEffectiveConfig::default()
    };
    effective.prompt_skills.enabled = vec![String::from("child-skill")];
    effective.context_compaction.context_budget = Some(32_000);
    ChildExecutionProfile {
        version: vulcan_session_core::v1::child_execution::CHILD_EXECUTION_PROFILE_VERSION,
        root_session_id: root.to_string(),
        parent_session_id: root.to_string(),
        task_id: SubagentTaskId::try_new(task_id.to_string()).unwrap(),
        segment_generation: 7,
        business_turn_id: TurnId::try_new(1).unwrap(),
        business_execution_id: String::from("business"),
        invocation_config: TaskInvocationConfig::main("Review"),
        resolved_config: TaskSessionResolvedConfig {
            requested_config: Default::default(),
            effective_config: effective.clone(),
            functional_system_prompt_layers: vec![],
            runtime_policy: vulcan_session_core::ExecutionRuntimePolicy::task_session(),
        },
        runtime_identity: vulcan_session_core::v1::child_execution::ChildExecutionRuntimeIdentity {
            public_task_id: String::from("code-reviewer"),
            display_title: String::from("Review code"),
            description: None,
            subagent: Some(String::from("reviewer")),
            depth: 1,
        },
        effective_config: effective,
        runtime_policy: vulcan_session_core::ExecutionRuntimePolicy::task_session(),
        execution_agent_id: Some(String::from("child-agent")),
        connection_id: String::from("captured-child-connection"),
        temperature: Some(0.25),
        request_overrides: Default::default(),
        admitted_tools: BTreeMap::from([(
            String::from("reply_question"),
            ChildToolOrigin {
                source_kind: ChildToolSourceKind::Native,
                namespace: String::from("collaboration"),
                original_name: String::from("reply_question"),
            },
        )]),
        fixed_agent_prompt: Some(String::from("Fixed child prompt")),
        prompt_context: ChildExecutionPromptContext {
            identity: String::from("reviewer"),
            delegated_task: String::from("Review"),
            delegation: None,
            functional_system_prompt: None,
        },
    }
}

/// Restoring a child request preserves history while replacing parent settings and route ownership.
/// 恢复子请求保留历史，同时替换父设置与路由归属。
#[test]
fn question_request_restores_child_settings_without_business_input() {
    // The host has supplied a child-owned request without creating another business prompt.
    // 宿主提供子自有请求，不创建另一条业务提示词。
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.prompt.clear();
    request.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
    request.connection_id_override = Some(String::from("parent-connection"));
    request.session_prompt_skill_overrides.insert(
        String::from("parent-skill"),
        PersistedPromptSkillState::Enabled,
    );
    request
        .conversation_state
        .continuation
        .last_provider_message_id = Some(String::from("child-response"));
    let history = serde_json::to_value(&request.conversation_state).unwrap();
    let profile = question_request_profile(request.session_id);
    restore_child_question_request(&mut request, &profile, 7).unwrap();
    assert_eq!(
        request.provider_id_override.as_deref(),
        Some("child-provider")
    );
    assert_eq!(request.model_id_override.as_deref(), Some("child-model"));
    assert_eq!(request.execution_agent_id.as_deref(), Some("child-agent"));
    assert_eq!(request.reasoning_effort, ReasoningEffortLevel::Low);
    assert_eq!(request.execution_mode, "plan");
    assert_eq!(request.temperature, Some(0.25));
    assert_eq!(
        request.connection_id_override.as_deref(),
        Some("captured-child-connection")
    );
    assert!(request.provider_route_lease_identity.is_none());
    assert_eq!(request.runtime_policy, profile.runtime_policy);
    assert_eq!(
        request.captured_child_tool_admission,
        Some(profile.admitted_tools)
    );
    assert_eq!(request.context_budget_override, Some(32_000));
    assert_eq!(request.session_prompt_skill_overrides.len(), 1);
    assert_eq!(
        request.session_prompt_skill_overrides["child-skill"],
        PersistedPromptSkillState::Enabled
    );
    assert_eq!(
        request.agent_prompt_snapshot.as_ref().unwrap().text,
        "Fixed child prompt"
    );
    assert!(matches!(
        request.execution_scope,
        ExecutionScope::TaskSession { .. }
    ));
    assert!(request.conversation_hook_turn_id.is_none());
    assert_eq!(
        serde_json::to_value(&request.conversation_state).unwrap(),
        history
    );
    assert!(request.prompt.is_empty());
}

/// Restored child business keeps history and exact settings without inheriting a main-session Hook.
/// 恢复子业务保留历史及精确设置，不继承主会话 Hook。
/// Returns nothing; source publication and rejection checks use actual Core transitions.
/// 不返回值；来源发布及拒绝检查使用实际 Core 转换。
#[test]
fn child_business_request_restores_original_config_without_new_input() {
    use crate::agent_runtime::execution_models::ExecutionTurnStartMode;
    use vulcan_session_core::v1::collaboration::{
        CollaborationExecutionId, CollaborationOperationId, CollaborationRunControl,
        SetRunControlInput,
    };
    use vulcan_session_core::v1::document::{ClientInputSubmission, SessionDocument};
    use vulcan_session_core::v1::ids::ClientActionId;
    // The template starts with a main-session Hook that child restoration must explicitly reject.
    // 模板起初携带主会话 Hook，子恢复必须明确拒绝。
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.prompt.clear();
    request.prompt_purpose = ExecutionPromptPurpose::AgentTask;
    request.conversation_hook_turn_id = Some(String::from("original-business-hook"));
    request.session_goal_context = None;
    request.session_plan_context = None;
    // Actual canonical root allocation supplies the profile's business turn.
    // 实际规范根分配提供配置的业务回合。
    let mut document = SessionDocument::new(request.session_id.to_string(), "project", "Child", 1);
    let execution = CollaborationExecutionId::try_new("restored-business").unwrap();
    let turn = document
        .submit_root_input(
            ClientInputSubmission::new(
                ClientActionId::try_new(execution.as_str()).unwrap(),
                "Original delegated work",
                vec![],
            ),
            2,
        )
        .unwrap()
        .into_value();
    // The fixture's resolved settings intentionally differ from the request template.
    // 夹具已解析设置刻意不同于请求模板。
    let mut profile = question_request_profile(request.session_id);
    profile.segment_generation = document.segment_generation();
    profile.business_turn_id = turn;
    profile.business_execution_id = execution.as_str().to_owned();
    document
        .capture_child_execution_profile(profile.clone(), 3)
        .unwrap();
    document
        .set_collaboration_run_control(SetRunControlInput {
            operation_id: CollaborationOperationId::try_new("start-business").unwrap(),
            state: CollaborationRunControl::Running,
            changed_at_ms: 4,
        })
        .unwrap();
    // Dirty source and wrong purpose must fail before mutating the request.
    // 脏来源和错误用途必须在修改请求之前失败。
    let original_provider = request.provider_id_override.clone();
    assert!(restore_child_business_request(&mut request, &document, &execution).is_err());
    assert_eq!(request.provider_id_override, original_provider);
    let revision = document
        .prepare_flush_candidates()
        .unwrap()
        .unwrap()
        .revision;
    document.advance_durable(revision).unwrap();
    assert!(restore_child_business_request(&mut request, &document, &execution).is_err());
    assert_eq!(request.provider_id_override, original_provider);
    request.conversation_hook_turn_id = None;
    request.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
    assert!(restore_child_business_request(&mut request, &document, &execution).is_err());
    assert_eq!(request.provider_id_override, original_provider);
    request.prompt_purpose = ExecutionPromptPurpose::AgentTask;
    // Freeze both histories to prove configuration restoration does not append or rewrite input.
    // 冻结双方历史，证明配置恢复没有追加或改写输入。
    let source_before = serde_json::to_value((&document.metadata, document.events())).unwrap();
    let history_before = serde_json::to_value(&request.conversation_state).unwrap();
    restore_child_business_request(&mut request, &document, &execution).unwrap();
    assert_eq!(
        serde_json::to_value((&document.metadata, document.events())).unwrap(),
        source_before
    );
    assert_eq!(
        serde_json::to_value(&request.conversation_state).unwrap(),
        history_before
    );
    assert_eq!(
        request.provider_id_override.as_deref(),
        Some("child-provider")
    );
    assert_eq!(request.model_id_override.as_deref(), Some("child-model"));
    assert_eq!(
        request.connection_id_override.as_deref(),
        Some("captured-child-connection")
    );
    assert_eq!(
        request.captured_child_tool_admission,
        Some(profile.admitted_tools)
    );
    assert!(request.conversation_hook_turn_id.is_none());
    assert_eq!(
        request.turn_start_mode,
        Some(ExecutionTurnStartMode::RestoredCheckpoint)
    );
    assert!(request.prompt_purpose.runs_completed_turn_hooks());
    assert!(request.prompt.is_empty());
}

/// Repreparation preserves current authorization instead of restoring a wider captured ceiling.
/// 再准备保留当前授权，不恢复更宽的已捕获上限。
/// Exercises the recovery branch with an exact invocation and rejects a replacement execution.
/// 使用精确调用验证恢复分支，并拒绝替代执行身份。
#[test]
fn recovered_child_repreparation_preserves_narrowed_knowledge() {
    // The durable ceiling includes a library removed by the current host authorization.
    // 可靠上限包含已被当前宿主授权移除的知识库。
    let task_id = Uuid::new_v4();
    let mut profile = question_request_profile(task_id);
    profile.request_overrides.knowledge_access = Some(
        vulcan_session_core::v1::child_execution::ChildKnowledgeAccess {
            project_id: "project".into(),
            library_ids: BTreeSet::from(["allowed".into(), "revoked".into()]),
        },
    );
    let mut request = test_parent_execution_request(task_id);
    request.prompt.clear();
    request.conversation_hook_turn_id = None;
    request.prompt_purpose = ExecutionPromptPurpose::AgentTask;
    request.connection_id_override = Some(profile.connection_id.clone());
    request.captured_child_tool_admission = Some(profile.admitted_tools.clone());
    request.knowledge_access = Some(ExecutionKnowledgeAccessContext {
        project_id: "project".into(),
        library_ids: vec!["allowed".into()],
        search_enabled: true,
    });
    let provider_config = ProviderConfigurationFile::default();
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    let mut context =
        TaskExecutionRuntimeContext::new(provider_config, Arc::new(foundation), None, request);
    context.recovered_child_profile = Some(profile.clone());
    let mut invocation = TaskExecutionRequest {
        current_session_id: Uuid::parse_str(&profile.parent_session_id).unwrap(),
        root_session_id: Uuid::parse_str(&profile.root_session_id).unwrap(),
        task_id,
        execution_id: profile.business_execution_id.clone(),
        public_task_id: profile.runtime_identity.public_task_id.clone(),
        prompt: profile.invocation_config.prompt.clone(),
        description: profile.runtime_identity.description.clone(),
        subagent: profile.runtime_identity.subagent.clone(),
        invocation_config: profile.invocation_config.clone(),
        display_title: profile.runtime_identity.display_title.clone(),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: true,
    };
    let (_, restored) =
        build_task_runtime_preparation_request(&context, &invocation, &profile.resolved_config)
            .unwrap();
    assert_eq!(
        restored.connection_id_override.as_ref(),
        Some(&profile.connection_id)
    );
    assert_eq!(
        restored.captured_child_tool_admission.as_ref(),
        Some(&profile.admitted_tools)
    );
    assert_eq!(
        restored.knowledge_access.unwrap().library_ids,
        vec!["allowed"]
    );
    assert!(restored.prompt.is_empty());
    assert_eq!(
        restored.turn_start_mode,
        Some(crate::agent_runtime::execution_models::ExecutionTurnStartMode::RestoredCheckpoint)
    );
    invocation.execution_id = "replacement-execution".into();
    assert!(
        build_task_runtime_preparation_request(&context, &invocation, &profile.resolved_config)
            .is_err()
    );
}

/// Bad generations and invalid captured settings cannot partially retarget the request.
/// 错误代际和无效捕获设置不能部分改变请求目标。
#[test]
fn question_request_rejects_invalid_profile_before_mutation() {
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.prompt.clear();
    request.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
    let before = request.clone();
    let mut profile = question_request_profile(request.session_id);
    assert!(restore_child_question_request(&mut request, &profile, 8).is_err());
    profile.effective_config.provider_model.reasoning_effort = Some(String::from("unknown"));
    assert!(restore_child_question_request(&mut request, &profile, 7).is_err());
    assert_eq!(request.execution_scope, before.execution_scope);
    assert_eq!(request.provider_id_override, before.provider_id_override);
    assert_eq!(request.reasoning_effort, before.reasoning_effort);
    assert_eq!(
        request.captured_child_tool_admission,
        before.captured_child_tool_admission
    );
    assert_eq!(
        request.session_prompt_skill_overrides,
        before.session_prompt_skill_overrides
    );
}

/// JSON reload and child restoration preserve exact routes, reasoning, and session memory policy.
/// JSON 重载与子恢复保留精确路由、推理及会话记忆策略。
#[test]
fn child_request_overrides_roundtrip_through_question_restoration() {
    use vulcan_workbench_model::{
        SessionMediaUnderstandingModelSelection, SessionMediaUnderstandingReasoningEffort,
        SessionMediaUnderstandingSelection, SessionProviderToolTargetSelection,
    };
    // Child request contains settings that differ from the later preparation template.
    // 子请求包含与后续准备模板不同的设置。
    let mut original = test_parent_execution_request(Uuid::new_v4());
    // Exact non-secret tool route must survive without consulting new global defaults.
    // 精确非敏感工具路由必须独立于新全局默认值存续。
    let target = SessionProviderToolTargetSelection {
        connection_id: String::from("child-connection"),
        target_id: String::from("child-target"),
    };
    original.provider_tool_selections_override =
        Some(BTreeMap::from([("web_search".into(), target.clone())]));
    original.provider_tool_media_understanding_selections_override = Some(BTreeMap::from([
        (
            "image_understanding".into(),
            SessionMediaUnderstandingSelection::ModelReplacement {
                selection: SessionMediaUnderstandingModelSelection {
                    provider_id: "media-provider".into(),
                    model_id: "media-model".into(),
                    connection_id: "media-connection".into(),
                },
                reasoning_effort: Some(SessionMediaUnderstandingReasoningEffort::XHigh),
            },
        ),
        (
            "audio_understanding".into(),
            SessionMediaUnderstandingSelection::ProviderTool {
                selection: target.clone(),
            },
        ),
    ]));
    original.provider_tool_enabled_capabilities_override =
        Some(BTreeSet::from(["web_search".into()]));
    original.provider_extension_target_sets_override = Some(BTreeMap::from([(
        "web_search".into(),
        BTreeSet::from([target.clone()]),
    )]));
    original.provider_extension_modes_override = Some(BTreeMap::from([
        (
            "image_generate".into(),
            vulcan_workbench_model::SessionProviderExtensionModeSelection {
                mode: vulcan_workbench_model::SessionProviderExtensionMode::Single,
                single_target: Some(target),
            },
        ),
        (
            "video_generate".into(),
            vulcan_workbench_model::SessionProviderExtensionModeSelection {
                mode: vulcan_workbench_model::SessionProviderExtensionMode::Multi,
                single_target: None,
            },
        ),
    ]));
    original.session_vmm.precheck_enabled = Some(false);
    original.session_vmm.memory_writeback_enabled = Some(true);
    original.output_style_snapshot = Some(vulcan_prompt_composer::PromptOutputStyleSnapshot::new(
        "child-style",
        "Child style",
        "Exact child instructions",
        "child-resource",
    ));
    original.project_id = Some("child-project".into());
    original.knowledge_access = Some(ExecutionKnowledgeAccessContext {
        project_id: "child-project".into(),
        library_ids: vec!["child-library".into()],
        search_enabled: true,
    });
    // Profile capture uses the same helper called by real child business preparation.
    // 配置捕获使用真实子业务准备调用的相同助手。
    let mut profile = question_request_profile(original.session_id);
    profile.request_overrides = capture_child_request_overrides(&original).unwrap();
    // Serialize the complete durable profile, not only an in-memory adapter value.
    // 序列化完整可靠配置，而非仅内存适配值。
    let profile = serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
    // A new template deliberately carries another capability and session policy.
    // 新模板刻意携带另一能力和会话策略。
    let mut restored = test_parent_execution_request(original.session_id);
    restored.prompt.clear();
    restored.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
    restored.provider_tool_enabled_capabilities_override = Some(BTreeSet::from(["foreign".into()]));
    restored.session_vmm.precheck_enabled = Some(true);
    restored.project_vmm.enabled = Some(false);
    restored.knowledge_access = Some(ExecutionKnowledgeAccessContext {
        project_id: "foreign-project".into(),
        library_ids: vec!["foreign-library".into()],
        search_enabled: true,
    });
    restore_child_question_request(&mut restored, &profile, 7).unwrap();
    assert_eq!(
        restored.provider_tool_selections_override,
        original.provider_tool_selections_override
    );
    assert_eq!(
        restored.provider_tool_media_understanding_selections_override,
        original.provider_tool_media_understanding_selections_override
    );
    assert_eq!(
        restored.provider_tool_enabled_capabilities_override,
        original.provider_tool_enabled_capabilities_override
    );
    assert_eq!(
        restored.provider_extension_target_sets_override,
        original.provider_extension_target_sets_override
    );
    assert_eq!(
        restored.provider_extension_modes_override,
        original.provider_extension_modes_override
    );
    assert_eq!(restored.session_vmm, original.session_vmm);
    assert_eq!(restored.project_vmm.enabled, Some(false));
    assert_eq!(
        restored.output_style_snapshot,
        original.output_style_snapshot
    );
    assert!(restored.knowledge_access.is_none());
    assert_eq!(
        profile
            .request_overrides
            .knowledge_access
            .as_ref()
            .unwrap()
            .library_ids,
        BTreeSet::from(["child-library".into()])
    );
}

/// Captures exact knowledge identity ceilings and rejects project mismatches before persistence.
/// 在持久化前捕获精确知识身份上限并拒绝项目不匹配。
#[test]
fn child_request_overrides_knowledge_capture_is_exact() {
    // Request identity and authorized context must agree before any provider work.
    // 在任何供应商工作前，请求身份必须与授权上下文一致。
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.project_id = Some("project".into());
    request.knowledge_access = Some(ExecutionKnowledgeAccessContext {
        project_id: "foreign".into(),
        library_ids: vec!["library".into()],
        search_enabled: true,
    });
    assert!(capture_child_request_overrides(&request).is_err());
    request.knowledge_access.as_mut().unwrap().project_id = "project".into();
    // Search visibility is recomputed from live library modes rather than persisted as a policy.
    // 检索可见性根据实时库模式重新计算，不作为策略持久化。
    let captured = capture_child_request_overrides(&request).unwrap();
    assert_eq!(
        captured.knowledge_access.as_ref().unwrap().library_ids,
        BTreeSet::from(["library".into()])
    );
    // Old per-session policy fields are rejected even under the new outer profile version.
    // 即使外层配置使用新版本，也拒绝旧会话级策略字段。
    let mut old = serde_json::to_value(&captured).unwrap();
    old["knowledge_access"]["retrieval_mode"] = "raw_bm25".into();
    assert!(
        serde_json::from_value::<
            vulcan_session_core::v1::child_execution::ChildExecutionRequestOverrides,
        >(old)
        .is_err()
    );
    // Absence removes stale style and callback state from a later request template.
    // 缺省设置移除后续请求模板中的过期风格及回调状态。
    request.output_style_snapshot = Some(vulcan_prompt_composer::PromptOutputStyleSnapshot::new(
        "template",
        "Template",
        "Template instructions",
        "template-resource",
    ));
    restore_child_request_overrides(&mut request, &Default::default());
    assert!(request.output_style_snapshot.is_none());
    assert!(request.knowledge_access.is_none());
}

/// Each optional request map preserves explicit emptiness independently of the other selections.
/// 每个可选请求映射独立于其他选择保留显式空值。
#[test]
fn child_request_overrides_preserve_all_empty_and_inherited_combinations() {
    for mask in 0_u8..32 {
        // All thirty-two optional boundaries are intentional request contracts.
        // 三十二种可选边界均是明确请求契约。
        let mut request = test_parent_execution_request(Uuid::new_v4());
        request.provider_tool_selections_override = (mask & 1 != 0).then(BTreeMap::new);
        request.provider_tool_media_understanding_selections_override =
            (mask & 2 != 0).then(BTreeMap::new);
        request.provider_tool_enabled_capabilities_override = (mask & 4 != 0).then(BTreeSet::new);
        request.provider_extension_target_sets_override = (mask & 8 != 0).then(BTreeMap::new);
        request.provider_extension_modes_override = (mask & 16 != 0).then(BTreeMap::new);
        // Capture before replacing all template fields with their opposite optional state.
        // 在将全部模板字段替换为相反可选状态之前捕获。
        let captured = capture_child_request_overrides(&request).unwrap();
        request.provider_tool_selections_override = (mask & 1 == 0).then(BTreeMap::new);
        request.provider_tool_media_understanding_selections_override =
            (mask & 2 == 0).then(BTreeMap::new);
        request.provider_tool_enabled_capabilities_override = (mask & 4 == 0).then(BTreeSet::new);
        request.provider_extension_target_sets_override = (mask & 8 == 0).then(BTreeMap::new);
        request.provider_extension_modes_override = (mask & 16 == 0).then(BTreeMap::new);
        restore_child_request_overrides(&mut request, &captured);
        assert_eq!(capture_child_request_overrides(&request).unwrap(), captured);
    }
}

/// Unsupported memory transport and malformed route identities fail explicitly without retargeting.
/// 不支持的记忆传输及格式错误的路由身份明确失败，不改变请求目标。
#[test]
fn child_request_overrides_reject_secret_layers_and_invalid_profile() {
    use vulcan_session_core::v1::config::ProviderToolTargetConfig;
    // Session policy cannot smuggle transport credentials into durable child metadata.
    // 会话策略不能将传输凭据带入可靠子元数据。
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.session_vmm.grpc_api_key = Some(String::from("fixture-secret-value"));
    // Diagnostic must not contain the rejected secret.
    // 诊断不得包含被拒绝的秘密。
    let error = capture_child_request_overrides(&request).unwrap_err();
    assert!(!error.contains("fixture-secret-value"));
    request.session_vmm = Default::default();
    request.prompt.clear();
    request.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
    // Invalid child identity is rejected before request model or tool fields change.
    // 无效子身份在请求模型或工具字段变化前被拒绝。
    let mut profile = question_request_profile(request.session_id);
    profile.request_overrides.provider_tool_selections = Some(BTreeMap::from([(
        "web_search".into(),
        ProviderToolTargetConfig {
            connection_id: " ".into(),
            target_id: "target".into(),
        },
    )]));
    // Preserve the original model assertion independently of the malformed route.
    // 独立于格式错误路由保存原模型断言。
    let original_model = request.model_id_override.clone();
    assert!(restore_child_question_request(&mut request, &profile, 7).is_err());
    assert_eq!(request.model_id_override, original_model);
    assert!(request.captured_child_tool_admission.is_none());
}

/// Verifies child agents cannot use parent-owned interaction or memory tools.
/// 验证智能体不能使用父级拥有的交互或记忆工具。
#[test]
fn child_forbidden_tool_ids_include_parent_owned_tools() {
    let forbidden_tools = expected_child_forbidden_tool_ids();
    for tool_id in [
        "spawn_agent",
        "agent_orchestration_info",
        "send_message",
        "wait_agent",
        "interrupt_agent",
        "close_agent",
        "list_agents",
        "ask",
        "submit_plan",
        "todolist",
        "vmm_memory_search",
        "vmm_turn_details",
        "vmm_memory_write",
        "vmm_memory_delete",
    ] {
        assert!(
            forbidden_tools.contains(&tool_id.to_string()),
            "child-agent hard-disabled tools must include {tool_id}"
        );
    }
}

/// Verifies child preparation receives the complete prompt-skill capability policy instead of only legacy lists.
/// 验证子执行准备会收到完整提示词技能能力策略，而不只是旧版列表。
#[test]
fn task_prompt_skill_snapshot_propagates_allow_only_policy() {
    let mut request = test_parent_execution_request(Uuid::new_v4());
    let snapshot = PromptSkillSnapshot {
        policy: CapabilityPolicySnapshot {
            mode: CapabilityPolicyMode::AllowOnly,
            selectors: vec![String::from("content-plugin:review-helper")],
        },
        enabled: vec![String::from("content-plugin:review-helper")],
        disabled: Vec::new(),
    };

    apply_task_prompt_skill_snapshot(&mut request, &snapshot);

    assert_eq!(request.prompt_skill_policy_override, snapshot.policy);
    assert_eq!(
        request
            .session_prompt_skill_overrides
            .get("content-plugin:review-helper"),
        Some(&PersistedPromptSkillState::Enabled)
    );
}

/// Verifies execution-context registration returns a diagnostic instead of panicking on lock poisoning.
/// 验证执行上下文注册表锁污染时会返回诊断错误而不是 panic。
#[test]
fn install_execution_context_reports_poisoned_registry() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let poison_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = task_runtime
            .execution_contexts
            .write()
            .expect("task execution context registry should lock before poisoning");
        panic!("poison task execution context registry for test");
    }));
    assert!(poison_result.is_err());

    let session_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(session_id),
    );
    let install_result = task_runtime.install_execution_context(session_id, context);

    let error = match install_result {
        Ok(_) => panic!("poisoned task execution context registry should reject installation"),
        Err(error) => error,
    };
    assert!(error.contains("task execution context registry is locked"));
}

/// Verifies explicit execution-context release returns the authoritative registry-lock failure.
/// 验证显式释放执行上下文会返回权威的注册表锁失败。
#[test]
fn execution_context_guard_release_reports_poisoned_registry() {
    // taskRuntime owns the execution-context registration and the registry poisoned after installation.
    // taskRuntime 持有执行上下文注册项，以及安装后被中毒的注册表。
    let task_runtime = Arc::new(TaskRuntime::new());
    // sessionId identifies the exact context generation under test.
    // sessionId 标识待测试的精确上下文世代。
    let session_id = Uuid::new_v4();
    // providerConfig supplies the runtime state captured by the registered context.
    // providerConfig 提供注册上下文捕获的运行时状态。
    let provider_config = ProviderConfigurationFile::default();
    // foundation supplies the shared dependencies required by the context constructor.
    // foundation 提供上下文构造器所需的共享依赖。
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    // context is the exact runtime value installed before the registry becomes unavailable.
    // context 是注册表不可用前安装的精确运行时值。
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(session_id),
    );
    // guard owns the installed context generation whose release result must be observable.
    // guard 拥有已安装的上下文世代，其释放结果必须可观测。
    let guard = task_runtime
        .install_execution_context(session_id, context)
        .expect("execution context should install before poisoning");
    // poisonResult proves the authoritative write registry is unavailable during release.
    // poisonResult 证明释放时权威写注册表不可用。
    let poison_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = task_runtime
            .execution_contexts
            .write()
            .expect("execution-context registry should lock before poisoning");
        panic!("poison execution-context registry before explicit release");
    }));
    assert!(poison_result.is_err());

    // error is the explicit cleanup failure returned to the normal execution path.
    // error 是返回给正常执行路径的显式清理失败。
    let error = guard
        .release()
        .expect_err("poisoned execution-context registry must reject release");

    assert!(error.contains("task execution context registry is locked"));
    assert!(error.contains(&session_id.to_string()));
}

/// Verifies execution-context lookup reports registry lock poisoning instead of returning a fabricated missing context.
/// 验证执行上下文查询会报告注册表锁中毒，而不是返回伪造的上下文缺失。
#[test]
fn execution_context_for_session_reports_poisoned_registry() {
    // taskRuntime owns the execution-context registry deliberately poisoned below.
    // taskRuntime 持有下方刻意中毒的执行上下文注册表。
    let task_runtime = Arc::new(TaskRuntime::new());
    // poisonResult proves the authoritative lookup registry is unavailable.
    // poisonResult 证明权威查询注册表已经不可用。
    let poison_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // guard keeps the write lock held until the deliberate panic poisons it.
        // guard 将写锁保持到刻意 panic，使其进入中毒状态。
        let _guard = task_runtime
            .execution_contexts
            .write()
            .expect("task execution context registry should lock before poisoning");
        panic!("poison task execution context registry for lookup test");
    }));
    assert!(poison_result.is_err());
    // sessionId identifies the lookup that must fail rather than resolve to None.
    // sessionId 标识必须失败而不能解析为 None 的查询。
    let session_id = Uuid::new_v4();

    // lookupResult retains the runtime-context success type for explicit result matching.
    // lookupResult 保留运行时上下文成功类型，供显式结果匹配。
    let lookup_result = task_runtime.execution_context_for_session(session_id);
    // error is the authoritative registry-read failure returned to the caller.
    // error 是返回给调用方的权威注册表读取失败。
    let error = match lookup_result {
        Ok(_) => panic!("poisoned execution-context registry must reject lookup"),
        Err(error) => error,
    };

    assert!(error.contains("task execution context registry is locked"));
    assert!(error.contains(&session_id.to_string()));
}

/// Verifies an obsolete execution-context guard cannot remove a newer registration under the same session key.
/// 验证过期执行上下文守卫无法移除同一会话键下更新的注册项。
#[test]
fn execution_context_guard_preserves_replacement_registration() {
    // taskRuntime owns both context generations used by this ownership test.
    // taskRuntime 持有本所有权测试使用的两代上下文。
    let task_runtime = Arc::new(TaskRuntime::new());
    // sessionId is the shared registry key whose context is deliberately replaced.
    // sessionId 是刻意替换其上下文的共享注册表键。
    let session_id = Uuid::new_v4();
    // providerConfig supplies identical provider state to both context generations.
    // providerConfig 为两代上下文提供相同的供应商状态。
    let provider_config = ProviderConfigurationFile::default();
    // foundation supplies the shared runtime dependencies captured by both contexts.
    // foundation 提供两代上下文共同捕获的运行时依赖。
    let foundation = Arc::new(RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    ));
    // originalRequest identifies the context generation owned by the stale guard.
    // originalRequest 标识由过期守卫拥有的上下文世代。
    let mut original_request = test_parent_execution_request(session_id);
    original_request.prompt = String::from("original context");
    // replacementRequest identifies the context generation that must remain registered.
    // replacementRequest 标识必须继续注册的替代上下文世代。
    let mut replacement_request = test_parent_execution_request(session_id);
    replacement_request.prompt = String::from("replacement context");
    // originalContext is the first value installed under the session key.
    // originalContext 是在会话键下安装的第一个值。
    let original_context = TaskExecutionRuntimeContext::new(
        provider_config.clone(),
        Arc::clone(&foundation),
        None,
        original_request,
    );
    // replacementContext is the newer value that must survive stale cleanup.
    // replacementContext 是必须在过期清理后继续存在的新值。
    let replacement_context =
        TaskExecutionRuntimeContext::new(provider_config, foundation, None, replacement_request);
    // originalGuard owns only the first context registration generation.
    // originalGuard 只拥有第一代上下文注册项。
    let original_guard = task_runtime
        .install_execution_context(session_id, original_context)
        .expect("original execution context should install");
    // replacementGuard owns the current context registration generation.
    // replacementGuard 拥有当前上下文注册世代。
    let replacement_guard = task_runtime
        .install_execution_context(session_id, replacement_context)
        .expect("replacement execution context should install");

    original_guard
        .release()
        .expect("stale execution-context generation should release idempotently");

    // currentContext is the value that must remain after the stale guard drops.
    // currentContext 是过期守卫销毁后必须保留的当前值。
    let current_context = task_runtime
        .execution_context_for_session(session_id)
        .expect("execution-context registry should remain readable")
        .expect("replacement execution context should remain registered");
    assert_eq!(
        current_context.request_template.prompt,
        "replacement context"
    );

    replacement_guard
        .release()
        .expect("current execution-context generation should release");

    assert!(
        task_runtime
            .execution_context_for_session(session_id)
            .expect("execution-context registry should remain readable")
            .is_none()
    );
}

/// Verifies child execution requests use the resolved TaskSession runtime policy exactly.
/// 验证子代理执行请求精确使用已解析的 TaskSession 运行时策略。
#[test]
fn task_runtime_preparation_request_uses_resolved_runtime_policy() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let mut resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );
    resolved_config.runtime_policy = vulcan_session_core::ExecutionRuntimePolicy {
        hooks_enabled: false,
        vmm_enabled: true,
        memory_recall_enabled: false,
        memory_writeback_enabled: false,
        database_projection_enabled: false,
    };
    resolved_config
        .effective_config
        .context_compaction
        .auto_compaction_enabled = false;
    resolved_config
        .effective_config
        .context_compaction
        .context_budget = Some(12_000);

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert_eq!(child_request.runtime_policy, resolved_config.runtime_policy);
    assert_eq!(
        child_request.execution_scope,
        ExecutionScope::TaskSession {
            root_session_id: SessionNodeId::from(parent_session_id),
            task_session_id: SessionNodeId::from(task_id),
        }
    );
    let child_compaction_policy = child_request
        .context_compaction_policy
        .expect("child execution request should carry resolved compaction policy");
    assert!(!child_compaction_policy.auto);
    assert_eq!(child_request.context_budget_override, Some(12_000));
}

/// Verifies an explicit child provider/model selection clears the parent's connection and lease.
/// 验证子代理显式选择供应商/模型时会清除父级凭据连接与路由租约。
#[test]
fn task_runtime_preparation_request_does_not_mix_parent_connection_with_child_route() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    // The cataloged child target does not offer the parent's Ultra level.
    // 目录中的子目标不提供父级的 Ultra 档位。
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    // A restored parent has its own captured ceiling; initial delegation must capture the new child's tools.
    // 恢复父代理具有自己的捕获权限上限；首次委派必须捕获新子代理的工具。
    parent_request.captured_child_tool_admission = Some(BTreeMap::new());
    parent_request.connection_id_override = Some(String::from("parent-connection"));
    parent_request.reasoning_effort = ReasoningEffortLevel::Ultra;
    // A child launched while the parent turn runs a manual Continue must not inherit that action.
    // 父回合执行手动 Continue 期间启动的子代理不得继承该动作。
    parent_request.continuation_action_id =
        Some(vulcan_session_core::v1::ids::ClientActionId::try_new("parent-continue").unwrap());
    parent_request.provider_route_lease_identity =
        Some(vulcan_workbench_model::SessionProviderRouteLeaseIdentity {
            schema_version: 1,
            provider_id: String::from("parent-provider"),
            connection_id: String::from("parent-connection"),
            model_id: String::from("parent-model"),
            protocol_profile_id: String::from("openai-responses.v1"),
            manifest_revision: 7,
            manifest_generation: 11,
            catalog_revision: String::from("parent-catalog"),
            route_revision: String::from("parent-route"),
        });
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let mut resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );
    // The explicit provider owns a model id that itself contains `/`.
    // 显式供应商持有本身包含 `/` 的模型标识。
    resolved_config.effective_config.provider_model.provider_id = Some(String::from("openrouter"));
    resolved_config.effective_config.provider_model.model_id =
        Some(String::from("openai/gpt-5.6-sol"));

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert_eq!(
        child_request.provider_id_override.as_deref(),
        Some("openrouter")
    );
    assert_eq!(
        child_request.model_id_override.as_deref(),
        Some("openai/gpt-5.6-sol")
    );
    let target = context.foundation.public_ai_runtime().unwrap();
    let selection = target
        .resolve_model_selection(
            &target.configuration_snapshot().unwrap(),
            "openrouter",
            "openai/gpt-5.6-sol",
        )
        .unwrap();
    // An omitted effort uses the established target normalization when the model changes.
    // 更换模型且省略档位时，沿用目标模型的既有档位规范化规则。
    assert_ne!(child_request.reasoning_effort, ReasoningEffortLevel::Ultra);
    assert_eq!(
        child_request.reasoning_effort,
        crate::agent_runtime::provider_reasoning::resolve_effective_reasoning_effort(
            &selection.model.capabilities,
            Some(context.request_template.reasoning_effort),
        ),
    );
    assert_eq!(child_request.connection_id_override, None);
    assert_eq!(child_request.provider_route_lease_identity, None);
    assert!(child_request.captured_child_tool_admission.is_none());
    assert!(child_request.continuation_action_id.is_none());
}

/// Verifies ordinary child-agent execution hides parent-session tools by default.
/// 验证普通智能体默认隐藏父会话工具。
#[test]
fn task_runtime_preparation_request_hides_parent_tools_by_default() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert_eq!(
        child_request.tool_request_hidden_tool_ids,
        expected_child_forbidden_tool_ids()
    );
    assert_eq!(child_request.tool_request_rejection_reason, None);
    assert!(!child_request.tool_request_rejection_all_tools);
    assert!(child_request.tool_request_rejection_tool_ids.is_empty());
}

/// Verifies mirror child agents preserve tool schemas but reject parent-session tool calls.
/// 验证镜像智能体会保留工具 Schema，但拒绝父会话工具调用。
#[test]
fn task_runtime_preparation_request_preserves_tools_but_rejects_calls_for_mirror() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    );
    let mut invocation_config = TaskInvocationConfig::main("review this change");
    invocation_config.subagent_mode = Some(String::from(SUBAGENT_MODE_MIRROR));
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config,
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert!(child_request.tool_request_hidden_tool_ids.is_empty());
    assert_eq!(
        child_request.tool_request_rejection_reason.as_deref(),
        Some(SUBAGENT_REJECTED_TOOL_REASON)
    );
    assert!(!child_request.tool_request_rejection_all_tools);
    assert_eq!(
        child_request.tool_request_rejection_tool_ids,
        expected_child_forbidden_tool_ids()
    );
}

/// Verifies clone-latest runtime initialization preserves the parent runtime snapshot.
/// 验证克隆最新运行时初始化会保留父级运行时快照。
#[test]
fn spawn_agent_clone_latest_runtime_preserves_parent_snapshot() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let parent_session_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    let parent_snapshot = CoreConversationSnapshot {
        messages: vec![vulcan_core::types::ConversationMessage {
            id: String::from("u1"),
            payload: CoreConversationPayload::UserText {
                text: String::from("parent"),
                attachments: Vec::new(),
            },
        }],
        records: vec![vulcan_core::types::ConversationRecord {
            id: String::from("r1"),
            role: vulcan_core::types::TranscriptRole::Assistant,
            record_kind: vulcan_core::types::TranscriptRecordKind::Hidden,
            visible: false,
            title: String::from("agent feedback"),
            body: String::from("parent-runtime-record"),
            metadata: Some(json!({
                "kind": "subagent_feedback"
            })),
            created_at: String::from("1"),
        }],
        continuation: vulcan_core::types::ProviderContinuation {
            provider_id: Some(String::from("openai")),
            protocol_profile_id: Some(String::from("openai-responses")),
            model_id: Some(String::from("gpt-test")),
            last_provider_message_id: Some(String::from("resp_1")),
            last_local_message_id: Some(String::from("assistant-1")),
            context_cache_epoch_id: None,
            context_anchor_revision: None,
            context_rewrite_fingerprint: None,
            updated_at: Some(String::from("1")),
        },
    };
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    )
    .with_parent_snapshot(parent_snapshot);
    let _guard = task_runtime
        .install_execution_context(parent_session_id, context)
        .expect("execution context should install");

    let child_snapshot = initial_spawn_snapshot_for_context_source(
        &task_runtime,
        parent_session_id,
        TaskInitialContextSource::CloneLatestRuntime,
    )
    .expect("clone-latest runtime source should use parent context");

    assert_eq!(child_snapshot.messages.len(), 1);
    assert_eq!(child_snapshot.records.len(), 1);
    assert_eq!(child_snapshot.records[0].id, "r1");
    assert_eq!(child_snapshot.records[0].body, "parent-runtime-record");
    assert_eq!(
        child_snapshot.records[0].metadata.as_ref(),
        Some(&json!({
            "kind": "subagent_feedback"
        }))
    );
    assert_eq!(
        child_snapshot.continuation.provider_id.as_deref(),
        Some("openai")
    );
    assert_eq!(
        child_snapshot
            .continuation
            .last_provider_message_id
            .as_deref(),
        Some("resp_1")
    );
}

/// Verifies new mirror child tasks inherit context without injecting display-only status prompts.
/// 验证新建镜像子任务继承上下文但不会注入仅用于显示的状态提示词。
#[test]
fn spawn_agent_mirror_uses_cloned_runtime_without_status_prompt() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    let parent_snapshot = CoreConversationSnapshot {
        messages: vec![vulcan_core::types::ConversationMessage {
            id: String::from("u1"),
            payload: CoreConversationPayload::UserText {
                text: String::from("parent"),
                attachments: Vec::new(),
            },
        }],
        records: Vec::new(),
        continuation: Default::default(),
    };
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    )
    .with_parent_snapshot(parent_snapshot);
    let _guard = task_runtime
        .install_execution_context(parent_session_id, context)
        .expect("execution context should install");
    let args = parse_task_tool_arguments(json!({
        "prompt": "review this change",
        "task_id": "mirror-review",
        "agent_mode": SUBAGENT_MODE_MIRROR
    }))
    .expect("mirror task arguments should parse");
    let resolved_identifier = ResolvedTaskSessionIdentifier {
        task_id,
        public_task_id: String::from("mirror-review"),
        is_resumed: false,
    };

    let request =
        prepare_task_execution_request(&task_runtime, parent_session_id, resolved_identifier, args)
            .expect("mirror task execution request should be prepared");

    assert_eq!(request.snapshot.messages.len(), 1);
    assert_eq!(request.snapshot.messages[0].id, "u1");
}

/// Verifies new task records capture the parent fixed agent prompt used by child runtime launches.
/// 验证新建任务记录会捕获子代理运行时启动使用的父级固定代理提示词。
#[test]
fn spawn_agent_record_captures_parent_agent_prompt_snapshot() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.agent_prompt_snapshot =
        ExecutionAgentPromptSnapshot::fixed_parent_runtime("Parent creation-time agent prompt");
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let _guard = task_runtime
        .install_execution_context(parent_session_id, context.clone())
        .expect("execution context should install");
    let args = parse_task_tool_arguments(json!({
        "prompt": "reply only: ok",
        "task_id": "fixed-prompt-child"
    }))
    .expect("default task arguments should parse");
    let resolved_identifier = ResolvedTaskSessionIdentifier {
        task_id,
        public_task_id: String::from("fixed-prompt-child"),
        is_resumed: false,
    };

    let request =
        prepare_task_execution_request(&task_runtime, parent_session_id, resolved_identifier, args)
            .expect("default task execution request should be prepared");
    let record_prompt = task_runtime
        .sessions
        .read()
        .expect("task sessions should be readable")
        .get(&task_id)
        .and_then(|record| record.agent_prompt_snapshot.clone())
        .expect("task record should store the fixed parent prompt");
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Provider rendered preamble"),
        &request.invocation_config,
    );
    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &request, &resolved_config)
            .expect("valid task runtime preparation");
    let child_prompt = child_request
        .agent_prompt_snapshot
        .expect("child launch should receive the fixed parent prompt");

    assert_eq!(record_prompt.text, "Parent creation-time agent prompt");
    assert_eq!(child_prompt.text, record_prompt.text);
    assert_ne!(child_prompt.text, "Provider rendered preamble");
}

/// Verifies expert child tasks always start without parent conversation turns.
/// 验证专家子任务始终不携带父对话回合启动。
#[test]
fn spawn_agent_expert_forces_empty_initial_snapshot() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    let parent_snapshot = CoreConversationSnapshot {
        messages: vec![vulcan_core::types::ConversationMessage {
            id: String::from("u1"),
            payload: CoreConversationPayload::UserText {
                text: String::from("parent context that expert must not inherit"),
                attachments: Vec::new(),
            },
        }],
        records: Vec::new(),
        continuation: Default::default(),
    };
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        test_parent_execution_request(parent_session_id),
    )
    .with_parent_snapshot(parent_snapshot);
    let _guard = task_runtime
        .install_execution_context(parent_session_id, context)
        .expect("execution context should install");
    let args = parse_task_tool_arguments(json!({
        "prompt": "review this change",
        "task_id": "expert-review",
        "agent_mode": SUBAGENT_MODE_EXPERT,
        "subagent_profile_id": "engineering/code-reviewer"
    }))
    .expect("expert task arguments should parse");
    let resolved_identifier = ResolvedTaskSessionIdentifier {
        task_id,
        public_task_id: String::from("expert-review"),
        is_resumed: false,
    };

    let request =
        prepare_task_execution_request(&task_runtime, parent_session_id, resolved_identifier, args)
            .expect("expert task execution request should be prepared");

    assert!(request.snapshot.messages.is_empty());
    assert_eq!(
        request.subagent.as_deref(),
        Some("engineering/code-reviewer")
    );
    let debug = &request.invocation_config.extra["_subagent_runtime_debug"];
    assert_eq!(debug["creation_mode"], "agent");
    assert_eq!(debug["agent_id"], "engineering/code-reviewer");
    assert!(debug.get("agent_mode").is_none());
    assert!(debug.get("runtime_agent_mode").is_none());
    assert!(debug.get("prompt_source").is_none());
    assert!(debug.get("fork_turns").is_none());
    assert!(debug.get("initial_snapshot_messages").is_none());
}

/// Verifies custom spawn-agent debug metadata only reports creation-facing fields.
/// 验证自定义 spawn_agent 调试元数据只上报创建侧字段。
#[test]
fn spawn_agent_custom_debug_reports_creation_mode() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let mapped_args = task_tool_args_from_spawn_agent_args(json!({
        "message": "Tell the repository story.",
        "task_name": "git-storyteller",
        "creation_mode": "custom",
        "system_prompt": "You are a git historian."
    }))
    .expect("custom spawn arguments should map to task arguments");
    let args = parse_task_tool_arguments(mapped_args).expect("custom task arguments should parse");
    let resolved_identifier = ResolvedTaskSessionIdentifier {
        task_id,
        public_task_id: String::from("git-storyteller"),
        is_resumed: false,
    };

    let request =
        prepare_task_execution_request(&task_runtime, parent_session_id, resolved_identifier, args)
            .expect("custom task execution request should be prepared");
    let debug = &request.invocation_config.extra["_subagent_runtime_debug"];

    assert_eq!(
        request.invocation_config.system_prompt.as_deref(),
        Some("You are a git historian.")
    );
    assert_eq!(
        request.invocation_config.subagent_mode.as_deref(),
        Some(SUBAGENT_MODE_DEFAULT)
    );
    assert_eq!(debug["creation_mode"], "custom");
    assert_eq!(debug["has_custom_system_prompt"], true);
    assert!(debug.get("agent_mode").is_none());
    assert!(debug.get("runtime_agent_mode").is_none());
    assert!(debug.get("prompt_source").is_none());
    assert!(debug.get("fork_turns").is_none());
    assert!(debug.get("initial_snapshot_messages").is_none());
    assert!(debug.get("inherit_parent_config").is_none());
    assert!(debug.get("is_resumed").is_none());
}

/// Verifies clone-latest runtime initialization fails when the parent runtime context is missing.
/// 验证缺失父级运行时上下文时克隆最新运行时初始化会失败。
#[test]
fn clone_latest_runtime_requires_registered_parent_context() {
    let task_runtime = TaskRuntime::new();
    let error = initial_spawn_snapshot_for_context_source(
        &task_runtime,
        Uuid::new_v4(),
        TaskInitialContextSource::CloneLatestRuntime,
    )
    .expect_err("clone-latest runtime source should reject missing parent context");

    assert!(error.contains("registered parent runtime context"));
}

/// Verifies child execution requests carry structured subagent prompt context.
/// 验证子智能体执行请求会携带结构化智能体提示词上下文。
#[test]
fn task_runtime_preparation_request_carries_subagent_prompt_context() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.agent_prompt_snapshot =
        ExecutionAgentPromptSnapshot::fixed_parent_runtime("Parent fixed agent prompt");
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let mut invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let mut controller_config = test_preparation_controller_config("Base prompt");
    controller_config.system_prompt = String::from("Composed TaskSession prompt");
    invocation.controller_config = Some(controller_config);
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    let agent_prompt_snapshot = child_request
        .agent_prompt_snapshot
        .expect("child request should carry fixed parent runtime prompt snapshot");
    assert_eq!(agent_prompt_snapshot.text, "Parent fixed agent prompt");
    assert_ne!(agent_prompt_snapshot.text, "Composed TaskSession prompt");
    assert_eq!(
        agent_prompt_snapshot.source,
        crate::agent_runtime::execution_models::ExecutionAgentPromptSnapshotSource::FixedParentRuntime
    );
    let subagent_prompt_context = child_request
        .subagent_prompt_context
        .expect("child request should carry subagent prompt context");
    assert_eq!(subagent_prompt_context.identity, "reviewer");
    assert_eq!(subagent_prompt_context.delegated_task, "Review code");
    assert!(subagent_prompt_context.functional_system_prompt.is_none());
}

/// Verifies a detached re-preparation changes the workspace while keeping the exact child attempt.
/// 验证分离执行重新准备会更换工作区，同时保留精确的子代理尝试。
#[test]
fn detached_project_directory_refresh_preserves_exact_child_request() {
    use crate::agent_runtime::execution_models::{
        ExecutionProviderRequestContinuation, ExecutionTurnStartMode,
    };
    use crate::vulcan_tools_bridge::ProjectShellGuard;
    use vulcan_workbench_model::TaskProjectSummary;

    // Both bindings belong to one project; the previous guard remains frozen for existing calls.
    // 两份绑定属于同一项目；旧守卫保持冻结，供已有调用使用。
    let child = Uuid::new_v4();
    let config = ProviderConfigurationFile::default();
    let foundation =
        crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(&config);
    let original = TaskProjectSummary::new(
        "project",
        "Project",
        "/old",
        false,
        0,
        None,
        None,
        vec![child],
    );
    let current = TaskProjectSummary::new(
        "project",
        "Project",
        "/new",
        false,
        0,
        None,
        None,
        vec![child],
    );
    let mut request = test_parent_execution_request(child);
    request.workspace_path = original.path.clone();
    request.project_id = Some(original.id.clone());
    request.project_shell_guard = Some(
        ProjectShellGuard::new(|| Err("stale binding".into())).with_project(original, move || {
            Ok(Some(
                ProjectShellGuard::new(|| Ok(())).with_project(current.clone(), || Ok(None)),
            ))
        }),
    );
    let context = TaskExecutionRuntimeContext::new(config, Arc::new(foundation), None, request);
    let continuation = ExecutionProviderRequestContinuation {
        chatgpt_plan_turn_routing: None,
        logical_request_id: "same-request".into(),
        logical_turn_id: Some("same-turn".into()),
        next_provider_attempt_index: 1,
        pending_continuation_action_id: None,
        allows_assistant_tail_restore: false,
    };
    let refreshed = super::super::runtime_launch::prepare_task_runtime_project_request(
        &context,
        Default::default(),
        continuation.clone(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(refreshed.session_id, child);
    assert_eq!(refreshed.workspace_path, "/new");
    assert_eq!(refreshed.provider_request_continuation, Some(continuation));
    assert!(matches!(
        refreshed.turn_start_mode,
        Some(ExecutionTurnStartMode::RestoredCheckpoint)
    ));
    assert!(refreshed.project_shell_guard.unwrap().validate().is_ok());
    assert_eq!(context.request_template.workspace_path, "/old");
    assert!(
        context
            .request_template
            .project_shell_guard
            .as_ref()
            .unwrap()
            .validate()
            .is_err()
    );
}

/// Verifies preparation reports a poisoned task registry instead of replacing the stored prompt snapshot with a fallback.
/// 验证准备阶段会报告中毒的任务注册表，而不是用回退值替换已存储的提示词快照。
#[test]
fn task_runtime_preparation_request_reports_poisoned_prompt_snapshot_registry() {
    // parentSessionId identifies the main execution context that provides the fallback snapshot.
    // parentSessionId 标识提供回退快照的主执行上下文。
    let parent_session_id = Uuid::new_v4();
    // taskId identifies the child whose authoritative task record cannot be read.
    // taskId 标识权威任务记录无法读取的子任务。
    let task_id = Uuid::new_v4();
    // providerConfig supplies the minimal runtime foundation required by request preparation.
    // providerConfig 提供请求准备所需的最小运行时基础配置。
    let provider_config = ProviderConfigurationFile::default();
    // foundation owns the task registry deliberately poisoned below.
    // foundation 持有下方刻意中毒的任务注册表。
    let foundation = RuntimeFoundation::build_from_optional_mcp_access(
        &provider_config,
        &AgentProfileCatalog::default(),
        None,
        None,
    );
    // taskRuntime is the shared handle used by the preparation request to read task records.
    // taskRuntime 是准备请求读取任务记录时使用的共享句柄。
    let task_runtime = foundation.task_runtime();
    // poisonResult proves the task registry can no longer provide authoritative snapshot facts.
    // poisonResult 证明任务注册表已无法提供权威快照事实。
    let poison_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // guard keeps the registry locked until the deliberate panic poisons it.
        // guard 将注册表保持加锁到刻意 panic，使其进入中毒状态。
        let _guard = task_runtime
            .sessions
            .write()
            .expect("task-session registry should lock before poisoning");
        panic!("poison task-session registry for prompt snapshot preparation test");
    }));
    assert!(poison_result.is_err());
    // parentRequest contains a valid fallback that must not hide the failed authoritative lookup.
    // parentRequest 包含合法回退值，但它不得掩盖权威查询失败。
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.agent_prompt_snapshot =
        ExecutionAgentPromptSnapshot::fixed_parent_runtime("Fallback parent agent prompt");
    // context carries the poisoned foundation into child request preparation.
    // context 将已中毒的运行时基础传入子请求准备流程。
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    // invocation describes the child execution whose stored prompt identity is authoritative.
    // invocation 描述已存储提示词身份具有权威性的子任务执行。
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    // resolvedConfig supplies the effective child execution settings.
    // resolvedConfig 提供子任务执行的生效配置。
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    // error is the explicit registry diagnostic returned before any fallback can be selected.
    // error 是选择任何回退值之前返回的明确注册表诊断。
    let error = build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
        .expect_err("poisoned task-session registry should reject request preparation");

    assert!(error.contains("task-session registry is locked"));
    assert!(error.contains(&task_id.to_string()));
}

/// Verifies child execution requests do not inherit provider context injection from the parent turn.
/// 验证子智能体执行请求不会继承父回合的 Provider 上下文注入。
#[test]
fn task_runtime_preparation_request_clears_parent_context_injection() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.context_injection = Some(vulcan_core::types::ProviderContextInjection {
        persistent_blocks: vec![String::from("<memory>parent-only</memory>")],
        transient_prefix: String::new(),
        fingerprint: String::from("parent-injection"),
        ..vulcan_core::types::ProviderContextInjection::default()
    });
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("plain-child"),
        prompt: String::from("reply ok"),
        description: Some(String::from("Reply ok")),
        subagent: None,
        invocation_config: TaskInvocationConfig::main("reply ok"),
        display_title: String::from("Reply ok"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert!(child_request.context_injection.is_none());
}

/// Verifies TaskSession requests rebuild child-owned transient runtime state from scratch.
/// 验证 TaskSession 请求会从零重建子级拥有的临时运行态。
#[tokio::test]
async fn task_runtime_preparation_request_clears_parent_transient_runtime_state() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.project_id = Some(String::from("parent-project"));
    parent_request.provider_route_lease_identity =
        Some(vulcan_workbench_model::SessionProviderRouteLeaseIdentity {
            schema_version: 1,
            provider_id: String::from("parent-provider"),
            connection_id: String::from("parent-connection"),
            model_id: String::from("parent-model"),
            protocol_profile_id: String::from("openai-responses.v1"),
            manifest_revision: 7,
            manifest_generation: 11,
            catalog_revision: String::from("parent-catalog"),
            route_revision: String::from("parent-route"),
        });
    parent_request.tool_request_rejection_reason = Some(String::from("parent rejection"));
    parent_request.tool_request_rejection_all_tools = true;
    parent_request
        .tool_request_rejection_tool_ids
        .push(String::from("parent_tool"));
    parent_request
        .tool_request_hidden_tool_ids
        .push(String::from("parent_hidden_tool"));
    parent_request
        .boundary_events
        .push(vulcan_session_boundary::SessionBoundaryEvent::new(
            "parent-boundary",
            SessionNodeId::from(parent_session_id),
            1,
            vulcan_session_boundary::SessionBoundaryEventKind::TurnStarted,
            vulcan_session_boundary::SessionEventScope::Turn,
            vulcan_session_boundary::SessionEventVisibility::Hidden,
            1,
        ));
    parent_request
        .runtime_system_updates
        .push(vulcan_context::RuntimeSystemUpdateEvent {
            turn_id: Some(String::from("parent-turn")),
            update_id: String::from("parent-update"),
            effective_after_event_id: Some(String::from("parent-boundary")),
            text: String::from("Parent-only dynamic system update."),
            trust: vulcan_context::RuntimeSystemUpdateTrust::TrustedHost,
            lowering_hint: vulcan_context::RuntimeSystemUpdateLoweringHint::Auto,
            fingerprint: Some(String::from("parent-fingerprint")),
            source: Some(String::from("parent")),
        });
    parent_request.session_goal_context = Some(ExecutionSessionGoalContext {
        goal_id: String::from("goal-1"),
        prompt_context: String::from("Parent goal context"),
    });
    parent_request.session_plan_context = Some(String::from("Parent plan context"));
    parent_request
        .embedded_turn_usage_segments
        .push(SessionTurnUsageSegment {
            kind: SessionTurnUsageSegmentKind::ContextCompaction,
            trigger: Some(String::from("parent")),
            execution_profile: None,
            provider_id: None,
            provider_name_snapshot: None,
            model_id: None,
            model_name_snapshot: None,
            provider_call_count: 1,
            tool_call_count: 0,
            input_tokens: 10,
            uncached_input_tokens: None,
            output_tokens: 2,
            reasoning_tokens: 0,
            total_tokens: 12,
            cached_input_tokens: None,
            cache_creation_input_tokens: None,
        });
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("plain-child"),
        prompt: String::from("reply ok"),
        description: Some(String::from("Reply ok")),
        subagent: None,
        invocation_config: TaskInvocationConfig::main("reply ok"),
        display_title: String::from("Reply ok"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid task runtime preparation");

    assert!(child_request.conversation_hook_turn_id.is_none());
    assert!(child_request.provider_route_lease_identity.is_none());
    assert!(child_request.tool_request_rejection_reason.is_none());
    assert!(!child_request.tool_request_rejection_all_tools);
    assert!(child_request.tool_request_rejection_tool_ids.is_empty());
    assert_eq!(
        child_request.tool_request_hidden_tool_ids,
        expected_child_forbidden_tool_ids()
    );
    assert!(child_request.boundary_events.is_empty());
    assert!(child_request.runtime_system_updates.is_empty());
    assert!(child_request.session_goal_context.is_none());
    assert!(child_request.session_plan_context.is_none());
    assert!(child_request.embedded_turn_usage_segments.is_empty());
    assert_eq!(child_request.session_id, task_id);
    assert_eq!(child_request.project_id.as_deref(), Some("parent-project"));
}

/// Verifies a child request inherits the immutable knowledge snapshot without losing its storage handle.
/// 验证子请求继承不可变知识库快照且不会丢失其存储句柄。
#[test]
fn task_runtime_preparation_request_preserves_enabled_knowledge_access() {
    let parent_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut parent_request = test_parent_execution_request(parent_session_id);
    parent_request.controller_runtime =
        Some(HostRuntimeHandle::new_for_test(HostRuntimeMetadata {
            data_root: std::env::temp_dir(),
            sqlite_path: std::env::temp_dir().join("unused.sqlite3"),
            sqlite_binding_id: String::from("knowledge-child-test-binding"),
            system_statistics_sqlite_path: std::env::temp_dir().join("unused-statistics.sqlite3"),
            system_statistics_sqlite_binding_id: String::from(
                "knowledge-child-test-statistics-binding",
            ),
        }));
    parent_request.knowledge_access = Some(ExecutionKnowledgeAccessContext {
        project_id: String::from("project-a"),
        library_ids: vec![String::from("550e8400-e29b-41d4-a716-446655440000")],
        search_enabled: true,
    });
    let context = TaskExecutionRuntimeContext::new(
        provider_config,
        Arc::new(foundation),
        None,
        parent_request,
    );
    let invocation = TaskExecutionRequest {
        current_session_id: parent_session_id,
        root_session_id: parent_session_id,
        task_id,
        execution_id: String::from("knowledge-execution"),
        public_task_id: String::from("knowledge-child"),
        prompt: String::from("search project knowledge"),
        description: Some(String::from("Search project knowledge")),
        subagent: None,
        invocation_config: TaskInvocationConfig::main("search project knowledge"),
        display_title: String::from("Search project knowledge"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let resolved_config = test_resolved_config(
        &test_preparation_controller_config("Base prompt"),
        &invocation.invocation_config,
    );

    let (_, child_request) =
        build_task_runtime_preparation_request(&context, &invocation, &resolved_config)
            .expect("valid knowledge-enabled task runtime preparation");

    let access = child_request
        .knowledge_access
        .expect("child should inherit knowledge access");
    assert_eq!(access.project_id, "project-a");
    assert_eq!(
        access.library_ids,
        vec![String::from("550e8400-e29b-41d4-a716-446655440000")]
    );
    assert!(child_request.controller_runtime.is_some());
}

/// Verifies stored child-task controller snapshots keep runtime knobs but not prompt material.
/// 验证已存储的子任务控制器快照会保留运行参数但不会保留提示词材料。
#[test]
fn build_task_controller_config_reuses_stored_controller_state_without_prompt() {
    let base = build_test_controller_config("Base prompt");
    let invocation_config = TaskInvocationConfig::main("Analyze the current repository.");
    let resolved_config = test_resolved_config(&base, &invocation_config);
    let stored = CoreControllerConfig {
        provider_id: String::from("stored-provider"),
        model_id: String::from("stored-model"),
        system_prompt: String::from("Stored prompt"),
        prompt_layers: vulcan_core::types::ProviderPromptLayers::from_system_prompt(String::from(
            "Stored prompt",
        )),
        temperature: Some(0.7),
        max_turns: 3,
        additional_params: Some(json!({ "stored": true })),
        context_injection: None,
    };

    let config = build_task_controller_config(
        &base,
        Some(stored.clone()),
        &Some(String::from("Analyze the current repository.")),
        &Some(String::from("explorer")),
        &invocation_config,
        &resolved_config,
    );

    assert!(config.system_prompt.is_empty());
    assert!(config.prompt_layers.is_empty());
    assert_eq!(config.provider_id, base.provider_id);
    assert_eq!(config.model_id, base.model_id);
    assert_eq!(config.temperature, stored.temperature);
    assert_eq!(config.max_turns, stored.max_turns);
    assert_eq!(config.additional_params, stored.additional_params);
}

/// Verifies parent controller preambles are not inherited as TaskSession prompt layers.
/// 验证父级控制器前导语不会作为 TaskSession 提示词层继承。
#[test]
fn task_parent_effective_config_ignores_rendered_controller_prompt() {
    let mut controller_config = build_test_controller_config("Provider rendered preamble");
    controller_config.system_prompt =
        String::from("Provider base\n\nProject rules\n\nTool catalog\n\nParent agent prompt");

    let effective_config = core_controller_config_to_effective_config(&controller_config);

    assert_eq!(
        effective_config.provider_model.provider_id.as_deref(),
        Some(controller_config.provider_id.as_str())
    );
    assert_eq!(
        effective_config.provider_model.model_id.as_deref(),
        Some(controller_config.model_id.as_str())
    );
    assert!(
        effective_config.system_prompt_layers.is_empty(),
        "provider-rendered controller preambles must not be inherited by child-agent prompt config"
    );
}

/// Verifies catalog expert prompts are extracted as functional subagent prompt text.
/// 验证目录专家提示词会提取为功能型智能体提示词文本。
#[test]
fn task_functional_system_prompt_extracts_expert_profile_prompt() {
    let base = build_test_controller_config("Base prompt");
    let mut invocation_config =
        TaskInvocationConfig::with_profile("engineering/code-reviewer", "Review code");
    invocation_config.subagent_mode = Some(String::from(SUBAGENT_MODE_EXPERT));
    let mut profile = vulcan_task_session::SubagentProfile::new(
        "engineering/code-reviewer",
        "Code Review Expert",
    );
    profile.base_system_prompt = Some(String::from(
        "You are the catalog code review expert. Apply review-specific rules.",
    ));
    let resolved_config = TaskSessionConfigResolver::resolve(TaskSessionConfigResolutionInput {
        global_default_config: SessionEffectiveConfig::default(),
        parent_config: Some(core_controller_config_to_effective_config(&base)),
        profile: Some(profile),
        invocation: invocation_config.clone(),
    });

    let prompt = task_functional_system_prompt(&base, &invocation_config, &resolved_config)
        .expect("expert profile prompt should become functional prompt text");

    assert!(prompt.contains("catalog code review expert"));
    assert!(!prompt.contains("Base prompt"));
}

/// Verifies default child-task controller config keeps controller concerns only.
/// 验证默认子任务控制器配置只保留控制器职责。
#[test]
fn build_task_controller_config_does_not_embed_subagent_prompt() {
    let base = build_test_controller_config("Base prompt");
    let description = Some(String::from("Analyze the current repository."));
    let subagent = Some(String::from("explorer"));
    let invocation_config = TaskInvocationConfig::main("Analyze the current repository.");
    let resolved_config = test_resolved_config(&base, &invocation_config);

    let config = build_task_controller_config(
        &base,
        None,
        &description,
        &subagent,
        &invocation_config,
        &resolved_config,
    );

    assert!(config.system_prompt.is_empty());
    assert!(config.prompt_layers.is_empty());
    assert!(!config.system_prompt.contains("Subagent identity"));
    assert!(!config.system_prompt.contains("Delegated task"));
}

/// Verifies invocation-level system prompt overrides become functional prompt text.
/// 验证调用级系统提示词覆盖会转为功能型提示词文本。
#[test]
fn task_functional_system_prompt_uses_invocation_system_prompt() {
    let base = build_test_controller_config("Base prompt");
    let mut invocation_config = TaskInvocationConfig::main("Review code");
    invocation_config.inherit_parent_config = Some(false);
    invocation_config.system_prompt = Some(String::from("You are a strict code reviewer."));
    invocation_config.system_prompt_append = Some(String::from("Focus only on correctness."));
    let resolved_config = test_resolved_config(&base, &invocation_config);

    let prompt = task_functional_system_prompt(&base, &invocation_config, &resolved_config)
        .expect("invocation prompt should become functional prompt text");

    assert!(!prompt.contains("Base prompt"));
    assert!(prompt.contains("You are a strict code reviewer."));
    assert!(prompt.contains("Focus only on correctness."));
}

/// Verifies flexible task arguments ignore legacy profile fields and keep supported overrides.
/// 验证灵活 task 参数会忽略旧 profile 字段并保留受支持覆盖项。
#[test]
fn task_invocation_config_ignores_profile_and_keeps_supported_overrides() {
    let mut args = test_task_args("review code", None);
    args.provider_model = Some(json!({
        "provider": "deepseek",
        "model": "deepseek-v4",
        "reasoning": "high",
        "mode": "Plan"
    }));
    args.tools = Some(json!({
        "allowed": ["shell_command", "vulcan_file_read"],
        "disabled": ["vmm_memory_write"]
    }));
    args.skills = Some(json!({
        "enabled": ["review.skill"],
        "disabled": ["draft.skill"]
    }));
    args.luaskills = Some(json!({ "enabled": ["vulcan-codekit"] }));
    args.mcp = Some(json!({ "servers": ["local-dev"] }));
    args.context_compaction = Some(json!({
        "context_budget": 12000,
        "max_provider_requests": 4,
        "auto_compaction_enabled": true
    }));
    args.runtime_policy = Some(json!({
        "vmmEnabled": true,
        "memoryRecallEnabled": true,
        "databaseProjectionEnabled": true
    }));
    args.extra = Some(json!({ "temperature": 0.1, "max_turns": 2 }));

    let config = task_invocation_config_from_args(&args);

    assert_eq!(
        config.provider_model.provider_id.as_deref(),
        Some("deepseek")
    );
    assert_eq!(
        config.provider_model.model_id.as_deref(),
        Some("deepseek-v4")
    );
    assert_eq!(config.provider_model.reasoning_effort.as_deref(), None);
    assert_eq!(
        config.provider_model.execution_mode.as_deref(),
        Some("Plan")
    );
    assert_eq!(
        config.tool_exposure.allowed_tools,
        vec!["shell_command", "vulcan_file_read"]
    );
    assert_eq!(
        config.tool_exposure.disabled_tools,
        vec!["vmm_memory_write"]
    );
    assert_eq!(config.prompt_skills.enabled, vec!["review.skill"]);
    assert_eq!(config.prompt_skills.disabled, vec!["draft.skill"]);
    assert_eq!(config.context_compaction.context_budget, Some(12000));
    assert_eq!(config.context_compaction.max_provider_requests, Some(4));
    assert_eq!(
        config.context_compaction.auto_compaction_enabled,
        Some(true)
    );
    assert_eq!(config.runtime_policy.vmm_enabled, Some(true));
    assert_eq!(config.runtime_policy.memory_recall_enabled, Some(true));
    assert_eq!(
        config.runtime_policy.database_projection_enabled,
        Some(true)
    );
    assert_eq!(config.extra["temperature"], json!(0.1));
}

/// Verifies TaskSession compaction planning follows the resolved automatic-compaction toggle.
/// 验证 TaskSession 压缩规划会跟随已解析的自动压缩开关。
#[test]
fn task_context_compaction_policy_follows_resolved_toggle() {
    let mut snapshot = ContextCompactionPolicySnapshot {
        auto_compaction_enabled: false,
        ..Default::default()
    };

    let disabled_policy = task_context_compaction_policy_from_snapshot(&snapshot);

    assert!(!disabled_policy.auto);
    assert!(disabled_policy.prune);

    snapshot.auto_compaction_enabled = true;
    let enabled_policy = task_context_compaction_policy_from_snapshot(&snapshot);

    assert!(enabled_policy.auto);
    assert_eq!(
        enabled_policy.tail_turns,
        ContextCompactionPolicy::default().tail_turns
    );
}

/// Verifies provider-request compaction requires automatic compaction and a positive threshold.
/// 验证 Provider 请求数压缩必须同时启用自动压缩并配置正数阈值。
#[test]
fn task_provider_request_limit_requires_auto_compaction_and_positive_limit() {
    let mut policy = ContextCompactionPolicySnapshot {
        auto_compaction_enabled: true,
        max_provider_requests: Some(3),
        ..Default::default()
    };

    assert!(task_provider_request_limit_is_enabled(&policy));
    assert!(!task_provider_request_limit_reached(&policy, 2));
    assert!(task_provider_request_limit_reached(&policy, 3));

    policy.auto_compaction_enabled = false;
    assert!(!task_provider_request_limit_is_enabled(&policy));
    assert!(!task_provider_request_limit_reached(&policy, 4));

    policy.auto_compaction_enabled = true;
    policy.max_provider_requests = Some(0);
    assert!(!task_provider_request_limit_is_enabled(&policy));
    assert!(!task_provider_request_limit_reached(&policy, 4));
}

/// Verifies shared-runtime task report conversion preserves the final assistant message id and cumulative usage.
/// 验证共享运行时任务报告转换会保留最终助手消息标识与累计用量。
#[test]
fn task_execution_outcome_from_report_preserves_final_assistant_message_id() {
    let root_session_id = Uuid::new_v4();
    let task_id = Uuid::new_v4();
    let snapshot = CoreConversationSnapshot {
        messages: vec![vulcan_core::types::ConversationMessage {
            id: String::from("assistant-final"),
            payload: vulcan_core::types::ConversationPayload::Assistant {
                text: String::from("done"),
                reasoning: String::new(),
                provider_message_id: None,
                provider_message_state: None,
                usage: None,
                tool_calls: Vec::new(),
            },
        }],
        records: Vec::new(),
        continuation: Default::default(),
    };
    let invocation = TaskExecutionRequest {
        current_session_id: root_session_id,
        root_session_id,
        task_id,
        execution_id: String::from("test-execution"),
        public_task_id: String::from("agent-review"),
        prompt: String::from("review this change"),
        description: Some(String::from("Review code")),
        subagent: Some(String::from("reviewer")),
        invocation_config: TaskInvocationConfig::main("review this change"),
        display_title: String::from("Review code (reviewer)"),
        parent_task_id: None,
        depth: 1,
        snapshot: CoreConversationSnapshot::default(),
        controller_config: None,
        is_resumed: false,
    };
    let controller_config = build_test_controller_config("Base prompt");
    let resolved_config = test_resolved_config(&controller_config, &invocation.invocation_config);
    let last_provider_usage = vulcan_core::types::ProviderUsageSnapshot {
        input_tokens: Some(120),
        uncached_input_tokens: None,
        output_tokens: Some(30),
        reasoning_tokens: Some(10),
        total_tokens: Some(160),
        cached_input_tokens: Some(40),
        cache_creation_input_tokens: None,
        ..vulcan_core::types::ProviderUsageSnapshot::default()
    };
    let cumulative_provider_usage = vulcan_core::types::ProviderUsageSnapshot {
        input_tokens: Some(220),
        uncached_input_tokens: None,
        output_tokens: Some(55),
        reasoning_tokens: Some(25),
        total_tokens: Some(300),
        cached_input_tokens: Some(80),
        cache_creation_input_tokens: None,
        ..vulcan_core::types::ProviderUsageSnapshot::default()
    };
    let report = ExecutionRunReport {
        session_id: task_id,
        preparation: None,
        assistant_output: Some(String::from("done")),
        thinking_output: None,
        conversation_state: Some(
            core_snapshot_to_session_conversation_state(&snapshot)
                .expect("valid task report conversation state"),
        ),
        provider_request_count: 2,
        last_successful_provider_usage: Some(last_provider_usage),
        cumulative_successful_provider_usage: Some(cumulative_provider_usage),
        embedded_turn_usage_segments: Vec::new(),
        mcp_discovery_rows: Vec::new(),
        mcp_discovery_errors: Vec::new(),
        warnings: Vec::new(),
        error: None,
        provider_failure_category: None,
        controller_events: vec![vulcan_core::types::CoreEvent {
            kind: vulcan_core::types::CoreEventKind::ToolFinished,
            title: String::from("工具调用完成"),
            body: String::from("done"),
            metadata: None,
        }],
    };

    let outcome =
        task_execution_outcome_from_report(&invocation, controller_config, resolved_config, report)
            .expect("shared-runtime report should convert");

    assert_eq!(
        outcome.final_assistant_message_id.as_deref(),
        Some("assistant-final")
    );
    assert_eq!(outcome.final_output_text, "done");
    assert_eq!(outcome.tool_calls_processed, 1);
    assert!(outcome.usage_segments.is_empty());
}

/// Verifies orchestration info reports the session's own model, not the global active model.
/// 验证调度信息报告会话自身的模型，而非全局激活模型。
#[tokio::test]
async fn orchestration_info_reports_the_session_route_as_session_model() {
    let task_runtime = Arc::new(TaskRuntime::new());
    let session_id = Uuid::new_v4();
    let provider_config = ProviderConfigurationFile::default();
    // The test foundation's global active model is openrouter/openai/gpt-5.6-sol.
    // 测试基础架构的全局激活模型为 openrouter/openai/gpt-5.6-sol。
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut request = test_parent_execution_request(session_id);
    request.provider_id_override = Some(String::from("openrouter"));
    request.model_id_override = Some(String::from("vendor/session-model"));
    let context =
        TaskExecutionRuntimeContext::new(provider_config, Arc::new(foundation), None, request);
    let _guard = task_runtime
        .install_execution_context(session_id, context)
        .expect("execution context should install");

    let result = task_runtime
        .invoke_agent_orchestration_info(session_id, json!({ "sections": ["models"] }))
        .await
        .expect("orchestration info should resolve the session model");

    assert_eq!(
        result.model_output["session_model"]["selector"],
        "openrouter/vendor/session-model"
    );
}

/// Builds one allowlist entry for subagent model tests.
/// 为子代理模型测试构建一条白名单条目。
fn test_grant(
    provider_id: &str,
    model_id: &str,
    note: &str,
) -> crate::provider_config::SubagentModelGrant {
    crate::provider_config::SubagentModelGrant {
        provider_id: provider_id.to_string(),
        model_id: model_id.to_string(),
        note: note.to_string(),
    }
}

/// Builds a context whose session runs `session_model` and whose system allowlist is `system`.
/// 构建会话运行 `session_model`、系统白名单为 `system` 的上下文。
fn allowlist_test_context(
    session_model: &str,
    system: Vec<crate::provider_config::SubagentModelGrant>,
    session: Option<Vec<crate::provider_config::SubagentModelGrant>>,
) -> TaskExecutionRuntimeContext {
    let provider_config = ProviderConfigurationFile {
        subagent_models: system,
        ..ProviderConfigurationFile::default()
    };
    let foundation = crate::agent_runtime::execution_preparation::tests::test_runtime_foundation(
        &provider_config,
    );
    let mut request = test_parent_execution_request(Uuid::new_v4());
    request.provider_id_override = Some(String::from("openrouter"));
    request.model_id_override = Some(session_model.to_string());
    request.subagent_model_policy =
        session.map(|models| crate::provider_config::SubagentModelPolicy {
            include_session_model: true,
            models,
        });
    TaskExecutionRuntimeContext::new(provider_config, Arc::new(foundation), None, request)
}

/// Builds the explicit `spawn_agent.model` snapshot for `selector`.
/// 为 `selector` 构建显式 `spawn_agent.model` 快照。
fn explicit_model(provider_id: &str, model_id: &str) -> ProviderModelSnapshot {
    ProviderModelSnapshot {
        provider_id: Some(provider_id.to_string()),
        model_id: Some(model_id.to_string()),
        ..ProviderModelSnapshot::default()
    }
}

/// Installs a synthetic effective reasoning contract without any external Provider request.
fn reasoning_test_context(
    support: vulcan_ai_contract::CapabilitySupport,
    control: vulcan_ai_contract::ReasoningControlMode,
    efforts: Vec<vulcan_ai_contract::ReasoningEffort>,
) -> TaskExecutionRuntimeContext {
    let context = allowlist_test_context("openai/gpt-5.6-sol", Vec::new(), None);
    let runtime = context.foundation.public_ai_runtime().unwrap();
    let mut configuration = runtime.configuration_snapshot().unwrap();
    configuration.model_capability_overrides.insert(
        vulcan_provider_adapters::PersistedAiConfiguration::provider_model_key(
            "openrouter",
            "openai/gpt-5.6-sol",
        ),
        vulcan_provider_adapters::ModelCapabilityOverrides {
            reasoning: Some(support),
            reasoning_control: Some(control),
            reasoning_efforts: Some(efforts),
            ..Default::default()
        },
    );
    runtime
        .replace_configuration(configuration.clone())
        .unwrap();
    runtime
        .reapply_model_catalog_overlays(&configuration)
        .unwrap();
    context
}

/// Checks explicit effort admission against the resolved target model, including fixed-off and adaptive models.
/// 验证显式档位按解析出的目标模型准入，覆盖固定关闭与自适应模型。
#[test]
fn explicit_spawn_reasoning_matches_the_target_models_capabilities() {
    use vulcan_ai_contract::{CapabilitySupport, ReasoningControlMode, ReasoningEffort};

    for (efforts, requested, expected) in [
        (
            vec![ReasoningEffort::High, ReasoningEffort::Low],
            "low",
            ReasoningEffortLevel::Low,
        ),
        (
            vec![ReasoningEffort::XHigh, ReasoningEffort::Medium],
            "x-high",
            ReasoningEffortLevel::XHigh,
        ),
        (
            vec![ReasoningEffort::Max, ReasoningEffort::High],
            "max",
            ReasoningEffortLevel::Max,
        ),
        (
            vec![ReasoningEffort::Ultra, ReasoningEffort::Low],
            "ultra",
            ReasoningEffortLevel::Ultra,
        ),
        (
            vec![ReasoningEffort::Adaptive],
            "adaptive",
            ReasoningEffortLevel::Adaptive,
        ),
    ] {
        let context = reasoning_test_context(
            CapabilitySupport::Native,
            ReasoningControlMode::EffortSelection,
            efforts,
        );
        assert_eq!(
            resolve_explicit_child_reasoning_effort(
                &context.foundation,
                "openrouter",
                "openai/gpt-5.6-sol",
                requested,
            )
            .unwrap(),
            expected,
        );
        assert!(
            resolve_explicit_child_reasoning_effort(
                &context.foundation,
                "openrouter",
                "openai/gpt-5.6-sol",
                "minimal",
            )
            .is_err()
        );
    }
    let context = reasoning_test_context(
        CapabilitySupport::Unsupported,
        ReasoningControlMode::FixedOff,
        vec![ReasoningEffort::None],
    );
    assert_eq!(
        resolve_explicit_child_reasoning_effort(
            &context.foundation,
            "openrouter",
            "openai/gpt-5.6-sol",
            "none",
        )
        .unwrap(),
        ReasoningEffortLevel::None,
    );
    assert!(
        resolve_explicit_child_reasoning_effort(
            &context.foundation,
            "openrouter",
            "openai/gpt-5.6-sol",
            "high",
        )
        .is_err()
    );
    assert_eq!(
        child_model_reasoning_efforts(&vulcan_ai_contract::ModelCapabilities::default()),
        vec![ReasoningEffortLevel::Off],
    );
}

/// Checks the initial provider request, resident follow-up, and durable recovery against the same effort.
/// 验证初次供应商请求、进程内续跑及持久恢复的档位一致。
#[test]
fn spawn_reasoning_reaches_provider_capture_and_exact_restoration() {
    use vulcan_ai_contract::{CapabilitySupport, ReasoningControlMode, ReasoningEffort};

    let mut context = reasoning_test_context(
        CapabilitySupport::Native,
        ReasoningControlMode::EffortSelection,
        vec![
            ReasoningEffort::High,
            ReasoningEffort::Low,
            ReasoningEffort::XHigh,
        ],
    );
    context.request_template.reasoning_effort = ReasoningEffortLevel::High;
    let runtime = context.foundation.task_runtime();
    let parent_id = context.request_template.session_id;
    let _registration = runtime
        .install_execution_context(parent_id, context.clone())
        .unwrap();
    for (index, (requested, expected)) in [
        (None, ReasoningEffortLevel::High),
        (Some("low"), ReasoningEffortLevel::Low),
        (Some("x-high"), ReasoningEffortLevel::XHigh),
        (Some("off"), ReasoningEffortLevel::Off),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = json!({"message": "Review", "task_name": format!("review-{index}")});
        if let Some(requested) = requested {
            args["reasoning_effort"] = json!(requested);
        }
        let parsed =
            parse_task_tool_arguments(task_tool_args_from_spawn_agent_args(args).unwrap()).unwrap();
        let identifier = resolve_new_spawn_task_session_id(&runtime, parent_id, &parsed).unwrap();
        let mut invocation =
            prepare_task_execution_request(&runtime, parent_id, identifier, parsed).unwrap();
        let resolved = test_resolved_config(
            &test_preparation_controller_config("Base"),
            &invocation.invocation_config,
        );
        let (_, child) =
            build_task_runtime_preparation_request(&context, &invocation, &resolved).unwrap();
        assert_eq!(child.reasoning_effort, expected);
        assert_eq!(
            context.request_template.reasoning_effort,
            ReasoningEffortLevel::High
        );
        let blueprint = crate::agent_runtime::provider::resolve_public_ai_provider_blueprint(
            context.foundation.public_ai_runtime().unwrap().as_ref(),
            &child.session_id.to_string(),
            None,
            child.reasoning_effort,
            child.provider_id_override.as_deref(),
            child.model_id_override.as_deref(),
            child.connection_id_override.as_deref(),
        )
        .unwrap();
        assert_eq!(blueprint.reasoning.requested_effort, expected);
        let mut profile = question_request_profile(child.session_id);
        profile.invocation_config = invocation.invocation_config.clone();
        profile.resolved_config = resolved.clone();
        profile.business_execution_id = invocation.execution_id.clone();
        profile.effective_config =
            capture_child_effective_config(&resolved.effective_config, &child).unwrap();
        let profile: vulcan_session_core::v1::child_execution::ChildExecutionProfile =
            serde_json::from_value(serde_json::to_value(profile).unwrap()).unwrap();
        let mut restored = test_parent_execution_request(child.session_id);
        restored.prompt.clear();
        restored.prompt_purpose = ExecutionPromptPurpose::QuestionExecution;
        restore_child_question_request(&mut restored, &profile, 7).unwrap();
        assert_eq!(restored.reasoning_effort, expected);
        // Rebuild an inbox successor from the resident task record and the unchanged parent context.
        // 用进程内的任务记录及原父级上下文重建收件箱后继执行。
        let follow_up_args = parse_task_tool_arguments(json!({
            "task_id": invocation.public_task_id,
            "prompt": "Follow-up",
        }))
        .unwrap();
        // The existing child identity must survive the follow-up without a new spawn.
        // 续跑必须沿用已有子代理身份。
        let follow_up_id = resolve_task_session_id(&runtime, parent_id, &follow_up_args).unwrap();
        assert!(follow_up_id.is_resumed);
        // This uses the same task record preparation as the send_message inbox path.
        // 与 send_message 的收件箱路径共用同一任务记录准备逻辑。
        let follow_up =
            prepare_task_execution_request(&runtime, parent_id, follow_up_id, follow_up_args)
                .unwrap();
        assert_eq!(follow_up.task_id, invocation.task_id);
        // Re-resolve the successor's config before using the parent template, as the live backend does.
        // 与实际后端一致，重新解析后继执行配置，然后使用父请求模板。
        let follow_up_config = test_resolved_config(
            &test_preparation_controller_config("Base"),
            &follow_up.invocation_config,
        );
        // The child request must keep the exact explicit effort even though the template comes from the parent.
        // 即使模板来自父级，子请求也必须保留精确的显式档位。
        let (_, resumed) =
            build_task_runtime_preparation_request(&context, &follow_up, &follow_up_config)
                .unwrap();
        assert_eq!(resumed.reasoning_effort, expected);
        invocation.is_resumed = true;
        // Cold recovery starts from the captured child template and exact original execution identity.
        // 冷恢复从捕获的子请求模板及原执行的精确身份开始。
        let mut resumed_context = context.clone();
        restored.prompt_purpose = ExecutionPromptPurpose::AgentTask;
        resumed_context.request_template = restored;
        resumed_context.recovered_child_profile = Some(profile);
        let (_, recovered) =
            build_task_runtime_preparation_request(&resumed_context, &invocation, &resolved)
                .unwrap();
        assert_eq!(recovered.reasoning_effort, expected);
    }
    let parsed = parse_task_tool_arguments(
        task_tool_args_from_spawn_agent_args(json!({
            "message": "Review", "task_name": "unsupported", "reasoning_effort": "max",
        }))
        .unwrap(),
    )
    .unwrap();
    let identifier = resolve_new_spawn_task_session_id(&runtime, parent_id, &parsed).unwrap();
    let invocation =
        prepare_task_execution_request(&runtime, parent_id, identifier, parsed).unwrap();
    let resolved = test_resolved_config(
        &test_preparation_controller_config("Base"),
        &invocation.invocation_config,
    );
    assert!(build_task_runtime_preparation_request(&context, &invocation, &resolved).is_err());
}

#[tokio::test]
async fn orchestration_reasoning_efforts_match_spawn_choices_and_visible_projection() {
    use vulcan_ai_contract::{CapabilitySupport, ReasoningControlMode, ReasoningEffort};
    let context = reasoning_test_context(
        CapabilitySupport::Native,
        ReasoningControlMode::EffortSelection,
        vec![ReasoningEffort::XHigh, ReasoningEffort::Low],
    );
    let rows =
        super::super::invocation_methods::agent_orchestration_info_models(&context, None).unwrap();
    let model = rows
        .iter()
        .find(|row| row["selector"] == "openrouter/openai/gpt-5.6-sol")
        .unwrap();
    assert_eq!(model["reasoning_efforts"], json!(["off", "low", "x-high"]));
    for effort in model["reasoning_efforts"].as_array().unwrap() {
        assert!(
            resolve_explicit_child_reasoning_effort(
                &context.foundation,
                "openrouter",
                "openai/gpt-5.6-sol",
                effort.as_str().unwrap(),
            )
            .is_ok()
        );
    }
    let session_id = context.request_template.session_id;
    let runtime = Arc::new(TaskRuntime::new());
    let _registration = runtime
        .install_execution_context(session_id, context)
        .unwrap();
    let candidate = build_subagent_tool_candidates(runtime, None)
        .into_iter()
        .find(|candidate| candidate.descriptor.id == AGENT_ORCHESTRATION_INFO_TOOL)
        .unwrap();
    let result = (candidate.invoke)(
        json!({"sections": ["models"]}),
        vulcan_tools_manager::VulcanToolInvocationContext {
            session_id: session_id.to_string(),
            turn_id: vulcan_session_core::v1::ids::TurnId::try_new(1).unwrap(),
            request_stream_id: vulcan_session_core::v1::ids::RequestStreamId::try_new("info")
                .unwrap(),
            api_call_id: vulcan_session_core::v1::ids::ApiCallId::try_new(1).unwrap(),
            tool_call_id: vulcan_session_core::v1::ids::ToolCallId::try_new(1).unwrap(),
            tool_seq: vulcan_session_core::v1::ids::Seq::try_new(1).unwrap(),
            controller_tool_call_id: String::from("info"),
            provider_tool_call_id: None,
        },
    )
    .await
    .unwrap();
    let visible = result.model_output.as_str().unwrap();
    for effort in model["reasoning_efforts"].as_array().unwrap() {
        assert!(
            visible.contains(&vulcan_tools_manager::result_markdown::inline_code(
                effort.as_str().unwrap()
            ))
        );
    }
}

#[test]
fn orchestration_reasoning_uses_eligible_accounts_and_omits_unavailable_models() {
    use vulcan_ai_contract::{CapabilitySupport, ReasoningControlMode, ReasoningEffort};
    let mut context = reasoning_test_context(
        CapabilitySupport::Native,
        ReasoningControlMode::EffortSelection,
        vec![ReasoningEffort::Low, ReasoningEffort::High],
    );
    let runtime = context.foundation.public_ai_runtime().unwrap();
    let mut configuration = runtime.configuration_snapshot().unwrap();
    let mut second = configuration.connection_graph.connections["test-openrouter"].clone();
    second.id = String::from("second-account");
    configuration
        .connection_graph
        .connections
        .insert(second.id.clone(), second);
    let mut second_catalog = runtime.source_catalog_snapshot().unwrap()["test-openrouter"].clone();
    second_catalog.connection_id = String::from("second-account");
    runtime
        .stage_source_catalog_for_testing(second_catalog)
        .unwrap();
    configuration
        .connection_graph
        .remember_model_connection("openrouter", "openai/gpt-5.6-sol", "second-account")
        .unwrap();
    configuration.set_model_enabled("openrouter", "vendor/unavailable", true);
    context
        .config
        .subagent_models
        .push(test_grant("openrouter", "vendor/unavailable", ""));
    runtime
        .replace_configuration(configuration.clone())
        .unwrap();
    runtime
        .reapply_model_catalog_overlays(&configuration)
        .unwrap();
    for (disabled, expected_accounts) in [(None, 2), (Some("test-openrouter"), 1)] {
        if let Some(disabled) = disabled {
            configuration
                .set_connection_enabled(disabled, false)
                .unwrap();
            runtime
                .replace_configuration(configuration.clone())
                .unwrap();
        }
        let rows =
            super::super::invocation_methods::agent_orchestration_info_models(&context, None)
                .unwrap();
        assert_eq!(rows.len(), 1);
        let model = rows
            .iter()
            .find(|row| row["selector"] == "openrouter/openai/gpt-5.6-sol")
            .unwrap();
        assert_eq!(model["account_count"], expected_accounts);
        assert_eq!(model["reasoning_efforts"], json!(["off", "low", "high"]));
    }
    configuration
        .set_connection_enabled("second-account", false)
        .unwrap();
    runtime.replace_configuration(configuration).unwrap();
    assert!(
        super::super::invocation_methods::agent_orchestration_info_models(&context, None)
            .unwrap()
            .is_empty()
    );
}

/// Verifies the model list holds only the session model and available allowlisted models with notes.
/// 验证模型清单只含会话模型与可用的白名单模型，并附带备注。
#[test]
fn orchestration_models_list_only_the_session_model_and_granted_models() {
    // Only openrouter/openai/gpt-5.6-sol is an enabled catalog model in the test foundation.
    // 测试基础架构中只有 openrouter/openai/gpt-5.6-sol 是已启用的目录模型。
    let granted = allowlist_test_context(
        "vendor/unlisted",
        vec![
            test_grant("openrouter", "openai/gpt-5.6-sol", "Use for quick reviews."),
            test_grant("openrouter", "vendor/disabled", "Not enabled."),
        ],
        None,
    );
    let rows =
        super::super::invocation_methods::agent_orchestration_info_models(&granted, None).unwrap();
    assert_eq!(rows.len(), 1, "unavailable models must not be listed");
    assert_eq!(rows[0]["selector"], "openrouter/openai/gpt-5.6-sol");
    assert_eq!(rows[0]["note"], "Use for quick reviews.");
    assert_eq!(rows[0]["is_session_model"], false);

    // With no grants, the session model is the only listed model.
    // 没有授权时，会话模型是唯一列出的模型。
    let session_only = allowlist_test_context("openai/gpt-5.6-sol", Vec::new(), None);
    let rows =
        super::super::invocation_methods::agent_orchestration_info_models(&session_only, None)
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["is_session_model"], true);

    // A session allowlist replaces the system list, even when empty.
    // 会话白名单替代系统清单，即使为空。
    let session_override = allowlist_test_context(
        "vendor/unlisted",
        vec![test_grant("openrouter", "openai/gpt-5.6-sol", "")],
        Some(Vec::new()),
    );
    assert!(
        super::super::invocation_methods::agent_orchestration_info_models(&session_override, None)
            .unwrap()
            .is_empty()
    );
}

/// Verifies spawns accept the session model and granted models and reject the rest with guidance.
/// 验证派生接受会话模型与已授权模型，拒绝其余模型并给出指引。
#[test]
fn spawn_models_outside_the_allowlist_are_rejected() {
    let context = allowlist_test_context(
        "vendor/session-model",
        vec![test_grant("openrouter", "openai/gpt-5.6-sol", "")],
        None,
    );
    validate_spawn_model_is_granted(
        &context,
        &explicit_model("openrouter", "vendor/session-model"),
    )
    .expect("the default policy includes the session model");
    validate_spawn_model_is_granted(
        &context,
        &explicit_model("openrouter", "openai/gpt-5.6-sol"),
    )
    .expect("allowlisted models are granted");
    let error =
        validate_spawn_model_is_granted(&context, &explicit_model("openrouter", "vendor/other"))
            .expect_err("models outside the allowlist are rejected");
    assert!(error.contains("openrouter/vendor/other"), "{error}");
}

/// Disabling inheritance rejects explicit and omitted calling-model selections without widening session overrides.
/// 关闭继承会拒绝显式及省略的调用模型选择，不放宽会话覆盖。
/// Uses the in-memory catalog only; verifies both admission and the model-visible list.
/// 仅使用内存目录；同时验证准入及模型可见列表。
#[test]
fn subagent_policy_rejects_unchecked_inheritance_and_accepts_explicit_grants() {
    // Explicitly granting another available model must work while calling-model inheritance stays disabled.
    // 显式授权另一个可用模型必须正常生效，同时调用模型继承保持关闭。
    let mut separate = allowlist_test_context(
        "vendor/parent",
        vec![test_grant(
            "openrouter",
            "openai/gpt-5.6-sol",
            "other model",
        )],
        None,
    );
    separate.config.subagent_exclude_session_model = true;
    assert!(
        validate_spawn_model_is_granted(
            &separate,
            &explicit_model("openrouter", "openai/gpt-5.6-sol")
        )
        .is_ok()
    );
    assert!(validate_spawn_model_is_granted(&separate, &ProviderModelSnapshot::default()).is_err());
    // The available calling model starts excluded, even though it exists in the public catalog.
    // 可用调用模型初始被排除，即使它存在于公开目录中。
    let mut context = allowlist_test_context("openai/gpt-5.6-sol", Vec::new(), None);
    context.config.subagent_exclude_session_model = true;
    assert!(validate_spawn_model_is_granted(&context, &ProviderModelSnapshot::default()).is_err());
    assert!(
        validate_spawn_model_is_granted(
            &context,
            &explicit_model("openrouter", "openai/gpt-5.6-sol")
        )
        .is_err()
    );
    assert!(
        super::super::invocation_methods::agent_orchestration_info_models(&context, None)
            .unwrap()
            .is_empty()
    );
    context
        .config
        .subagent_models
        .push(test_grant("openrouter", "openai/gpt-5.6-sol", "explicit"));
    assert!(validate_spawn_model_is_granted(&context, &ProviderModelSnapshot::default()).is_ok());
    assert_eq!(
        super::super::invocation_methods::agent_orchestration_info_models(&context, None)
            .unwrap()
            .len(),
        1
    );
    context.request_template.subagent_model_policy =
        Some(crate::provider_config::SubagentModelPolicy {
            include_session_model: false,
            models: Vec::new(),
        });
    assert!(validate_spawn_model_is_granted(&context, &ProviderModelSnapshot::default()).is_err());
    context.request_template.subagent_model_policy =
        Some(crate::provider_config::SubagentModelPolicy {
            include_session_model: true,
            models: Vec::new(),
        });
    assert!(validate_spawn_model_is_granted(&context, &ProviderModelSnapshot::default()).is_ok());
}

/// The public orchestration response cannot reintroduce an excluded calling model in a separate section.
/// 公开调度响应不能在独立区块中重新引入被排除的调用模型。
/// Uses the production tool entry with a synthetic context, without Provider calls.
/// 使用带合成上下文的生产工具入口，不调用 Provider。
#[tokio::test]
async fn subagent_policy_hides_excluded_calling_model_in_orchestration_info() {
    // Bind the context to the same exact session used by the orchestration tool.
    // 将上下文绑定到调度工具使用的同一精确会话。
    let runtime = Arc::new(TaskRuntime::new());
    let session_id = Uuid::new_v4();
    let mut context = allowlist_test_context("openai/gpt-5.6-sol", Vec::new(), None);
    context.request_template.session_id = session_id;
    context.request_template.subagent_model_policy =
        Some(crate::provider_config::SubagentModelPolicy {
            include_session_model: false,
            models: Vec::new(),
        });
    // Keep registration alive for the complete tool invocation.
    // 在完整工具调用期间保持注册有效。
    let _registration = runtime
        .install_execution_context(session_id, context)
        .unwrap();
    let result = runtime
        .invoke_agent_orchestration_info(session_id, json!({"sections":["models"]}))
        .await
        .unwrap();
    assert!(result.model_output["models"].as_array().unwrap().is_empty());
    assert!(result.model_output["session_model"].is_null());
}
