//! In-process native VMM data-plane bootstrap and schema.
//! 进程内原生 VMM 数据平面引导与数据结构。

use crate::data_plane::HostRuntimeHandle;
use crate::local_database_runtime::{
    LanceDbDirectoryBinding, LocalDatabaseRuntime, LogicalDatabase,
};
use crate::local_sql;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use vulcan_lancedb_engine::engine::LanceDbEngine;
use vulcan_lancedb_engine::types::{
    LanceDbColumnDef, LanceDbColumnType, LanceDbCosineCandidate, LanceDbCreateTableInput,
    LanceDbDeleteInput, LanceDbInputFormat, LanceDbOutputFormat, LanceDbSearchInput,
    LanceDbUpsertInput,
};
use vulcan_sqlite_engine::sql_exec::SqliteValue;

mod lexical;
pub use lexical::{VmmLexicalDocument, VmmLexicalHit, VmmLexicalIndexCounts};

/// Stable SQLite binding tag reserved for native VMM relational state.
/// 为原生 VMM 关系状态保留的稳定 SQLite 绑定标签。
///
/// Retained as a diagnostic label only: bindings are now keyed by the logical database and its
/// physical path, so nothing resolves a database from this string.
///
/// 仅作为诊断标签保留：绑定现在以逻辑数据库与其物理路径为键，因此没有任何东西再从这个字符串解析数据库。
pub const VMM_SQLITE_BINDING_TAG: &str = "vmm-state";

/// Stable LanceDB binding tag reserved for native VMM vectors.
/// 为原生 VMM 向量保留的稳定 LanceDB 绑定标签。
///
/// Retained as a diagnostic label only, for the same reason as [`VMM_SQLITE_BINDING_TAG`].
/// 仅作为诊断标签保留，理由同 [`VMM_SQLITE_BINDING_TAG`]。
pub const VMM_LANCEDB_BINDING_TAG: &str = "vmm-memory";

/// Stable identifier of the protected fallback VMM project.
/// 受保护兜底 VMM 项目的稳定标识符。
pub const DEFAULT_VMM_PROJECT_ID: i64 = 1;

/// Current schema version of the native VMM relational database.
/// 原生 VMM 关系数据库的当前结构版本。
pub const VMM_SCHEMA_VERSION: i64 = 1;

/// Most characters in a native VMM project name.
/// 原生 VMM 项目名称的最大字符数。
pub const VMM_PROJECT_NAME_MAX_CHARS: usize = 512;

/// Most characters in a native VMM project tag.
/// 原生 VMM 项目标签的最大字符数。
pub const VMM_PROJECT_TAG_MAX_CHARS: usize = 256;

/// Most characters in a VulcanCode project ID bound to a native VMM project.
/// 绑定到原生 VMM 项目的 VulcanCode 项目 ID 的最大字符数。
pub const VMM_VULCAN_PROJECT_ID_MAX_CHARS: usize = 512;

/// Stable key of the single durable native Core storage snapshot.
/// 单一持久化原生 Core 存储快照的稳定键。
pub const VMM_CORE_SNAPSHOT_KEY: &str = "native-core";

/// Prepared mutation state written before any cross-backend maintenance side effect.
/// 在任何跨后端维护副作用前写入的已准备变更状态。
pub const VMM_CORE_MUTATION_PREPARED: &str = "prepared";

/// Relationally committed mutation state awaiting stale-vector cleanup.
/// 关系状态已提交但仍等待陈旧向量清理的变更状态。
pub const VMM_CORE_MUTATION_COMMITTED: &str = "committed";

/// Fully reconciled mutation state safe to replay as an idempotent result.
/// 已完全对账、可安全作为幂等结果重放的变更状态。
pub const VMM_CORE_MUTATION_COMPLETED: &str = "completed";

/// Intake is still running and has not durably produced a pending turn.
/// 登记仍在执行，尚未耐久地产生待分析回合。
pub const VMM_PENDING_ANALYSIS_INTAKING: &str = "intaking";

/// A durable pending turn is ready for host-scheduled analysis.
/// 一个耐久待处理回合已准备好由宿主调度分析。
pub const VMM_PENDING_ANALYSIS_READY: &str = "ready";

/// The analysis job no longer retains its original conversation payload.
/// 分析作业已不再保留其原始会话载荷。
pub const VMM_PENDING_ANALYSIS_COMPLETED: &str = "completed";

/// The analysis job reached the explicit repeated-failure policy and released its turn.
/// 分析作业达到显式重复失败策略并已放行对应回合。
pub const VMM_PENDING_ANALYSIS_BYPASSED: &str = "analysis_bypassed";

/// The analysis job carried an unreadable durable payload and was isolated permanently.
/// 分析作业携带不可读取的耐久载荷并已被永久隔离。
pub const VMM_PENDING_ANALYSIS_CORRUPTED: &str = "corrupted";

/// Maximum Unicode character count accepted for one persisted analysis failure diagnostic.
/// 单条持久分析失败诊断允许的最大 Unicode 字符数。
pub const VMM_PENDING_ANALYSIS_ERROR_CHAR_LIMIT: usize = 512;

/// Completes one reconciled journal row while retaining only its compact idempotent result.
/// 完成一条已对账账本记录，并且只保留其紧凑幂等结果。
const COMPLETE_CORE_MUTATION_SQL: &str = "UPDATE vmm_core_mutations SET state = 'completed', before_snapshot_json = '', after_snapshot_json = '', updated_at_unix_ms = ? WHERE operation_id = ? AND state = 'committed';";

/// Maximum candidate rows requested from LanceDB before exact Core visibility filtering.
/// 在 Core 精确可见性过滤前从 LanceDB 请求的最大候选行数。
pub const VMM_VECTOR_SEARCH_LIMIT: u32 = 10_000;

/// Maximum full-vector rows processed together during a VMM read.
/// VMM 读取时一次处理的完整向量行数上限。
const VMM_VECTOR_READ_BATCH_ROWS: u32 = 200;

/// Read-consistency window the native VMM vector store runs with, in milliseconds.
/// 原生 VMM 向量存储使用的读一致性窗口，单位为毫秒。
const VMM_LANCEDB_READ_CONSISTENCY_MS: u64 = 250;

/// Long-lived in-process bindings for the native VMM SQLite and LanceDB stores.
/// 原生 VMM SQLite 与 LanceDB 存储使用的长生命周期进程内绑定。
#[derive(Clone)]
pub struct VmmDataPlaneHandle {
    /// Shared host-local database runtime that owns this VMM's SQLite and LanceDB stores.
    /// 持有本 VMM SQLite 与 LanceDB 存储的共享宿主本地数据库运行时。
    ///
    /// The handle owns only the local runtime, so this sub-plane cannot reach an external storage process.
    ///
    /// 本句柄只持有本地运行时，因此该子平面无法触及外部存储进程。
    pub local: Arc<LocalDatabaseRuntime>,
    /// Root directory dedicated to native VMM state.
    /// 原生 VMM 状态专用根目录。
    pub data_root: PathBuf,
    /// SQLite file containing relational state and Core snapshots.
    /// 保存关系状态与 Core 快照的 SQLite 文件。
    pub sqlite_path: PathBuf,
    /// LanceDB directory containing memory vectors.
    /// 保存记忆向量的 LanceDB 目录。
    pub lancedb_path: PathBuf,
}

/// Durable native Core maintenance mutation used to resume cross-backend commits.
/// 用于恢复跨后端提交的耐久原生 Core 维护变更。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeVmmCoreMutation {
    /// Stable user-operation UUID used as the idempotency identity.
    /// 作为幂等身份使用的稳定用户操作 UUID。
    pub operation_id: String,
    /// Exact maintenance operation kind, such as migration or clear.
    /// 准确的维护操作类型，例如迁移或清空。
    pub mutation_kind: String,
    /// Current durable state: prepared, committed, or completed.
    /// 当前耐久状态：已准备、已提交或已完成。
    pub state: String,
    /// Full vector-bearing snapshot before an unfinished operation, erased after completion.
    /// 未完成操作前包含向量的完整快照，完成后擦除。
    pub before_snapshot_json: String,
    /// Full vector-bearing snapshot after an unfinished operation, erased after completion.
    /// 未完成操作后包含向量的完整快照，完成后擦除。
    pub after_snapshot_json: String,
    /// Serialized typed operation result returned for transport retries.
    /// 供传输重试返回的已序列化强类型操作结果。
    pub result_json: String,
}

/// Carries one durable host-owned native VMM post-action analysis job.
/// 携带一条由宿主持有的耐久原生 VMM PostAction 分析作业。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeVmmPendingAnalysisJob {
    /// Stable root operation identity supplied by the native VMM client.
    /// 由原生 VMM 客户端提供的稳定根操作身份。
    pub operation_id: String,
    /// Fingerprint of the exact caller request excluding host-generated scheduling time.
    /// 排除宿主生成调度时间的准确调用方请求指纹。
    pub request_fingerprint: String,
    /// Serialized job payload retained only until successful completion.
    /// 仅保留至成功完成的序列化作业载荷。
    pub payload_json: String,
    /// Derived Core storage-mutation identity that atomically binds the pending turn.
    /// 用于原子绑定待处理回合的派生 Core 存储变更身份。
    pub intake_mutation_operation_id: String,
    /// Durable Core turn identity once intake commits.
    /// 登记提交后的耐久 Core 回合身份。
    pub turn_id: Option<String>,
    /// Current host scheduling state.
    /// 当前宿主调度状态。
    pub state: String,
    /// Number of failed background analysis attempts.
    /// 后台分析失败尝试次数。
    pub attempt_count: u32,
    /// Earliest Unix millisecond when another attempt may start.
    /// 可开始下一次尝试的最早 Unix 毫秒时间。
    pub next_attempt_at_unix_ms: i64,
    /// Bounded diagnostic text from the latest failed attempt.
    /// 最近一次失败尝试的有界诊断文本。
    pub last_error: Option<String>,
}

/// Identifies one dimension-checked LanceDB table assigned to a logical VMM vector space.
/// 标识分配给逻辑 VMM 向量空间且已校验维度的一张 LanceDB 表。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmmVectorSpaceBinding {
    /// Stable logical vector-space identity emitted by Core.
    /// Core 产生的稳定逻辑向量空间标识。
    pub vector_space_id: String,
    /// Host-owned safe physical LanceDB table name.
    /// 宿主持有的安全 LanceDB 物理表名。
    pub table_name: String,
    /// Exact vector dimension accepted by the table.
    /// 该表接受的精确向量维度。
    pub dimension: u32,
    /// Exact serialized physical embedding fingerprint locked to this logical space.
    /// 锁定到该逻辑空间的精确序列化物理向量指纹。
    pub physical_fingerprint_json: String,
}

/// Carries one native VMM memory vector and the stable facts needed for physical prefiltering.
/// 携带一条原生 VMM 记忆向量及物理预过滤所需的稳定事实。
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VmmVectorRecord {
    /// Stable Core memory identity used as the LanceDB primary key.
    /// 用作 LanceDB 主键的稳定 Core 记忆标识。
    pub memory_id: String,
    /// Numeric Core access class used only for physical candidate narrowing.
    /// 仅用于收窄物理候选的 Core 数值访问类别。
    pub access_class: u32,
    /// Optional source subject required by subject-private memories.
    /// 主体私有记忆所需的可选来源主体。
    pub source_subject_id: Option<String>,
    /// Exact owning Core scope.
    /// 精确的 Core 所属作用域。
    pub scope_id: String,
    /// Optional originating session used by replacement-scope filtering.
    /// 替换作用域过滤使用的可选来源会话。
    pub origin_session_source_id: Option<String>,
    /// Unit-normalized dense vector stored in LanceDB.
    /// 存储于 LanceDB 的单位归一化稠密向量。
    pub vector: Vec<f32>,
}

/// Carries one raw LanceDB candidate for exact Core visibility materialization.
/// 携带一条供 Core 精确物化可见性的原始 LanceDB 候选。
#[derive(Clone, Debug, PartialEq)]
pub struct VmmVectorCandidate {
    /// Stable Core memory identity.
    /// 稳定 Core 记忆标识。
    pub memory_id: String,
    /// Stored normalized vector used to recompute exact cosine similarity.
    /// 用于重新计算精确余弦相似度的已存归一化向量。
    pub vector: Vec<f32>,
}

/// Describes the safe physical filter applied before Core performs authoritative visibility checks.
/// 描述 Core 执行权威可见性校验前应用的安全物理过滤条件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmmVectorSearchFilter {
    /// Authenticated subject requesting private memories.
    /// 请求私有记忆的已认证主体。
    pub subject_id: String,
    /// Explicit scopes authorized for shared-memory reads.
    /// 已明确授权用于共享记忆读取的作用域。
    pub visible_scope_ids: Vec<String>,
    /// Optional stricter candidate scopes.
    /// 可选的更严格候选作用域。
    pub candidate_scope_ids: Option<Vec<String>>,
    /// Optional exact originating session.
    /// 可选的精确来源会话。
    pub origin_session_source_id: Option<String>,
}

/// Describes one host-owned one-level native VMM project.
/// 描述一个由宿主持有的单层原生 VMM 项目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeVmmProject {
    /// Stable numeric project identity used by every binding.
    /// 每条绑定使用的稳定数字项目身份。
    pub id: u64,
    /// Stable Core scope derived from the immutable numeric identity.
    /// 从不可变数字身份派生的稳定 Core 作用域。
    pub scope_id: String,
    /// User-editable display name.
    /// 用户可编辑的显示名称。
    pub name: String,
    /// Stable creation and rebinding tag.
    /// 用于创建与重新绑定的稳定标签。
    pub tag: String,
    /// Whether host policy protects this project from deletion.
    /// 宿主策略是否保护该项目不被删除。
    pub protected: bool,
}

/// Describes one VulcanCode project-to-memory-project binding.
/// 描述一条 VulcanCode 项目到记忆项目的绑定。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeVmmProjectBinding {
    /// Stable VulcanCode project identity.
    /// 稳定的 VulcanCode 项目身份。
    pub vulcan_project_id: String,
    /// Stable native VMM project identity.
    /// 稳定的原生 VMM 项目身份。
    pub vmm_project_id: u64,
}

/// Carries one project binding together with its ordered recall-only links.
/// 携带一条项目绑定及其有序的仅召回连带项目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeVmmProjectBindingAccess {
    /// Stable VulcanCode project identity.
    /// 稳定的 VulcanCode 项目身份。
    pub vulcan_project_id: String,
    /// Unique native VMM owner project identity used for writes.
    /// 写入使用的唯一原生 VMM 所有者项目身份。
    pub owner_project_id: u64,
    /// Ordered native VMM project identities used only for recall.
    /// 仅用于召回的有序原生 VMM 项目身份。
    pub linked_project_ids: Vec<u64>,
}

/// Carries one owner project and its ordered read-only linked projects.
/// 携带一个所有者项目及其有序只读连带项目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeVmmProjectAccess {
    /// Unique project receiving every project-owned write.
    /// 接收全部项目归属写入的唯一项目。
    pub owner: NativeVmmProject,
    /// Additional projects visible only to recall and queries.
    /// 仅对召回与查询可见的附加项目。
    pub linked: Vec<NativeVmmProject>,
}

