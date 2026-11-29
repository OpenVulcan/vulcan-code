//! Strict JSONL segment serialization and parsing.
//! 严格 JSONL 分片序列化与解析。
//!
//! Every segment is one event per line in `seq` order. The reader reports the
//! exact file, segment, and line for any corruption and never truncates,
//! reorders, or backfills.
//! 每个分片是每行一个事件的 JSONL，按 `seq` 排列。读取器对任何损坏都报告
//! 精确文件、分片与行号，绝不截断、重排或补写。

use std::path::Path;

use vulcan_session_core::v1::event::ConversationEvent;
use vulcan_session_core::v1::ids::Seq;

use super::errors::SessionV1Error;

/// Serializes one ordered event slice into one JSONL byte buffer.
/// 把一个有序事件切片序列化为一个 JSONL 字节缓冲。
///
/// Events with non-contiguous seq cause an explicit error; oversized events
/// are never truncated or externalized.
/// 不连续 seq 的事件引发显式错误；超大事件绝不截断或外置。
pub fn serialize_segment(events: &[ConversationEvent]) -> Result<Vec<u8>, SessionV1Error> {
    let mut buffer = Vec::new();
    stream_segment(events, &mut buffer)?;
    Ok(buffer)
}

/// Writes the canonical JSONL events to a caller-owned sink, returning discontinuity and I/O errors.
/// 将规范 JSONL 事件写入调用方的输出流，返回序列不连续或写入错误。
pub(super) fn stream_segment(
    events: &[ConversationEvent],
    mut output: impl std::io::Write,
) -> Result<(), SessionV1Error> {
    // Seed the zip range from the first authoritative seq so the loop checks exact contiguity.
    // 从首个权威 seq 初始化 zip 范围，使循环校验精确连续性。
    let expected_start = events.first().map(|event| event.seq().value()).unwrap_or(0);
    for (expected, event) in (expected_start..).zip(events.iter()) {
        if event.seq().value() != expected {
            return Err(SessionV1Error::discontinuity(
                "",
                "segment serialization",
                expected,
                event.seq().value(),
            ));
        }
        serde_json::to_writer(&mut output, event).map_err(|error| {
            SessionV1Error::atomic_write(
                "",
                "serialize",
                format!("serialize event seq {}: {error}", event.seq().value()),
            )
        })?;
        output
            .write_all(b"\n")
            .map_err(|error| SessionV1Error::atomic_write("", "serialize", error.to_string()))?;
    }
    Ok(())
}

/// Counts canonical bytes without retaining the serialized segment in memory.
/// 统计规范字节数，无需在内存中保留序列化后的整个分片。
pub(super) fn segment_len(events: &[ConversationEvent]) -> Result<usize, SessionV1Error> {
    /// Holds the number of bytes accepted by the serialization sink.
    /// 保存序列化输出流已接受的字节数。
    #[derive(Default)]
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("segment length overflow"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter::default();
    stream_segment(events, &mut counter)?;
    Ok(counter.0)
}

/// Parses one segment file strictly, checking internal seq contiguity.
/// 严格解析一个分片文件，检查内部 seq 连续性。
///
/// `expected_start_seq` is the seq the first line must carry; pass `None` when
/// the caller validates the boundary itself.
/// `expected_start_seq` 是第一行必须携带的 seq；由调用方自校验边界时传入
/// `None`。
pub fn parse_segment(
    path: &Path,
    segment_number: u64,
    expected_start_seq: Option<Seq>,
) -> Result<Vec<ConversationEvent>, SessionV1Error> {
    // Old segments may contain many inline images. Keep only one source line alongside the decoded events.
    // 旧分片可能包含大量内嵌图片，除已解析事件外只保留当前行的原始字节。
    use std::io::BufRead;
    let file = std::fs::File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => SessionV1Error::segment_missing(path, segment_number),
        _ => SessionV1Error::io(path.to_path_buf(), format!("open segment: {error}")),
    })?;
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::new();
    let mut events = Vec::new();
    let mut next_seq = expected_start_seq.map(|seq| seq.value()).unwrap_or(1u64);
    let mut byte_offset = 0u64;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                return Err(SessionV1Error::segment_corrupt(
                    path,
                    segment_number,
                    events.len() as u64 + 1,
                    Some(byte_offset),
                    format!("segment is not valid UTF-8: {error}"),
                ));
            }
            Err(error) => {
                return Err(SessionV1Error::io(
                    path.to_path_buf(),
                    format!("read segment: {error}"),
                ));
            }
        }
        let line_number = events.len() as u64 + 1;
        let line_text = line.trim_end_matches(['\n', '\r']);
        let line_start = byte_offset;
        byte_offset += line.len() as u64;
        if line_text.trim().is_empty() {
            continue;
        }
        let event: ConversationEvent = serde_json::from_str(line_text).map_err(|error| {
            SessionV1Error::segment_corrupt(
                path,
                segment_number,
                line_number,
                Some(line_start),
                format!("invalid event line: {error}"),
            )
        })?;
        if event.seq().value() != next_seq {
            return Err(SessionV1Error::discontinuity(
                path,
                format!("segment s{segment_number:07}"),
                next_seq,
                event.seq().value(),
            ));
        }
        next_seq += 1;
        events.push(event);
    }
    Ok(events)
}

/// Returns the byte length of one segment file.
/// 返回一个分片文件的字节长度。
pub fn segment_byte_len(path: &Path, segment_number: u64) -> Result<u64, SessionV1Error> {
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => SessionV1Error::segment_missing(path, segment_number),
            _ => SessionV1Error::io(path.to_path_buf(), format!("stat segment: {error}")),
        })
}
