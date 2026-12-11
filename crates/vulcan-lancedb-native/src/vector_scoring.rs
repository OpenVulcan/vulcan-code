//! Folds a nearest-neighbour batch into exact cosine scores without encoding its vectors.
//! 将最近邻检索批次归并为精确余弦分数，无需编码其中的完整向量。

use arrow_array::{Array, FixedSizeListArray, Float32Array, RecordBatch, StringArray};

use crate::error::{EngineResult, LanceDbEngineError};
use crate::types::LanceDbCosineCandidate;

/// Appends IDs and exact cosine scores from `batch` to `candidates` in the stream's row order.
/// 按读取流的行顺序，从 `batch` 追加标识和精确余弦分数至 `candidates`。
/// `vector_column` names the stored vectors and `query` carries the original coordinates.
/// `vector_column` 指定存储向量列，`query` 携带原始坐标。
/// Returns an error for an invalid projection or vector value.
/// 投影或向量值无效时返回错误。
pub(super) fn append_scores(
    candidates: &mut Vec<LanceDbCosineCandidate>,
    batch: &RecordBatch,
    vector_column: &str,
    query: &[f32],
) -> EngineResult<()> {
    let ids = batch
        .column_by_name("id")
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .ok_or_else(|| {
            LanceDbEngineError::internal("cosine candidate IDs must be UTF-8 strings")
        })?;
    let vectors = batch
        .column_by_name(vector_column)
        .and_then(|column| column.as_any().downcast_ref::<FixedSizeListArray>())
        .ok_or_else(|| {
            LanceDbEngineError::internal("cosine candidate vectors must have fixed dimension")
        })?;
    for row in 0..batch.num_rows() {
        if ids.is_null(row) || ids.value(row).trim().is_empty() || vectors.is_null(row) {
            return Err(LanceDbEngineError::internal(
                "cosine candidate has a missing ID or vector",
            ));
        }
        let values = vectors.value(row);
        let coordinates = values
            .as_any()
            .downcast_ref::<Float32Array>()
            .filter(|array| array.null_count() == 0)
            .ok_or_else(|| {
                LanceDbEngineError::internal(
                    "cosine candidate coordinates must be non-null float32 values",
                )
            })?;
        candidates.push(LanceDbCosineCandidate {
            id: ids.value(row).to_owned(),
            cosine_bits: exact_cosine(query, coordinates.values().as_ref())?.to_bits(),
        });
    }
    Ok(())
}

/// Scores equal-sized finite `query` and `candidate` coordinates using the VMM binary64 formula.
/// 使用 VMM binary64 公式对同维、有限的查询和候选坐标评分。
/// Returns a cosine in [-1, 1] or rejects incompatible, non-finite or zero vectors.
/// 返回 [-1, 1] 区间内的余弦值，或拒绝维度不符、非有限或零向量。
fn exact_cosine(query: &[f32], candidate: &[f32]) -> EngineResult<f64> {
    if query.len() != candidate.len() || query.is_empty() {
        return Err(LanceDbEngineError::internal(
            "cosine vectors have incompatible dimensions",
        ));
    }
    // The original vector and fused binary64 operations preserve the former VMM ranking and ties.
    // 原始向量及 binary64 融合运算保留原有 VMM 评分、排序与并列关系。
    let (dot, left_norm, right_norm) = query
        .iter()
        .zip(candidate)
        .try_fold(
            (0.0_f64, 0.0_f64, 0.0_f64),
            |(dot, left_norm, right_norm), (left, right)| {
                if !left.is_finite() || !right.is_finite() {
                    return None;
                }
                let left = f64::from(*left);
                let right = f64::from(*right);
                Some((
                    left.mul_add(right, dot),
                    left.mul_add(left, left_norm),
                    right.mul_add(right, right_norm),
                ))
            },
        )
        .ok_or_else(|| LanceDbEngineError::internal("cosine vector contains non-finite data"))?;
    if left_norm == 0.0 || right_norm == 0.0 {
        return Err(LanceDbEngineError::internal(
            "cosine vector has zero magnitude",
        ));
    }
    Ok((dot / (left_norm.sqrt() * right_norm.sqrt())).clamp(-1.0, 1.0))
}