/// Describes every VulcanCode project association that blocks native VMM project deletion.
/// 描述所有会阻止原生 VMM 项目删除的 VulcanCode 项目关联。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeVmmProjectUsage {
    /// Projects that use the VMM project as their unique write owner.
    /// 将该 VMM 项目用作唯一写入归属的项目。
    pub owner_vulcan_project_ids: Vec<String>,
    /// Projects that include the VMM project as an additional read-only query scope.
    /// 将该 VMM 项目作为附加只读查询作用域的项目。
    pub linked_vulcan_project_ids: Vec<String>,
}

impl fmt::Debug for VmmDataPlaneHandle {
    /// Formats one native VMM data-plane handle without exposing its runtime internals.
    /// 格式化原生 VMM 数据平面句柄而不暴露其运行时内部状态。
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VmmDataPlaneHandle")
            .field("data_root", &self.data_root)
            .field("sqlite_path", &self.sqlite_path)
            .field("lancedb_path", &self.lancedb_path)
            .finish()
    }
}

impl VmmDataPlaneHandle {
    /// Declares the LanceDB limits the native VMM vector store runs with.
    /// 声明原生 VMM 向量存储使用的 LanceDB 限制。
    ///
    /// These are the values the VMM's own storage binding declares, kept here because the
    /// subsystem that owns the bound is the place that knows why they are what they are.
    ///
    /// 这些是 VMM 自身存储绑定声明的值，保留在此是因为拥有该边界的子系统才是知道其取值理由的地方。
    fn vector_store_binding(&self) -> LanceDbDirectoryBinding {
        LanceDbDirectoryBinding {
            directory: self.lancedb_path.clone(),
            read_consistency_interval_ms: Some(VMM_LANCEDB_READ_CONSISTENCY_MS),
            max_upsert_payload: 16 * 1024 * 1024,
            max_search_limit: VMM_VECTOR_SEARCH_LIMIT as usize,
            max_concurrent_requests: 16,
        }
    }

    /// Returns the LanceDB engine holding this VMM's memory vectors.
    /// 返回保存本 VMM 记忆向量的 LanceDB 引擎。
    ///
    /// # Errors
    /// 错误
    /// Returns an explicit error when the vector directory cannot be opened, or when it is already
    /// open with different limits.
    /// 向量目录无法打开，或已以不同限制打开时返回显式错误。
    async fn vector_engine(&self) -> Result<LanceDbEngine, String> {
        self.local
            .lance_engine(self.vector_store_binding())
            .await
            .map_err(|error| format!("Failed to open the native VMM LanceDB database: {error}"))
    }

