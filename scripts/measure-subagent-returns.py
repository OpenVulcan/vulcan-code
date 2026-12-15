"""Measure the opt-in kernel benchmark on Windows using CPython and process counters."""

import ctypes
import json
import math
import re
import subprocess
import sys


def counters(process):
    # CPython owns this handle until the Popen instance is collected.
    handle = ctypes.c_void_p(int(process._handle))
    io = (ctypes.c_ulonglong * 6)()
    if not ctypes.windll.kernel32.GetProcessIoCounters(handle, ctypes.byref(io)):
        raise ctypes.WinError()
    # PROCESS_MEMORY_COUNTERS begins with two DWORDs followed by PeakWorkingSetSize.
    class Memory(ctypes.Structure):
        _fields_ = [
            ("size", ctypes.c_uint32),
            ("faults", ctypes.c_uint32),
            ("peak", ctypes.c_size_t),
            ("rest", ctypes.c_size_t * 7),
        ]

    memory = Memory()
    memory.size = ctypes.sizeof(memory)
    if not ctypes.windll.psapi.GetProcessMemoryInfo(handle, ctypes.byref(memory), memory.size):
        raise ctypes.WinError()
    return io[3], io[4], memory.peak


def measure(executable):
    rows = {}
    args = [executable, "benchmark_parallel_child_publication", "--ignored",
            "--nocapture", "--test-threads=1"]
    with subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as process:
        before = None
        for raw in process.stdout:
            line = raw.decode("utf8", "replace").strip()
            if line.startswith("BEGIN "):
                before = counters(process)
            if line.startswith("END "):
                read, written, peak = counters(process)
                match = re.fullmatch(r"END (\d+) loads=(\d+) wait_us=(\d+) samples_us=(.*)", line)
                if not match or before is None:
                    raise RuntimeError("Unpaired benchmark markers")
                width, loads, wait, samples = match.groups()
                values = json.loads(samples)
                if len(values) != int(width):
                    raise RuntimeError("Incomplete benchmark batch")
                delta = read - before[0], written - before[1]
                rows.setdefault(int(width), []).append((int(loads), int(wait), values, delta, peak))
                line += f" io={delta} peak={peak}"
                before = None
            print(line, flush=True)
        if process.wait() or before is not None or not rows:
            raise RuntimeError("Benchmark failed or no complete batches were found")
    for width, batches in sorted(rows.items()):
        samples = sorted(value for batch in batches for value in batch[2])
        count = len(samples)
        print(json.dumps({
            "concurrency": width,
            "samples": count,
            "p50_p95_p99_ms": [round(samples[math.ceil(count * q) - 1] / 1000, 2)
                               for q in (0.5, 0.95, 0.99)],
            "full_reads": sum(batch[0] for batch in batches),
            "mean_writer_wait_ms": round(sum(batch[1] for batch in batches) / 1000 / count, 2),
            "read_write_mib": [round(sum(batch[3][i] for batch in batches) / 2**20, 2)
                               for i in (0, 1)],
            "peak_working_set_mib": round(max(batch[4] for batch in batches) / 2**20, 2),
        }))


if __name__ == "__main__":
    if sys.platform != "win32" or len(sys.argv) != 2:
        raise SystemExit("Usage on Windows: python scripts/measure-subagent-returns.py <kernel-test.exe>")
    measure(sys.argv[1])
