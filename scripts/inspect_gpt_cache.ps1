#requires -Version 5.1
<#
.SYNOPSIS
    Summarizes GPT prompt-cache behavior from local Vulcan Code records.
    根据本机 Vulcan Code 记录汇总 GPT 提示缓存表现。
.PARAMETER DataRoot
    Directory containing sessions and statistics. Defaults to the current user's Vulcan Code data.
    包含 sessions 和 statistics 的目录，默认使用当前用户的 Vulcan Code 数据目录。
.PARAMETER ReportPath
    New Markdown report path. Defaults to a timestamped file on the desktop.
    新建的 Markdown 报告路径，默认在桌面生成带时间戳的文件。
.PARAMETER LowCachePercent
    Cache hit rate below which a request or turn is counted as low.
    请求或回合的缓存命中率低于此值时记为低命中。
.PARAMETER LongTurnCalls
    Minimum number of completed GPT requests with known usage in a long turn.
    长回合所需的最少 GPT 成功请求数，只计入用量已知的请求。
#>
[CmdletBinding()]
param(
    [string]$DataRoot = (Join-Path $env:USERPROFILE '.vulcan\code'),
    [string]$ReportPath,
    [ValidateRange(1, 99)][int]$LowCachePercent = 40,
    [ValidateRange(2, 1000)][int]$LongTurnCalls = 15
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -ne 'Desktop') {
    throw 'Run this script with Windows PowerShell (powershell.exe).'
}
if (-not $ReportPath) {
    # Keep each report as a new file so repeated runs preserve earlier evidence.
    # 每次写入新文件，以便多次运行时保留先前的证据。
    $reportName = 'VulcanCode-GPT-Cache-{0:yyyyMMdd-HHmmss-fff}.md' -f (Get-Date)
    $ReportPath = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) $reportName
}