    /// Lists all one-level native VMM projects in stable identity order.
    /// 按稳定身份顺序列出全部单层原生 VMM 项目。
    ///
    /// # Errors
    /// Returns a storage, JSON, or persisted-data validation error.
    /// 返回存储、JSON 或持久数据校验错误。
    pub async fn list_projects(&self) -> Result<Vec<NativeVmmProject>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "SELECT id, scope_id, name, tag, protected FROM vmm_projects ORDER BY id ASC;",
            vec![],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM project list: {error}"))?;
        let rows: Vec<NativeProjectRow> = serde_json::from_str(&result.json_data)
            .map_err(|error| format!("Failed to parse the native VMM project list: {error}"))?;
        rows.into_iter().map(native_project_from_row).collect()
    }

    /// Resolves one native VMM project by stable numeric identity.
    /// 按稳定数字身份解析一个原生 VMM 项目。
    ///
    /// # Errors
    /// Returns a validation, storage, JSON, or cardinality error.
    /// 返回校验、存储、JSON 或基数错误。
    pub async fn project_by_id(&self, project_id: u64) -> Result<Option<NativeVmmProject>, String> {
        let project_id = project_id_i64(project_id)?;
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "SELECT id, scope_id, name, tag, protected FROM vmm_projects WHERE id = ? LIMIT 1;",
            vec![SqliteValue::Integer(project_id)],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM project: {error}"))?;
        one_native_project(result.json_data.as_str())
    }

    /// Creates one one-level native VMM project with an immutable stable tag.
    /// 创建一个带不可变稳定标签的单层原生 VMM 项目。
    ///
    /// # Errors
    /// Returns a validation, uniqueness, storage, or readback error.
    /// 返回校验、唯一性、存储或回读错误。
    pub async fn create_project(&self, name: &str, tag: &str) -> Result<NativeVmmProject, String> {
        let name =
            validate_native_project_text(name, "VMM project name", VMM_PROJECT_NAME_MAX_CHARS)?;
        let tag = validate_native_project_text(tag, "VMM project tag", VMM_PROJECT_TAG_MAX_CHARS)?;
        let now = current_unix_epoch_millis_i64()?;
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"INSERT INTO vmm_projects(
    scope_id, name, tag, protected, created_at_unix_ms, updated_at_unix_ms
) VALUES ('pending:' || ?, ?, ?, 0, ?, ?);"#,
            vec![
                sqlite_text(tag),
                sqlite_text(name),
                sqlite_text(tag),
                SqliteValue::Integer(now),
                SqliteValue::Integer(now),
            ],
        )
        .await
        .map_err(|error| format!("Failed to create the native VMM project: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to create the native VMM project: {}",
                result.message
            ));
        }
        self.project_by_tag(tag).await?.ok_or_else(|| {
            String::from("The native VMM project cannot be read back by tag after creation")
        })
    }

    /// Resolves a native project by immutable tag or creates it exactly once.
    /// 按不可变标签解析原生项目，若不存在则只创建一次。
    ///
    /// # Parameters
    /// `name` is the editable display name used only when creation is required.
    /// `name` 是仅在需要创建时使用的可编辑显示名称。
    /// `tag` is the immutable VulcanCode project tag used for retry-safe rebinding.
    /// `tag` 是用于可重试重新绑定的不可变 VulcanCode 项目标签。
    ///
    /// # Errors
    /// Returns a storage, validation, or catalog consistency error.
    /// 返回存储、校验或目录一致性错误。
    pub async fn ensure_project(&self, name: &str, tag: &str) -> Result<NativeVmmProject, String> {
        let tag = validate_native_project_text(tag, "VMM project tag", VMM_PROJECT_TAG_MAX_CHARS)?;
        if let Some(project) = self.project_by_tag(tag).await? {
            return Ok(project);
        }
        match self.create_project(name, tag).await {
            Ok(project) => Ok(project),
            Err(create_error) => self.project_by_tag(tag).await?.ok_or(create_error),
        }
    }

    /// Renames one native VMM project without changing its identity, scope, tag, or bindings.
    /// 重命名一个原生 VMM 项目，且不改变身份、作用域、标签或绑定。
    ///
    /// # Errors
    /// Returns a validation, missing-project, or storage error.
    /// 返回校验、项目缺失或存储错误。
    pub async fn rename_project(
        &self,
        project_id: u64,
        name: &str,
    ) -> Result<NativeVmmProject, String> {
        let project_id_i64 = project_id_i64(project_id)?;
        let name =
            validate_native_project_text(name, "VMM project name", VMM_PROJECT_NAME_MAX_CHARS)?;
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "UPDATE vmm_projects SET name = ?, updated_at_unix_ms = ? WHERE id = ?;",
            vec![
                sqlite_text(name),
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                SqliteValue::Integer(project_id_i64),
            ],
        )
        .await
        .map_err(|error| format!("Failed to rename the native VMM project: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to rename the native VMM project: {}",
                result.message
            ));
        }
        self.project_by_id(project_id)
            .await?
            .ok_or_else(|| format!("Native VMM project {project_id} does not exist"))
    }

    /// Resolves every owner and linked-query association for one native VMM project.
    /// 解析一个原生 VMM 项目的全部归属与连带查询关联。
    ///
    /// # Errors
    /// Returns a validation, storage, or JSON error.
    /// 返回校验、存储或 JSON 错误。
    pub async fn project_usage(&self, project_id: u64) -> Result<NativeVmmProjectUsage, String> {
        let project_id = project_id_i64(project_id)?;
        local_sql::with_read_snapshot_async(&self.local, LogicalDatabase::VmmMetadata, move |connection| {
        let owner_result =
            vulcan_sqlite_engine::sql_exec::query_json(connection,
                "SELECT vulcan_project_id FROM vmm_project_bindings WHERE vmm_project_id = ? ORDER BY vulcan_project_id ASC;",
                &[SqliteValue::Integer(project_id)],
            )
            .map_err(|error| format!("Failed to read the native VMM project ownership links: {error}"))?;
        let linked_result =
            vulcan_sqlite_engine::sql_exec::query_json(connection,
                "SELECT vulcan_project_id FROM vmm_project_query_links WHERE linked_vmm_project_id = ? ORDER BY vulcan_project_id ASC;",
                &[SqliteValue::Integer(project_id)],
            )
            .map_err(|error| format!("Failed to read the native VMM project linked-query links: {error}"))?;
        let owner_rows: Vec<VulcanProjectIdRow> = serde_json::from_str(&owner_result.json_data)
            .map_err(|error| format!("Failed to parse the native VMM project ownership links: {error}"))?;
        let linked_rows: Vec<VulcanProjectIdRow> =
            serde_json::from_str(&linked_result.json_data)
                .map_err(|error| format!("Failed to parse the native VMM project linked-query links: {error}"))?;
        Ok(NativeVmmProjectUsage {
            owner_vulcan_project_ids: owner_rows
                .into_iter()
                .map(|row| row.vulcan_project_id)
                .collect(),
            linked_vulcan_project_ids: linked_rows
                .into_iter()
                .map(|row| row.vulcan_project_id)
                .collect(),
        })
        }).await
    }

    /// Lists every native project binding with its ordered recall-only links.
    /// 列出每条原生项目绑定及其有序的仅召回连带项目。
    ///
    /// # Errors
    /// Returns a storage, JSON, or persisted-identity validation error.
    /// 返回存储、JSON 或持久身份校验错误。
    pub async fn list_project_bindings(
        &self,
    ) -> Result<Vec<NativeVmmProjectBindingAccess>, String> {
        local_sql::with_read_snapshot_async(&self.local, LogicalDatabase::VmmMetadata, |connection| {
        let binding_result =
            vulcan_sqlite_engine::sql_exec::query_json(connection,
                "SELECT vulcan_project_id, vmm_project_id FROM vmm_project_bindings ORDER BY vulcan_project_id ASC;",
                &[],
            )
            .map_err(|error| format!("Failed to read the native VMM project binding list: {error}"))?;
        let link_result =
            vulcan_sqlite_engine::sql_exec::query_json(connection,
                "SELECT vulcan_project_id, linked_vmm_project_id, position FROM vmm_project_query_links ORDER BY vulcan_project_id ASC, position ASC, linked_vmm_project_id ASC;",
                &[],
            )
            .map_err(|error| format!("Failed to read the native VMM linked-query list: {error}"))?;
        let bindings: Vec<NativeProjectBindingRow> =
            serde_json::from_str(&binding_result.json_data)
                .map_err(|error| format!("Failed to parse the native VMM project binding list: {error}"))?;
        let links: Vec<NativeProjectQueryLinkRow> = serde_json::from_str(&link_result.json_data)
            .map_err(|error| format!("Failed to parse the native VMM linked-query list: {error}"))?;
        let mut links_by_project = BTreeMap::<String, Vec<u64>>::new();
        for link in links {
            let linked_project_id = u64::try_from(link.linked_vmm_project_id)
                .map_err(|_| String::from("A native VMM linked-query project contains an invalid identifier"))?;
            links_by_project
                .entry(link.vulcan_project_id)
                .or_default()
                .push(linked_project_id);
        }
        bindings
            .into_iter()
            .map(|binding| {
                let owner_project_id = u64::try_from(binding.vmm_project_id)
                    .map_err(|_| String::from("A native VMM project binding contains an invalid owner identifier"))?;
                let vulcan_project_id = binding.vulcan_project_id;
                Ok(NativeVmmProjectBindingAccess {
                    linked_project_ids: links_by_project
                        .remove(&vulcan_project_id)
                        .unwrap_or_default(),
                    vulcan_project_id,
                    owner_project_id,
                })
            })
            .collect()
        }).await
    }

    /// Deletes one non-protected project after atomically detaching every owner and query link.
    /// 原子解除全部所有者与查询连带关系后删除一个不受保护的项目。
    ///
    /// # Parameters
    /// `project_id` is the stable native VMM project selected after an explicit impact preview.
    /// `project_id` 是在明确影响预检后选择的稳定原生 VMM 项目标识。
    ///
    /// # Returns
    /// Returns the exact detached associations, or an empty value when a prior attempt already deleted the project.
    /// 返回准确解除的关联；若先前尝试已经删除该项目则返回空值。
    ///
    /// # Errors
    /// Returns when an existing project is protected or the storage transaction fails.
    /// 已存在项目受保护或存储事务失败时返回错误。
    pub async fn delete_project_with_bindings(
        &self,
        project_id: u64,
    ) -> Result<NativeVmmProjectUsage, String> {
        let Some(project) = self.project_by_id(project_id).await? else {
            return Ok(NativeVmmProjectUsage::default());
        };
        if project.protected {
            return Err(String::from("The default VMM project cannot be deleted"));
        }
        let usage = self.project_usage(project_id).await?;
        let project_id_i64 = project_id_i64(project_id)?;
        let script = format!(
            "BEGIN IMMEDIATE;\nDELETE FROM vmm_project_query_links WHERE linked_vmm_project_id = {project_id_i64};\nDELETE FROM vmm_project_bindings WHERE vmm_project_id = {project_id_i64};\nDELETE FROM vmm_projects WHERE id = {project_id_i64} AND protected = 0;\nCOMMIT;"
        );
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            script.as_str(),
            vec![],
        )
        .await
        .map_err(|error| {
            format!("Failed to delete the native VMM project and remove its bindings: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to delete the native VMM project and remove its bindings: {}",
                result.message
            ));
        }
        if self.project_by_id(project.id).await?.is_some() {
            return Err(format!("Native VMM project {project_id} was not deleted"));
        }
        Ok(usage)
    }

    /// Creates or replaces one VulcanCode project binding by stable project identities.
    /// 按稳定项目身份创建或替换一条 VulcanCode 项目绑定。
    ///
    /// # Errors
    /// Returns a validation, missing-target, or storage error.
    /// 返回校验、目标缺失或存储错误。
    pub async fn bind_vulcan_project(
        &self,
        vulcan_project_id: &str,
        vmm_project_id: u64,
    ) -> Result<NativeVmmProjectBinding, String> {
        let vulcan_project_id = validate_native_project_text(
            vulcan_project_id,
            "VulcanCode project ID",
            VMM_VULCAN_PROJECT_ID_MAX_CHARS,
        )?;
        if self.project_by_id(vmm_project_id).await?.is_none() {
            return Err(format!(
                "Native VMM project {vmm_project_id} to bind does not exist"
            ));
        }
        let now = current_unix_epoch_millis_i64()?;
        let escaped_project_id = sqlite_string_literal(vulcan_project_id);
        let vmm_project_id_i64 = project_id_i64(vmm_project_id)?;
        let script = format!(
            r#"BEGIN IMMEDIATE;
INSERT INTO vmm_project_bindings(
    vulcan_project_id, vmm_project_id, created_at_unix_ms, updated_at_unix_ms
) VALUES ('{escaped_project_id}', {vmm_project_id_i64}, {now}, {now})
ON CONFLICT(vulcan_project_id) DO UPDATE SET
    vmm_project_id = excluded.vmm_project_id,
    updated_at_unix_ms = excluded.updated_at_unix_ms;
DELETE FROM vmm_project_query_links
WHERE vulcan_project_id = '{escaped_project_id}'
  AND linked_vmm_project_id = {vmm_project_id_i64};
COMMIT;"#
        );
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            script.as_str(),
            vec![],
        )
        .await
        .map_err(|error| format!("Failed to save the native VMM project binding: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to save the native VMM project binding: {}",
                result.message
            ));
        }
        Ok(NativeVmmProjectBinding {
            vulcan_project_id: vulcan_project_id.to_owned(),
            vmm_project_id,
        })
    }

    /// Atomically replaces one VulcanCode project's write owner and ordered recall-only links.
    /// 原子替换一个 VulcanCode 项目的写入所有者与有序仅召回连带项目。
    ///
    /// # Errors
    /// Returns duplicate, owner-link, missing-project, validation, or storage errors.
    /// 返回重复、所有者链接、项目缺失、校验或存储错误。
    pub async fn set_project_access(
        &self,
        vulcan_project_id: &str,
        owner_project_id: u64,
        linked_project_ids: &[u64],
    ) -> Result<NativeVmmProjectAccess, String> {
        let vulcan_project_id = validate_native_project_text(
            vulcan_project_id,
            "VulcanCode project ID",
            VMM_VULCAN_PROJECT_ID_MAX_CHARS,
        )?;
        validate_project_access_ids(owner_project_id, linked_project_ids)?;
        if self.project_by_id(owner_project_id).await?.is_none() {
            return Err(format!(
                "Native VMM project {owner_project_id} to bind does not exist"
            ));
        }
        for project_id in linked_project_ids {
            if self.project_by_id(*project_id).await?.is_none() {
                return Err(format!(
                    "Linked-query native VMM project {project_id} does not exist"
                ));
            }
        }
        let script = build_project_access_assignment_script(
            vulcan_project_id,
            owner_project_id,
            linked_project_ids,
            current_unix_epoch_millis_i64()?,
        )?;
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            script.as_str(),
            vec![],
        )
        .await
        .map_err(|error| {
            format!("Failed to save the native VMM project access configuration: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to save the native VMM project access configuration: {}",
                result.message
            ));
        }
        self.resolve_project_access(vulcan_project_id).await
    }

    /// Removes one VulcanCode project binding and its query links.
    /// 移除一条 VulcanCode 项目绑定及其查询链接。
    ///
    /// # Errors
    /// Returns a validation or storage error.
    /// 返回校验或存储错误。
    pub async fn unbind_vulcan_project(&self, vulcan_project_id: &str) -> Result<(), String> {
        let vulcan_project_id = validate_native_project_text(
            vulcan_project_id,
            "VulcanCode project ID",
            VMM_VULCAN_PROJECT_ID_MAX_CHARS,
        )?;
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "DELETE FROM vmm_project_bindings WHERE vulcan_project_id = ?;",
            vec![sqlite_text(vulcan_project_id)],
        )
        .await
        .map_err(|error| format!("Failed to remove the native VMM project binding: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to remove the native VMM project binding: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Resolves one VulcanCode project's owner and ordered linked query projects.
    /// 解析一个 VulcanCode 项目的所有者及有序连带查询项目。
    ///
    /// # Errors
    /// Returns a validation, missing-binding, storage, JSON, or referential error.
    /// 返回校验、绑定缺失、存储、JSON 或引用完整性错误。
    pub async fn resolve_project_access(
        &self,
        vulcan_project_id: &str,
    ) -> Result<NativeVmmProjectAccess, String> {
        let vulcan_project_id = validate_native_project_text(
            vulcan_project_id,
            "VulcanCode project ID",
            VMM_VULCAN_PROJECT_ID_MAX_CHARS,
        )?;
        let owner_result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT p.id, p.scope_id, p.name, p.tag, p.protected
FROM vmm_project_bindings b
JOIN vmm_projects p ON p.id = b.vmm_project_id
WHERE b.vulcan_project_id = ?
LIMIT 1;"#,
            vec![sqlite_text(vulcan_project_id)],
        )
        .await
        .map_err(|error| format!("Failed to resolve the native VMM owner project: {error}"))?;
        let owner = one_native_project(owner_result.json_data.as_str())?.ok_or_else(|| {
            format!(
                "VulcanCode project `{vulcan_project_id}` is not bound to a native VMM project yet"
            )
        })?;
        let linked_result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT p.id, p.scope_id, p.name, p.tag, p.protected
FROM vmm_project_query_links l
JOIN vmm_projects p ON p.id = l.linked_vmm_project_id
WHERE l.vulcan_project_id = ?
ORDER BY l.position ASC, p.id ASC;"#,
            vec![sqlite_text(vulcan_project_id)],
        )
        .await
        .map_err(|error| {
            format!("Failed to resolve the native VMM linked-query projects: {error}")
        })?;
        let linked_rows: Vec<NativeProjectRow> = serde_json::from_str(&linked_result.json_data)
            .map_err(|error| {
                format!("Failed to resolve the native VMM linked-query projects: {error}")
            })?;
        let linked = linked_rows
            .into_iter()
            .map(native_project_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(NativeVmmProjectAccess { owner, linked })
    }

    /// Atomically replaces one bound VulcanCode project's ordered linked query projects.
    /// 原子替换一个已绑定 VulcanCode 项目的有序连带查询项目。
    ///
    /// # Errors
    /// Returns duplicate, owner-link, missing-target, binding, or storage errors.
    /// 返回重复、所有者链接、目标缺失、绑定或存储错误。
    pub async fn replace_query_links(
        &self,
        vulcan_project_id: &str,
        linked_vmm_project_ids: &[u64],
    ) -> Result<NativeVmmProjectAccess, String> {
        let access = self.resolve_project_access(vulcan_project_id).await?;
        let unique = linked_vmm_project_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        if unique.len() != linked_vmm_project_ids.len() {
            return Err(String::from(
                "Native VMM linked-query projects must not be duplicated",
            ));
        }
        if linked_vmm_project_ids.contains(&access.owner.id) {
            return Err(String::from(
                "Native VMM linked-query projects must not include the owner project",
            ));
        }
        for project_id in linked_vmm_project_ids {
            if self.project_by_id(*project_id).await?.is_none() {
                return Err(format!(
                    "Linked-query native VMM project {project_id} does not exist"
                ));
            }
        }
        let vulcan_project_id = validate_native_project_text(
            vulcan_project_id,
            "VulcanCode project ID",
            VMM_VULCAN_PROJECT_ID_MAX_CHARS,
        )?;
        let escaped_project_id = sqlite_string_literal(vulcan_project_id);
        let now = current_unix_epoch_millis_i64()?;
        let mut script = format!(
            "BEGIN IMMEDIATE;\nDELETE FROM vmm_project_query_links WHERE vulcan_project_id = '{escaped_project_id}';\n"
        );
        for (position, project_id) in linked_vmm_project_ids.iter().enumerate() {
            let position = i64::try_from(position).map_err(|_| {
                String::from(
                    "The number of native VMM linked-query projects exceeds the supported range",
                )
            })?;
            script.push_str(
                format!(
                    "INSERT INTO vmm_project_query_links(vulcan_project_id, linked_vmm_project_id, position, created_at_unix_ms) VALUES ('{escaped_project_id}', {project_id}, {position}, {now});\n"
                )
                .as_str(),
            );
        }
        script.push_str("COMMIT;");
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            script.as_str(),
            vec![],
        )
        .await
        .map_err(|error| format!("Failed to save the native VMM linked-query projects: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to save the native VMM linked-query projects: {}",
                result.message
            ));
        }
        self.resolve_project_access(vulcan_project_id).await
    }

    /// Resolves one native VMM project by immutable tag.
    /// 按不可变标签解析一个原生 VMM 项目。
    async fn project_by_tag(&self, tag: &str) -> Result<Option<NativeVmmProject>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "SELECT id, scope_id, name, tag, protected FROM vmm_projects WHERE tag = ? LIMIT 1;",
            vec![sqlite_text(tag)],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM project by tag: {error}"))?;
        one_native_project(result.json_data.as_str())
    }

    /// Resolves one previously registered logical vector space without creating a table.
    /// 解析一个此前已登记的逻辑向量空间，且不会创建数据表。
    ///
    /// # Parameters
    /// 参数
    /// `vector_space_id` is the exact Core identity stored in the relational snapshot.
    /// `vector_space_id` 是关系快照中保存的精确 Core 标识。
    ///
    /// # Returns
    /// 返回值
    /// The persisted binding, no value before first creation, or a controlled storage error.
    /// 返回已持久化绑定；首次创建前返回空；存储异常时返回受控错误。
    pub async fn resolve_vector_space(
        &self,
        vector_space_id: &str,
    ) -> Result<Option<VmmVectorSpaceBinding>, String> {
        if vector_space_id.trim().is_empty() {
            return Err(String::from(
                "The VMM vector space identifier must not be empty",
            ));
        }
        let result =
            local_sql::query_json_async(
                &self.local,
                LogicalDatabase::VmmMetadata,
                "SELECT vector_space_id, table_name, dimension, physical_fingerprint_json FROM vmm_vector_spaces WHERE vector_space_id = ? LIMIT 1;",
                vec![sqlite_text(vector_space_id)],
            ).await
            .map_err(|error| format!("Failed to read the VMM vector space: {error}"))?;
        let rows: Vec<VectorSpaceRow> =
            serde_json::from_str(&result.json_data).map_err(|error| {
                format!("Failed to parse the VMM vector space query result: {error}")
            })?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => {
                let dimension = u32::try_from(row.dimension)
                    .ok()
                    .filter(|dimension| *dimension > 0)
                    .ok_or_else(|| {
                        String::from("The persisted dimension of the VMM vector space is invalid")
                    })?;
                Ok(Some(VmmVectorSpaceBinding {
                    vector_space_id: row.vector_space_id.clone(),
                    table_name: row.table_name.clone(),
                    dimension,
                    physical_fingerprint_json: row.physical_fingerprint_json.clone(),
                }))
            }
            _ => Err(String::from(
                "The VMM vector space identifier returned multiple records",
            )),
        }
    }

    /// Loads the relational-only native Core snapshot when one has been committed.
    /// 在原生 Core 快照已经提交时加载仅含关系数据的快照。
    ///
    /// # Returns
    /// 返回值
    /// The stored JSON document, no value on first use, or a controlled storage/JSON error.
    /// 返回已存 JSON 文档；首次使用时返回空；存储或 JSON 异常时返回受控错误。
    pub async fn load_core_snapshot_json(&self) -> Result<Option<String>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "SELECT snapshot_json FROM vmm_core_snapshots WHERE snapshot_key = ? LIMIT 1;",
            vec![sqlite_text(VMM_CORE_SNAPSHOT_KEY)],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM Core snapshot: {error}"))?;
        let rows: Vec<SnapshotJsonRow> =
            serde_json::from_str(&result.json_data).map_err(|error| {
                format!("Failed to parse the native VMM Core snapshot query result: {error}")
            })?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => Ok(Some(row.snapshot_json.clone())),
            _ => Err(String::from(
                "The native VMM Core snapshot key returned multiple records",
            )),
        }
    }

    /// Inserts or validates one durable native post-action analysis job.
    /// 插入或校验一条耐久原生 PostAction 分析作业。
    ///
    /// # Parameters
    /// 参数
    /// `job` carries the exact operation identity, request fingerprint, serialized semantics,
    /// and derived intake mutation identity.
    /// `job` 携带准确操作身份、请求指纹、序列化语义与派生登记变更身份。
    ///
    /// # Returns
    /// 返回值
    /// The authoritative stored row, including an existing ready or completed state on retry.
    /// 返回权威持久记录；重试时可能已经处于就绪或完成状态。
    pub async fn enqueue_pending_analysis_job(
        &self,
        job: &NativeVmmPendingAnalysisJob,
    ) -> Result<NativeVmmPendingAnalysisJob, String> {
        if job.operation_id.trim().is_empty()
            || job.request_fingerprint.trim().is_empty()
            || job.payload_json.trim().is_empty()
            || job.intake_mutation_operation_id.trim().is_empty()
            || job.state != VMM_PENDING_ANALYSIS_INTAKING
            || job.turn_id.is_some()
            || job.attempt_count != 0
            || job.next_attempt_at_unix_ms != 0
            || job.last_error.is_some()
        {
            return Err(String::from(
                "The initial fields of the native VMM pending analysis job are invalid",
            ));
        }
        let now = current_unix_epoch_millis_i64()?;
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"INSERT OR IGNORE INTO vmm_pending_analysis_jobs(
                       operation_id, request_fingerprint, payload_json,
                       intake_mutation_operation_id, turn_id, state, attempt_count,
                       next_attempt_at_unix_ms, last_error, created_at_unix_ms, updated_at_unix_ms
                   ) VALUES (?, ?, ?, ?, NULL, 'intaking', 0, 0, NULL, ?, ?);"#,
            vec![
                sqlite_text(&job.operation_id),
                sqlite_text(&job.request_fingerprint),
                sqlite_text(&job.payload_json),
                sqlite_text(&job.intake_mutation_operation_id),
                SqliteValue::Integer(now),
                SqliteValue::Integer(now),
            ],
        )
        .await
        .map_err(|error| {
            format!("Failed to register the native VMM pending analysis job: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to register the native VMM pending analysis job: {}",
                result.message
            ));
        }
        let stored = self
            .load_pending_analysis_job(&job.operation_id)
            .await?
            .ok_or_else(|| {
                String::from("The native VMM pending analysis job is not visible after writing")
            })?;
        if stored.request_fingerprint != job.request_fingerprint
            || stored.intake_mutation_operation_id != job.intake_mutation_operation_id
        {
            return Err(format!(
                "Native VMM PostAction operation `{}` is already bound to a different request payload",
                job.operation_id
            ));
        }
        Ok(stored)
    }

    /// Loads one durable native post-action analysis job by root operation identity.
    /// 按根操作身份加载一条耐久原生 PostAction 分析作业。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` is the stable native VMM client operation identity.
    /// `operation_id` 是稳定的原生 VMM 客户端操作身份。
    ///
    /// # Returns
    /// 返回值
    /// The exact stored job when present, otherwise no value.
    /// 存在时返回准确持久作业，否则返回空值。
    pub async fn load_pending_analysis_job(
        &self,
        operation_id: &str,
    ) -> Result<Option<NativeVmmPendingAnalysisJob>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT operation_id, request_fingerprint, payload_json,
                          intake_mutation_operation_id, turn_id, state, attempt_count,
                          next_attempt_at_unix_ms, last_error
                   FROM vmm_pending_analysis_jobs
                   WHERE operation_id = ?
                   LIMIT 1;"#,
            vec![sqlite_text(operation_id)],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM pending analysis job: {error}"))?;
        let rows: Vec<NativeVmmPendingAnalysisJobRow> = serde_json::from_str(&result.json_data)
            .map_err(|error| {
                format!("Failed to parse the native VMM pending analysis job: {error}")
            })?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => row.clone().into_job().map(Some),
            _ => Err(String::from(
                "The native VMM PostAction operation identifier returned multiple job records",
            )),
        }
    }

    /// Lists every intake or ready native analysis job that still owns its original payload.
    /// 列出仍持有原始载荷的全部登记中或就绪原生分析作业。
    ///
    /// # Returns
    /// 返回值
    /// Active jobs in stable creation order for project-maintenance conflict detection.
    /// 返回按创建顺序排列、用于项目维护冲突检测的活动作业。
    ///
    /// # Errors
    /// 错误
    /// Returns an error when SQLite access or typed row decoding fails.
    /// SQLite 访问或强类型行解码失败时返回错误。
    pub async fn list_active_pending_analysis_jobs(
        &self,
    ) -> Result<Vec<NativeVmmPendingAnalysisJob>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT operation_id, request_fingerprint, payload_json,
                          intake_mutation_operation_id, turn_id, state, attempt_count,
                          next_attempt_at_unix_ms, last_error
                   FROM vmm_pending_analysis_jobs
                   WHERE state IN ('intaking', 'ready')
                   ORDER BY created_at_unix_ms, operation_id;"#,
            vec![],
        )
        .await
        .map_err(|error| {
            format!("Failed to list active native VMM pending analysis jobs: {error}")
        })?;
        let rows: Vec<NativeVmmPendingAnalysisJobRow> = serde_json::from_str(&result.json_data)
            .map_err(|error| {
                format!("Failed to parse active native VMM pending analysis jobs: {error}")
            })?;
        rows.into_iter()
            .map(NativeVmmPendingAnalysisJobRow::into_job)
            .collect()
    }

    /// Lists every durable native analysis job for maintenance audit projections.
    /// 列出用于维护审计投影的全部耐久原生分析作业。
    ///
    /// # Returns
    /// 返回值
    /// Active and terminal jobs in stable creation order; terminal payloads remain erased.
    /// 返回按创建顺序排列的活动态与终态作业；终态载荷保持已擦除状态。
    ///
    /// # Errors
    /// 错误
    /// Returns an error when SQLite access or typed row validation fails.
    /// SQLite 访问或强类型记录校验失败时返回错误。
    pub async fn list_analysis_jobs_for_audit(
        &self,
    ) -> Result<Vec<NativeVmmPendingAnalysisJob>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT operation_id, request_fingerprint, payload_json,
                          intake_mutation_operation_id, turn_id, state, attempt_count,
                          next_attempt_at_unix_ms, last_error
                   FROM vmm_pending_analysis_jobs
                   ORDER BY created_at_unix_ms, operation_id;"#,
            vec![],
        )
        .await
        .map_err(|error| format!("Failed to list native VMM analysis audit jobs: {error}"))?;
        let rows: Vec<NativeVmmPendingAnalysisJobRow> = serde_json::from_str(&result.json_data)
            .map_err(|error| format!("Failed to parse native VMM analysis audit jobs: {error}"))?;
        rows.into_iter()
            .map(NativeVmmPendingAnalysisJobRow::into_job)
            .collect()
    }

    /// Deletes terminal analysis audit rows after their referenced Core turns are permanently gone.
    /// 在其引用的 Core 回合永久消失后删除终态分析审计记录。
    ///
    /// # Parameters
    /// 参数
    /// `operation_ids` contains exact durable analysis-operation identities selected by the
    /// caller after comparing the authoritative active and recycle-bin snapshots.
    /// `operation_ids` 包含调用方对照权威活动区与回收站快照后选出的准确耐久分析操作身份。
    ///
    /// # Returns
    /// 返回值
    /// Returns success only after every selected terminal row is absent.
    /// 仅当全部选中终态记录均已不存在时返回成功。
    ///
    /// # Errors
    /// 错误
    /// Returns an error for an empty identity, SQLite failure, or a row that remains because it
    /// is still active rather than terminal.
    /// 操作身份为空、SQLite 失败，或记录仍因处于活动态而保留时返回错误。
    pub async fn delete_terminal_analysis_jobs(
        &self,
        operation_ids: &[String],
    ) -> Result<(), String> {
        let normalized_ids = operation_ids
            .iter()
            .map(|operation_id| operation_id.trim())
            .map(|operation_id| {
                if operation_id.is_empty() {
                    Err(String::from("The operation identity of native VMM terminal analysis jobs must not be empty"))
                } else {
                    Ok(operation_id.to_owned())
                }
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        if normalized_ids.is_empty() {
            return Ok(());
        }

        // A bounded parameter batch avoids SQLite variable limits while keeping every identity
        // typed; partial completion is safe because deletion is idempotent and verified below.
        // 有界参数批次既避免 SQLite 变量上限，也保证每个身份均为强类型；删除具备幂等性并会在下方校验，因此部分完成可安全重试。
        const DELETE_BATCH_SIZE: usize = 128;
        let normalized_ids = normalized_ids.into_iter().collect::<Vec<_>>();
        for operation_id_batch in normalized_ids.chunks(DELETE_BATCH_SIZE) {
            let placeholders = std::iter::repeat_n("?", operation_id_batch.len())
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "DELETE FROM vmm_pending_analysis_jobs WHERE state IN ('completed', 'analysis_bypassed', 'corrupted') AND operation_id IN ({placeholders});"
            );
            let parameters = operation_id_batch
                .iter()
                .map(sqlite_text)
                .collect::<Vec<_>>();
            let result = local_sql::execute_script_async(
                &self.local,
                LogicalDatabase::VmmMetadata,
                sql.as_str(),
                parameters.clone(),
            )
            .await
            .map_err(|error| {
                format!("Failed to delete native VMM terminal analysis audit jobs: {error}")
            })?;
            if !result.success {
                return Err(format!(
                    "Failed to delete native VMM terminal analysis audit jobs: {}",
                    result.message
                ));
            }
        }

        let remaining_operation_ids = self
            .list_analysis_jobs_for_audit()
            .await?
            .into_iter()
            .map(|job| job.operation_id)
            .collect::<BTreeSet<_>>();
        if let Some(remaining) = normalized_ids
            .iter()
            .find(|operation_id| remaining_operation_ids.contains(operation_id.as_str()))
        {
            return Err(format!(
                "Native VMM analysis audit job `{remaining}` is still active and cannot be deleted as a terminal record"
            ));
        }
        Ok(())
    }

    /// Records one bounded failed analysis attempt and schedules its next retry.
    /// 记录一次有界分析失败并调度下一次重试。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` identifies the job, `next_attempt_at_unix_ms` is the retry boundary,
    /// and `last_error` is already bounded diagnostic text.
    /// `operation_id` 标识作业，`next_attempt_at_unix_ms` 是重试边界，
    /// `last_error` 是已限制长度的诊断文本。
    pub async fn record_pending_analysis_failure(
        &self,
        operation_id: &str,
        next_attempt_at_unix_ms: i64,
        last_error: &str,
    ) -> Result<(), String> {
        if last_error.chars().count() > VMM_PENDING_ANALYSIS_ERROR_CHAR_LIMIT {
            return Err(String::from(
                "The native VMM analysis failure diagnostics exceed the persistence length limit",
            ));
        }
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"UPDATE vmm_pending_analysis_jobs
                   SET attempt_count = attempt_count + 1,
                       next_attempt_at_unix_ms = ?,
                       last_error = ?,
                       updated_at_unix_ms = ?
                   WHERE operation_id = ? AND state = 'ready';"#,
            vec![
                SqliteValue::Integer(next_attempt_at_unix_ms),
                sqlite_text(last_error),
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                sqlite_text(operation_id),
            ],
        )
        .await
        .map_err(|error| format!("Failed to record the native VMM analysis failure: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to record the native VMM analysis failure: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Finalizes one failed analysis job and erases its original conversation payload.
    /// 终结一条失败分析作业并擦除其原始会话载荷。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` and `request_fingerprint` guard the exact accepted request, `terminal_state`
    /// must be bypassed or corrupted, and `last_error` is the bounded final diagnostic.
    /// `operation_id` 与 `request_fingerprint` 守护准确已接受请求，`terminal_state`
    /// 必须为已放行或已损坏，`last_error` 是有界最终诊断。
    ///
    /// # Errors
    /// 错误
    /// Returns an error for an unsupported state, oversized diagnostic, or failed SQLite update.
    /// 状态不受支持、诊断过长或 SQLite 更新失败时返回错误。
    pub async fn finalize_failed_pending_analysis_job(
        &self,
        operation_id: &str,
        request_fingerprint: &str,
        terminal_state: &str,
        last_error: &str,
    ) -> Result<(), String> {
        if !matches!(
            terminal_state,
            VMM_PENDING_ANALYSIS_BYPASSED | VMM_PENDING_ANALYSIS_CORRUPTED
        ) {
            return Err(format!(
                "Unsupported native VMM analysis job terminal state `{terminal_state}`"
            ));
        }
        if last_error.trim().is_empty()
            || last_error.chars().count() > VMM_PENDING_ANALYSIS_ERROR_CHAR_LIMIT
        {
            return Err(String::from(
                "The final diagnostics of the native VMM analysis job are empty or exceed the length limit",
            ));
        }
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"UPDATE vmm_pending_analysis_jobs
                   SET state = ?, payload_json = '', attempt_count = attempt_count + 1,
                       next_attempt_at_unix_ms = 0, last_error = ?, updated_at_unix_ms = ?
                   WHERE operation_id = ? AND request_fingerprint = ? AND state = 'ready';"#,
            vec![
                sqlite_text(terminal_state),
                sqlite_text(last_error),
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                sqlite_text(operation_id),
                sqlite_text(request_fingerprint),
            ],
        )
        .await
        .map_err(|error| {
            format!("Failed to finalize the failed native VMM analysis job: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to finalize the failed native VMM analysis job: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Completes one analysis job and erases its original conversation payload.
    /// 完成一条分析作业并擦除其原始会话载荷。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` and `request_fingerprint` jointly guard exact idempotent completion.
    /// `operation_id` 与 `request_fingerprint` 共同守护准确幂等完成。
    pub async fn complete_pending_analysis_job(
        &self,
        operation_id: &str,
        request_fingerprint: &str,
    ) -> Result<(), String> {
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"UPDATE vmm_pending_analysis_jobs
                   SET state = 'completed', payload_json = '', last_error = NULL,
                       updated_at_unix_ms = ?
                   WHERE operation_id = ? AND request_fingerprint = ?;"#,
            vec![
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                sqlite_text(operation_id),
                sqlite_text(request_fingerprint),
            ],
        )
        .await
        .map_err(|error| format!("Failed to complete the native VMM analysis job: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to complete the native VMM analysis job: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Deletes startup leftovers that never durably produced a pending turn.
    /// 删除启动时遗留且从未耐久产生待处理回合的登记作业。
    ///
    /// # Returns
    /// 返回值
    /// Success after every unbound intake row and payload is erased.
    /// 全部未绑定登记记录及载荷被擦除后返回成功。
    pub async fn delete_abandoned_pending_analysis_intakes(&self) -> Result<(), String> {
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            "DELETE FROM vmm_pending_analysis_jobs WHERE state = 'intaking' AND turn_id IS NULL;",
            vec![],
        )
        .await
        .map_err(|error| format!("Failed to delete unfinished native VMM intake jobs: {error}"))?;
        if !result.success {
            return Err(format!(
                "Failed to delete unfinished native VMM intake jobs: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Deletes one exact uncommitted intake job after Core recovery confirms no turn exists.
    /// 在 Core 恢复确认不存在回合后删除一条准确的未提交登记作业。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` and `request_fingerprint` identify the exact uncommitted request.
    /// `operation_id` 与 `request_fingerprint` 标识准确的未提交请求。
    pub async fn delete_pending_analysis_intake(
        &self,
        operation_id: &str,
        request_fingerprint: &str,
    ) -> Result<(), String> {
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"DELETE FROM vmm_pending_analysis_jobs
                   WHERE operation_id = ? AND request_fingerprint = ?
                     AND state = 'intaking' AND turn_id IS NULL;"#,
            vec![sqlite_text(operation_id), sqlite_text(request_fingerprint)],
        )
        .await
        .map_err(|error| {
            format!("Failed to delete the uncommitted native VMM intake job: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to delete the uncommitted native VMM intake job: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Loads one native Core maintenance mutation by its stable operation identity.
    /// 按稳定操作身份加载一条原生 Core 维护变更。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` is the exact caller UUID used for idempotent replay.
    /// `operation_id` 是用于幂等重放的准确调用方 UUID。
    ///
    /// # Returns
    /// 返回值
    /// The durable mutation when present, otherwise no value.
    /// 存在时返回耐久变更，否则返回空值。
    pub async fn load_core_mutation(
        &self,
        operation_id: &str,
    ) -> Result<Option<NativeVmmCoreMutation>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT operation_id, mutation_kind, state, before_snapshot_json,
                          after_snapshot_json, result_json
                   FROM vmm_core_mutations
                   WHERE operation_id = ?
                   LIMIT 1;"#,
            vec![sqlite_text(operation_id)],
        )
        .await
        .map_err(|error| format!("Failed to read the native VMM maintenance mutation: {error}"))?;
        let rows: Vec<NativeVmmCoreMutationRow> =
            serde_json::from_str(&result.json_data).map_err(|error| {
                format!("Failed to parse the native VMM maintenance mutation: {error}")
            })?;
        match rows.as_slice() {
            [] => Ok(None),
            [row] => Ok(Some(row.clone().into_mutation())),
            _ => Err(String::from(
                "The native VMM maintenance operation identifier returned multiple records",
            )),
        }
    }

    /// Lists every unfinished native Core maintenance mutation in creation order.
    /// 按创建顺序列出全部未完成的原生 Core 维护变更。
    ///
    /// # Returns
    /// 返回值
    /// Durable prepared or committed mutations requiring forward recovery.
    /// 返回需要向前恢复的已准备或已提交耐久变更。
    pub async fn list_unfinished_core_mutations(
        &self,
    ) -> Result<Vec<NativeVmmCoreMutation>, String> {
        let result = local_sql::query_json_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"SELECT operation_id, mutation_kind, state, before_snapshot_json,
                          after_snapshot_json, result_json
                   FROM vmm_core_mutations
                   WHERE state != 'completed'
                   ORDER BY created_at_unix_ms, operation_id;"#,
            vec![],
        )
        .await
        .map_err(|error| {
            format!("Failed to read unfinished native VMM maintenance mutations: {error}")
        })?;
        let rows: Vec<NativeVmmCoreMutationRow> =
            serde_json::from_str(&result.json_data).map_err(|error| {
                format!("Failed to parse unfinished native VMM maintenance mutations: {error}")
            })?;
        Ok(rows
            .into_iter()
            .map(NativeVmmCoreMutationRow::into_mutation)
            .collect())
    }

    /// Persists a prepared native Core mutation before vectors or relational state can change.
    /// 在向量或关系状态发生变化前持久化一条已准备的原生 Core 变更。
    ///
    /// # Parameters
    /// 参数
    /// `mutation` contains the exact before/after snapshots and replay result.
    /// `mutation` 包含准确的操作前后快照与重放结果。
    ///
    /// # Returns
    /// 返回值
    /// Success only after the preparation row is durable.
    /// 仅在准备记录已耐久化后返回成功。
    pub async fn prepare_core_mutation(
        &self,
        mutation: &NativeVmmCoreMutation,
    ) -> Result<(), String> {
        if mutation.state != VMM_CORE_MUTATION_PREPARED {
            return Err(String::from(
                "A native VMM maintenance mutation must be written in the prepared state",
            ));
        }
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"INSERT INTO vmm_core_mutations(
                       operation_id, mutation_kind, state, before_snapshot_json,
                       after_snapshot_json, result_json, created_at_unix_ms, updated_at_unix_ms
                   ) VALUES (?, ?, 'prepared', ?, ?, ?, ?, ?);"#,
            vec![
                sqlite_text(&mutation.operation_id),
                sqlite_text(&mutation.mutation_kind),
                sqlite_text(&mutation.before_snapshot_json),
                sqlite_text(&mutation.after_snapshot_json),
                sqlite_text(&mutation.result_json),
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
            ],
        )
        .await
        .map_err(|error| {
            format!("Failed to prepare the native VMM maintenance mutation: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to prepare the native VMM maintenance mutation: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Atomically commits the relational snapshot and advances its mutation journal.
    /// 原子提交关系快照并推进对应的变更账本。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` identifies the exact prepared mutation.
    /// `operation_id` 标识准确的已准备变更。
    /// `snapshot_json` is the validated relational-only after snapshot.
    /// `snapshot_json` 是已校验且仅含关系数据的操作后快照。
    /// `pending_turn_id` atomically binds a host analysis job when this is an intake mutation.
    /// `pending_turn_id` 在当前变更属于登记操作时原子绑定宿主分析作业。
    /// `removed_turn_ids` is the exact before/after loss set, including recoverable trash records.
    /// `removed_turn_ids` 是事务前后的准确消失集合，计算时包含可恢复回收记录。
    ///
    /// # Returns
    /// 返回值
    /// Success after snapshot, journal and related queue changes commit in one transaction.
    /// 快照、账本及关联队列变更在同一事务提交后返回成功。
    pub async fn commit_core_mutation(
        &self,
        operation_id: &str,
        snapshot_json: &str,
        pending_turn_id: Option<&str>,
        removed_turn_ids: &[String],
    ) -> Result<(), String> {
        if pending_turn_id.is_some_and(|id| removed_turn_ids.iter().any(|removed| removed == id)) {
            return Err(
                "Native VMM cannot register and permanently remove the same turn in one commit."
                    .to_owned(),
            );
        }
        let operation_id = sqlite_string_literal(operation_id);
        let snapshot_json = sqlite_string_literal(snapshot_json);
        let now = current_unix_epoch_millis_i64()?;
        let pending_turn_update = pending_turn_id.map_or_else(String::new, |turn_id| {
            let turn_id = sqlite_string_literal(turn_id);
            format!(
                "UPDATE vmm_pending_analysis_jobs SET turn_id = '{turn_id}', state = 'ready', next_attempt_at_unix_ms = 0, last_error = NULL, updated_at_unix_ms = {now} WHERE intake_mutation_operation_id = '{operation_id}' AND state = 'intaking';\n"
            )
        });
        // Only proven permanent removals discard queue rows; recycle/restore has an empty loss set.
        // 只有已证实的永久移除才丢弃队列行；回收/恢复的消失集合为空。
        let mut removed_turn_updates = String::new();
        for chunk in removed_turn_ids.chunks(256) {
            // Bound individual statements without splitting the enclosing atomic transaction.
            // 限制单条语句大小，但不拆分外层原子事务。
            let identities = chunk
                .iter()
                .map(|id| format!("'{}'", sqlite_string_literal(id)))
                .collect::<Vec<_>>()
                .join(",");
            removed_turn_updates.push_str(&format!(
                "DELETE FROM vmm_pending_analysis_jobs WHERE turn_id IN ({identities});\n"
            ));
        }
        let script = format!(
            r#"BEGIN IMMEDIATE;
INSERT INTO vmm_core_snapshots(snapshot_key, snapshot_json, updated_at_unix_ms)
VALUES ('{snapshot_key}', '{snapshot_json}', {now})
ON CONFLICT(snapshot_key) DO UPDATE SET
    snapshot_json = excluded.snapshot_json,
    updated_at_unix_ms = excluded.updated_at_unix_ms;
UPDATE vmm_core_mutations
SET state = '{committed}', updated_at_unix_ms = {now}
WHERE operation_id = '{operation_id}' AND state = '{prepared}';
{pending_turn_update}{removed_turn_updates}COMMIT;"#,
            snapshot_key = VMM_CORE_SNAPSHOT_KEY,
            committed = VMM_CORE_MUTATION_COMMITTED,
            prepared = VMM_CORE_MUTATION_PREPARED,
        );
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            script.as_str(),
            vec![],
        )
        .await
        .map_err(|error| {
            format!("Failed to commit the native VMM maintenance relation state: {error}")
        })?;
        if !result.success {
            return Err(format!(
                "Failed to commit the native VMM maintenance relation state: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Marks one committed native Core mutation fully reconciled and releases recovery snapshots.
    /// 将一条已提交原生 Core 变更标记为完全对账并释放恢复快照。
    ///
    /// # Parameters
    /// 参数
    /// `operation_id` identifies the exact committed mutation.
    /// `operation_id` 标识准确的已提交变更。
    ///
    /// # Returns
    /// 返回值
    /// Success after the completed marker and compacted recovery payload are durable.
    /// 完成标记与压缩后的恢复载荷耐久化后返回成功。
    pub async fn complete_core_mutation(&self, operation_id: &str) -> Result<(), String> {
        let result = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            COMPLETE_CORE_MUTATION_SQL,
            vec![
                SqliteValue::Integer(current_unix_epoch_millis_i64()?),
                sqlite_text(operation_id),
            ],
        )
        .await
        .map_err(|error| {
            format!(
                "Failed to complete the native VMM maintenance mutation reconciliation: {error}"
            )
        })?;
        if !result.success {
            return Err(format!(
                "Failed to complete the native VMM maintenance mutation reconciliation: {}",
                result.message
            ));
        }
        Ok(())
    }

    /// Resolves or creates the dimension-specific LanceDB table for one logical vector space.
    /// 为一个逻辑向量空间解析或创建维度固定的 LanceDB 表。
    ///
    /// # Parameters
    /// 参数
    /// `vector_space_id` is the exact Core identity, `dimension` is the nonzero vector width,
    /// and `physical_fingerprint_json` is the exact Host AI compatibility fingerprint.
    /// `vector_space_id` 是精确 Core 标识，`dimension` 是非零向量宽度，
    /// `physical_fingerprint_json` 是精确的宿主 AI 兼容性指纹。
    ///
    /// # Returns
    /// 返回值
    /// A stable physical binding, or a dimension, schema, or storage error.
    /// 返回稳定物理绑定，或维度、结构、存储错误。
    pub async fn ensure_vector_space(
        &self,
        vector_space_id: &str,
        dimension: u32,
        physical_fingerprint_json: &str,
    ) -> Result<VmmVectorSpaceBinding, String> {
        if vector_space_id.trim().is_empty()
            || dimension == 0
            || physical_fingerprint_json.trim().is_empty()
        {
            return Err(String::from(
                "The VMM vector space identifier, dimension and physical fingerprint must be valid",
            ));
        }
        let result =
            local_sql::query_json_async(
                &self.local,
                LogicalDatabase::VmmMetadata,
                "SELECT vector_space_id, table_name, dimension, physical_fingerprint_json FROM vmm_vector_spaces WHERE vector_space_id = ? LIMIT 1;",
                vec![sqlite_text(vector_space_id)],
            ).await
            .map_err(|error| format!("Failed to read the VMM vector space: {error}"))?;
        let rows: Vec<VectorSpaceRow> =
            serde_json::from_str(&result.json_data).map_err(|error| {
                format!("Failed to parse the VMM vector space query result: {error}")
            })?;
        if let Some(row) = rows.first() {
            let stored_dimension = u32::try_from(row.dimension).map_err(|_| {
                String::from(
                    "The persisted dimension of the VMM vector space is out of the supported range",
                )
            })?;
            if stored_dimension != dimension {
                return Err(format!(
                    "The persisted dimension {stored_dimension} of VMM vector space `{vector_space_id}` disagrees with the requested dimension {dimension}"
                ));
            }
            if row.physical_fingerprint_json != physical_fingerprint_json {
                return Err(format!(
                    "The physical vector fingerprint of VMM vector space `{vector_space_id}` disagrees with the current embedding route"
                ));
            }
            return Ok(VmmVectorSpaceBinding {
                vector_space_id: row.vector_space_id.clone(),
                table_name: row.table_name.clone(),
                dimension: stored_dimension,
                physical_fingerprint_json: row.physical_fingerprint_json.clone(),
            });
        }

        let table_name = vector_table_name(vector_space_id, dimension);
        self.vector_engine()
            .await?
            .create_table(LanceDbCreateTableInput {
                table_name: table_name.clone(),
                columns: vector_table_columns(dimension),
                overwrite_if_exists: true,
            })
            .await
            .map_err(|error| format!("Failed to create the VMM LanceDB vector table: {error}"))?;
        let now = current_unix_epoch_millis_i64()?;
        let inserted = local_sql::execute_script_async(
            &self.local,
            LogicalDatabase::VmmMetadata,
            r#"INSERT INTO vmm_vector_spaces(
    vector_space_id, table_name, dimension, physical_fingerprint_json,
    created_at_unix_ms, updated_at_unix_ms
) VALUES (?, ?, ?, ?, ?, ?);"#,
            vec![
                sqlite_text(vector_space_id),
                sqlite_text(table_name.as_str()),
                SqliteValue::Integer(i64::from(dimension)),
                sqlite_text(physical_fingerprint_json),
                SqliteValue::Integer(now),
                SqliteValue::Integer(now),
            ],
        )
        .await
        .map_err(|error| format!("Failed to register the VMM vector space: {error}"))?;
        if !inserted.success {
            return Err(format!(
                "Failed to register the VMM vector space: {}",
                inserted.message
            ));
        }
        Ok(VmmVectorSpaceBinding {
            vector_space_id: vector_space_id.to_string(),
            table_name,
            dimension,
            physical_fingerprint_json: physical_fingerprint_json.to_string(),
        })
    }

    /// Upserts validated records into their dimension-specific table in bounded JSON batches.
    /// 将已校验记录作为大小受限的 JSON 批次写入其维度固定的 LanceDB 表。
    ///
    /// # Parameters
    /// 参数
    /// `binding` selects the exact table and `records` carry normalized rows.
    /// `binding` 选择精确表，`records` 携带归一化记录。
    ///
    /// # Returns
    /// 返回值
    /// Success after every batch is accepted. A retry merges by the same memory IDs.
    /// 全部批次被接受后返回成功。重试使用相同的记忆 ID 执行合并。
    pub async fn upsert_vectors(
        &self,
        binding: &VmmVectorSpaceBinding,
        records: &[VmmVectorRecord],
    ) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let expected_dimension = usize::try_from(binding.dimension).map_err(|_| {
            String::from("The VMM vector dimension exceeds the range supported by this platform")
        })?;
        if records.iter().any(|record| {
            record.memory_id.trim().is_empty()
                || record.scope_id.trim().is_empty()
                || record.vector.len() != expected_dimension
                || record.vector.iter().any(|value| !value.is_finite())
        }) {
            return Err(String::from(
                "The VMM LanceDB vector batch contains invalid records",
            ));
        }
        // The engine's limit applies to the complete JSON array passed to LanceDB.
        // 引擎限制作用于传给 LanceDB 的完整 JSON 数组。
        let engine = self.vector_engine().await?;
        let max_payload = engine.options().max_upsert_payload;
        // Retain only the current array and the next encoded row while streaming the batches.
        // 流式写入批次时只保留当前数组和下一行编码。
        let mut batch = vec![b'['];
        for record in records {
            let row = serde_json::to_vec(&serde_json::json!({
                "id": record.memory_id,
                "access_class": record.access_class,
                "source_subject_id": record.source_subject_id,
                "scope_id": record.scope_id,
                "origin_session_source_id": record.origin_session_source_id,
                "vector": record.vector,
            }))
            .map_err(|error| format!("Failed to encode a VMM LanceDB vector row: {error}"))?;
            // Include both brackets and every comma in the exact serialized byte count.
            // 将两个方括号及每个逗号计入准确的序列化字节数。
            let single_row_payload = row.len() + 2;
            if single_row_payload > max_payload {
                return Err(format!(
                    "A VMM LanceDB vector row requires {single_row_payload} bytes including JSON brackets (max {max_payload})"
                ));
            }
            let needs_separator = batch.len() > 1;
            if batch.len() + usize::from(needs_separator) + row.len() + 1 > max_payload {
                Self::write_vector_batch(&engine, &binding.table_name, batch).await?;
                batch = vec![b'['];
            } else if needs_separator {
                batch.push(b',');
            }
            batch.extend_from_slice(&row);
        }
        Self::write_vector_batch(&engine, &binding.table_name, batch).await
    }

    /// Closes the bounded JSON `batch` and merges its rows in `table_name` through `engine` by memory ID.
    /// 将受限 JSON `batch` 封口，并通过 `engine` 按记忆 ID 合并至 `table_name`。
    /// Returns after a successful upsert or an explicit storage error.
    /// 写入成功后返回，存储失败时返回明确错误。
    async fn write_vector_batch(
        engine: &LanceDbEngine,
        table_name: &str,
        mut batch: Vec<u8>,
    ) -> Result<(), String> {
        batch.push(b']');
        // The caller advances the mutation journal after every batch completes.
        // 调用方在所有批次完成后推进变更账本。
        engine
            .vector_upsert(LanceDbUpsertInput {
                table_name: table_name.to_owned(),
                input_format: LanceDbInputFormat::JsonRows,
                data: batch,
                key_columns: vec![String::from("id")],
            })
            .await
            .map_err(|error| format!("Failed to write the VMM LanceDB vector batch: {error}"))?;
        Ok(())
    }

    /// Deletes exact memory identities from one physical vector-space table.
    /// 从一个物理向量空间表删除精确记忆标识。
    ///
    /// # Parameters
    /// 参数
    /// `binding` selects the table and `memory_ids` is an exact trusted identity list.
    /// `binding` 选择表，`memory_ids` 是精确可信标识列表。
    ///
    /// # Returns
    /// 返回值
    /// The actual deleted row total after all bounded chunks complete, or a storage/count error.
    /// 全部有界分块完成后返回实际删除行数总计，否则返回存储或计数错误。
    pub async fn delete_vectors(
        &self,
        binding: &VmmVectorSpaceBinding,
        memory_ids: &[String],
    ) -> Result<u64, String> {
        // Count engine receipts, not requested identities, since rows may already be absent.
        // 统计引擎回执而非请求身份数，因为记录可能已经不存在。
        let mut deleted_rows = 0_u64;
        let engine = self.vector_engine().await?;
        for chunk in memory_ids.chunks(200) {
            if chunk.is_empty() {
                continue;
            }
            let identities = chunk
                .iter()
                .map(|identity| format!("'{}'", lance_string_literal(identity)))
                .collect::<Vec<_>>()
                .join(", ");
            // Each successful chunk reports its own physical table mutation.
            // 每个成功分块报告自身的物理表变更。
            let deletion = engine
                .delete(LanceDbDeleteInput {
                    table_name: binding.table_name.clone(),
                    condition: format!("id IN ({identities})"),
                })
                .await
                .map_err(|error| format!("Failed to delete VMM LanceDB vectors: {error}"))?;
            deleted_rows = deleted_rows
                .checked_add(deletion.deleted_rows)
                .ok_or_else(|| String::from("The VMM physical vector deletion count overflowed"))?;
        }
        Ok(deleted_rows)
    }

    /// Loads every requested vector by exact memory identity for Core restart hydration.
    /// 按精确记忆标识加载全部请求向量，用于 Core 重启回填。
    ///
    /// # Parameters
    /// 参数
    /// `binding` selects one dimension-bound table and `memory_ids` is the complete expected set.
    /// `binding` 选择一张绑定维度的表，`memory_ids` 是完整预期集合。
    ///
    /// # Returns
    /// 返回值
    /// Exactly one validated vector per requested identity, or an error when LanceDB is incomplete.
    /// 每个请求标识对应一条已校验向量；LanceDB 数据不完整时返回错误。
    pub async fn load_vectors(
        &self,
        binding: &VmmVectorSpaceBinding,
        memory_ids: &[String],
    ) -> Result<Vec<VmmVectorCandidate>, String> {
        let expected_dimension = usize::try_from(binding.dimension).map_err(|_| {
            String::from("The VMM vector dimension exceeds the range supported by this platform")
        })?;
        if expected_dimension == 0
            || memory_ids.iter().any(|identity| identity.trim().is_empty())
            || memory_ids.iter().collect::<BTreeSet<_>>().len() != memory_ids.len()
        {
            return Err(String::from(
                "Invalid VMM LanceDB vector backfill parameters",
            ));
        }
        let mut probe_vector = vec![0.0_f32; expected_dimension];
        probe_vector[0] = 1.0;
        let mut loaded = Vec::with_capacity(memory_ids.len());
        let engine = self.vector_engine().await?;
        for chunk in memory_ids.chunks(VMM_VECTOR_READ_BATCH_ROWS as usize) {
            let expected_ids = chunk.iter().map(String::as_str).collect::<BTreeSet<_>>();
            let identities = chunk
                .iter()
                .map(|identity| format!("'{}'", lance_string_literal(identity)))
                .collect::<Vec<_>>()
                .join(", ");
            let limit = u32::try_from(chunk.len())
                .map_err(|_| String::from("The VMM LanceDB vector backfill batch is too large"))?;
            let result = engine
                .vector_search(LanceDbSearchInput {
                    table_name: binding.table_name.clone(),
                    vector: probe_vector.clone(),
                    limit,
                    filter: format!("id IN ({identities})"),
                    vector_column: String::from("vector"),
                    output_format: LanceDbOutputFormat::JsonRows,
                })
                .await
                .map_err(|error| format!("Failed to backfill VMM LanceDB vectors: {error}"))?;
            let rows: Vec<VectorCandidateRow> =
                serde_json::from_slice(&result.data).map_err(|error| {
                    format!("Failed to parse the VMM LanceDB backfill results: {error}")
                })?;
            let mut returned_ids = BTreeSet::new();
            for row in rows {
                if !expected_ids.contains(row.id.as_str())
                    || !returned_ids.insert(row.id.clone())
                    || row.vector.len() != expected_dimension
                    || row.vector.iter().any(|value| !value.is_finite())
                {
                    return Err(String::from(
                        "VMM LanceDB returned an invalid vector backfill record",
                    ));
                }
                loaded.push(VmmVectorCandidate {
                    memory_id: row.id,
                    vector: row.vector,
                });
            }
            if returned_ids.len() != expected_ids.len() {
                return Err(String::from(
                    "VMM LanceDB is missing memory vectors referenced by the Core snapshot",
                ));
            }
        }
        Ok(loaded)
    }

    /// Searches one vector space after applying safe identity and scope prefilters.
    /// 应用安全身份及作用域预过滤后检索一个向量空间。
    ///
    /// # Parameters
    /// 参数
    /// `binding` selects the physical table, `query_vector` is normalized, and `filter` carries explicit grants.
    /// `binding` 选择物理表，`query_vector` 已归一化，`filter` 携带明确授权。
    ///
    /// # Returns
    /// 返回值
    /// Raw ordered candidates for exact Core materialization, or a validation/storage error.
    /// 返回供 Core 精确物化的原始有序候选，或校验、存储错误。
    pub async fn search_vectors(
        &self,
        binding: &VmmVectorSpaceBinding,
        query_vector: Vec<f32>,
        filter: &VmmVectorSearchFilter,
    ) -> Result<Vec<VmmVectorCandidate>, String> {
        let input = vector_search_input(binding, query_vector, filter)?;
        let expected_dimension = input.vector.len();
        let result = self
            .vector_engine()
            .await?
            .vector_search(input)
            .await
            .map_err(|error| format!("Failed to search VMM LanceDB vectors: {error}"))?;
        let rows: Vec<VectorCandidateRow> = serde_json::from_slice(&result.data)
            .map_err(|error| format!("Failed to parse the VMM LanceDB search results: {error}"))?;
        rows.into_iter()
            .map(|row| {
                if row.id.trim().is_empty()
                    || row.vector.len() != expected_dimension
                    || row.vector.iter().any(|value| !value.is_finite())
                {
                    return Err(String::from(
                        "VMM LanceDB returned an invalid vector candidate",
                    ));
                }
                Ok(VmmVectorCandidate {
                    memory_id: row.id,
                    vector: row.vector,
                })
            })
            .collect()
    }

    /// Returns compact exact scores after the native engine processes the candidate vectors in batches.
    /// 原生引擎分批处理候选向量后，返回紧凑的精确分数。
    /// `binding` and `filter` select authorized candidates. `query_vector` is normalized for L2 ranking.
    /// `binding` 和 `filter` 选择已授权候选，`query_vector` 已归一化并用于 L2 排名。
    /// `score_vector` is the original query for exact cosine scoring. Returns scores or a storage error.
    /// `score_vector` 是精确余弦评分使用的原始查询向量。返回候选分数或存储错误。
    pub async fn search_vector_scores(
        &self,
        binding: &VmmVectorSpaceBinding,
        query_vector: Vec<f32>,
        score_vector: &[f32],
        filter: &VmmVectorSearchFilter,
    ) -> Result<Vec<LanceDbCosineCandidate>, String> {
        let input = vector_search_input(binding, query_vector, filter)?;
        let candidates = self
            .vector_engine()
            .await?
            .vector_cosine_candidates(input, score_vector.to_vec(), VMM_VECTOR_READ_BATCH_ROWS)
            .await
            .map_err(|error| format!("Failed to score VMM LanceDB vector candidates: {error}"))?;
        if candidates.iter().any(|candidate| {
            candidate.id.trim().is_empty()
                || !(-1.0..=1.0).contains(&f64::from_bits(candidate.cosine_bits))
        }) {
            return Err(String::from(
                "VMM LanceDB returned an invalid scored candidate",
            ));
        }
        Ok(candidates)
    }
}

/// Carries the single-column SQLite snapshot query row.
/// 携带 SQLite 快照查询的单列记录。
#[derive(Debug, Deserialize)]
struct SnapshotJsonRow {
    /// Serialized relational-only Core snapshot.
    /// 已序列化的仅关系 Core 快照。
    snapshot_json: String,
}

/// Carries one native post-action analysis job returned by SQLite.
/// 携带 SQLite 返回的一条原生 PostAction 分析作业。
#[derive(Clone, Debug, Deserialize)]
struct NativeVmmPendingAnalysisJobRow {
    /// Stable root operation identity.
    /// 稳定根操作身份。
    operation_id: String,
    /// Exact caller-request fingerprint.
    /// 准确调用方请求指纹。
    request_fingerprint: String,
    /// Serialized job semantics, erased after completion.
    /// 作业序列化语义，完成后擦除。
    payload_json: String,
    /// Derived intake storage-mutation operation identity.
    /// 派生登记存储变更操作身份。
    intake_mutation_operation_id: String,
    /// Durable pending turn identity after intake commits.
    /// 登记提交后的耐久待处理回合身份。
    turn_id: Option<String>,
    /// Current host scheduling state.
    /// 当前宿主调度状态。
    state: String,
    /// Number of failed analysis attempts.
    /// 分析失败尝试次数。
    attempt_count: i64,
    /// Earliest retry timestamp in Unix milliseconds.
    /// 最早重试 Unix 毫秒时间戳。
    next_attempt_at_unix_ms: i64,
    /// Latest bounded failure diagnostic.
    /// 最近一次有界失败诊断。
    last_error: Option<String>,
}

impl NativeVmmPendingAnalysisJobRow {
    /// Converts and validates one private SQLite row into the public durable job.
    /// 将一条私有 SQLite 记录转换并校验为公开耐久作业。
    ///
    /// # Returns
    /// 返回值
    /// A strongly typed job, or an error for invalid persisted counters or state.
    /// 返回强类型作业；持久计数或状态无效时返回错误。
    fn into_job(self) -> Result<NativeVmmPendingAnalysisJob, String> {
        if !matches!(
            self.state.as_str(),
            VMM_PENDING_ANALYSIS_INTAKING
                | VMM_PENDING_ANALYSIS_READY
                | VMM_PENDING_ANALYSIS_COMPLETED
                | VMM_PENDING_ANALYSIS_BYPASSED
                | VMM_PENDING_ANALYSIS_CORRUPTED
        ) {
            return Err(format!(
                "Invalid native VMM pending analysis job state `{}`",
                self.state
            ));
        }
        let attempt_count = u32::try_from(self.attempt_count)
            .map_err(|_| String::from("Invalid native VMM pending analysis job attempt count"))?;
        let state_shape_valid = match self.state.as_str() {
            VMM_PENDING_ANALYSIS_INTAKING => {
                self.turn_id.is_none() && !self.payload_json.is_empty()
            }
            VMM_PENDING_ANALYSIS_READY => self.turn_id.is_some() && !self.payload_json.is_empty(),
            VMM_PENDING_ANALYSIS_COMPLETED => self.payload_json.is_empty(),
            VMM_PENDING_ANALYSIS_BYPASSED | VMM_PENDING_ANALYSIS_CORRUPTED => {
                self.turn_id.is_some()
                    && self.payload_json.is_empty()
                    && self
                        .last_error
                        .as_deref()
                        .is_some_and(|error| !error.trim().is_empty())
            }
            _ => false,
        };
        if !state_shape_valid || self.next_attempt_at_unix_ms < 0 {
            return Err(String::from(
                "Invalid native VMM pending analysis job persisted state shape",
            ));
        }
        if self
            .last_error
            .as_ref()
            .is_some_and(|error| error.chars().count() > VMM_PENDING_ANALYSIS_ERROR_CHAR_LIMIT)
        {
            return Err(String::from(
                "The native VMM pending analysis job diagnostics exceed the length limit",
            ));
        }
        Ok(NativeVmmPendingAnalysisJob {
            operation_id: self.operation_id,
            request_fingerprint: self.request_fingerprint,
            payload_json: self.payload_json,
            intake_mutation_operation_id: self.intake_mutation_operation_id,
            turn_id: self.turn_id,
            state: self.state,
            attempt_count,
            next_attempt_at_unix_ms: self.next_attempt_at_unix_ms,
            last_error: self.last_error,
        })
    }
}

/// Carries one durable native Core maintenance mutation returned by SQLite.
/// 携带 SQLite 返回的一条耐久原生 Core 维护变更。
#[derive(Clone, Debug, Deserialize)]
struct NativeVmmCoreMutationRow {
    /// Stable user-operation UUID.
    /// 稳定用户操作 UUID。
    operation_id: String,
    /// Exact maintenance operation kind.
    /// 准确维护操作类型。
    mutation_kind: String,
    /// Current durable journal state.
    /// 当前耐久账本状态。
    state: String,
    /// Full vector-bearing before snapshot.
    /// 包含向量的完整操作前快照。
    before_snapshot_json: String,
    /// Full vector-bearing after snapshot.
    /// 包含向量的完整操作后快照。
    after_snapshot_json: String,
    /// Serialized typed replay result.
    /// 已序列化的强类型重放结果。
    result_json: String,
}

impl NativeVmmCoreMutationRow {
    /// Converts the private SQLite row into the public recovery record.
    /// 将私有 SQLite 记录转换为公开恢复记录。
    ///
    /// # Returns
    /// 返回值
    /// A durable native Core mutation with identical field values.
    /// 返回字段值完全一致的耐久原生 Core 变更。
    fn into_mutation(self) -> NativeVmmCoreMutation {
        NativeVmmCoreMutation {
            operation_id: self.operation_id,
            mutation_kind: self.mutation_kind,
            state: self.state,
            before_snapshot_json: self.before_snapshot_json,
            after_snapshot_json: self.after_snapshot_json,
            result_json: self.result_json,
        }
    }
}

/// Carries one SQLite row for a one-level native VMM project.
/// 携带一条单层原生 VMM 项目的 SQLite 记录。
#[derive(Debug, Deserialize)]
struct NativeProjectRow {
    /// Positive stable project identity.
    /// 正数稳定项目身份。
    id: i64,
    /// Core scope derived from the stable identity.
    /// 从稳定身份派生的 Core 作用域。
    scope_id: String,
    /// User-editable display name.
    /// 用户可编辑的显示名称。
    name: String,
    /// Immutable creation and rebinding tag.
    /// 不可变的创建与重新绑定标签。
    tag: String,
    /// SQLite boolean indicating deletion protection.
    /// 表示删除保护状态的 SQLite 布尔值。
    protected: i64,
}

/// Carries one VulcanCode project identity returned by a binding query.
/// 携带绑定查询返回的一条 VulcanCode 项目身份。
#[derive(Debug, Deserialize)]
struct VulcanProjectIdRow {
    /// Stable VulcanCode project identity.
    /// 稳定的 VulcanCode 项目身份。
    vulcan_project_id: String,
}

/// Carries one persisted native VMM owner binding row.
/// 携带一条持久化原生 VMM 所有者绑定记录。
#[derive(Debug, Deserialize)]
struct NativeProjectBindingRow {
    /// Stable VulcanCode project identity.
    /// 稳定的 VulcanCode 项目身份。
    vulcan_project_id: String,
    /// Stable native VMM owner project identity.
    /// 稳定的原生 VMM 所有者项目身份。
    vmm_project_id: i64,
}

/// Carries one persisted ordered native VMM query-link row.
/// 携带一条持久化有序原生 VMM 查询连带记录。
#[derive(Debug, Deserialize)]
struct NativeProjectQueryLinkRow {
    /// Stable VulcanCode project identity.
    /// 稳定的 VulcanCode 项目身份。
    vulcan_project_id: String,
    /// Stable linked native VMM project identity.
    /// 稳定的连带原生 VMM 项目身份。
    linked_vmm_project_id: i64,
}

/// Carries one persisted logical-to-physical vector-space binding.
/// 携带一条持久化逻辑到物理向量空间绑定。
#[derive(Debug, Deserialize)]
struct VectorSpaceRow {
    /// Stable logical identity.
    /// 稳定逻辑标识。
    vector_space_id: String,
    /// Safe physical table name.
    /// 安全物理表名。
    table_name: String,
    /// Stored positive dimension.
    /// 已存正数维度。
    dimension: i64,
    /// Exact serialized physical compatibility fingerprint.
    /// 精确序列化的物理兼容性指纹。
    physical_fingerprint_json: String,
}

/// Carries the LanceDB columns needed to materialize one raw candidate.
/// 携带物化一条原始候选所需的 LanceDB 列。
#[derive(Debug, Deserialize)]
struct VectorCandidateRow {
    /// Stable memory identity.
    /// 稳定记忆标识。
    id: String,
    /// Stored normalized vector.
    /// 已存归一化向量。
    vector: Vec<f32>,
}

/// Bootstraps the isolated native VMM space below `.vulcan/code/vmm`.
/// 在 `.vulcan/code/vmm` 下引导隔离的原生 VMM 空间。
///
/// `host_runtime` supplies the host's already-open in-process database runtime. The returned handle
/// owns no child process and reaches no external service: the VMM's relational state is a file the host
/// already opened, and its vectors are a directory the engine opens on first use.
///
/// `host_runtime` 提供宿主已打开的进程内数据库运行时。返回句柄不持有任何子进程，也不访问外部服务：VMM 的
/// 关系状态是宿主已打开的文件，其向量是引擎在首次使用时打开的目录。
///
/// This bootstrap is the authoritative place for the VMM's own paths — the VMM knows where its state
/// lives and the application bootstrap does not — so it registers them into the one shared runtime
/// rather than opening a second runtime with a second health check.
///
/// 本引导是 VMM 自身路径的权威位置——VMM 知道自己的状态在哪里，而应用引导不知道——因此它把路径注册进
/// 唯一的共享运行时，而不是另开一个带有第二次健康检查的运行时。
pub async fn bootstrap_vmm_data_plane(
    host_runtime: &HostRuntimeHandle,
) -> Result<VmmDataPlaneHandle, String> {
    let data_root = host_runtime.data_root.join("vmm");
    let sqlite_root = data_root.join("sqlite");
    let lancedb_path = data_root.join("lancedb");
    let sqlite_path = sqlite_root.join("vmm.sqlite3");

    ensure_trusted_directory(&data_root)?;
    ensure_trusted_directory(&sqlite_root)?;
    ensure_trusted_directory(&lancedb_path)?;

    let local = Arc::clone(&host_runtime.local);
    local
        .bind(LogicalDatabase::VmmMetadata, sqlite_path.clone())
        .map_err(|error| format!("Failed to bind the native VMM SQLite database: {error}"))?;

    let schema_result = local_sql::execute_script_async(
        &local,
        LogicalDatabase::VmmMetadata,
        build_vmm_schema_script(),
        vec![],
    )
    .await
    .map_err(|error| format!("Failed to initialize the native VMM data schema: {error}"))?;
    if !schema_result.success {
        return Err(format!(
            "Failed to initialize the native VMM data schema: {}",
            schema_result.message
        ));
    }
    // The stored version is never rewritten; a database written by another version is refused.
    // 已存版本绝不改写；由其他版本写入的数据库被拒绝。
    let version_result = local_sql::query_json_async(
        &local,
        LogicalDatabase::VmmMetadata,
        "SELECT value FROM vmm_metadata WHERE key = 'schema_version';",
        vec![],
    )
    .await
    .map_err(|error| format!("Failed to read the native VMM schema version: {error}"))?;
    let stored_version = serde_json::from_str::<Vec<serde_json::Value>>(&version_result.json_data)
        .map_err(|error| format!("Failed to parse the native VMM schema version: {error}"))?
        .first()
        .and_then(|row| row.get("value"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    if stored_version.as_deref() != Some(VMM_SCHEMA_VERSION.to_string().as_str()) {
        return Err(format!(
            "Unsupported native VMM schema version {}; this build supports version {VMM_SCHEMA_VERSION}.",
            stored_version.as_deref().unwrap_or("(missing)")
        ));
    }

    let handle = VmmDataPlaneHandle {
        local,
        data_root,
        sqlite_path,
        lancedb_path,
    };
    // Initialize the lexical index before publishing readiness, so a caller that receives the
    // handle can rely on the FTS surface already existing.
    // 在发布就绪状态前初始化全文索引，使收到句柄的调用方可以依赖全文检索面已经存在。
    handle.ensure_lexical_index().await?;
    Ok(handle)
}

/// Builds the complete first-install schema for native VMM state.
/// 构建原生 VMM 状态的完整首次安装数据结构。
#[must_use]
pub fn build_vmm_schema_script() -> String {
    format!(
        r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS vmm_metadata (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

INSERT OR IGNORE INTO vmm_metadata (key, value)
VALUES ('schema_version', '{schema_version}');

CREATE TABLE IF NOT EXISTS vmm_projects (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    scope_id TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL CHECK(length(trim(name)) > 0),
    tag TEXT NOT NULL UNIQUE CHECK(length(trim(tag)) > 0),
    protected INTEGER NOT NULL DEFAULT 0 CHECK(protected IN (0, 1)),
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL
);

INSERT OR IGNORE INTO vmm_projects (
    id,
    scope_id,
    name,
    tag,
    protected,
    created_at_unix_ms,
    updated_at_unix_ms
) VALUES (
    {default_project_id},
    'vmm-project:1',
    'default',
    'default',
    1,
    0,
    0
);

CREATE TRIGGER IF NOT EXISTS vmm_project_scope_after_insert
AFTER INSERT ON vmm_projects
WHEN NEW.id != {default_project_id}
  AND NEW.scope_id LIKE 'pending:%'
BEGIN
    UPDATE vmm_projects
    SET scope_id = 'vmm-project:' || NEW.id
    WHERE id = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS vmm_project_stable_identity_guard
BEFORE UPDATE OF id, scope_id, tag ON vmm_projects
WHEN OLD.scope_id NOT LIKE 'pending:%'
  AND (
      NEW.id != OLD.id
      OR NEW.scope_id != OLD.scope_id
      OR NEW.tag != OLD.tag
  )
BEGIN
    SELECT RAISE(ABORT, 'native VMM project identity cannot be changed');
END;

CREATE TRIGGER IF NOT EXISTS vmm_default_project_delete_guard
BEFORE DELETE ON vmm_projects
WHEN OLD.id = {default_project_id}
BEGIN
    SELECT RAISE(ABORT, 'default VMM project cannot be deleted');
END;

CREATE TRIGGER IF NOT EXISTS vmm_default_project_identity_guard
BEFORE UPDATE OF id, scope_id, tag, protected ON vmm_projects
WHEN OLD.id = {default_project_id}
  AND (
      NEW.id != OLD.id
      OR NEW.scope_id != OLD.scope_id
      OR NEW.tag != OLD.tag
      OR NEW.protected != OLD.protected
  )
BEGIN
    SELECT RAISE(ABORT, 'default VMM project identity cannot be changed');
END;

CREATE TABLE IF NOT EXISTS vmm_project_bindings (
    vulcan_project_id TEXT PRIMARY KEY,
    vmm_project_id INTEGER NOT NULL,
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL,
    FOREIGN KEY(vmm_project_id) REFERENCES vmm_projects(id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS idx_vmm_project_bindings_target
ON vmm_project_bindings(vmm_project_id, vulcan_project_id);

CREATE TABLE IF NOT EXISTS vmm_project_query_links (
    vulcan_project_id TEXT NOT NULL,
    linked_vmm_project_id INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK(position >= 0),
    created_at_unix_ms INTEGER NOT NULL,
    PRIMARY KEY(vulcan_project_id, linked_vmm_project_id),
    FOREIGN KEY(vulcan_project_id)
        REFERENCES vmm_project_bindings(vulcan_project_id) ON DELETE CASCADE,
    FOREIGN KEY(linked_vmm_project_id)
        REFERENCES vmm_projects(id) ON DELETE RESTRICT
);

CREATE TABLE IF NOT EXISTS vmm_core_snapshots (
    snapshot_key TEXT PRIMARY KEY,
    snapshot_json TEXT NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS vmm_pending_analysis_jobs (
    operation_id TEXT PRIMARY KEY CHECK(length(trim(operation_id)) > 0),
    request_fingerprint TEXT NOT NULL CHECK(length(trim(request_fingerprint)) > 0),
    payload_json TEXT NOT NULL,
    intake_mutation_operation_id TEXT NOT NULL UNIQUE
        CHECK(length(trim(intake_mutation_operation_id)) > 0),
    turn_id TEXT UNIQUE,
    state TEXT NOT NULL CHECK(state IN ('intaking', 'ready', 'completed', 'analysis_bypassed', 'corrupted')),
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK(attempt_count >= 0),
    next_attempt_at_unix_ms INTEGER NOT NULL DEFAULT 0 CHECK(next_attempt_at_unix_ms >= 0),
    last_error TEXT CHECK(last_error IS NULL OR length(last_error) <= {analysis_error_char_limit}),
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL,
    CHECK(
        (state = 'intaking' AND turn_id IS NULL)
        OR (state = 'ready' AND turn_id IS NOT NULL AND length(payload_json) > 0)
        OR (state = 'completed' AND length(payload_json) = 0)
        OR (state IN ('analysis_bypassed', 'corrupted') AND turn_id IS NOT NULL AND length(payload_json) = 0 AND length(trim(last_error)) > 0)
    )
);

CREATE INDEX IF NOT EXISTS idx_vmm_pending_analysis_due
ON vmm_pending_analysis_jobs(state, next_attempt_at_unix_ms, created_at_unix_ms);

CREATE TABLE IF NOT EXISTS vmm_core_mutations (
    operation_id TEXT PRIMARY KEY CHECK(length(trim(operation_id)) > 0),
    mutation_kind TEXT NOT NULL CHECK(length(trim(mutation_kind)) > 0),
    state TEXT NOT NULL CHECK(state IN ('prepared', 'committed', 'completed')),
    before_snapshot_json TEXT NOT NULL,
    after_snapshot_json TEXT NOT NULL,
    result_json TEXT NOT NULL,
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL,
    CHECK(
        (state IN ('prepared', 'committed') AND length(before_snapshot_json) > 0 AND length(after_snapshot_json) > 0)
        OR (state = 'completed' AND length(before_snapshot_json) = 0 AND length(after_snapshot_json) = 0)
    )
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_vmm_core_mutations_single_unfinished
ON vmm_core_mutations((1))
WHERE state != 'completed';

CREATE TABLE IF NOT EXISTS vmm_vector_spaces (
    vector_space_id TEXT PRIMARY KEY,
    table_name TEXT NOT NULL UNIQUE,
    dimension INTEGER NOT NULL CHECK(dimension > 0),
    physical_fingerprint_json TEXT NOT NULL CHECK(length(trim(physical_fingerprint_json)) > 0),
    created_at_unix_ms INTEGER NOT NULL,
    updated_at_unix_ms INTEGER NOT NULL
);
"#,
        schema_version = VMM_SCHEMA_VERSION,
        default_project_id = DEFAULT_VMM_PROJECT_ID,
        analysis_error_char_limit = VMM_PENDING_ANALYSIS_ERROR_CHAR_LIMIT,
    )
}

/// Builds the fixed LanceDB schema shared by all native VMM vector-space tables.
/// 构建全部原生 VMM 向量空间表共享的固定 LanceDB 结构。
fn vector_table_columns(dimension: u32) -> Vec<LanceDbColumnDef> {
    vec![
        LanceDbColumnDef {
            name: String::from("id"),
            column_type: LanceDbColumnType::String,
            vector_dim: 0,
            nullable: false,
        },
        LanceDbColumnDef {
            name: String::from("access_class"),
            column_type: LanceDbColumnType::Uint32,
            vector_dim: 0,
            nullable: false,
        },
        LanceDbColumnDef {
            name: String::from("source_subject_id"),
            column_type: LanceDbColumnType::String,
            vector_dim: 0,
            nullable: true,
        },
        LanceDbColumnDef {
            name: String::from("scope_id"),
            column_type: LanceDbColumnType::String,
            vector_dim: 0,
            nullable: false,
        },
        LanceDbColumnDef {
            name: String::from("origin_session_source_id"),
            column_type: LanceDbColumnType::String,
            vector_dim: 0,
            nullable: true,
        },
        LanceDbColumnDef {
            name: String::from("vector"),
            column_type: LanceDbColumnType::VectorFloat32,
            vector_dim: dimension,
            nullable: false,
        },
    ]
}

/// Builds the shared nearest-neighbour input for `binding` using the normalized `query_vector` and exact `filter`.
/// 以归一化查询和准确过滤条件，为向量空间生成共用最近邻检索输入。
/// Returns a validated query with the VMM candidate limit or a controlled validation error.
/// 返回带有 VMM 候选上限的已校验检索，或受控的校验错误。
fn vector_search_input(
    binding: &VmmVectorSpaceBinding,
    query_vector: Vec<f32>,
    filter: &VmmVectorSearchFilter,
) -> Result<LanceDbSearchInput, String> {
    let expected_dimension = usize::try_from(binding.dimension).map_err(|_| {
        String::from("The VMM vector dimension exceeds the range supported by this platform")
    })?;
    if query_vector.len() != expected_dimension
        || query_vector.iter().any(|value| !value.is_finite())
        || filter.subject_id.trim().is_empty()
        || filter.visible_scope_ids.is_empty()
    {
        return Err(String::from("Invalid VMM LanceDB vector query parameters"));
    }
    Ok(LanceDbSearchInput {
        table_name: binding.table_name.clone(),
        vector: query_vector,
        limit: VMM_VECTOR_SEARCH_LIMIT,
        filter: build_vector_filter(filter)?,
        vector_column: String::from("vector"),
        output_format: LanceDbOutputFormat::JsonRows,
    })
}

/// Builds one safe physical LanceDB predicate from explicit Core read grants.
/// 根据明确的 Core 读取授权构建一条安全物理 LanceDB 谓词。
fn build_vector_filter(filter: &VmmVectorSearchFilter) -> Result<String, String> {
    let visible_scopes = lance_string_set(&filter.visible_scope_ids)?;
    let subject = lance_string_literal(&filter.subject_id);
    let mut predicates = vec![format!(
        "((access_class = 1 AND source_subject_id = '{subject}') OR (access_class = 2 AND scope_id IN ({visible_scopes})))"
    )];
    if let Some(candidate_scope_ids) = &filter.candidate_scope_ids {
        predicates.push(format!(
            "scope_id IN ({})",
            lance_string_set(candidate_scope_ids)?
        ));
    }
    if let Some(origin_session_source_id) = &filter.origin_session_source_id {
        predicates.push(format!(
            "origin_session_source_id = '{}'",
            lance_string_literal(origin_session_source_id)
        ));
    }
    Ok(predicates.join(" AND "))
}

/// Encodes a nonempty list as safe single-quoted LanceDB string literals.
/// 将非空列表编码为安全的 LanceDB 单引号字符串字面量。
fn lance_string_set(values: &[String]) -> Result<String, String> {
    if values.is_empty() || values.iter().any(|value| value.trim().is_empty()) {
        return Err(String::from(
            "The VMM LanceDB filter scope must not be empty",
        ));
    }
    Ok(values
        .iter()
        .map(|value| format!("'{}'", lance_string_literal(value)))
        .collect::<Vec<_>>()
        .join(", "))
}

/// Escapes one trusted identity for a LanceDB SQL string literal.
/// 转义一条可信标识以用于 LanceDB SQL 字符串字面量。
fn lance_string_literal(value: &str) -> String {
    value.replace('\'', "''")
}

/// Derives a deterministic safe physical table name from vector-space identity and dimension.
/// 根据向量空间标识与维度派生确定性安全物理表名。
fn vector_table_name(vector_space_id: &str, dimension: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(vector_space_id.as_bytes());
    hasher.update(dimension.to_le_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("vmm_vec_{}", &digest[..24])
}

/// Converts text into one typed SQLite parameter.
/// 将文本转换为一条类型化 SQLite 参数。
fn sqlite_text(value: impl Into<String>) -> SqliteValue {
    SqliteValue::Text(value.into())
}

/// Validates one complete owner-plus-recall project identity set before persistence.
/// 在持久化前校验一组完整的归属项目与仅召回项目身份。
fn validate_project_access_ids(
    owner_project_id: u64,
    linked_project_ids: &[u64],
) -> Result<(), String> {
    project_id_i64(owner_project_id)?;
    let unique = linked_project_ids.iter().copied().collect::<BTreeSet<_>>();
    if unique.len() != linked_project_ids.len() {
        return Err(String::from(
            "Native VMM linked-query projects must not be duplicated",
        ));
    }
    if linked_project_ids.contains(&owner_project_id) {
        return Err(String::from(
            "Native VMM linked-query projects must not include the owner project",
        ));
    }
    for project_id in linked_project_ids {
        project_id_i64(*project_id)?;
    }
    Ok(())
}

/// Builds one SQLite transaction that publishes owner and recall associations together.
/// 构建一个同时发布归属与召回关联的 SQLite 事务。
fn build_project_access_assignment_script(
    vulcan_project_id: &str,
    owner_project_id: u64,
    linked_project_ids: &[u64],
    now: i64,
) -> Result<String, String> {
    validate_project_access_ids(owner_project_id, linked_project_ids)?;
    let escaped_project_id = sqlite_string_literal(vulcan_project_id);
    let owner_project_id = project_id_i64(owner_project_id)?;
    let mut script = format!(
        "BEGIN IMMEDIATE;\nINSERT INTO vmm_project_bindings(vulcan_project_id, vmm_project_id, created_at_unix_ms, updated_at_unix_ms) VALUES ('{escaped_project_id}', {owner_project_id}, {now}, {now}) ON CONFLICT(vulcan_project_id) DO UPDATE SET vmm_project_id = excluded.vmm_project_id, updated_at_unix_ms = excluded.updated_at_unix_ms;\nDELETE FROM vmm_project_query_links WHERE vulcan_project_id = '{escaped_project_id}';\n"
    );
    for (position, project_id) in linked_project_ids.iter().enumerate() {
        let project_id = project_id_i64(*project_id)?;
        let position = i64::try_from(position).map_err(|_| {
            String::from(
                "The number of native VMM linked-query projects exceeds the supported range",
            )
        })?;
        script.push_str(
            format!(
                "INSERT INTO vmm_project_query_links(vulcan_project_id, linked_vmm_project_id, position, created_at_unix_ms) VALUES ('{escaped_project_id}', {project_id}, {position}, {now});\n"
            )
            .as_str(),
        );
    }
    script.push_str("COMMIT;");
    Ok(script)
}

/// Converts one public native VMM project id into the exact SQLite integer domain.
/// 将一个公开的原生 VMM 项目标识转换到准确的 SQLite 整数域。
fn project_id_i64(project_id: u64) -> Result<i64, String> {
    if project_id == 0 {
        return Err(String::from(
            "The native VMM project identifier must be greater than zero",
        ));
    }
    i64::try_from(project_id).map_err(|_| {
        String::from("The native VMM project identifier exceeds the range supported by SQLite")
    })
}

/// Validates and trims one persisted native project text field.
/// 校验并裁剪一个待持久化的原生项目文本字段。
fn validate_native_project_text<'a>(
    value: &'a str,
    label: &str,
    max_chars: usize,
) -> Result<&'a str, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    if value.contains('\0') {
        return Err(format!("{label} must not contain NUL characters"));
    }
    if value.chars().count() > max_chars {
        return Err(format!("{label} must not exceed {max_chars} characters"));
    }
    Ok(value)
}

/// Converts and validates one persisted project row at the host boundary.
/// 在宿主边界转换并校验一条持久化项目记录。
fn native_project_from_row(row: NativeProjectRow) -> Result<NativeVmmProject, String> {
    let id = u64::try_from(row.id)
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| String::from("Invalid persisted native VMM project identifier"))?;
    let expected_scope_id = format!("vmm-project:{id}");
    if row.scope_id != expected_scope_id {
        return Err(format!(
            "The persisted scope of native VMM project {id} disagrees with its stable identity"
        ));
    }
    let protected = match row.protected {
        0 => false,
        1 => true,
        _ => {
            return Err(format!(
                "Invalid protection flag of native VMM project {id}"
            ));
        }
    };
    if id == DEFAULT_VMM_PROJECT_ID as u64 && !protected {
        return Err(String::from(
            "The default VMM project must stay delete-protected",
        ));
    }
    validate_native_project_text(
        row.name.as_str(),
        "VMM project name",
        VMM_PROJECT_NAME_MAX_CHARS,
    )?;
    validate_native_project_text(
        row.tag.as_str(),
        "VMM project tag",
        VMM_PROJECT_TAG_MAX_CHARS,
    )?;
    Ok(NativeVmmProject {
        id,
        scope_id: row.scope_id,
        name: row.name,
        tag: row.tag,
        protected,
    })
}

/// Decodes a query that is required to return at most one native project.
/// 解码一项最多允许返回一个原生项目的查询。
fn one_native_project(json_data: &str) -> Result<Option<NativeVmmProject>, String> {
    let mut rows: Vec<NativeProjectRow> = serde_json::from_str(json_data)
        .map_err(|error| format!("Failed to parse the native VMM project query result: {error}"))?;
    match rows.len() {
        0 => Ok(None),
        1 => native_project_from_row(rows.pop().ok_or_else(|| {
            String::from("The native VMM project query result is unexpectedly empty")
        })?)
        .map(Some),
        _ => Err(String::from(
            "The native VMM project query returned multiple records",
        )),
    }
}

/// Escapes one validated identity for a SQLite single-quoted string literal.
/// 转义一个已校验身份以用于 SQLite 单引号字符串字面量。
fn sqlite_string_literal(value: &str) -> String {
    value.replace('\'', "''")
}

/// Ensures one host-owned directory exists and is not a symbolic link.
/// 确保宿主持有的目录存在且不是符号链接。
fn ensure_trusted_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(format!(
            "The native VMM data directory is not a trusted regular directory: {}",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir_all(path)
            .map_err(|create_error| {
                format!(
                    "Failed to create the native VMM data directory ({}): {create_error}",
                    path.display()
                )
            }),
        Err(error) => Err(format!(
            "Failed to read the native VMM data directory ({}): {error}",
            path.display()
        )),
    }
}

/// Returns the current Unix epoch in milliseconds for binding identity only.
/// 返回仅用于绑定身份的当前 Unix 毫秒时间。
fn current_unix_epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Returns current Unix milliseconds within SQLite's signed integer range.
/// 返回位于 SQLite 有符号整数范围内的当前 Unix 毫秒数。
fn current_unix_epoch_millis_i64() -> Result<i64, String> {
    i64::try_from(current_unix_epoch_millis()).map_err(|_| {
        String::from("The current Unix millisecond time exceeds the range supported by SQLite")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens an in-memory database with the first-install schema applied.
    /// 打开一个已应用首次安装结构的内存数据库。
    fn schema_connection() -> rusqlite::Connection {
        let connection = rusqlite::Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(&build_vmm_schema_script())
            .expect("apply VMM schema");
        connection
    }

    /// Verifies the first-install schema creates fallback project ID one and refuses to delete or
    /// re-identify it.
    /// 验证首次安装结构创建 ID 为一的兜底项目，并拒绝删除或改变其身份。
    #[test]
    fn schema_creates_and_protects_default_project() {
        let connection = schema_connection();
        let protected: i64 = connection
            .query_row(
                "SELECT protected FROM vmm_projects WHERE id = ?1",
                [DEFAULT_VMM_PROJECT_ID],
                |row| row.get(0),
            )
            .expect("default project exists");
        assert_eq!(protected, 1);
        assert!(
            connection
                .execute(
                    "DELETE FROM vmm_projects WHERE id = ?1",
                    [DEFAULT_VMM_PROJECT_ID]
                )
                .is_err()
        );
        assert!(
            connection
                .execute(
                    "UPDATE vmm_projects SET tag = 'renamed' WHERE id = ?1",
                    [DEFAULT_VMM_PROJECT_ID],
                )
                .is_err()
        );
        let remaining: i64 = connection
            .query_row("SELECT COUNT(*) FROM vmm_projects", [], |row| row.get(0))
            .expect("count projects");
        assert_eq!(remaining, 1);
    }

    /// Verifies re-running the schema keeps a stored schema version instead of rewriting it.
    /// 验证重新执行结构脚本会保留已存的结构版本而不改写。
    #[test]
    fn schema_rerun_keeps_the_stored_version() {
        let connection = schema_connection();
        connection
            .execute(
                "UPDATE vmm_metadata SET value = '999' WHERE key = 'schema_version'",
                [],
            )
            .expect("simulate a newer database");
        connection
            .execute_batch(&build_vmm_schema_script())
            .expect("re-apply VMM schema");
        let stored: String = connection
            .query_row(
                "SELECT value FROM vmm_metadata WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .expect("stored version");
        assert_eq!(stored, "999");
    }

    /// Verifies vectors are assigned to LanceDB while SQLite stores only vector-space metadata.
    /// 验证向量归属 LanceDB，而 SQLite 只保存向量空间元数据。
    #[test]
    fn schema_does_not_store_vector_payloads_in_sqlite() {
        let schema = build_vmm_schema_script();
        assert!(schema.contains("vmm_vector_spaces"));
        assert!(!schema.contains("vector_json"));
        assert!(!schema.contains("embedding_json"));
    }

    /// Verifies the native maintenance journal preserves recovery and idempotency inputs.
    /// 验证原生维护账本保留恢复与幂等所需输入。
    #[test]
    fn schema_creates_single_unfinished_native_maintenance_journal() {
        let schema = build_vmm_schema_script();
        assert!(schema.contains("CREATE TABLE IF NOT EXISTS vmm_core_mutations"));
        assert!(schema.contains("before_snapshot_json TEXT NOT NULL"));
        assert!(schema.contains("after_snapshot_json TEXT NOT NULL"));
        assert!(schema.contains("result_json TEXT NOT NULL"));
        assert!(schema.contains("state = 'completed' AND length(before_snapshot_json) = 0"));
        assert!(schema.contains("idx_vmm_core_mutations_single_unfinished"));
        assert!(schema.contains("WHERE state != 'completed'"));
        assert!(COMPLETE_CORE_MUTATION_SQL.contains("before_snapshot_json = ''"));
        assert!(COMPLETE_CORE_MUTATION_SQL.contains("after_snapshot_json = ''"));
        assert!(!COMPLETE_CORE_MUTATION_SQL.contains("result_json = ''"));
    }

    /// Verifies post-action analysis jobs bind turns atomically and erase completed payloads.
    /// 验证 PostAction 分析作业原子绑定回合并擦除已完成载荷。
    #[test]
    fn schema_creates_durable_post_action_analysis_queue() {
        let schema = build_vmm_schema_script();
        assert!(schema.contains("CREATE TABLE IF NOT EXISTS vmm_pending_analysis_jobs"));
        assert!(schema.contains("intake_mutation_operation_id TEXT NOT NULL UNIQUE"));
        assert!(
            schema
                .contains("state TEXT NOT NULL CHECK(state IN ('intaking', 'ready', 'completed', 'analysis_bypassed', 'corrupted'))")
        );
        assert!(schema.contains("state IN ('analysis_bypassed', 'corrupted')"));
        assert!(schema.contains("idx_vmm_pending_analysis_due"));
    }

    /// Verifies failed terminal jobs require a turn, erased payload, and retained diagnostic.
    /// 验证失败终态作业必须包含回合、已擦除载荷与保留诊断。
    #[test]
    fn pending_analysis_terminal_rows_enforce_failure_shape() {
        let terminal_row = NativeVmmPendingAnalysisJobRow {
            operation_id: String::from("operation"),
            request_fingerprint: String::from("sha256:test"),
            payload_json: String::new(),
            intake_mutation_operation_id: String::from("intake"),
            turn_id: Some(String::from("vmm-turn-1")),
            state: String::from(VMM_PENDING_ANALYSIS_BYPASSED),
            attempt_count: 5,
            next_attempt_at_unix_ms: 0,
            last_error: Some(String::from("analysis failed five times")),
        };
        let job = terminal_row.clone().into_job().expect("valid terminal job");
        assert_eq!(job.state, VMM_PENDING_ANALYSIS_BYPASSED);

        let mut missing_diagnostic = terminal_row.clone();
        missing_diagnostic.last_error = None;
        assert!(missing_diagnostic.into_job().is_err());

        let mut retained_payload = terminal_row;
        retained_payload.state = String::from(VMM_PENDING_ANALYSIS_CORRUPTED);
        retained_payload.payload_json = String::from("{}");
        assert!(retained_payload.into_job().is_err());
    }

    /// Verifies owner and recall links are published by one ordered SQLite transaction.
    /// 验证归属与召回链接通过一个有序 SQLite 事务共同发布。
    #[test]
    fn project_access_assignment_is_one_transaction() {
        let script = build_project_access_assignment_script("project'a", 2, &[3, 4], 99)
            .expect("project access assignment should build");
        assert!(script.starts_with("BEGIN IMMEDIATE;"));
        assert!(script.ends_with("COMMIT;"));
        assert!(script.contains("VALUES ('project''a', 2, 99, 99)"));
        assert!(script.contains("VALUES ('project''a', 3, 0, 99)"));
        assert!(script.contains("VALUES ('project''a', 4, 1, 99)"));
        assert!(
            script
                .find("vmm_project_bindings")
                .expect("owner statement")
                < script
                    .find("DELETE FROM vmm_project_query_links")
                    .expect("link reset statement")
        );
    }

    /// Verifies complete access assignment rejects duplicate and owner-linked recall targets.
    /// 验证完整访问配置拒绝重复及包含所有者的召回目标。
    #[test]
    fn project_access_assignment_rejects_invalid_link_sets() {
        assert_eq!(
            validate_project_access_ids(2, &[3, 3]).expect_err("duplicates must fail"),
            "Native VMM linked-query projects must not be duplicated"
        );
        assert_eq!(
            validate_project_access_ids(2, &[2]).expect_err("owner link must fail"),
            "Native VMM linked-query projects must not include the owner project"
        );
    }
}