if (-not ('VulcanCode.CacheInspection' -as [type])) {
    Add-Type -ReferencedAssemblies 'System.dll','System.Core.dll','System.Web.Extensions.dll' -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Web.Script.Serialization;
using JsonObject = System.Collections.Generic.IDictionary<string, object>;

namespace VulcanCode
{
    // Reads the committed V1 journal, local usage ledger, and recent Responses captures into a private summary.
    // 读取已提交的 V1 日志、本机用量库和近期 Responses 追踪，生成不含正文的摘要。
    public sealed class CacheInspection
    {
        // Bound single-file reads and JSON depth so a large capture cannot dominate the scan.
        // 限制单文件读取量和 JSON 深度，避免超大追踪拖累整个扫描。
        private const int MaxFileBytes = 32 * 1024 * 1024;
        private const int MaxExamples = 24;
        private static readonly CultureInfo Invariant = CultureInfo.InvariantCulture;
        private static readonly Regex SafeId = new Regex(@"\A[a-zA-Z0-9._:-]{1,128}\z");
        private static readonly Regex SegmentName = new Regex(@"\As[0-9]{7,}-[ab]\.jsonl\z");
        private static readonly Regex SlotName = new Regex(@"\Aslot-[0-9]{2}\z");
        private static readonly Regex EventName = new Regex(@"""kind""\s*:\s*""(?:api_started|api_stats|tool_call)""");
        private readonly JavaScriptSerializer json = new JavaScriptSerializer { MaxJsonLength = MaxFileBytes, RecursionLimit = 128 };

        // Store only metadata and hashes after parsing one record at a time.
        // 每次解析一条记录，之后只保留元数据和哈希。
        private sealed class Call
        {
            // Stable journal identity and timing.
            // 稳定日志标识和时间。
            public long Id, Turn, Start, End, Dispatch = -1, Terminal = -1, RetainedFrom = -1;
            // Reported usage dimensions, with -1 reserved for a missing value.
            // 实际上报的用量维度，-1 表示缺失。
            public long Input = -1, Cached = -1;
            // Route identity, purpose, and safe request facts.
            // 路线标识、用途以及可安全保存的请求事实。
            public string Provider, Model, Profile, Connection, Entry, Purpose, Status, SystemHash, ToolHash, RouteHash;
            public bool Gpt, Step5;
            public Wire Wire;
            public bool Known { get { return Status == "completed" && Input > 0 && Cached >= 0 && Cached <= Input; } }
            public string Route { get { return RouteLabel(Model, Provider, Entry); } }
        }

        // One completed native inline-image read, with its path hashed only for local equality checks.
        // 一次成功的原生内嵌图读取，其路径哈希只用于脚本内部比较。
        private sealed class ImageRead
        {
            public long Seq;
            public string PathHash;
        }

        // One committed HTTP capture reduced to prefix-relevant fingerprints and item kinds.
        // 一份已提交的 HTTP 追踪，仅保留与前缀相关的指纹和项类型。
        private sealed class Wire
        {
            public long Sequence;
            public string Tools, Settings, Instructions;
            public bool DeveloperFirst;
            public string[] Items, Kinds;
            public string[] Images;
        }

        // Counts actual Responses request shapes by model and service entry.
        // 按模型和服务入口记录实际 Responses 请求结构的计数。
        private sealed class TraceCount
        {
            public int Success, SuccessDeveloper, SuccessInstructions, Failure, FailureDeveloper, FailureInstructions;
        }

        // One weighted summary of successful calls. Unknown fields stay outside the denominator.
        // 成功调用的加权汇总，未知字段不进入分母。
        private sealed class Usage
        {
            public int Completed, Known, Zero;
            public long Input, Cached, Largest;
            public double Percent { get { return Input > 0 ? 100.0 * Cached / Input : -1; } }
            public string Cells { get { return String.Format(Invariant, "{0}/{1} | {2:N0} | {3:N0} | {4} | {5} | {6:N0}", Known, Completed, Input, Cached, Rate(Cached, Input), Zero, Largest); } }

            // Accumulates one successful request and preserves separately known token coverage.
            // 累加一次成功请求，并单独保留已知用量的覆盖率。
            public void Add(long input, long cached)
            {
                Completed++;
                if (input <= 0 || cached < 0 || cached > input) return;
                Known++;
                if (cached == 0) Zero++;
                Input += input;
                Cached += cached;
                Largest = Math.Max(Largest, input);
            }
        }

        // Records one adjacent same-turn comparison, whether or not a wire pair survived.
        // 记录一次同回合相邻请求的比较，并保留追踪是否齐全。
        private sealed class Pair
        {
            public string Session, Shape, FirstDifference;
            public Call Before, After;
            public bool Low, HasWire, Trimmed, Compaction, ReRead, NewImage, LogicalSystemChanged, LogicalToolsChanged, LogicalRouteChanged, InstructionsChanged;
            public int MissingImages;
        }

        // Global report counters and safe rows are retained after each session is released.
        // 每个会话处理完就释放其记录，只保留全局计数和脱敏报告行。
        private readonly Dictionary<string, Usage> ledgerTotals = new Dictionary<string, Usage>();
        private readonly Dictionary<string, TraceCount> traceTotals = new Dictionary<string, TraceCount>();
        private readonly Dictionary<string, string> ledgerRoutes = new Dictionary<string, string>();
        private readonly HashSet<string> ambiguousLedgerKeys = new HashSet<string>();
        private readonly List<string> sessionRows = new List<string>();
        private readonly List<string> turnRows = new List<string>();
        private readonly List<Pair> pairs = new List<Pair>();
        private readonly Dictionary<string, int> issues = new Dictionary<string, int>();
        private int sessions, gptSessions, gptCalls, routeKnown;
        private int compactions, imagesRead, sessionsWithErrorRingOnly;

        // SQLite's Windows system library opens the database with SQLITE_OPEN_READONLY.
        // 通过 Windows 系统 SQLite 库使用 SQLITE_OPEN_READONLY 打开数据库。
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
        private static extern int sqlite3_open_v2(byte[] filename, out IntPtr db, int flags, IntPtr vfs);
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
        private static extern int sqlite3_close(IntPtr db);
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
        private static extern int sqlite3_busy_timeout(IntPtr db, int milliseconds);
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int RowCallback(IntPtr state, int count, IntPtr values, IntPtr names);
        [DllImport("winsqlite3.dll", CallingConvention = CallingConvention.Cdecl)]
        private static extern int sqlite3_exec(IntPtr db, string sql, RowCallback callback, IntPtr state, IntPtr error);

        // Resolves the data root and returns one Markdown document with local aggregates.
        // 解析数据根目录并返回一份包含本机汇总的 Markdown 文档。
        public static string Run(string dataRoot, int lowPercent, int longTurnCalls)
        {
            // Only the documented sessions and statistics directories are accessed.
            // 只访问数据目录下已定义的 sessions 和 statistics。
            string root = Path.GetFullPath(dataRoot);
            string sessionRoot = Path.Combine(root, "sessions");
            if (!Directory.Exists(sessionRoot)) throw new IOException("Vulcan Code sessions directory does not exist. Check -DataRoot.");
            var scan = new CacheInspection();
            scan.ReadLedger(Path.Combine(root, "statistics", "provider-usage.sqlite3"));
            foreach (string project in Directories(sessionRoot))
                foreach (string directory in Directories(project))
                    scan.ScanSession(directory, lowPercent, longTurnCalls);
            return scan.Report(lowPercent, longTurnCalls);
        }

        // Enumerates ordinary child directories to stay inside the selected data root.
        // 枚举普通子目录，将扫描范围固定在所选数据根内。
        private static IEnumerable<string> Directories(string path)
        {
            return Directory.EnumerateDirectories(path)
                .Where(child => (File.GetAttributes(child) & FileAttributes.ReparsePoint) == 0);
        }

        // Combines matching columns from the two timing records into a private lookup key.
        // 用两份时间记录的共同字段组成仅在内存中使用的关联键。
        private static string LedgerKey(string provider, string model, string connection, long dispatch, long terminal, long input, long cached)
        {
            return String.Format(Invariant, "{0}\t{1}\t{2}\t{3}\t{4}\t{5}\t{6}", provider, model, connection, dispatch, terminal, input, cached);
        }

        // Reads successful GPT and Step-5 conversation usage and indexes only unambiguous route matches.
        // 读取 GPT 与 Step-5 的成功对话用量，只用唯一匹配项索引服务入口。
        private void ReadLedger(string path)
        {
            if (!File.Exists(path)) { Issue("用量库缺失"); return; }
            const string sql = @"SELECT provider_id, service_entry_id, requested_model, mapped_model,
                connection_id, dispatched_at_ms, terminal_at_ms, input_tokens, cache_read_tokens
                FROM provider_usage_attempts_v3
                WHERE status = 'succeeded' AND operation IN ('conversation','conversation_respond')
                  AND (requested_model LIKE 'gpt-%' OR mapped_model LIKE 'gpt-%' OR requested_model = 'step-5');";
            IntPtr db = IntPtr.Zero;
            try
            {
                if (sqlite3_open_v2(Encoding.UTF8.GetBytes(path + "\0"), out db, 1, IntPtr.Zero) != 0)
                { Issue("用量库无法以只读方式打开"); return; }
                sqlite3_busy_timeout(db, 3000);
                RowCallback row = delegate(IntPtr state, int count, IntPtr values, IntPtr names)
                {
                    // Identifiers used by the journal lookup are protocol IDs. Numeric columns may be NULL.
                    // 日志关联使用协议标识符，数值列可以为 NULL。
                    var columns = new string[count];
                    for (int index = 0; index < count; index++)
                        columns[index] = Marshal.PtrToStringAnsi(Marshal.ReadIntPtr(values, index * IntPtr.Size));
                    long input = Integer(columns[7]), cached = Integer(columns[8]);
                    string model = IsGpt(columns[2]) || columns[2] == "step-5" ? columns[2] : columns[3];
                    string route = RouteLabel(model, columns[0], columns[1]);
                    if (!ledgerTotals.ContainsKey(route)) ledgerTotals.Add(route, new Usage());
                    ledgerTotals[route].Add(input, cached);
                    if (Integer(columns[5]) > 0 && Integer(columns[6]) > 0)
                    {
                        string key = LedgerKey(columns[0], columns[2], columns[4], Integer(columns[5]), Integer(columns[6]), input, cached);
                        if (ledgerRoutes.ContainsKey(key)) ambiguousLedgerKeys.Add(key);
                        else ledgerRoutes.Add(key, columns[1]);
                    }
                    return 0;
                };
                if (sqlite3_exec(db, sql, row, IntPtr.Zero, IntPtr.Zero) != 0)
                {
                    ledgerRoutes.Clear();
                    ledgerTotals.Clear();
                    Issue("用量库查询失败或使用其他结构");
                }
                GC.KeepAlive(row);
            }
            catch (DllNotFoundException) { Issue("Windows SQLite 不可用"); }
            catch (EntryPointNotFoundException) { Issue("Windows SQLite 入口不可用"); }
            finally { if (db != IntPtr.Zero) sqlite3_close(db); }
        }

        // Reads only the banks committed by metadata.split_list, then joins compact facts by API call ID.
        // 只读取 metadata.split_list 已提交的日志文件，然后用 API 调用标识关联摘要事实。
        private void ScanSession(string path, int lowPercent, int longTurnCalls)
        {
            string metadataPath = Path.Combine(path, "metadata.json");
            if (!File.Exists(metadataPath)) return;
            sessions++;
            var calls = new Dictionary<long, Call>();
            var reads = new List<ImageRead>();
            string sessionId;
            try
            {
                JsonObject metadata = ReadJson(metadataPath);
                sessionId = Str(metadata, "session_id");
                long generation = Int(metadata, "segment_generation");
                object[] split = Get(metadata, "split_list") as object[];
                Guid parsedId;
                if (Str(metadata, "contract") != "vulcan.session.v1" || !Guid.TryParse(sessionId, out parsedId) || generation < 1 || split == null)
                { Issue("会话格式缺失或不支持"); return; }
                string segments = Path.Combine(path, "segments", "g" + generation.ToString("D7", Invariant));
                foreach (object part in split)
                {
                    JsonObject entry = part as JsonObject;
                    string name = Str(entry, "file_name");
                    if (name == null || !SegmentName.IsMatch(name)) { Issue("日志目录项无效"); continue; }
                    ReadSegment(Path.Combine(segments, name), Int(entry, "byte_len"), calls, reads);
                }
            }
            catch (Exception error)
            {
                if (!ReadError(error)) throw;
                Issue("会话元数据不可读");
                return;
            }

            var ordered = calls.Values.Where(call => call.Start > 0 || call.End > 0)
                .OrderBy(call => call.Start > 0 ? call.Start : call.End).ToArray();
            if (!ordered.Any(call => call.Gpt && call.Purpose != "compaction")) return;
            gptSessions++;
            string session = "GPT-" + Hash(sessionId).Substring(0, 12);
            string trace = Path.Combine(path, "temp", "provider-api-trace");
            if (ReadTraces(trace, sessionId, calls, false) == 0 && Directory.Exists(Path.Combine(trace, "errors")))
            {
                sessionsWithErrorRingOnly++;
                ReadTraces(Path.Combine(trace, "errors"), sessionId, calls, true);
            }
            AccumulateSession(session, ordered, reads, lowPercent, longTurnCalls);
        }

        // Reads a committed log bank a line at a time. Parse errors reduce coverage instead of guessing a record.
        // 逐行读取已提交日志。遇到解析错误时降低覆盖率，不猜测记录内容。
        private void ReadSegment(string path, long expectedLength, Dictionary<long, Call> calls, List<ImageRead> reads)
        {
            try
            {
                using (FileStream file = Open(path))
                {
                    if (file.Length > MaxFileBytes) { Issue("日志超出单文件读取上限"); return; }
                    if (file.Length != expectedLength) { Issue("日志长度与已提交目录不符，可重跑"); return; }
                    using (var reader = new StreamReader(file, Encoding.UTF8, true))
                    {
                        string line;
                        while ((line = reader.ReadLine()) != null)
                        {
                            if (!EventName.IsMatch(line)) continue;
                            try { ReadEvent(Parse(line), calls, reads); }
                            catch (Exception error)
                            {
                                if (!ReadError(error)) throw;
                                Issue("日志事件不可解析");
                            }
                        }
                    }
                }
            }
            catch (Exception error)
            {
                if (!ReadError(error)) throw;
                Issue("日志文件不可读取");
            }
        }

        // Projects one V1 event into request metadata, known usage, or an exact native-image receipt.
        // 把单条 V1 事件投影成请求元数据、已知用量或有明确结构的原生图片回执。
        private void ReadEvent(JsonObject row, Dictionary<long, Call> calls, List<ImageRead> reads)
        {
            JsonObject evt = Obj(row, "event");
            string kind = Str(evt, "kind");
            long seq = Int(row, "seq"), id = Int(evt, "api_call_id");
            if (seq < 1 || id < 1) return;
            if (kind == "tool_call")
            {
                string output = Str(Obj(evt, "output"), "model_output");
                if (Str(evt, "status") != "completed" || Str(evt, "tool_name") != "read_media" ||
                    !(Get(Obj(evt, "output"), "is_error") is bool) || (bool)Get(Obj(evt, "output"), "is_error") ||
                    String.IsNullOrEmpty(output) || !output.StartsWith("{", StringComparison.Ordinal)) return;
                JsonObject receipt = Parse(output);
                JsonObject resource = Obj(receipt, "resource");
                string path = Str(resource, "resource_path");
                if (Int(receipt, "$vulcan_native_media_input") == 1 && Str(resource, "kind") == "image" &&
                    Str(resource, "source_kind") == "inline_data" && !String.IsNullOrEmpty(path))
                    reads.Add(new ImageRead { Seq = seq, PathHash = Hash(path) });
                return;
            }
            if (kind != "api_started" && kind != "api_stats") return;
            Call call;
            if (!calls.TryGetValue(id, out call)) calls.Add(id, call = new Call { Id = id });
            call.Turn = Int(row, "turn_id");
            call.Purpose = Str(evt, "purpose");
            if (kind == "api_started")
            {
                call.Start = seq;
                JsonObject request = Obj(evt, "request"), evidence = Obj(evt, "request_budget_evidence");
                call.Provider = Str(request, "provider");
                call.Model = Str(request, "model");
                call.Profile = Str(request, "profile");
                call.Connection = Str(request, "connection_id");
                call.RetainedFrom = Int(Obj(evt, "projection"), "retained_from_seq");
                call.SystemHash = Str(evidence, "system_prompt_fingerprint");
                call.ToolHash = Str(evidence, "toolset_fingerprint");
                call.RouteHash = Str(evidence, "model_route_fingerprint");
            }
            else
            {
                call.End = seq;
                call.Provider = Str(evt, "provider");
                call.Model = Str(evt, "model");
                call.Profile = Str(evt, "profile");
                call.Connection = Str(evt, "connection_id");
                call.Status = Str(evt, "status");
                JsonObject timing = Obj(evt, "timing"), usage = Obj(evt, "usage");
                call.Dispatch = Int(timing, "dispatched_at_ms");
                call.Terminal = Int(timing, "completed_at_ms");
                call.Input = Int(usage, "input_tokens");
                call.Cached = Int(usage, "cache_read_tokens");
                if (call.Dispatch > 0 && call.Terminal > 0)
                {
                    string key = LedgerKey(call.Provider, call.Model, call.Connection, call.Dispatch, call.Terminal, call.Input, call.Cached);
                    string entry;
                    if (!ambiguousLedgerKeys.Contains(key) && ledgerRoutes.TryGetValue(key, out entry)) call.Entry = entry;
                }
            }
            call.Gpt = IsGpt(call.Model);
            call.Step5 = call.Provider == "stepfun" && call.Model == "step-5";
        }

        // Reads committed trace banks and returns their slot count. The independent error ring contributes only request-shape totals.
        // 读取已提交追踪文件组并返回槽位数。独立错误追踪只用于核对请求结构总数。
        private int ReadTraces(string path, string sessionId, Dictionary<long, Call> calls, bool errorRing)
        {
            if (!Directory.Exists(path)) return 0;
            string[] slots = Directories(path).Where(dir => SlotName.IsMatch(Path.GetFileName(dir))).ToArray();
            foreach (string slot in slots)
            {
                try
                {
                    JsonObject pointer = ReadJson(Path.Combine(slot, "identity.json"));
                    Call call;
                    long id = Int(pointer, "api_call_id"), attempt = Int(pointer, "attempt_index");
                    long sequence = Int(pointer, "trace_sequence"), bank = Int(pointer, "payload_bank");
                    if (!calls.TryGetValue(id, out call) || !call.Gpt || call.Purpose == "compaction" ||
                        (!errorRing && call.Status != "completed")) continue;
                    if (Int(pointer, "schema_version") != 1 || attempt < 0 || sequence < 1 || (bank != 0 && bank != 1))
                    { Issue("追踪标识格式不支持"); continue; }
                    string directory = Path.Combine(slot, "payload-" + bank.ToString(Invariant));
                    JsonObject payload = ReadJson(Path.Combine(directory, "identity.json"));
                    if (!SameTrace(pointer, payload) || Str(pointer, "input_sha256") != Str(payload, "input_sha256") ||
                        Str(pointer, "output_sha256") != Str(payload, "output_sha256"))
                    { Issue("追踪切换中或文件组不完整，可重跑"); continue; }
                    if (!errorRing && !CompletedTrace(directory, pointer)) continue;
                    JsonObject capture = ReadJson(Path.Combine(directory, "input.jsonl"), Str(pointer, "input_sha256"));
                    JsonObject request = Obj(capture, "request"), route = Obj(capture, "route");
                    if (!SameTrace(pointer, capture) || Str(capture, "session_id") != sessionId || Str(capture, "model_id") != call.Model ||
                        Str(Obj(route, "provider"), "id") != call.Provider || Str(Obj(route, "connection"), "id") != call.Connection ||
                        Str(Obj(route, "protocol_route"), "protocol_profile_id") != call.Profile ||
                        Str(request, "capture_point") != "transport_dispatch")
                    { Issue("追踪与会话调用身份不匹配"); continue; }
                    string entry = Str(Obj(route, "service_entry"), "id");
                    if (String.IsNullOrEmpty(entry) || (call.Entry != null && call.Entry != entry))
                    { Issue("追踪与用量库服务入口不一致"); continue; }
                    Wire facts = WireFacts(Obj(request, "body"), sequence);
                    if (facts == null) continue;
                    if (errorRing)
                    {
                        TraceCount total = TraceTotal(RouteLabel(call.Model, call.Provider, entry));
                        total.Failure++;
                        if (facts.DeveloperFirst) total.FailureDeveloper++;
                        if (facts.Instructions != null) total.FailureInstructions++;
                    }
                    else
                    {
                        call.Entry = entry;
                        if (call.Wire == null || call.Wire.Sequence < sequence) call.Wire = facts;
                    }
                }
                catch (Exception error)
                {
                    if (!ReadError(error)) throw;
                    Issue("追踪不可读取、超限或正在写入");
                }
            }
            return slots.Length;
        }

        // Verifies the physical capture finished cleanly before using it for a successful-request comparison.
        // 验证物理追踪正常完成，之后才把它用于成功请求比较。
        private bool CompletedTrace(string directory, JsonObject pointer)
        {
            JsonObject response = ReadJson(Path.Combine(directory, "output.jsonl"), Str(pointer, "output_sha256"));
            JsonObject outcome = Obj(response, "outcome");
            return SameTrace(pointer, response) && Str(outcome, "classification") == "response_completed" &&
                Object.Equals(Get(outcome, "complete"), true);
        }

        // Reduces a Responses body to sorted-key JSON hashes, retaining array order and actual input-item boundaries.
        // 把 Responses 正文缩减为按键排序的 JSON 哈希，保留数组顺序及实际输入项边界。
        private Wire WireFacts(JsonObject body, long seq)
        {
            object[] input = Get(body, "input") as object[];
            if (input == null || input.Length == 0 || !(input[0] is JsonObject)) return null;
            // Compare all other top-level body fields without assuming which changes affect server rendering.
            // 比较其余全部顶层正文字段，不预先假定哪些变化会影响服务端渲染。
            var settings = new SortedDictionary<string, object>(StringComparer.Ordinal);
            foreach (var field in body)
                if (field.Key != "input" && field.Key != "tools" && field.Key != "instructions") settings.Add(field.Key, field.Value);
            var images = new List<string>();
            var kinds = new List<string>();
            var hashes = new List<string>();
            foreach (object item in input)
            {
                JsonObject message = item as JsonObject;
                kinds.Add(Label(Str(message, "type")) + "/" + Label(Str(message, "role")));
                hashes.Add(Digest(item));
                object[] parts = Get(message, "content") as object[];
                if (parts != null) foreach (object part in parts)
                    if (Str(part as JsonObject, "type") == "input_image") images.Add(Digest(part));
            }
            string instructions = Str(body, "instructions");
            return new Wire { Sequence = seq, Tools = Digest(Get(body, "tools")), Settings = Digest(settings),
                Instructions = String.IsNullOrEmpty(instructions) ? null : Hash(instructions),
                DeveloperFirst = Str(input[0] as JsonObject, "type") == "message" && Str(input[0] as JsonObject, "role") == "developer",
                Items = hashes.ToArray(),
                Kinds = kinds.ToArray(), Images = images.ToArray() };
        }

        // Produces weighted per-route and per-turn usage plus adjacent-request evidence in the same conversation.
        // 生成按入口和回合加权的用量，以及同一会话中相邻请求的证据。
        private void AccumulateSession(string session, Call[] ordered, List<ImageRead> reads, int lowPercent, int longTurnCalls)
        {
            imagesRead += reads.Count;
            compactions += ordered.Count(call => call.Purpose == "compaction" && call.Status == "completed");

            // Compare adjacent generation requests. A change of model or connection starts a new baseline.
            // 比较相邻的生成请求。模型或连接切换后重新建立基线。
            var sessionPairs = new List<Pair>();
            Call previous = null;
            bool compacted = false;
            foreach (Call current in ordered)
            {
                if (current.Purpose == "compaction") { compacted |= current.Status == "completed"; continue; }
                if (previous != null && current.Gpt && current.Known && previous.Known &&
                    previous.Turn > 0 && previous.Turn == current.Turn && previous.Start > 0 && current.Start > previous.Start &&
                    SameRoute(previous, current))
                    sessionPairs.Add(Compare(session, previous, current, reads, compacted, lowPercent));
                previous = current;
                compacted = false;
            }
            pairs.AddRange(sessionPairs);

            foreach (var group in ordered.Where(call => (call.Gpt || call.Step5) && call.Purpose != "compaction")
                                         .GroupBy(call => call.Route).OrderBy(group => group.Key))
            {
                Usage usage = Summarize(group);
                gptCalls += group.Count(call => call.Gpt && call.Status == "completed");
                routeKnown += group.Count(call => call.Gpt && call.Status == "completed" && call.Entry != null);
                foreach (Call call in group.Where(item => item.Wire != null))
                {
                    TraceCount total = TraceTotal(group.Key);
                    total.Success++;
                    if (call.Wire.DeveloperFirst) total.SuccessDeveloper++;
                    if (call.Wire.Instructions != null) total.SuccessInstructions++;
                }
                var completed = group.Where(call => call.Status == "completed");
                sessionRows.Add("| " + session + " | " + group.Key + " | " + usage.Cells + " | " +
                    Time(completed.Select(call => call.Terminal).DefaultIfEmpty(-1).Max()) + " |");
                foreach (var turn in group.Where(call => call.Turn > 0).GroupBy(call => call.Turn))
                {
                    Usage turnUsage = Summarize(turn);
                    if (turnUsage.Known < longTurnCalls) continue;
                    Pair[] low = sessionPairs.Where(pair => pair.Low && pair.After.Turn == turn.Key && pair.After.Route == group.Key).ToArray();
                    turnRows.Add("| " + session + " | " + turn.Key + " | " + group.Key + " | " + turnUsage.Cells +
                        " | " + Time(turn.Where(call => call.Status == "completed").Max(call => call.Terminal)) +
                        " | " + (turnUsage.Percent < lowPercent ? "低" : "—") + " | " + low.Length +
                        " | " + low.Count(pair => pair.HasWire) + " | " + low.Count(pair => pair.ReRead) +
                        " | " + low.Count(pair => pair.Compaction || pair.Trimmed) + " |");
                }
            }
            // The pairs retain outcomes and safe metadata. Per-item digests can now be released.
            // 比较结果只保留结论和安全元数据，此时可释放逐项摘要。
            foreach (Call call in ordered) call.Wire = null;
        }

        // Compares adjacent requests. Journal features show timing, while captured bodies show actual mutation.
        // 比较相邻请求。日志特征用于核对发生时点，追踪正文用于确认实际改写。
        private Pair Compare(string session, Call before, Call after, List<ImageRead> reads, bool compacted, int lowPercent)
        {
            // A reread is relevant only if an earlier read of that path was already in the retained window.
            // 仅当同一路径的旧读图已在保留窗口内时，才把本次重复读取计为相关。
            var earlier = new HashSet<string>(reads.Where(read => after.RetainedFrom > 0 &&
                read.Seq >= after.RetainedFrom && read.Seq >= before.RetainedFrom && read.Seq < before.Start).Select(read => read.PathHash));
            var added = reads.Where(read => read.Seq > before.Start && read.Seq < after.Start).ToArray();
            var pair = new Pair { Session = session, Before = before, After = after, Shape = "无相邻成功追踪",
                Low = 100.0 * after.Cached / after.Input < lowPercent, Compaction = compacted,
                Trimmed = before.RetainedFrom > 0 && after.RetainedFrom > before.RetainedFrom,
                NewImage = added.Length > 0, ReRead = added.Any(read => earlier.Contains(read.PathHash)),
                LogicalSystemChanged = Changed(before.SystemHash, after.SystemHash), LogicalToolsChanged = Changed(before.ToolHash, after.ToolHash),
                LogicalRouteChanged = Changed(before.RouteHash, after.RouteHash) };
            if (before.Wire == null || after.Wire == null) return pair;

            // Keep instructions separate so their presence is never mistaken for an edit to earlier input.
            // 单独记录 instructions，避免将该字段变化误判为改写了旧 input。
            Wire old = before.Wire, next = after.Wire;
            pair.HasWire = true;
            pair.InstructionsChanged = old.Instructions != next.Instructions;
            int common = 0;
            while (common < old.Items.Length && common < next.Items.Length && old.Items[common] == next.Items[common]) common++;
            if (common != old.Items.Length)
            {
                string replacement = common < next.Kinds.Length ? next.Kinds[common] : "已删除";
                pair.FirstDifference = "input[" + common + "] " + old.Kinds[common] + " → " + replacement;
            }
            var removed = old.Images.GroupBy(hash => hash).ToDictionary(group => group.Key, group => group.Count());
            foreach (string hash in next.Images) if (removed.ContainsKey(hash)) removed[hash]--;
            pair.MissingImages = removed.Values.Sum(count => Math.Max(0, count));
            if (old.Tools != next.Tools) pair.Shape = "工具定义变化";
            else if (old.Settings != next.Settings) pair.Shape = "请求参数变化";
            else if (common != old.Items.Length) pair.Shape = "旧输入改变";
            else if (pair.InstructionsChanged) pair.Shape = "仅顶层指令变化";
            else pair.Shape = "旧输入保留";
            return pair;
        }

        // Formats the report with coverage counts, weighted ratios, and limited examples of the largest losses.
        // 报告包含覆盖计数、加权比率，以及按损失量排序的少数请求样例。
        private string Report(int lowPercent, int longTurnCalls)
        {
            var report = new StringBuilder();
            report.AppendLine("# Vulcan Code GPT 缓存排查").AppendLine();
            report.AppendLine("- 生成时间（设备本地） " + DateTimeOffset.Now.ToString("yyyy-MM-dd HH:mm:ss zzz", Invariant));
            report.AppendLine(String.Format(Invariant, "- 扫描到 {0} 份会话元数据，其中 {1} 个曾调用 GPT。GPT 对话成功 {2} 次，确认服务入口 {3} 次。", sessions, gptSessions, gptCalls, routeKnown));
            report.AppendLine(String.Format(Invariant, "- 可用的 GPT 成功 Responses 请求体 {0} 份。首项为 developer 的有 {1} 份，带非空顶层 instructions 的有 {2} 份。",
                traceTotals.Values.Sum(total => total.Success), traceTotals.Values.Sum(total => total.SuccessDeveloper), traceTotals.Values.Sum(total => total.SuccessInstructions)));
            report.AppendLine(String.Format(Invariant, "- {0} 个 GPT 会话只保留独立错误追踪。核对到 {1} 份失败请求体，首项为 developer 的有 {2} 份，带非空顶层 instructions 的有 {3} 份。",
                sessionsWithErrorRingOnly, traceTotals.Values.Sum(total => total.Failure), traceTotals.Values.Sum(total => total.FailureDeveloper), traceTotals.Values.Sum(total => total.FailureInstructions)));
            report.AppendLine(String.Format(Invariant, "- 在 GPT 会话日志中发现 {0} 次成功压缩及 {1} 次成功的原生内嵌读图。", compactions, imagesRead));
            report.AppendLine(String.Format(Invariant, "- 命中率 = Σ缓存读取 / Σ输入。低命中阈值 < {0}%。长回合至少有 {1} 次用量已知的成功请求。入口缺失写为未知。", lowPercent, longTurnCalls));
            foreach (var issue in issues.OrderBy(entry => entry.Key)) report.AppendLine("- " + issue.Key + " " + issue.Value);

            if (traceTotals.Count > 0)
            {
                report.AppendLine().AppendLine("## 实际请求结构").AppendLine();
                report.AppendLine("| 模型与入口 | 成功抓包 | 首项 developer | 顶层 instructions | 失败抓包 | 首项 developer | 顶层 instructions |");
                report.AppendLine("|---|---:|---:|---:|---:|---:|---:|");
                foreach (var row in traceTotals.OrderBy(entry => entry.Key))
                {
                    TraceCount tally = row.Value;
                    report.AppendLine(String.Format(Invariant, "| {0} | {1} | {2} | {3} | {4} | {5} | {6} |",
                        row.Key, tally.Success, tally.SuccessDeveloper, tally.SuccessInstructions,
                        tally.Failure, tally.FailureDeveloper, tally.FailureInstructions));
                }
            }

            report.AppendLine().AppendLine("## 相邻续轮证据").AppendLine();
            report.AppendLine("比较同会话、同回合、同模型和连接的相邻成功生成请求，两次均须有用量。特征可重叠。旧输入保留表示前次 input 仍完整位于本次开头，且请求其余正文字段相同。上游缓存断点和缓存可用性仍会影响命中。重复读图和压缩记录用于核对发生时点。").AppendLine();
            report.AppendLine("| 模型与入口 | 续轮低 / 其余 | 无请求对 低 / 其余 | 旧输入保留 低 / 其余 | 旧输入改变 低 / 其余 | 工具或参数变化 低 / 其余 | 仅顶层指令变化 低 / 其余 | 旧图片减少 低 / 其余 |");
            report.AppendLine("|---|---:|---:|---:|---:|---:|---:|---:|");
            foreach (var group in pairs.GroupBy(pair => pair.After.Route).OrderBy(group => group.Key))
                report.AppendLine("| " + group.Key + " | " + Split(group, pair => true) + " | " + Split(group, pair => !pair.HasWire) +
                    " | " + Split(group, pair => pair.Shape == "旧输入保留") + " | " + Split(group, pair => pair.FirstDifference != null) +
                    " | " + Split(group, pair => pair.Shape == "工具定义变化" || pair.Shape == "请求参数变化") +
                    " | " + Split(group, pair => pair.Shape == "仅顶层指令变化") + " | " + Split(group, pair => pair.MissingImages > 0) + " |");

            report.AppendLine().AppendLine("| 模型与入口 | 续轮低 / 其余 | 新增内嵌读图 低 / 其余 | 重复读图 低 / 其余 | 压缩或保留边界推进 低 / 其余 | 日志系统提示词变化 低 / 其余 | 日志工具变化 低 / 其余 |");
            report.AppendLine("|---|---:|---:|---:|---:|---:|---:|");
            foreach (var group in pairs.GroupBy(pair => pair.After.Route).OrderBy(group => group.Key))
                report.AppendLine("| " + group.Key + " | " + Split(group, pair => true) +
                    " | " + Split(group, pair => pair.NewImage) + " | " + Split(group, pair => pair.ReRead) +
                    " | " + Split(group, pair => pair.Compaction || pair.Trimmed) + " | " + Split(group, pair => pair.LogicalSystemChanged) +
                    " | " + Split(group, pair => pair.LogicalToolsChanged) + " |");

            report.AppendLine().AppendLine("### 低命中样例").AppendLine();
            report.AppendLine("| 会话 / 回合 | 时间 | 模型与入口 | 前次 → 本次 | 本次缓存读取 / 输入 | 物理请求比较 | 同期特征 |");
            report.AppendLine("|---|---|---|---|---:|---|---|");
            foreach (Pair pair in pairs.Where(pair => pair.Low)
                .OrderByDescending(pair => pair.HasWire)
                .ThenByDescending(pair => pair.After.Input - pair.After.Cached).Take(MaxExamples))
            {
                var facts = new List<string>();
                if (pair.ReRead) facts.Add("重读已有路径");
                else if (pair.NewImage) facts.Add("新增内嵌读图");
                if (pair.MissingImages > 0) facts.Add("请求旧图片项减少 " + pair.MissingImages);
                if (pair.Compaction) facts.Add("压缩完成");
                if (pair.Trimmed) facts.Add("历史保留边界推进");
                if (pair.LogicalSystemChanged) facts.Add("日志系统提示词变化");
                if (pair.LogicalToolsChanged) facts.Add("日志工具变化");
                if (pair.LogicalRouteChanged) facts.Add("日志路线指纹变化");
                if (pair.InstructionsChanged) facts.Add("顶层 instructions 变化");
                report.AppendLine(String.Format(Invariant, "| {0} / {1} | {2} | {3} | {4} → {5} | {6:N0} / {7:N0} | {8}{9} | {10} |",
                    pair.Session, pair.After.Turn, Time(pair.After.Terminal), pair.After.Route, Rate(pair.Before.Cached, pair.Before.Input),
                    Rate(pair.After.Cached, pair.After.Input), pair.After.Cached, pair.After.Input, pair.Shape,
                    pair.FirstDifference == null ? "" : "，" + pair.FirstDifference, facts.Count == 0 ? "—" : String.Join("、", facts)));
            }

            report.AppendLine().AppendLine("## 长回合").AppendLine();
            report.AppendLine("| 会话 | 回合 | 模型与入口 | 已知 / 成功 | 已知输入 | 缓存读取 | 命中率 | 零命中请求 | 最大单次输入 | 最后时间 | 回合低命中 | 低命中续轮 | 其中有追踪对 | 其中重读图 | 其中压缩或裁剪 |");
            report.AppendLine("|---|---:|---|---:|---:|---:|---:|---:|---:|---|---|---:|---:|---:|---:|");
            foreach (string row in turnRows) report.AppendLine(row);
            if (turnRows.Count == 0) report.AppendLine().AppendLine("没有达到长回合阈值的记录。");

            report.AppendLine().AppendLine("## 全部已识别会话").AppendLine();
            report.AppendLine("| 会话 | 模型与入口 | 已知 / 成功 | 已知输入 | 缓存读取 | 命中率 | 零命中请求 | 最大单次输入 | 最后时间 |");
            report.AppendLine("|---|---|---:|---:|---:|---:|---:|---:|---|");
            foreach (string row in sessionRows) report.AppendLine(row);

            report.AppendLine().AppendLine("## 用量库全局汇总").AppendLine();
            report.AppendLine("这里按用量库统计独立的成功对话请求，包含无法关联到会话日志的记录。与会话表有重叠。").AppendLine();
            report.AppendLine("| 模型与入口 | 已知 / 成功 | 已知输入 | 缓存读取 | 命中率 | 零命中请求 | 最大单次输入 |");
            report.AppendLine("|---|---:|---:|---:|---:|---:|---:|");
            foreach (var item in ledgerTotals.OrderBy(entry => entry.Key)) report.AppendLine("| " + item.Key + " | " + item.Value.Cells + " |");
            return report.ToString();
        }

        // Reads one bounded JSON file through a shared read handle. Trace checksums protect against concurrent slot reuse.
        // 通过共享只读句柄读取一个有限大小的 JSON 文件，追踪校验和用于防止环槽并发复用造成误配。
        private JsonObject ReadJson(string path, string sha256 = null)
        {
            using (FileStream file = Open(path))
            {
                if (file.Length > MaxFileBytes) throw new InvalidDataException("File exceeds the inspection limit.");
                if (sha256 != null)
                {
                    using (SHA256 hash = SHA256.Create())
                        if (!String.Equals(Hex(hash.ComputeHash(file)), sha256, StringComparison.OrdinalIgnoreCase))
                            throw new InvalidDataException("Trace checksum differs from the committed pointer.");
                    file.Position = 0;
                }
                using (var reader = new StreamReader(file, Encoding.UTF8, true)) return Parse(reader.ReadToEnd());
            }
        }

        // Returns an exact JSON object without exposing any parse-error text to the report.
        // 返回确切的 JSON 对象，报告不包含解析错误原文。
        private JsonObject Parse(string value) { return json.DeserializeObject(value) as JsonObject; }

        // Canonicalizes objects by ordinal keys and preserves ordered JSON arrays for digest comparison.
        // 按序数字典键规范化对象，并保留 JSON 数组的顺序用于摘要比较。
        private static object Canonical(object value)
        {
            var map = value as JsonObject;
            if (map != null)
            {
                var sorted = new SortedDictionary<string, object>(StringComparer.Ordinal);
                foreach (var field in map) sorted.Add(field.Key, Canonical(field.Value));
                return sorted;
            }
            var array = value as object[];
            return array == null ? value : array.Select(Canonical).ToArray();
        }

        // Joins traces only when their reserved schema and physical identifiers match.
        // 只有预留结构版本和物理标识一致时才关联追踪。
        private static bool SameTrace(JsonObject left, JsonObject right)
        {
            return Int(left, "schema_version") == Int(right, "schema_version") && Int(left, "trace_sequence") == Int(right, "trace_sequence") &&
                Int(left, "api_call_id") == Int(right, "api_call_id") && Int(left, "attempt_index") == Int(right, "attempt_index");
        }

        // A provider/model/connection change ends a comparison baseline. Known service entry IDs must also agree.
        // 供应商、模型或连接变化会结束比较基线。已知的服务入口也须一致。
        private static bool SameRoute(Call before, Call after)
        {
            return before.Provider == after.Provider && before.Model == after.Model && before.Profile == after.Profile &&
                !String.IsNullOrEmpty(before.Connection) && before.Connection == after.Connection &&
                (before.Entry == null || after.Entry == null || before.Entry == after.Entry);
        }

        // Aggregates only success events with explicit input and cache-read fields.
        // 汇总成功事件，并且只用有明确输入和缓存读取字段的事件计算比例。
        private static Usage Summarize(IEnumerable<Call> calls)
        {
            var usage = new Usage();
            foreach (Call call in calls.Where(call => call.Status == "completed")) usage.Add(call.Input, call.Cached);
            return usage;
        }

        // Counts a feature in the low-cache cohort and in the remaining cohort.
        // 分别统计低命中组和其余组中的某个特征。
        private static string Split(IEnumerable<Pair> group, Func<Pair, bool> select)
        {
            return group.Count(pair => pair.Low && select(pair)) + " / " + group.Count(pair => !pair.Low && select(pair));
        }

        // Returns the shape counters for one safe route label.
        // 返回一个安全线路标签所对应的请求形状计数。
        private TraceCount TraceTotal(string route)
        {
            TraceCount total;
            if (!traceTotals.TryGetValue(route, out total)) traceTotals.Add(route, total = new TraceCount());
            return total;
        }

        // Small helpers preserve typed fields, redact unsafe identifiers, and render local time or an explicit unknown.
        // 这些小函数用于保持字段类型、过滤不安全标识，并显示本地时间或明确的未知值。
        private static FileStream Open(string path) { return File.Open(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete); }
        private static bool ReadError(Exception error) { return error is IOException || error is InvalidDataException || error is UnauthorizedAccessException || error is ArgumentException || error is InvalidOperationException || error is FormatException; }
        private void Issue(string code) { int count; issues.TryGetValue(code, out count); issues[code] = count + 1; }
        private static object Get(JsonObject value, string field) { object item; return value != null && value.TryGetValue(field, out item) ? item : null; }
        private static JsonObject Obj(JsonObject value, string field) { return Get(value, field) as JsonObject; }
        private static string Str(JsonObject value, string field) { return Get(value, field) as string; }
        private static long Int(JsonObject value, string field) { return Integer(Convert.ToString(Get(value, field), Invariant)); }
        private static long Integer(string value) { long result; return Int64.TryParse(value, NumberStyles.Integer, Invariant, out result) ? result : -1; }
        private static bool IsGpt(string value) { return value != null && value.StartsWith("gpt-", StringComparison.OrdinalIgnoreCase); }
        private static bool Changed(string before, string after) { return before != null && after != null && before != after; }
        private static string Label(string value) { return value != null && SafeId.IsMatch(value) ? value : "未知"; }
        private static string RouteLabel(string model, string provider, string entry) { return Label(model) + " · " + Label(provider) + "/" + Label(entry); }
        private string Digest(object value) { return Hash(json.Serialize(Canonical(value))); }
        private static string Hash(string value) { using (SHA256 hash = SHA256.Create()) return Hex(hash.ComputeHash(Encoding.UTF8.GetBytes(value))); }
        private static string Hex(byte[] bytes) { return BitConverter.ToString(bytes).Replace("-", "").ToLowerInvariant(); }
        private static string Rate(long cached, long input) { return input > 0 ? (100.0 * cached / input).ToString("0.0", Invariant) + "%" : "未知"; }
        private static string Time(long stamp) { return stamp > 0 && stamp <= 253402300799999L ? DateTimeOffset.FromUnixTimeMilliseconds(stamp).ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss", Invariant) : "未知"; }
    }
}
'@
}

# Write exactly one new report and keep session files open only for reading.
# 只新建一份报告，会话文件始终只以读取方式打开。
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReportPath)
Write-Host '正在读取 Vulcan Code 会话和缓存用量…'
$report = [VulcanCode.CacheInspection]::Run($DataRoot, $LowCachePercent, $LongTurnCalls)
$file = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
try {
    $writer = New-Object IO.StreamWriter($file, (New-Object Text.UTF8Encoding($true)))
    try { $writer.Write($report) } finally { $writer.Dispose() }
} finally {
    $file.Dispose()
}
Write-Output $destination
